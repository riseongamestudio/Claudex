import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { resolveCodexExecutable, nativeMacExecutable } from '../lib/codex-binary.mjs';

function mac(files, { links = {}, ...options } = {}) {
  const present = new Set(files), native = new Set(options.native ?? files);
  return resolveCodexExecutable({ platform: 'darwin', arch: 'arm64', homeDir: '/Users/test',
    env: { PATH: '/opt/homebrew/bin:/usr/local/bin' },
    exists: name => present.has(name), nativeMac: name => native.has(name),
    realpath: name => { const value = links[name] ?? name; if (!present.has(value)) throw new Error('missing'); return value; },
    ...Object.fromEntries(Object.entries(options).filter(([key]) => key !== 'native')) });
}

test('macOS direct Homebrew native and explicit override preserve exact installation', () => {
  assert.equal(mac(['/opt/homebrew/bin/codex']), '/opt/homebrew/bin/codex');
  assert.equal(mac(['/private/custom/codex'], { env: { PATH: '/opt/homebrew/bin', CLAUDE_CODEX_BRIDGE_CODEX_BIN: '/private/custom/codex' } }), '/private/custom/codex');
  assert.equal(mac(['/opt/homebrew/bin/codex'], { env: { PATH: '/opt/homebrew/bin', CLAUDE_CODEX_BRIDGE_CODEX_BIN: '/missing/codex' } }), null);
  assert.equal(mac(['/opt/homebrew/bin/codex'], { env: { PATH: '/opt/homebrew/bin', CLAUDE_CODEX_BRIDGE_CODEX_BIN: 'codex' } }), null);
});

test('macOS npm JS symlink resolves optional platform package without running the shim', () => {
  const wrapper = '/opt/homebrew/lib/node_modules/@openai/codex/bin/codex.js';
  const binary = '/opt/homebrew/lib/node_modules/@openai/codex/node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex';
  assert.equal(mac([wrapper, binary], { links: { '/opt/homebrew/bin/codex': wrapper }, native: [binary] }), binary);
});

test('macOS npm legacy vendor layout and x64 optional package are found', () => {
  const root = '/usr/local/lib/node_modules/@openai/codex';
  const binary = `${root}/vendor/x86_64-apple-darwin/codex/codex`;
  assert.equal(mac([binary], { arch: 'x64' }), binary);
});

test('macOS Codex app fallback works without changing PATH, shell wrappers are refused', () => {
  const bundled = '/Applications/Codex.app/Contents/Resources/codex';
  assert.equal(mac([bundled], { env: { PATH: '' } }), bundled);
  const user = '/Users/test/Applications/Codex.app/Contents/Resources/codex';
  assert.equal(mac([user], { env: { PATH: '' } }), user);
  assert.equal(mac(['/opt/homebrew/bin/codex'], { native: [] }), null);
});

test('Mach-O/universal signatures accepted, shell/JS/PE/ELF rejected without execution', t => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-native-image-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const file = path.join(root, 'codex');
  for (const header of ['cffaedfe', 'feedfacf', 'cafebabe', 'bebafeca']) {
    fs.writeFileSync(file, Buffer.from(header, 'hex'), { mode: 0o700 });
    assert.equal(nativeMacExecutable(file), true);
  }
  for (const data of ['#!/bin/sh\n', '#!/usr/bin/env node\n', 'MZbinary', '\x7fELF', '']) {
    fs.writeFileSync(file, data);
    assert.equal(nativeMacExecutable(file), false);
  }
});

test('Windows direct codex.exe and override behavior stay unchanged', () => {
  const native = path.join('C:/native', 'codex.exe');
  assert.equal(resolveCodexExecutable({ platform: 'win32', env: { PATH: 'C:/native' },
    exists: name => name === native }), native);
  assert.equal(resolveCodexExecutable({ platform: 'win32', env: { CLAUDE_CODEX_BRIDGE_CODEX_BIN: 'C:/pinned/codex.exe' },
    exists: () => true }), 'C:/pinned/codex.exe');
  assert.equal(resolveCodexExecutable({ platform: 'win32', env: { PATH: 'C:/native', CLAUDE_CODEX_BRIDGE_CODEX_BIN: 'C:/missing.exe' },
    exists: name => name === native }), null);
});
