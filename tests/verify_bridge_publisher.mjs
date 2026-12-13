// Synthetic offline fixtures only: no bridge, live rollout, app or network access.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { observeRecipientRollout, publishDeliveryProvenance, withDeliveryProvenance, ISSUER_VERSION }
  from '../integrations/bridge-claude-codex/lib/delivery-provenance.mjs';
import { COMMON_RUNTIME_FILES, NATIVE_RUNTIME_FILES, PORTABLE_RUNTIME_FILES, checkManifests, nativeBundleEntries }
  from '../integrations/bridge-claude-codex/scripts/manifests.mjs';

const project = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const vendor = path.join(project, 'integrations/bridge-claude-codex');
const digest = text => crypto.createHash('sha256').update(text).digest('hex');
const escape = text => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
let passed = 0;
async function test(name, run) { await run(); passed++; console.log(`PASS ${name}`); }

async function fixture(run, { header, message = 'Body <tag> & payload' } = {}) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'cockdex-publisher-'));
  try {
    const recipient = crypto.randomUUID(), carrier = crypto.randomUUID(), sender = crypto.randomUUID();
    const codex = path.join(root, '.codex'), directory = path.join(codex, 'sessions/2026/12/12');
    await fs.mkdir(directory, { recursive: true });
    const filename = path.join(directory, `rollout-fixture-${recipient}.jsonl`);
    await fs.writeFile(filename, (header?.(recipient) ?? JSON.stringify({ type: 'session_meta', payload: { id: recipient } })) + '\n');
    const options = { recipientThreadId: recipient, bridgeMessageId: crypto.randomUUID(), senderApp: 'claude',
      senderId: sender, transportThreadId: carrier, message, deliveredText: message, homeDir: root,
      env: { CODEX_HOME: codex }, deadline: Date.now() + 5000 };
    const row = ({ id = 'fco_fixture', text = escape(message), source = carrier, mirror = false } = {}) => {
      const item = { type: mirror ? 'FunctionCallOutput' : 'function_call_output', id, namespace: 'codex_app',
        name: 'send_message_to_thread', output: `<codex_delegation><source_thread_id>${source}</source_thread_id><input>${text}</input></codex_delegation>` };
      return JSON.stringify(mirror ? { type: 'event_msg', payload: { type: 'item_completed', item } }
        : { type: 'response_item', payload: item });
    };
    const append = (...rows) => fs.appendFile(filename, rows.join('\n') + '\n');
    const records = async () => {
      const tree = path.join(root, '.cockdex/bridge-provenance/v1');
      try { return (await fs.readdir(tree, { recursive: true })).filter(name => name.endsWith('.json')); }
      catch (error) { if (error.code === 'ENOENT') return []; throw error; }
    };
    await run({ root, codex, filename, options, row, append, records });
  } finally { await fs.rm(root, { recursive: true }); }
}

await test('exact original body retained; native digest canonical; identical mirror once', () => fixture(async f => {
  f.options.message = ' \u001c\u0085 Body <tag> & payload \u0085\u001f ';
  f.options.deliveredText = f.options.message;
  const baseline = await observeRecipientRollout(f.options);
  await f.append(f.row({ text: escape(f.options.message) }), f.row({ text: escape(f.options.message), mirror: true }));
  const result = await publishDeliveryProvenance({ ...f.options, baseline });
  assert.equal(result.sender_id, f.options.senderId);
  assert.equal(result.native_text_sha256, digest('Body <tag> & payload'));
  assert.equal(result.message_sha256, digest(f.options.message));
  assert.equal(result.issuer_version, ISSUER_VERSION);
  assert.equal((await f.records()).length, 1);
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /EEXIST/);
  assert.equal((await f.records()).length, 1);
}));

