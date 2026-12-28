#!/usr/bin/env node
import { isMainModule } from '../lib/entry-point.mjs';
import { runWorkerEvent } from '../lib/worker-event.mjs';

if (isMainModule(import.meta.url)) process.exitCode = await runWorkerEvent();
