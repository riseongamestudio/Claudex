// No shell, command-line interpolation, daemon start, or live launch on import.
import { spawn } from 'node:child_process';

export function launchWorker({ python, script, args, spawnProcess = spawn }) {
  if (typeof python !== 'string' || typeof script !== 'string' ||
      !Array.isArray(args) || args.some(value => typeof value !== 'string')) {
    throw new TypeError('python/script paths and an argv string array are required');
  }
  const child = spawnProcess(python, [script, 'run', ...args], {
    detached: true, windowsHide: true, stdio: 'ignore', shell: false,
  });
  child.unref();
  // Caller must register an error handler and verify IPC status, not just PID.
  return child;
}