await test('native HTML decoder and whitespace agree with Python canonicalizer', async () => {
  const cases = [
    [' \t&amp;&lt;&gt;&quot;&apos;&#x1F600;\r\n', '&<>"\'😀'],
    ['\u001c\u0085body\u001f\u0085', 'body'],
    ['\ufeffbody\ufeff', '\ufeffbody\ufeff'],
    ['&#9;body&#32;', 'body'],
    ['&amp;lt;', '&lt;'],
  ];
  const expected = JSON.parse(execFileSync('python', ['-c', 'import html,json,sys;sys.stdin.reconfigure(encoding="utf-8");print(json.dumps([html.unescape(x).strip() for x in json.load(sys.stdin)]))'],
    { input: JSON.stringify(cases.map(pair => pair[0])), encoding: 'utf8' }));
  for (let index = 0; index < cases.length; index++) await fixture(async f => {
    const [raw, canonical] = cases[index]; assert.equal(expected[index], canonical);
    const baseline = await observeRecipientRollout(f.options);
    await f.append(f.row({ text: raw }));
    const record = await publishDeliveryProvenance({ ...f.options, deliveredText: canonical, baseline });
    assert.equal(record.native_text_sha256, digest(expected[index]));
  });
});

for (const raw of ['&#11;body', '&#127;body', '&#xFDD0;body', '&#0;body', '&notin;body', '&amp body', '&#65body']) {
  await test(`unsupported entity fails closed ${raw}`, () => fixture(async f => {
    const baseline = await observeRecipientRollout(f.options); await f.append(f.row({ text: raw }));
    await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }));
    assert.deepEqual(await f.records(), []);
  }));
}

for (const conflict of [ { text: 'different' }, { source: crypto.randomUUID() } ]) {
  await test('conflicting same-ID mirror is rejected even when only one matches', () => fixture(async f => {
    const baseline = await observeRecipientRollout(f.options);
    await f.append(f.row(), f.row({ ...conflict, mirror: true }));
    await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /Conflicting native mirrors/);
    assert.deepEqual(await f.records(), []);
  }));
}

await test('two distinct matching IDs are ambiguous', () => fixture(async f => {
  const baseline = await observeRecipientRollout(f.options); await f.append(f.row(), f.row({ id: 'fco_second' }));
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /ambiguous/);
}));

await test('same-ID namespace and canonically equivalent raw-output conflicts fail closed', async () => {
  for (const altered of [row => row.replace('"codex_app"', '"other_app"'), row => row.replace('<input>', '<input> ')]) {
    await fixture(async f => {
      const baseline = await observeRecipientRollout(f.options);
      await f.append(f.row(), altered(f.row({ mirror: true })));
      await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /Conflicting native mirrors/);
      assert.deepEqual(await f.records(), []);
    });
  }
});

await test('malformed matching-tool mirror cannot be ignored', () => fixture(async f => {
  const baseline = await observeRecipientRollout(f.options);
  await f.append(f.row(), f.row({ mirror: true }).replace('<codex_delegation>', '<invalid>'));
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /Malformed/);
}));

await test('only appended incoming records and exact actual carrier count', () => fixture(async f => {
  await f.append(f.row()); const baseline = await observeRecipientRollout(f.options);
  await f.append(f.row({ id: 'fco_wrong_carrier', source: crypto.randomUUID() }));
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /absent/);
}));

for (const duplicate of ['"id":"fco_bad",', '"\\u0069d":"fco_bad",']) {
  await test('duplicate or escaped-alias JSON keys fail closed', () => fixture(async f => {
    const baseline = await observeRecipientRollout(f.options);
    await f.append(f.row().replace('"id":', duplicate + '"id":'));
    await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /Duplicate JSON key/);
    assert.deepEqual(await f.records(), []);
  }));
}

await test('duplicate session header keys fail closed', () => fixture(async f => {
  await assert.rejects(observeRecipientRollout(f.options), /Duplicate JSON key/);
}, { header: id => `{"type":"session_meta","payload":{"id":"wrong","id":"${id}"}}` }));

await test('rollout rotation is rejected', () => fixture(async f => {
  const baseline = await observeRecipientRollout(f.options);
  await fs.rename(f.filename, f.filename + '.old');
  await fs.writeFile(f.filename, JSON.stringify({ type: 'session_meta', payload: { id: f.options.recipientThreadId } }) + '\n');
  await f.append(f.row());
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /rotated/);
}));

await test('rollout truncation or changed baseline never publishes', () => fixture(async f => {
  await f.append(JSON.stringify({ note: 'baseline-long-content'.repeat(40) }));
  const baseline = await observeRecipientRollout(f.options);
  await fs.truncate(f.filename, baseline.header.length); await f.append(f.row());
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /rotated or truncated/);
}));

