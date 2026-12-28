import assert from 'node:assert/strict';
import test from 'node:test';
import { cleanEnvironment, launchWorker } from './launch.mjs';

test('headless worker gets scrubbed environment without modifying its parent', () => {
  const env = { PATH: 'tools', CODEX_HOME: 'codex', openai_api_key: 'sample-secret', Token: 'sample-token', PASSWORD: 'sample-password' };
  const original = { ...env };
  let call;
  const child = { unref() { this.unrefed = true; } };
  assert.equal(launchWorker({ python: 'python', script: 'worker_host.py', args: ['--name', 'Guard test'], env,
    spawnProcess(...args) { call = args; return child; } }), child);
  assert.deepEqual(call[2].env, { PATH: 'tools', CODEX_HOME: 'codex' });
  assert.equal(call[2].shell, false);
  assert.equal(child.unrefed, true);
  assert.deepEqual(env, original);
  assert.deepEqual(cleanEnvironment({ SECRET: 'sample', CREDENTIAL: 'sample', PASSW: 'sample', PATH: 'tools' }), { PATH: 'tools' });
});
