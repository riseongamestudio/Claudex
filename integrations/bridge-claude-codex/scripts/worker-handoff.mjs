#!/usr/bin/env node
// Runner integration only. No conversation identity or user authority is forged.
import { isMainModule } from '../lib/entry-point.mjs';
import { defaultStateDir } from '../lib/state-directory.mjs';
import { ensureCall } from '../lib/call-time.mjs';
import { releaseWorker, adoptWorker } from '../lib/worker-launch.mjs';

export const USAGE = `Usage:
  node scripts/worker-handoff.mjs release --thread-id UUID --operation-id UUID --owner-pid PID --cwd ABSOLUTE --name "Two words" --model CURRENT_MODEL --effort CURRENT_EFFORT
  node scripts/worker-handoff.mjs adopt --thread-id UUID --operation-id SAME_UUID

release must be called by the old runner, outside its standalone app-server child,
at a completed-turn boundary. It records consent without stopping or sending.
The runner must then close its server and exit, without restarting that UUID.
adopt waits for neither: it refuses while either exact old process is still alive.
It resumes the same UUID once, preserves configuration, and sends no task.
Use the same CODEX_HOME and CLAUDE_CODEX_BRIDGE_STATE_DIR as the installed bridge.
Do not call release from a model tool or paste it into individual worker prompts.
`;

export function parseHandoffArgs(argv) {
  if (argv.length === 1 && argv[0] === '--help') return { help: true };
  const [command, ...rest] = argv;
  if (!['release', 'adopt'].includes(command) || rest.length % 2) throw new Error('Invalid handoff arguments.');
  const allowed = command === 'release' ? ['thread-id', 'operation-id', 'owner-pid', 'cwd', 'name', 'model', 'effort']
    : ['thread-id', 'operation-id'];
  const args = {};
  for (let i = 0; i < rest.length; i += 2) {
    const option = rest[i].startsWith('--') ? rest[i].slice(2) : '';
    const key = option.replaceAll('-', '_');
    if (!allowed.includes(option) || Object.hasOwn(args, key) || !rest[i + 1]) throw new Error('Invalid handoff arguments.');
    args[key] = rest[i + 1];
  }
  if (allowed.some(key => !Object.hasOwn(args, key.replaceAll('-', '_')))) throw new Error('Missing handoff argument.');
  if ('owner_pid' in args) {
    if (!/^[1-9][0-9]*$/.test(args.owner_pid)) throw new Error('Invalid owner PID.');
    args.owner_pid = Number(args.owner_pid);
  }
  return { command, args };
}

export async function runWorkerHandoff({ argv = process.argv.slice(2), env = process.env,
  stdout = process.stdout, stderr = process.stderr, execute, context = {} } = {}) {
  let call;
  try {
    const parsed = parseHandoffArgs(argv);
    if (parsed.help) { stdout.write(USAGE); return 0; }
    call = ensureCall(context.signal);
    const config = { env, stateDir: defaultStateDir({ env }) };
    const handler = execute ?? (parsed.command === 'release' ? releaseWorker : adoptWorker);
    const result = await handler({ args: parsed.args, config, context: { ...context, signal: call.signal } });
    stdout.write(JSON.stringify(result) + '\n');
    return 0;
  } catch (error) {
    const reason = error.reason ?? 'invalid_argument';
    stdout.write(JSON.stringify({ status: 'handoff-refused', reason, sent: false,
      ...(error.deliveryUnknown ? { inspect_only: true } : {}) }) + '\n');
    stderr.write(error.reason ? error.message + '\n' : 'Invalid handoff invocation. Use --help.\n');
    return 1;
  } finally { call?.dispose(); }
}

if (isMainModule(import.meta.url)) process.exitCode = await runWorkerHandoff();
