import { readFileSync, readdirSync, lstatSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, join } from 'node:path';
import { spawn } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { failure } from './outcome.mjs';
import { remainingMs, throwIfStopped, WRITE_RESERVE_MS } from './call-time.mjs';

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
  const url = 'claude://claude.ai/epitaxy/' + local;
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

const opening = new Map();
export async function resolveOrWake(id, resolve, { env = process.env, signal, directories, open = openCard } = {}) {
  try { return await resolve(); }
  catch (error) {
    if (error.reason !== 'target_unavailable') throw error;
    const card = desktopCards(directories ?? cardDirectories(env)).get(id);
    if (!card || card.conflict || card.archived !== false) throw error;
    throwIfStopped(signal);
    if (remainingMs(signal) < WRITE_RESERVE_MS + 1000) throw failure('Not enough time to wake Claude Desktop. No message was sent.', 'target_unverified');
    if (!opening.has(id)) opening.set(id, open(card.local, env));
    const launch = opening.get(id);
    try {
      await launch;
      const stop = Date.now() + Math.min(18000, remainingMs(signal) - WRITE_RESERVE_MS);
      while (Date.now() < stop) {
        await delay(250, undefined, { signal });
        let endpoint;
        try { endpoint = await resolve(); }
        catch (e) { if (e.reason === 'target_unavailable') continue; throw e; }
        if (endpoint.sessionId !== id || !DESKTOP.has(endpoint.entrypoint))
          throw failure('Claude Desktop session changed while waking. No message was sent.', 'target_changed');
        return endpoint;
      }
      throw failure('Claude Desktop did not register its inbox in time. No message was sent. Verify the session before retrying.', 'target_unavailable');
    } finally { if (opening.get(id) === launch) opening.delete(id); }
  }
}

/** Public descriptions of live sessions, each named as the chat a person sees. */
export function asChats(sessions, directories) {
  const wanted = new Set(sessions.filter(session => !DESKTOP.has(session.entrypoint)).map(session => session.sessionId));
  const titles = desktopTitles(wanted, directories);
  return sessions.map(session => titles.has(session.sessionId)
    ? { ...session, entrypoint: 'claude-desktop', name: titles.get(session.sessionId) || session.name } : session);
}
