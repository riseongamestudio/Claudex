// A fresh module graph, with the launcher's OS PID and parent identity intact.
// Never spawn a child process for this: Claude verifies the direct parent PID.
import { parentPort, workerData } from 'node:worker_threads';
import { PassThrough, Writable } from 'node:stream';
import { createHash } from 'node:crypto';

const input = new PassThrough();
let lifecycle, serial = 0;
const writes = new Map();
const output = new Writable({ write(data, _encoding, done) {
  const id = ++serial;
  writes.set(id, done);
  parentPort.postMessage({ type: 'output', id, data });
} });
function idle() { if (lifecycle?.inspect()) parentPort.postMessage({ type: 'idle' }); }
parentPort.on('message', async message => {
  if (message.type === 'input') {
    input.write(Buffer.from(message.data), () => parentPort.postMessage({ type: 'inputAck', id: message.id }));
  } else if (message.type === 'outputAck') {
    const done = writes.get(message.id);
    writes.delete(message.id);
    done?.();
    idle();
  } else if (message.type === 'end') {
    lifecycle?.resume();
    input.end();
  } else if (message.type === 'control') {
    try {
      const value = message.method === 'prepare' ? await lifecycle.prepare()
        : message.method === 'resume' ? lifecycle.resume() : lifecycle.inspect();
      parentPort.postMessage({ type: 'controlReply', id: message.id, value });
    } catch { parentPort.postMessage({ type: 'controlReply', id: message.id, error: true }); }
  }
});
try {
  const runtime = await import(workerData.moduleUrl);
  // This optional hook pins ledger-worker code before an in-place update.
  await runtime.prepareMcpRuntime?.();
  const running = runtime.runMcpServer({ input, output, env: workerData.env,
    lifecycle: { attach: value => { lifecycle = value; }, idle } });
  if (!lifecycle) throw new Error('Runtime has no quiescence API.');
  parentPort.postMessage({ type: 'ready', version: runtime.runtimeVersion,
    contract: createHash('sha256').update(JSON.stringify(runtime.runtimeContract)).digest('hex'),
    pid: process.pid, ppid: process.ppid });
  await running;
  parentPort.postMessage({ type: 'ended' });
} catch { parentPort.postMessage({ type: 'failed' }); }
finally { parentPort.close(); }
