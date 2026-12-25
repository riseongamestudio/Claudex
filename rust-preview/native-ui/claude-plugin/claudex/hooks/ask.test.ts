import { expect, mock, test } from 'claude-code/testing'

const MODE = 'mcp__ccd_session_mgmt__set_session_permission_mode'

// Claude asks before it takes more access. What is pressed in Claudex is
// handed to Claude as its answer, and nothing is answered without a press.
function around(on: any, reply: any) {
  const seen = { asked: [] as any[], ran: 0 }
  mock.clock(on)
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => ({ value: 'one' }))
  on('classic.PermissionRequest', () => ({}))
  on('http.fetch', (_: any, e: any) => {
    if (e.url.endsWith('/claude/ask')) seen.asked.push(JSON.parse(e.body ?? e.init?.body))
    return { value: { ok: true, status: 200, text: JSON.stringify(reply) } }
  })
  return seen
}
const more = { tool_name: MODE, tool_input: { session_id: 'self', mode: 'bypassPermissions' } } as any

test('the question for more access reaches Claudex, and a yes goes back', async ($, on) => {
  const seen = around(on, { behavior: 'allow', epoch: 'e' })
  const said: any = await $.classic.PermissionRequest(more)
  expect(seen.asked.length).toBe(1)
  expect(seen.asked[0].tool).toBe(MODE)
  expect(seen.asked[0].input.mode).toBe('bypassPermissions')
  expect(said.decision).toEqual({ behavior: 'allow' })
})
test('a no goes back as a no', async ($, on) => {
  around(on, { behavior: 'deny', message: 'không' })
  const said: any = await $.classic.PermissionRequest(more)
  expect(said.decision.behavior).toBe('deny')
})
test('answered in Claude first, or refused by Claudex, there is no answer of ours', async ($, on) => {
  around(on, { settled: true })
  const said: any = await $.classic.PermissionRequest(more)
  expect(said?.decision).toBe(undefined)
})
test('with permissions bypassed a command is refused at once, and a question still waits', async ($, on) => {
  const seen = around(on, { behavior: 'allow' })
  const bypassed = { permission_mode: 'bypassPermissions', tool_input: {} }
  const said: any = await $.classic.PermissionRequest({ ...bypassed, tool_name: 'Bash' } as any)
  expect(said?.decision).toBe(undefined)
  expect(seen.asked.length).toBe(0)
  await $.classic.PermissionRequest({ ...bypassed, tool_name: 'AskUserQuestion' } as any)
  await $.classic.PermissionRequest({ ...bypassed, permission_mode: 'default', tool_name: 'Bash' } as any)
  expect(seen.asked.length).toBe(2)
})
