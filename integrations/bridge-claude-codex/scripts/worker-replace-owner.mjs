#!/usr/bin/env node
// Explicit operator maintenance. Never stops, sends, retries input or changes model/effort.
import { isMainModule } from '../lib/entry-point.mjs';
import { defaultStateDir } from '../lib/state-directory.mjs';
import { ensureCall } from '../lib/call-time.mjs';
import { preparePrivateOwnerReplacement, replacePrivateOwner, recoverPrivateOwner } from '../lib/worker-launch.mjs';

export const USAGE = `Usage:
  node scripts/worker-replace-owner.mjs recover --thread-id UUID
  node scripts/worker-replace-owner.mjs prepare --thread-id UUID --recovery-id UUID --ticket ABSOLUTE_NEW_FILE --authorize-owner-replacement yes
  node scripts/worker-replace-owner.mjs replace --thread-id SAME_UUID --ticket SAME_FILE

prepare is read-only except for the new maintenance intent ticket. It requires an
exact terminal rollout, no user hold/pending/retry, and the exact live process tree.
Only after prepare succeeds may the operator cleanly stop the old host via its
existing stop command. This CLI never stops it. replace refuses until that owner
and its children have exited, then verifies native terminal history and atomically
registers the replacement owner. No input is sent. A maintenance stop is audited
and consumed; pre-existing user stop/pause/cancel is never accepted or cleared.
Use the same CODEX_HOME and CLAUDE_CODEX_BRIDGE_STATE_DIR as the registered owner.
`;

export function parseReplacementArgs(argv) {
  if (argv.length === 1 && argv[0] === '--help') return { help: true };
  const [phase, ...rest] = argv;
  const keys = phase === 'prepare' ? ['thread-id', 'recovery-id', 'ticket', 'authorize-owner-replacement']
    : phase === 'replace' ? ['thread-id', 'ticket'] : phase === 'recover' ? ['thread-id'] : null;
  if (!keys || rest.length % 2) throw new Error('Invalid owner replacement arguments');
  const args = {};
  for (let i = 0; i < rest.length; i += 2) {
    const name = rest[i].startsWith('--') ? rest[i].slice(2) : '';
    if (!keys.includes(name) || Object.hasOwn(args, name) || !rest[i + 1]) throw new Error('Invalid owner replacement arguments');
    args[name] = rest[i + 1];
  }
  if (keys.some(key => !Object.hasOwn(args, key)) || phase === 'prepare' && args['authorize-owner-replacement'] !== 'yes')
    throw new Error('Missing exact owner replacement arguments');
  return { phase, args: { threadId: args['thread-id'], ticketFile: args.ticket,
    ...(phase === 'prepare' ? { recoveryId: args['recovery-id'], authorize: true } : {}) } };
}

export async function runOwnerReplacement({ argv = process.argv.slice(2), env = process.env,
  stdout = process.stdout, stderr = process.stderr, execute, context = {} } = {}) {
  let call;
  try {
    const parsed = parseReplacementArgs(argv);
    if (parsed.help) { stdout.write(USAGE); return 0; }
    call = ensureCall(context.signal);
    const handler = execute ?? (parsed.phase === 'prepare' ? preparePrivateOwnerReplacement : parsed.phase === 'recover' ? recoverPrivateOwner : replacePrivateOwner);
    const result = await handler({ ...parsed.args, config: { env, stateDir: defaultStateDir({ env }) }, signal: call.signal });
    stdout.write(JSON.stringify(result) + '\n'); return 0;
  } catch (error) {
    stdout.write(JSON.stringify({ status: 'owner-replacement-refused', reason: error.reason ?? 'invalid_argument',
      sent: false, stopped: false, ...(error.deliveryUnknown ? { inspect_only: true } : {}) }) + '\n');
    stderr.write(error.reason ? error.message + '\n' : 'Invalid owner replacement invocation. Use --help.\n');
    return 1;
  } finally { call?.dispose(); }
}

if (isMainModule(import.meta.url)) process.exitCode = await runOwnerReplacement();
