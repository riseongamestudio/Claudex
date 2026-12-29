import { readFileSync, readdirSync, lstatSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, join, resolve as absolute } from 'node:path';
import { request } from 'node:http';
import { spawn } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { failure } from './outcome.mjs';
import { beforeWrite, remainingMs, throwIfStopped, WRITE_RESERVE_MS } from './call-time.mjs';
import { defaultStatePath } from './state-directory.mjs';

// A chat of Claude Desktop can go on in a background process (`claude --bg --resume`).
// That process registers as `cli` under a title of its own, but the chat is still the
// one in Desktop: its card there, not the process, tells what the conversation is.
const DESKTOP = new Set(['claude-desktop', 'claude-desktop-3p']);
const CARDS = 'claude-code-sessions';

function list(directory) {
  try { return readdirSync(directory).map(name => join(directory, name)); } catch { return []; }
}

function cardDirectories(env = process.env) {
  if (process.platform === 'win32') return [
    ...(env.LOCALAPPDATA ? list(join(env.LOCALAPPDATA, 'Claude-Data')).map(profile => join(profile, CARDS)) : []),
    ...(env.APPDATA ? [join(env.APPDATA, 'Claude', CARDS)] : []),
  ];
  return [join(homedir(), 'Library', 'Application Support', 'Claude', CARDS)];
}

const uuid = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i;

// Desktop may mirror a card across profiles. Title/archive changes do not
// necessarily move lastActivityAt. Never resurrect a superseded session ID.
const cachedCards = new Map();
function cardFields(file, local) {
  const meta = lstatSync(file, { bigint: true });
  if (!meta.isFile() || meta.size > 16n * 1024n * 1024n) return null;
  const stamp = [meta.ino, meta.mtimeNs, meta.ctimeNs, meta.size].join(':');
  const saved = cachedCards.get(file);
  if (saved?.stamp === stamp) return saved.fields;
  const c = JSON.parse(readFileSync(file, 'utf8'));
  if (c?.sessionId !== local || c.recordKind !== 'ccd') return null;
  // Cache only discovery fields, never card content, prompts or account data.
  const fields = { id: c.cliSessionId, local, archived: c.isArchived, activity: Number(c.lastActivityAt) || 0,
    at: Math.max(...['lastActivityAt', 'titleSetAtMs', 'archiveSetAtMs'].map(k => Number(c[k]) || 0)),
    title: typeof c.title === 'string' ? c.title : '', cwd: typeof c.cwd === 'string' ? c.cwd : '' };
  if (cachedCards.size >= 4096) cachedCards.clear();
  cachedCards.set(file, { stamp, fields });
  return fields;
}

export function desktopCards(directories = cardDirectories()) {
  const cards = new Map(), deleted = new Map();
  for (const file of directories.flatMap(list).flatMap(list).flatMap(list)) {
    const local = basename(file, '.json');
    if (local.startsWith('deleted_') && uuid.test(local.slice(8))) {
      const key = 'local_' + local.slice(8);
      try { deleted.set(key, Math.max(deleted.get(key) ?? 0, lstatSync(file).mtimeMs)); }
      catch { deleted.set(key, Infinity); }
      continue;
    }
    if (!local.startsWith('local_') || !uuid.test(local.slice(6)) || !file.endsWith('.json')) continue;
    let card;
    try { card = cardFields(file, local); } catch { continue; }
    if (!card) continue;
    const prior = cards.get(local);
    if (prior && prior.at > card.at) continue;
    const conflict = prior?.at === card.at && (prior.conflict || prior.id !== card.id || prior.archived !== card.archived);
    cards.set(local, { ...card, conflict: !!conflict });
  }
  const byId = new Map();
  for (const card of cards.values()) {
    if (!uuid.test(card.id) || deleted.get(card.local) >= card.activity) continue;
    if (byId.has(card.id)) card.conflict = true;
    byId.set(card.id, card);
  }
  return byId;
}

export function desktopTitles(wanted, directories) {
  if (!wanted.size) return new Map();
  return new Map([...desktopCards(directories)].filter(([id, c]) => wanted.has(id) && !c.conflict)
    .map(([id, c]) => [id, c.title]));
}

export function sleepingChats(live, directories) {
  const ids = new Set(live.map(s => s.session_id));
  return [...desktopCards(directories).values()]
    .filter(c => !ids.has(c.id) && !c.conflict && c.archived === false && c.title)
    .sort((a, b) => b.at - a.at)
    .map(c => ({ session_id: c.id, title: c.title, cwd: c.cwd, entrypoint: 'claude-desktop', status: 'sleeping' }));
}

