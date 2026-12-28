import { expect, mock, test } from 'claude-code/testing'

const MODE = 'mcp__ccd_session_mgmt__set_session_permission_mode'

// Claude asks before it takes more access. What is pressed in Claudex is
// handed to Claude as its answer, and nothing is answered without a press.
function around(on: any, reply: any, delayed = false) {
  const seen = { asked: [] as any[], settled: [] as any[], open: new Map<string, (reply: any) => void>(), transit: new Map<string, (reply: any) => void>(), ran: 0, clock: mock.clock(on) }
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => ({ value: 'one' }))
  on('classic.PermissionRequest', () => ({}))
  on('classic.PostToolUse', () => ({}))
  on('classic.PostToolUseFailure', () => ({}))
  on('classic.PermissionDenied', () => ({}))
  on('turn.complete', (_: any, e: any) => ({ text: e.answer }))
  on('tool.call', () => ({ result: {} }))
  on('http.fetch', (_: any, e: any) => {
    const body = JSON.parse(e.body ?? e.init?.body)
    if (e.url.endsWith('/claude/ask')) {
      seen.asked.push(body)
      if (reply === null) return new Promise((done) => (delayed ? seen.transit : seen.open).set(body.key, done))
    }
    if (e.url.endsWith('/claude/settled')) {
      seen.settled.push(body)
      const waiting = seen.open.get(body.key)
      seen.open.delete(body.key)
      waiting?.({ value: { ok: true, status: 200, text: '{"settled":true}' } })
    }
    return { value: { ok: true, status: 200, text: JSON.stringify(reply) } }
  })
  return seen
}
async function completed(seen: any, result: Promise<any>) {
  let over = false
  result.finally(() => { over = true })
  for (let i = 0; i < 40 && !over; i++) await seen.clock.advance(25)
  expect(over).toBe(true)
  return result
}
async function visible(seen: any) {
  for (let i = 0; i < 40 && !seen.asked.length; i++) await seen.clock.advance(25)
  expect(seen.asked.length).toBe(1)
}
const more = { tool_name: MODE, tool_input: { session_id: 'self', mode: 'bypassPermissions' } } as any

test('the question for more access reaches Claudex, and a yes goes back', async ($, on) => {
  const seen = around(on, { behavior: 'allow', epoch: 'e' })
  const said: any = await completed(seen, $.classic.PermissionRequest(more))
  expect(seen.asked.length).toBe(1)
  expect(seen.asked[0].tool).toBe(MODE)
  expect(seen.asked[0].input.mode).toBe('bypassPermissions')
  expect(said.decision).toEqual({ behavior: 'allow' })
})
test('a no goes back as a no', async ($, on) => {
  const seen = around(on, { behavior: 'deny', message: 'không' })
  const said: any = await completed(seen, $.classic.PermissionRequest(more))
  expect(said.decision.behavior).toBe('deny')
})
test('answered in Claude first, or refused by Claudex, there is no answer of ours', async ($, on) => {
  const seen = around(on, { settled: true })
  const said: any = await completed(seen, $.classic.PermissionRequest(more))
  expect(said?.decision).toBe(undefined)
})
test('with permissions bypassed a command is refused at once, and a question still waits', async ($, on) => {
  const seen = around(on, { behavior: 'allow' })
  const bypassed = { permission_mode: 'bypassPermissions', tool_input: {} }
  const said: any = await completed(seen, $.classic.PermissionRequest({ ...bypassed, tool_name: 'Bash' } as any))
  expect(said?.decision).toBe(undefined)
  expect(seen.asked.length).toBe(0)
  await completed(seen, $.classic.PermissionRequest({ ...bypassed, tool_name: 'AskUserQuestion' } as any))
  await completed(seen, $.classic.PermissionRequest({ ...bypassed, permission_mode: 'default', tool_name: 'Bash' } as any))
  expect(seen.asked.length).toBe(2)
})

test('a completed MCP call closes its mirrored permission without an answer', async ($, on) => {
  const seen = around(on, null)
  const waiting = $.classic.PermissionRequest(more)
  await visible(seen)
  await $.classic.PostToolUse({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'mode-one', tool_response: {} } as any)
  const said = await completed(seen, waiting)
  expect(said?.decision).toBe(undefined)
  expect(seen.settled.some((row) => row.key === seen.asked[0].key)).toBe(true)
})

