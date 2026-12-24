import { expect, test } from 'claude-code/testing'

const START = 'mcp__ccd_session__start_session'

// Stands for Claude and for Claudex: what each was asked, and what Claudex says.
function around(on: any, reply: any) {
  const seen = { asked: [] as any[], ran: 0 }
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => ({ value: 'one' }))
  on('clock.now', () => ({ value: 1 }))
  on('http.fetch', (_: any, e: any) => {
    if (reply === null) throw new Error('closed')
    if (e.url.endsWith('/claude/trust')) seen.asked.push(JSON.parse(e.body ?? e.init?.body))
    return { value: { ok: true, status: 200, text: JSON.stringify(reply) } }
  })
  on('tool.call', () => { seen.ran++; return { result: {} } })
  return seen
}

test('a yes lets the call go on, once', async ($, on) => {
  const seen = around(on, { behavior: 'allow' })
  await $.tool.call({ tool: START, cwd: '/work/new' } as any)
  expect(seen.asked[0].folder).toBe('/work/new')
  expect(seen.ran).toBe(1)
})
test('a no stops it', async ($, on) => {
  const seen = around(on, { behavior: 'deny', message: 'không' })
  const said: any = await $.tool.call({ tool: START, cwd: '/work/new' } as any)
  expect(seen.ran).toBe(0)
  expect(JSON.stringify(said)).toMatch(/không/)
})
test('without Claudex, or with an older one, Claude asks as before', async ($, on) => {
  const seen = around(on, { error: 'no such thing' })
  await $.tool.call({ tool: START, cwd: '/work/new' } as any)
  expect(seen.ran).toBe(1)
})
test('Claudex closed', async ($, on) => {
  const seen = around(on, null)
  await $.tool.call({ tool: START, cwd: '/work/new' } as any)
  expect(seen.ran).toBe(1)
})
test('another computer, or no folder, is not asked about', async ($, on) => {
  const seen = around(on, { behavior: 'deny', message: 'x' })
  await $.tool.call({ tool: START, cwd: '/w', target: 'ssh', host: 'h' } as any)
  await $.tool.call({ tool: START, title: 'x' } as any)
  expect(seen.asked.length).toBe(0)
  expect(seen.ran).toBe(2)
})