await test('incomplete appended JSON and 4MiB bound fail closed', () => fixture(async f => {
  const baseline = await observeRecipientRollout(f.options);
  await fs.appendFile(f.filename, f.row());
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /Incomplete/);
  await fs.appendFile(f.filename, ' '.repeat(4 * 1024 * 1024) + '\n');
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline }), /rotated or truncated/);
}));

await test('multiple recipient rollout paths are ambiguous', () => fixture(async f => {
  const archived = path.join(f.codex, 'archived_sessions'); await fs.mkdir(archived);
  await fs.copyFile(f.filename, path.join(archived, path.basename(f.filename)));
  await assert.rejects(observeRecipientRollout(f.options), /ambiguous/);
}));

await test('successful transport survives projection failure; exactly one send', () => fixture(async f => {
  let calls = 0;
  const result = await withDeliveryProvenance(f.options, async () => { calls++; await f.append(f.row(), f.row({ id: 'fco_other' })); return { success: true }; });
  assert.deepEqual(result, { success: true }); assert.equal(calls, 1); assert.deepEqual(await f.records(), []);
}));

await test('successful single transport returns its original receipt and projects after append', () => fixture(async f => {
  const receipt = { success: true, native: 'unchanged-fixture-receipt' }; let calls = 0;
  assert.equal(await withDeliveryProvenance(f.options, async () => {
    calls++; await f.append(f.row()); return receipt;
  }), receipt);
  assert.equal(calls, 1); assert.equal((await f.records()).length, 1);
}));

await test('one native send with delayed 25ms rollout append resolves inside the same budget', () => fixture(async f => {
  const receipt = { success: true }; let calls = 0, appendDone;
  const result = await withDeliveryProvenance(f.options, async () => {
    calls++;
    appendDone = delay(25).then(() => f.append(f.row()));
    return receipt;
  });
  await appendDone;
  assert.equal(result, receipt); assert.equal(calls, 1); assert.equal((await f.records()).length, 1);
}));

await test('partial native tail settles after 25ms without another send', () => fixture(async f => {
  let calls = 0, appendDone;
  const result = await withDeliveryProvenance(f.options, async () => {
    calls++; const line = f.row(); const split = Math.floor(line.length / 2);
    await fs.appendFile(f.filename, line.slice(0, split));
    appendDone = delay(25).then(() => fs.appendFile(f.filename, line.slice(split) + '\n'));
    return 'native-success';
  });
  await appendDone;
  assert.equal(result, 'native-success'); assert.equal(calls, 1); assert.equal((await f.records()).length, 1);
}));

await test('concurrent append detected by final stat is retried until one settled matching item', () => fixture(async f => {
  const originalOpen = fs.open; let injected = false, calls = 0, publisherReads = 0;
  fs.open = async (...args) => {
    const handle = await originalOpen(...args);
    if (args[0] !== f.filename) return handle;
    publisherReads++;
    let stats = 0;
    return new Proxy(handle, { get(target, key) {
      if (key === 'stat') return async (...statArgs) => {
        if (++stats === 2 && !injected) {
          injected = true;
          await f.append(JSON.stringify({ type: 'event_msg', payload: { type: 'agent_message', message: 'Concurrent unrelated native append' } }));
        }
        return target.stat(...statArgs);
      };
      const value = Reflect.get(target, key, target);
      return typeof value === 'function' ? value.bind(target) : value;
    } });
  };
  try {
    assert.equal(await withDeliveryProvenance(f.options, async () => {
      calls++; await f.append(f.row()); return 'native-success';
    }), 'native-success');
  } finally { fs.open = originalOpen; }
  assert.equal(injected, true); assert.equal(calls, 1); assert.equal(publisherReads, 3);
  assert.equal((await f.records()).length, 1);
}));

