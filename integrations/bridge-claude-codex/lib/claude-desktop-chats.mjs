import { readFileSync, readdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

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

/** Titles by conversation ID, of the wanted ones that are chats of Claude Desktop. */
export function desktopTitles(wanted, directories = cardDirectories()) {
  const found = new Map();
  if (!wanted.size) return found;
  const files = directories.flatMap(list).flatMap(list).flatMap(list)
    .filter(file => /[\\/]local_[^\\/]+\.json$/.test(file));
  for (const file of files) {
    let card;
    try { card = JSON.parse(readFileSync(file, 'utf8')); } catch { continue; }
    if (!card || !wanted.has(card.cliSessionId)) continue;
    // Each account keeps its own copy; the one used last knows the title.
    const at = Number(card.lastActivityAt) || 0;
    const known = found.get(card.cliSessionId);
    if (!known || known.at < at) found.set(card.cliSessionId, { at, title: typeof card.title === 'string' ? card.title : '' });
  }
  return new Map([...found].map(([id, { title }]) => [id, title]));
}

/** Public descriptions of live sessions, each named as the chat a person sees. */
export function asChats(sessions, directories) {
  const wanted = new Set(sessions.filter(session => !DESKTOP.has(session.entrypoint)).map(session => session.sessionId));
  const titles = desktopTitles(wanted, directories);
  return sessions.map(session => titles.has(session.sessionId)
    ? { ...session, entrypoint: 'claude-desktop', name: titles.get(session.sessionId) || session.name } : session);
}