// Same background-only link as Claudex's native show_in_claude. This only
// selects an existing card: no text, permissions, CLI resume or new session.
async function openCard(local, env) {
  const url = 'claude://claude.ai/epitaxy' + (local ? '/' + local : '');
  let programs = [];
  if (process.platform === 'darwin') programs = [['/usr/bin/open', ['-g', url]]];
  if (process.platform === 'win32' && env.LOCALAPPDATA) {
    const apps = list(join(env.LOCALAPPDATA, 'Microsoft', 'WindowsApps'))
      .filter(dir => basename(dir).startsWith('Claude_')).map(dir => join(dir, 'claude-desktop.exe'));
    programs = [...apps, join(env.LOCALAPPDATA, 'AnthropicClaude', 'claude.exe')].map(exe => [exe, ['--startup', url]]);
  }
  for (const [exe, args] of programs) {
    const launched = await new Promise(resolve => {
      const child = spawn(exe, args, { shell: false, stdio: 'ignore', windowsHide: true });
      child.once('error', () => resolve(false));
      child.once('spawn', () => { child.unref(); resolve(true); });
    });
    if (launched) return;
  }
  throw failure('Claude Desktop could not open the saved conversation. Open it in Desktop and retry. No message was sent.', 'target_unavailable');
}

// Desktop may still be displaying a session whose process was evicted. In
// that case selecting the same card is a no-op. Mirror the native host's
// rouse path: go to the session list and reselect the original card once.
// This phase never carries a message. The caller reserves and writes only
// after verifying its own endpoint.
const opening = new Map();
export async function resolveOrWake(id, resolve, { env = process.env, signal, directories, open = openCard,
  turnMs = 6000, settleMs = 1000, pollMs = 250, wakeMs = 32000, peerRelay } = {}) {
  try { return await resolve(); }
  catch (error) {
    if (error.reason !== 'target_unavailable') throw error;
    const lookup = () => desktopCards(directories ?? cardDirectories(env)).get(id);
    const card = lookup();
    if (!card || card.conflict || card.archived !== false) throw error;
    throwIfStopped(signal);
    if (remainingMs(signal) < WRITE_RESERVE_MS + 1000) throw failure('Not enough time to wake Claude Desktop. No message was sent.', 'target_unverified');
    const checkCard = () => {
      const current = lookup();
      if (!current || current.conflict || current.archived !== false || current.local !== card.local)
        throw failure('Claude Desktop conversation changed while waking. No message was sent.', 'target_changed');
    };
    let launch = opening.get(id);
    if (launch && launch.local !== card.local)
      throw failure('Claude Desktop conversation changed while waking. No message was sent.', 'target_changed');
    if (!launch) {
      launch = { local: card.local, first: open(card.local, env), users: 0 };
      opening.set(id, launch);
    }
    launch.users++;
    try {
      await launch.first;
      const start = performance.now();
      const left = () => Math.min(wakeMs - (performance.now() - start), remainingMs(signal) - WRITE_RESERVE_MS);
      while (left() > 0) {
        await delay(Math.min(pollMs, left()), undefined, { signal });
        throwIfStopped(signal);
        let endpoint;
        try { endpoint = await resolve(); }
        catch (e) {
          if (e.reason !== 'target_unavailable') throw e;
          if (peerRelay && performance.now() - start >= turnMs) {
            const relay = await peerRelay(card, signal);
            peerRelay = undefined;
            if (relay) {
              checkCard();
              throwIfStopped(signal);
              return { sessionId: id, peerRelay: relay };
            }
          }
          if (!launch.reselect && performance.now() - start >= turnMs && left() > settleMs + pollMs) {
            checkCard();
            throwIfStopped(signal);
            launch.reselect = (async () => {
              await open('', env);
              // Restore the selected card even if a caller cancels while the
              // list is opening. Never restore a deleted or reassigned card.
              await delay(settleMs);
              checkCard();
              await open(card.local, env);
            })();
          }
          await launch.reselect;
          continue;
        }
        if (endpoint.sessionId !== id || !DESKTOP.has(endpoint.entrypoint))
          throw failure('Claude Desktop session changed while waking. No message was sent.', 'target_changed');
        checkCard();
        throwIfStopped(signal);
        return endpoint;
      }
      throw failure('Claude Desktop did not register its inbox after waking. No message was sent. Verify the session before retrying.', 'target_unavailable');
    } finally { if (--launch.users === 0) opening.delete(id); }
  }
}

