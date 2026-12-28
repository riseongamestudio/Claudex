// Installer integration tests with private homes and in-process client doubles.
// Neither application's CLI nor the signed-in user's configuration is used.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { main, prepareInstallation, PLUGIN_NAME } from '../scripts/install.mjs';

const release = JSON.parse(fs.readFileSync(new URL('../package.json', import.meta.url))).version;
const currentStamp = new RegExp('^' + release.replaceAll('.', '\\.') + '\\+codex\\.');
const legacy = 'mcp__plugin_codex-claude-desktop-bridge_codex-claude-desktop-bridge';
const current = `mcp__plugin_${PLUGIN_NAME}_${PLUGIN_NAME}`;

function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'claudex-install-keep-'));
  t.after(() => {
    const resolved = fs.realpathSync(root);
    assert.equal(path.dirname(resolved), fs.realpathSync(os.tmpdir()));
    assert.ok(path.basename(resolved).startsWith('claudex-install-keep-'));
    fs.rmSync(resolved, { recursive: true });
  });
  const home = path.join(root, 'Home with spaces');
  fs.mkdirSync(home);
  const env = { HOME: home, USERPROFILE: home, CODEX_HOME: path.join(home, '.codex'),
    CLAUDE_CONFIG_DIR: path.join(home, '.claude'),
    CLAUDE_CODEX_BRIDGE_STATE_DIR: path.join(home, 'bridge-state') };
  const prepared = prepareInstallation({ homeDir: home, env, log() {} });
  // Settings extracts a closed native bundle, not an entire Git checkout.
  const bundle = path.join(home, '.claudex/bridge-bundles/isolated-fixture');
  fs.cpSync(prepared.destination, bundle, { recursive: true });
  // Match the released 1.2.3 stage: these worker files first ship in 1.2.4.
  for (const file of ['lib/claude-desktop-chats.mjs', 'lib/worker-launch.mjs',
    'scripts/worker-handoff.mjs', 'scripts/worker-replace-owner.mjs', 'worker-host/owner_handoff.py', 'worker-host/private_server.py', 'worker-host/worker_guard.py', 'worker-host/worker_lifecycle.py', 'worker-host/worker_health.py', 'worker-host/worker_recovery.py', 'worker-host/worker_rpc.py', 'worker-host/worker_ui.py',
    'worker-host/worker_host.py', 'worker-host/transport.py', 'worker-host/launch.mjs']) {
    fs.unlinkSync(path.join(prepared.destination, file));
  }
  fs.rmdirSync(path.join(prepared.destination, 'worker-host'));
  for (const file of ['package.json', 'config/plugin-source.json',
    '.claude-plugin/plugin.json', '.codex-plugin/plugin.json']) {
    const filename = path.join(prepared.destination, file);
    const doc = JSON.parse(fs.readFileSync(filename, 'utf8'));
    doc.version = '1.2.3+codex.20261228000000000';
    fs.writeFileSync(filename, JSON.stringify(doc, null, 2) + '\n');
  }
  const settings = path.join(env.CLAUDE_CONFIG_DIR, 'settings.json');
  fs.mkdirSync(path.dirname(settings), { recursive: true });
  const permissions = {
    allow: ['Read', `${legacy}__list_codex_threads`],
    ask: [`${legacy}__send_to_codex`], deny: [`${legacy}__send_to_claude`],
    defaultMode: 'default',
  };
  fs.writeFileSync(settings, JSON.stringify({ permissions, theme: 'dark' }) + '\n');
  fs.mkdirSync(env.CODEX_HOME, { recursive: true });
  const config = path.join(env.CODEX_HOME, 'config.toml');
  fs.writeFileSync(config, `[plugins."${PLUGIN_NAME}@personal"]\nenabled = true\n`);
  const cache = path.join(env.CODEX_HOME, 'plugins/cache/personal', PLUGIN_NAME);
  fs.mkdirSync(cache, { recursive: true });
  fs.cpSync(prepared.destination, path.join(cache, '1.2.3+codex.20261228000000000'), { recursive: true });
  const calls = [], logs = [];
  const execute = (app, args) => {
    calls.push([app, ...args]);
    const command = args.join(' ');
    if (command === '--version') return `${app} fixture`;
    if (app === 'codex' && command === 'features list') return '';
    if (app === 'codex' && command === `plugin add ${PLUGIN_NAME}@personal --json`) {
      for (const entry of fs.readdirSync(cache)) fs.rmSync(path.join(cache, entry), { recursive: true });
      const version = JSON.parse(fs.readFileSync(path.join(prepared.destination, 'package.json'))).version;
      fs.cpSync(prepared.destination, path.join(cache, version), { recursive: true });
      return '{}';
    }
    if (app === 'claude' && command === 'plugin marketplace list --json') {
      return JSON.stringify([{ name: 'claude-codex-local', source: { source: 'directory', path: prepared.destination } }]);
    }
    if (app === 'claude' && command === 'plugin list --json') {
      const version = JSON.parse(fs.readFileSync(path.join(prepared.destination, 'package.json'))).version;
      return JSON.stringify([{ id: `${PLUGIN_NAME}@claude-codex-local`, scope: 'user', enabled: true,
        readFromFolder: prepared.destination, folderVersion: version }]);
    }
    if (app === 'claude' && command === `plugin update ${PLUGIN_NAME}@claude-codex-local --scope user --json`) return '{}';
    throw new Error(`Unexpected fixture CLI call: ${app} ${command}`);
  };
  return { home, env, prepared, settings, permissions, config, cache, calls, logs, bundle,
    run: async (args, embedded = false) => {
      const installer = embedded
        ? (await import(pathToFileURL(path.join(bundle, 'scripts/install.mjs')).href)).main : main;
      return installer(args, { homeDir: home, env, execute, log: text => logs.push(text) });
    } };
}

