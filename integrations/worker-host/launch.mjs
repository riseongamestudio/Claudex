// No shell, command-line interpolation, daemon start, or live launch on import.
import { spawn } from 'node:child_process';

export function cleanEnvironment(environment = process.env) {
  return Object.fromEntries(Object.entries(environment)
    .filter(([name, value]) => !/KEY|TOKEN|PASSW|CREDENTIAL|SECRET/i.test(name) && typeof value === 'string'));
}

export function launchWorker({ python, script, args, env = process.env, spawnProcess = spawn }) {
  if (typeof python !== 'string' || typeof script !== 'string' ||
      !Array.isArray(args) || args.some(value => typeof value !== 'string')) {
    throw new TypeError('python/script paths and an argv string array are required');
  }
  const child = spawnProcess(python, [script, 'run', ...args], {
    detached: true, windowsHide: true, stdio: 'ignore', shell: false, env: cleanEnvironment(env),
  });
  child.unref();
  // Caller must register an error handler and verify IPC status, not just PID.
  return child;
}
