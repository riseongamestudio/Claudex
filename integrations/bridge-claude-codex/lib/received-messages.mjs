import fs from 'node:fs/promises';
import path from 'node:path';
import { readSession } from './store.mjs';
import { throwIfStopped } from './call-time.mjs';
import { publicDelivery } from './delivery.mjs';

export async function listReceived(stateDir, recipient, { limit = 10, messageId, signal } = {}) {
  const rows = []; let bytes = 0, checked = 0, incomplete = false;
  let entries;
  try { entries = await fs.readdir(stateDir, { withFileTypes: true }); }
  catch (e) { if (e.code === 'ENOENT') return { deliveries: [], incomplete: false }; throw e; }
  for (const entry of entries) {
    throwIfStopped(signal);
    if (!entry.isDirectory() || !/^[a-f0-9]{64}$/.test(entry.name)) continue;
    if (++checked > 1024) { incomplete = true; break; }
    const file = path.join(stateDir, entry.name, 'state.json');
    try {
      const stat = await fs.lstat(file);
      if (!stat.isFile() || stat.isSymbolicLink() || stat.size > 8 * 1024 * 1024 ||
          (bytes += stat.size) > 64 * 1024 * 1024) { incomplete = true; continue; }
      const state = readSession({ key: entry.name, stateFile: file });
      for (const row of Object.values(state.messages)) {
        if (row.route?.to?.kind !== recipient.kind || row.route.to.id !== recipient.id ||
            row.route.to.host_id || (messageId && row.id !== messageId) ||
            !['submitted', 'uncertain', 'sending'].includes(row.status)) continue;
        rows.push(publicDelivery(row));
      }
    } catch (e) { if (e.code !== 'ENOENT') incomplete = true; }
  }
  rows.sort((a, b) => b.created_at - a.created_at);
  return { deliveries: rows.slice(0, Math.max(1, Math.min(100, limit))), incomplete };
}
