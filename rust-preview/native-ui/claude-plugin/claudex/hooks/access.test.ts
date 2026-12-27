import { expect, mock, test } from 'claude-code/testing'

// Claudex asks once for less access; Claude Desktop is the one that changes it.
test('a change of access goes to Claude Desktop as asked, and the mode is told', async ($, on) => {
  const seen = { calls: [] as any[], usage: null as any, result: null as any, given: false }
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => ({ value: 'one' }))
  on('session.model', () => ({ value: 'claude-opus-5-6' }))
  on('session.usage', () => ({ value: { context: { tokens: 1, window: 2 } } }))
  on('state.get', () => ({ value: { value: 'bypassPermissions', version: 1 } }))
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  const clock = mock.clock(on)
  on('mcp.call', (_: any, e: any) => { seen.calls.push(e); return { value: { content: [] } } })
  on('http.fetch', async (_: any, e: any) => {
    const body = JSON.parse(e.body ?? e.init?.body)
    let reply: any = {}
    if (e.url.endsWith('/claude/result')) seen.result = body
    else if (e.url.endsWith('/claude/next')) {
      seen.usage = body.usage
      if (seen.given) return new Promise(() => {})
      seen.given = true
      reply = { n: 7, do: 'access', mode: 'plan' }
    }
    return { value: { ok: true, status: 200, text: JSON.stringify(reply) } }
  })
  await $.session.start({ source: 'startup', cwd: '/w' } as any)
  for (let i = 0; i < 20 && !seen.result; i++) await clock.advance(100)
  expect(seen.usage.mode).toBe('bypassPermissions')
  expect(seen.calls.length).toBe(1)
  expect(JSON.stringify(seen.calls[0])).toMatch(/set_session_permission_mode.*plan/)
  expect(seen.result.error).toBe(undefined)
})