for (const selection of ['--all', '--claude', '--codex']) test(`Settings ${selection} update preserves every permission under --keep-permissions`, async t => {
  const f = fixture(t);
  const before = fs.readFileSync(f.settings), codexBefore = fs.readFileSync(f.config);
  await f.run([selection, '--keep-permissions'], true);
  assert.deepEqual(fs.readFileSync(f.settings), before);
  assert.deepEqual(fs.readFileSync(f.config), codexBefore);
  assert.match(JSON.parse(fs.readFileSync(path.join(f.prepared.destination, 'package.json'))).version, currentStamp);
  assert.match(fs.readdirSync(f.cache)[0], selection === '--claude' ? /^1\.2\.3\+codex\./ : currentStamp);
  assert.equal(f.calls.filter(([app, ...args]) => app === 'claude' && args[1] === 'update').length, selection === '--codex' ? 0 : 1);
  assert.ok(f.logs.some(text => text === 'Apps were not restarted. Tool permissions were not changed.'));
});

test('an explicitly disabled Codex plugin is preserved before updating either application', async t => {
  const f = fixture(t);
  fs.writeFileSync(f.config, `[plugins."${PLUGIN_NAME}@personal"]\nenabled = false\n`);
  const before = fs.readFileSync(f.settings), codexBefore = fs.readFileSync(f.config);
  await assert.rejects(f.run(['--all', '--keep-permissions']), /turned off/);
  assert.deepEqual(fs.readFileSync(f.settings), before);
  assert.deepEqual(fs.readFileSync(f.config), codexBefore);
  assert.match(JSON.parse(fs.readFileSync(path.join(f.prepared.destination, 'package.json'))).version, /^1\.2\.3\+codex\./);
  assert.equal(f.calls.some(([, ...args]) => ['add', 'update', 'install'].includes(args[1])), false);
});

test('ordinary installation still migrates legacy rules and adds only its narrow send grant', async t => {
  const f = fixture(t);
  // An existing ask for send must remain an ask; the ordinary grant refuses it.
  const doc = JSON.parse(fs.readFileSync(f.settings));
  doc.permissions.ask = [];
  fs.writeFileSync(f.settings, JSON.stringify(doc));
  await f.run(['--all']);
  const permissions = JSON.parse(fs.readFileSync(f.settings)).permissions;
  assert.ok(permissions.allow.includes(`${legacy}__list_codex_threads`));
  assert.ok(permissions.allow.includes(`${current}__list_codex_threads`));
  assert.ok(permissions.allow.includes(`${current}__send_to_codex`));
  assert.deepEqual(permissions.deny, [`${legacy}__send_to_claude`, `${current}__send_to_claude`]);
});

function emptyLegacyCacheWithBackup(f) {
  const copy = path.join(f.cache, '1.2.3+codex.20261228000000000');
  // Fixtures are private temporary homes; live cache directories are never used.
  for (const entry of fs.readdirSync(copy)) fs.rmSync(path.join(copy, entry), { recursive: true });
  const backup = path.join(f.home, 'plugins', '.bridge-claude-codex.backup-20261228000000000-00000000-0000-4000-8000-000000000000');
  fs.renameSync(f.prepared.destination, backup);
  prepareInstallation({ homeDir: f.home, env: f.env, sourceRoot: f.bundle, log() {} });
  return { copy, backup };
}

test('update accepts an empty stamped Codex cache only when its exact retained installer stage exists', async t => {
  const f = fixture(t);
  const { copy, backup } = emptyLegacyCacheWithBackup(f);
  assert.equal(fs.readdirSync(copy).length, 0);
  assert.equal(fs.existsSync(path.join(backup, '.bridge-installed')), true);
  await f.run(['--all', '--keep-permissions']);
  assert.ok(f.calls.some(([app, ...args]) => app === 'codex' && args.join(' ') === `plugin add ${PLUGIN_NAME}@personal --json`));
  assert.deepEqual(JSON.parse(fs.readFileSync(f.settings)).permissions, f.permissions);
});

for (const kind of ['hidden-file', 'empty-subdirectory', 'edited-runtime', 'unverified-stage', 'unknown-version']) {
  test(`empty-cache upgrade exception preserves ${kind}`, async t => {
    const f = fixture(t);
    const { copy, backup } = emptyLegacyCacheWithBackup(f);
    if (kind === 'hidden-file') fs.writeFileSync(path.join(copy, '.private-note'), 'synthetic user bytes');
    if (kind === 'empty-subdirectory') fs.mkdirSync(path.join(copy, 'private-notes'));
    if (kind === 'edited-runtime') {
      fs.cpSync(backup, copy, { recursive: true });
      fs.appendFileSync(path.join(copy, 'lib/bridge-service.mjs'), '\n// synthetic local edit\n');
    }
    if (kind === 'unverified-stage') fs.writeFileSync(path.join(backup, 'private-note'), 'synthetic user bytes');
    if (kind === 'unknown-version') fs.renameSync(copy, path.join(f.cache, '1.2.1+codex.20261201000000000'));
    await assert.rejects(f.run(['--all', '--keep-permissions']), /differs from every installer stage/);
    assert.equal(f.calls.some(([, ...args]) => ['add', 'update', 'install'].includes(args[1])), false);
    if (kind === 'hidden-file') assert.equal(fs.readFileSync(path.join(copy, '.private-note'), 'utf8'), 'synthetic user bytes');
    if (kind === 'empty-subdirectory') assert.equal(fs.statSync(path.join(copy, 'private-notes')).isDirectory(), true);
    if (kind === 'edited-runtime') assert.match(fs.readFileSync(path.join(copy, 'lib/bridge-service.mjs'), 'utf8'), /synthetic local edit/);
  });
}