await test('truncation detected by final stat is a hard failure, not a retry', () => fixture(async f => {
  const originalOpen = fs.open; let reads = 0, injected = false;
  fs.open = async (...args) => {
    const handle = await originalOpen(...args);
    if (args[0] !== f.filename) return handle;
    reads++; let stats = 0;
    return new Proxy(handle, { get(target, key) {
      if (key === 'stat') return async (...statArgs) => {
        if (++stats === 2 && !injected) { injected = true; await fs.truncate(f.filename, 0); }
        return target.stat(...statArgs);
      };
      const value = Reflect.get(target, key, target);
      return typeof value === 'function' ? value.bind(target) : value;
    } });
  };
  try {
    assert.equal(await withDeliveryProvenance(f.options, async () => {
      await f.append(f.row()); return 'native-success';
    }), 'native-success');
  } finally { fs.open = originalOpen; }
  assert.equal(injected, true); assert.equal(reads, 2); assert.deepEqual(await f.records(), []);
}));

await test('hard rotation rejects distinct NTFS identities that collide as JavaScript Numbers', () => fixture(async f => {
  // NTFS file IDs can exceed 2^53. Two distinct adjacent IDs then round to
  // the same Number, while fast replacement files can share a creation tick.
  const beforeInode = 2n ** 54n, afterInode = beforeInode + 1n;
  assert.equal(Number(beforeInode), Number(afterInode));
  const originalOpen = fs.open; let reads = 0, sends = 0;
  fs.open = async (...args) => {
    const handle = await originalOpen(...args);
    if (args[0] !== f.filename) return handle;
    const inode = ++reads === 1 ? beforeInode : afterInode;
    return new Proxy(handle, { get(target, key) {
      if (key === 'stat') return async (...statArgs) => {
        const stat = await target.stat(...statArgs), exact = statArgs[0]?.bigint === true;
        return new Proxy(stat, { get(info, field) {
          if (field === 'ino') return exact ? inode : Number(inode);
          if (field === 'birthtimeNs') return 1797142534570548700n;
          if (field === 'birthtimeMs') return exact ? 1797142534570n : 1797142534570.5486;
          const value = Reflect.get(info, field, info);
          return typeof value === 'function' ? value.bind(info) : value;
        } });
      };
      const value = Reflect.get(target, key, target);
      return typeof value === 'function' ? value.bind(target) : value;
    } });
  };
  try {
    assert.equal(await withDeliveryProvenance(f.options, async () => {
      sends++;
      await fs.rename(f.filename, f.filename + '.old');
      await fs.writeFile(f.filename, JSON.stringify({ type: 'session_meta', payload: { id: f.options.recipientThreadId } }) + '\n');
      await f.append(f.row());
      return 'native-success';
    }), 'native-success');
  } finally { fs.open = originalOpen; }
  assert.equal(sends, 1); assert.equal(reads, 2);
  assert.deepEqual(await f.records(), [], 'replacement file cannot publish evidence for the original baseline identity');
}));

for (const failure of ['ambiguous', 'mirror-conflict', 'rotation']) {
  await test(`hard ${failure} stops after the first observation without resend`, () => fixture(async f => {
    const originalOpen = fs.open; let reads = 0, calls = 0;
    fs.open = async (...args) => { if (args[0] === f.filename) reads++; return originalOpen(...args); };
    try {
      assert.equal(await withDeliveryProvenance(f.options, async () => {
        calls++;
        if (failure === 'rotation') {
          await fs.rename(f.filename, f.filename + '.old');
          await fs.writeFile(f.filename, JSON.stringify({ type: 'session_meta', payload: { id: f.options.recipientThreadId } }) + '\n');
          await f.append(f.row());
        } else await f.append(f.row(), f.row(failure === 'ambiguous' ? { id: 'fco_second' } : { text: 'conflicting text', mirror: true }));
        return 'native-success';
      }), 'native-success');
    } finally { fs.open = originalOpen; }
    assert.equal(calls, 1); assert.equal(reads, 2); assert.deepEqual(await f.records(), []);
  }));
}

await test('missing native item exhausts one bounded observation budget with no background publication', () => fixture(async f => {
  let calls = 0; const started = Date.now();
  assert.equal(await withDeliveryProvenance(f.options, async () => { calls++; return 'native-success'; }), 'native-success');
  assert.equal(calls, 1); assert(Date.now() - started < 1500); assert.deepEqual(await f.records(), []);
  await f.append(f.row()); await delay(30);
  assert.deepEqual(await f.records(), []);
}));