test('a different tool input cannot close the real permission', async ($, on) => {
  const seen = around(on, null)
  const waiting = $.classic.PermissionRequest(more)
  let over = false
  waiting.then(() => { over = true })
  await visible(seen)
  await $.classic.PostToolUseFailure({ tool_name: MODE, tool_input: { ...more.tool_input, mode: 'plan' }, tool_use_id: 'other', error: 'no' } as any)
  await seen.clock.advance(200)
  expect(over).toBe(false)
  expect(seen.settled.length).toBe(0)
  await $.classic.PermissionDenied({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'actual', reason: 'policy' } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
})

test('a result arriving before the permission leaves no stale card', async ($, on) => {
  const seen = around(on, null)
  await $.classic.PostToolUseFailure({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'early', error: 'policy' } as any)
  expect((await completed(seen, $.classic.PermissionRequest(more)))?.decision).toBe(undefined)
  expect(seen.asked.length).toBe(0)
})

test('settling during the short grace interval does not flash a card', async ($, on) => {
  const seen = around(on, null)
  const waiting = $.classic.PermissionRequest(more)
  await seen.clock.advance(25)
  expect(seen.asked.length).toBe(0)
  await $.classic.PermissionDenied({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'fast', reason: 'mcpServerPolicy' } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
  expect(seen.asked.length).toBe(0)
})

test('turn completion closes unresolved permissions and late requests', async ($, on) => {
  const seen = around(on, null)
  const waiting = $.classic.PermissionRequest(more)
  await visible(seen)
  await $.turn.complete({ turnId: 't1', answer: '', durationMs: 1, isAborted: false, reason: 'answer' } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
  expect((await completed(seen, $.classic.PermissionRequest(more)))?.decision).toBe(undefined)
  expect(seen.asked.length).toBe(1)
})

test('actual execution closes a permission before a slow tool finishes', async ($, on) => {
  const seen = around(on, null)
  on('tool.run', () => ({ result: {} }))
  const waiting = $.classic.PermissionRequest(more)
  await visible(seen)
  await $.tool.run({ tool: MODE, tool_use_id: 'running', ...more.tool_input } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
})

test('a question remains visible while its tool is running', async ($, on) => {
  const seen = around(on, null)
  on('tool.run', () => ({ result: {} }))
  const input = { questions: [{ question: 'Chọn màu', options: [{ label: 'Xanh' }] }] }
  const waiting = $.classic.PermissionRequest({ tool_name: 'AskUserQuestion', tool_input: input } as any)
  let over = false
  waiting.then(() => { over = true })
  await visible(seen)
  await $.tool.run({ tool: 'AskUserQuestion', tool_use_id: 'question', ...input } as any)
  await seen.clock.advance(200)
  expect(over).toBe(false)
  expect(seen.settled.length).toBe(0)
  await $.classic.PostToolUse({ tool_name: 'AskUserQuestion', tool_input: input, tool_use_id: 'question', tool_response: {} } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
})

test('the host call id wins over an identical tool name and input', async ($, on) => {
  const control = { release: () => {}, actual: '' }
  const held = new Promise<void>((done) => { control.release = done })
  const seen = around(on, null)
  on('classic.PreToolUse', async (_: any, e: any) => { control.actual = e.tool_use_id; await held; return { deny: 'mcpServerPolicy' } })
  const running = $.tool.call({ tool: MODE, tool_use_id: 'id-from-engine', ...more.tool_input } as any)
  for (let i = 0; i < 20 && !control.actual; i++) await seen.clock.advance(1)
  expect(control.actual !== '').toBe(true)
  const waiting = $.classic.PermissionRequest(more)
  let over = false
  waiting.then(() => { over = true })
  await visible(seen)
  await $.classic.PostToolUse({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'some-other-call', tool_response: {} } as any)
  await seen.clock.advance(200)
  expect(over).toBe(false)
  // The engine may have normalized input by execution; its pinned id remains.
  await $.classic.PostToolUse({ tool_name: MODE, tool_input: {}, tool_use_id: control.actual, tool_response: {} } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
  control.release()
  await running
})

test('tool.call completion clears a permission even without a run event', async ($, on) => {
  const control = { release: () => {}, entered: false }
  const held = new Promise<void>((done) => { control.release = done })
  const seen = around(on, null)
  on('classic.PreToolUse', async () => { control.entered = true; await held; return { deny: 'mcpServerPolicy' } })
  const running = $.tool.call({ tool: MODE, tool_use_id: 'held-call', ...more.tool_input } as any)
  for (let i = 0; i < 20 && !control.entered; i++) await seen.clock.advance(1)
  const waiting = $.classic.PermissionRequest(more)
  await visible(seen)
  control.release()
  await running
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
})

test('a subagent completion cannot close the main loop permission', async ($, on) => {
  const seen = around(on, null)
  const waiting = $.classic.PermissionRequest(more)
  let over = false
  waiting.then(() => { over = true })
  await visible(seen)
  await $.classic.PostToolUse({ agent_id: 'worker', tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'child', tool_response: {} } as any)
  await seen.clock.advance(200)
  expect(over).toBe(false)
  await $.classic.PostToolUse({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'main', tool_response: {} } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
})

test('a settle arriving before ask registration cannot leave a ghost', async ($, on) => {
  const seen = around(on, null, true)
  const waiting = $.classic.PermissionRequest(more)
  await visible(seen)
  await $.classic.PostToolUse({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: 'done', tool_response: {} } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
  expect(seen.settled.length > 0).toBe(true)
  // The same HTTP request reaches the host only after the first settle.
  for (const [key, finish] of seen.transit) seen.open.set(key, finish)
  seen.transit.clear()
  for (let i = 0; i < 20 && seen.open.size; i++) await seen.clock.advance(25)
  expect(seen.open.size).toBe(0)
  expect(seen.settled.length > 1).toBe(true)
})

test('fallback compares complete input structurally, not property order', async ($, on) => {
  const seen = around(on, null)
  const waiting = $.classic.PermissionRequest(more)
  await visible(seen)
  await $.classic.PostToolUse({ tool_name: MODE, tool_input: { mode: 'bypassPermissions', session_id: 'self' }, tool_use_id: 'done', tool_response: {} } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
})

test('ExitPlanMode remains a real question until it completes', async ($, on) => {
  const seen = around(on, null)
  on('tool.run', () => ({ result: {} }))
  const input = { plan: 'Read-only proposal' }
  const waiting = $.classic.PermissionRequest({ tool_name: 'ExitPlanMode', tool_input: input } as any)
  let over = false
  waiting.then(() => { over = true })
  await visible(seen)
  await $.tool.run({ tool: 'ExitPlanMode', tool_use_id: 'plan', ...input } as any)
  await seen.clock.advance(200)
  expect(over).toBe(false)
  await $.classic.PostToolUse({ tool_name: 'ExitPlanMode', tool_input: input, tool_use_id: 'plan', tool_response: {} } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
})

test('concurrent identical calls are not assigned an arbitrary identity', async ($, on) => {
  const seen = around(on, null)
  const control = { release: () => {}, ids: [] as string[] }
  const held = new Promise<void>((done) => { control.release = done })
  on('classic.PreToolUse', async (_: any, e: any) => { control.ids.push(e.tool_use_id); await held; return { deny: 'policy' } })
  const first = $.tool.call({ tool: MODE, tool_use_id: 'one', ...more.tool_input } as any)
  const second = $.tool.call({ tool: MODE, tool_use_id: 'two', ...more.tool_input } as any)
  for (let i = 0; i < 20 && control.ids.length < 2; i++) await seen.clock.advance(1)
  expect(control.ids.length).toBe(2)
  const waiting = $.classic.PermissionRequest(more)
  let over = false
  waiting.then(() => { over = true })
  await visible(seen)
  await $.classic.PostToolUse({ tool_name: MODE, tool_input: more.tool_input, tool_use_id: control.ids[0], tool_response: {} } as any)
  await seen.clock.advance(200)
  expect(over).toBe(false)
  await $.turn.complete({ turnId: 't1', answer: '', durationMs: 1, isAborted: false, reason: 'answer' } as any)
  expect((await completed(seen, waiting))?.decision).toBe(undefined)
  control.release()
  await Promise.all([first, second])
})