// The Desktop governor can leave even a reselected card paused. Claudex can
// ask Desktop's own send_message to start it. Only pass a reservation reference
// over the app's private loopback connection, never credentials in a URL,
// message text, a workspace path, or a prompt on the helper conversation.
function localRequest(place, path, data, signal, waitMs) {
  const body = Buffer.from(JSON.stringify(data));
  return new Promise((resolve, reject) => {
    const req = request({ host: '127.0.0.1', port: place.port, path, method: 'POST', agent: false,
      signal: AbortSignal.any([AbortSignal.timeout(waitMs), ...(signal ? [signal] : [])]),
      headers: { Authorization: 'Bearer ' + place.token, 'Content-Type': 'application/json', 'Content-Length': body.length } },
    res => {
      let response = '';
      res.setEncoding('utf8');
      res.on('error', reject);
      res.on('data', chunk => { response += chunk; if (response.length > 4096) res.destroy(new Error('Invalid relay reply')); });
      res.on('end', () => {
        try {
          const result = JSON.parse(response);
          if (res.statusCode !== 200 || result.epoch !== place.epoch) throw Error('Relay changed');
          resolve(result);
        } catch (error) { reject(error); }
      });
    });
    req.on('error', reject);
    req.end(body);
  });
}

function localRelay(stateDir, home) {
  if (absolute(stateDir) !== absolute(defaultStatePath(home))) return;
  let place;
  try {
    const file = join(home, '.claudex', 'claude-relay', 'active.json');
    const stat = lstatSync(file);
    if (!stat.isFile() || stat.size > 4096) return;
    place = JSON.parse(readFileSync(file, 'utf8'));
    const port = /^http:\/\/127\.0\.0\.1:(\d{1,5})$/.exec(place.url)?.[1];
    if (!port || +port > 65535 || +port < 1 || place.schemaVersion !== 1 ||
        !/^[a-f0-9]{64}$/.test(place.token) || !/^[a-f0-9]{32}$/.test(place.epoch)) return;
    place.port = +port;
    return place;
  } catch { return; }
}

// Reading an earlier attempt must never open a card, submit a prompt or
// overwrite the original transport outcome. Only the receiving history can
// promote a queue receipt or a timeout. No message content crosses this API.
export async function reconcileClaudeReceipt(record, signal, stateDir, home = homedir()) {
  if (!record || record.manual || record.direction !== 'to_claude' ||
      record.route?.from?.kind !== 'codex' || record.route?.to?.kind !== 'claude' ||
      !(record.status === 'uncertain' || (record.status === 'submitted' &&
        record.receipt?.method === 'claude_mod' && record.receipt.status === 'queued'))) return record;
  const place = localRelay(stateDir, home);
  if (!place || remainingMs(signal) < 1500) return record;
  try {
    const reply = await localRequest(place, '/claude/peer-receipt', {
      sender: record.route.from.id, target: record.route.to.id, message_id: record.id,
    }, signal, 1500);
    if (reply.received !== true) return record;
    const verified = { ...record, status: 'submitted', interrupted: false, receipt: {
      method: record.receipt?.method ?? 'claude_desktop', status: 'written', acknowledged: true, observed: true,
    } };
    delete verified.error;
    return verified;
  } catch { return record; }
}

export async function desktopPeerRelay(card, signal, stateDir, home = homedir()) {
  const place = localRelay(stateDir, home);
  if (!place) return;
  try {
    const ready = await localRequest(place, '/claude/peer-ready', { target: card.id, local: card.local }, signal, 1500);
    if (ready.ready !== true) return;
  } catch { return; }
  return async ({ sender, messageId, attemptId }) => {
    beforeWrite(signal);
    let reply;
    try {
      reply = await localRequest(place, '/claude/peer-wake', { target: card.id, local: card.local,
        sender, message_id: messageId, attempt_id: attemptId }, signal, 46000);
    } catch { /* A lost response after dispatch is never a safe retry. */ }
    if (reply?.attempt_id === attemptId && reply.status === 'received')
      return { status: 'written', method: 'claude_desktop', acknowledged: true, observed: true };
    if (reply?.attempt_id === attemptId && reply.status === 'not_sent')
      throw failure('Claude Desktop could not verify the sleeping chat or its helper. No message was sent.', 'target_unavailable');
    throw failure('Claude Desktop did not confirm the peer message. Inspect the original receipt before retrying.',
      'delivery_unconfirmed', { deliveryUnknown: true });
  };
}

/** Public descriptions of live sessions, each named as the chat a person sees. */
export function asChats(sessions, directories) {
  const wanted = new Set(sessions.filter(session => !DESKTOP.has(session.entrypoint)).map(session => session.sessionId));
  const titles = desktopTitles(wanted, directories);
  return sessions.map(session => titles.has(session.sessionId)
    ? { ...session, entrypoint: 'claude-desktop', name: titles.get(session.sessionId) || session.name } : session);
}