await test('cancellation during a pending observation settles without a late background retry', () => fixture(async f => {
  const abort = new AbortController(); let cancelled;
  assert.equal(await withDeliveryProvenance({ ...f.options, signal: abort.signal }, async () => {
    cancelled = delay(25).then(() => abort.abort()); return 'native-success';
  }), 'native-success');
  await cancelled; await f.append(f.row()); await delay(30);
  assert.deepEqual(await f.records(), []);
}));

for (const uncertain of [false, true]) await test(`send error/disconnect propagates unchanged; no projection (${uncertain})`, () => fixture(async f => {
  let calls = 0; const error = Object.assign(new Error('transport disconnected'), { deliveryUnknown: uncertain });
  await assert.rejects(withDeliveryProvenance(f.options, async () => { calls++; await f.append(f.row()); throw error; }), value => value === error);
  assert.equal(calls, 1); assert.deepEqual(await f.records(), []);
}));

await test('cancelled projection never publishes after wrapper returns', () => fixture(async f => {
  const abort = new AbortController();
  const result = await withDeliveryProvenance({ ...f.options, signal: abort.signal }, async () => {
    await f.append(f.row()); abort.abort(); return 'native-success';
  });
  assert.equal(result, 'native-success'); assert.deepEqual(await f.records(), []);
  await new Promise(resolve => setTimeout(resolve, 30)); assert.deepEqual(await f.records(), []);
}));

await test('expired deadlines cannot start a publication', () => fixture(async f => {
  const baseline = await observeRecipientRollout(f.options); await f.append(f.row());
  await assert.rejects(publishDeliveryProvenance({ ...f.options, baseline, deadline: Date.now() - 1 }), /expired/);
  assert.deepEqual(await f.records(), []);
}));

await test('missing rollout never prevents the already authorized single native send', () => fixture(async f => {
  await fs.unlink(f.filename); let calls = 0;
  assert.equal(await withDeliveryProvenance(f.options, async () => { calls++; return 42; }), 42);
  assert.equal(calls, 1); assert.deepEqual(await f.records(), []);
}));

await test('real service hook and every runtime variant include module/docs; candidate identity consistent', async () => {
  const source = await fs.readFile(path.join(vendor, 'lib/bridge-service.mjs'), 'utf8');
  assert.match(source, /import \{ withDeliveryProvenance \} from '\.\/delivery-provenance\.mjs'/);
  assert.match(source, /await withDeliveryProvenance\(\{ recipientThreadId: route\.to\.id, bridgeMessageId: messageId,/);
  assert.match(source, /senderApp: route\.from\.kind, senderId: route\.from\.id, transportThreadId: host\.threadId/);
  assert.match(source, /message: args\.message, deliveredText: notice, env: config\.env, signal/);
  assert.match(source, /\(\) => sendToCodex\(\{ pipePath: host\.pipePath, contextThreadId: host\.threadId, catalog: desktop\.catalog,/);
  assert.equal((source.match(/await withDeliveryProvenance\(/g) ?? []).length, 1);
  for (const files of [COMMON_RUNTIME_FILES, NATIVE_RUNTIME_FILES, PORTABLE_RUNTIME_FILES]) {
    assert(files.includes('lib/delivery-provenance.mjs')); assert(files.includes('docs/COCKDEX-PROJECTION.md'));
  }
  for (const filename of COMMON_RUNTIME_FILES) await fs.access(path.join(vendor, filename));
  const packaged = nativeBundleEntries(checkManifests(vendor));
  for (const filename of ['lib/delivery-provenance.mjs', 'docs/COCKDEX-PROJECTION.md']) {
    assert((await fs.readFile(path.join(vendor, filename))).equals(packaged.find(entry => entry.name === filename).data));
  }
  for (const name of ['package.json', 'config/plugin-source.json', '.claude-plugin/plugin.json', '.codex-plugin/plugin.json']) {
    assert.equal(JSON.parse(await fs.readFile(path.join(vendor, name), 'utf8')).version, ISSUER_VERSION);
  }
  const manifest = JSON.parse(await fs.readFile(path.join(vendor, '.claude-plugin/plugin.json'), 'utf8'));
  assert(manifest.mcpServers['bridge-claude-codex'].args.includes(`--plugin-version=${ISSUER_VERSION}`));
});

console.log(`${passed} publisher fixture checks passed; no live send/install/restart performed.`);
