import { expect, mock, test } from 'claude-code/testing'

// Runs one command from Claudex and gives back what Claude Desktop was asked.
async function carried($: any, on: any, command: any, reply: (e: any) => any) {
  const seen = { calls: [] as any[], result: null as any, given: false }
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => ({ value: 'one' }))
  on('session.model', () => ({ value: 'claude-opus-5-6' }))
  on('session.usage', () => ({ value: { context: { tokens: 1, window: 2 } } }))
  on('state.get', () => ({ value: undefined }))
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  const clock = mock.clock(on)
  on('mcp.call', (_: any, e: any) => { seen.calls.push(JSON.stringify(e)); return reply(e) })
  on('http.fetch', async (_: any, e: any) => {
    const body = JSON.parse(e.body ?? e.init?.body)
    let said: any = {}
    if (e.url.endsWith('/claude/result')) seen.result = body
    else if (e.url.endsWith('/claude/next')) {
      if (seen.given) return new Promise(() => {})
      seen.given = true
      said = { n: 7, ...command }
    }
    return { value: { ok: true, status: 200, text: JSON.stringify(said) } }
  })
  await $.session.start({ source: 'startup', cwd: '/w' } as any)
  for (let i = 0; i < 40 && !seen.result; i++) await clock.advance(500)
  return seen
}
const NEW = 'local_00000000-0000-4000-8000-000000000001'
const said = (text: string, isError = false) => ({ value: { content: [{ type: 'text', text }], isError } })

test('a new chat gets the words as written, and is let go of', async ($, on) => {
  const seen = await carried($, on, { do: 'create', folder: '/w', text: 'Xin chào', title: 'Xin chào' },
    () => said(`Started ${NEW}`))
  expect(seen.calls.length).toBe(2)
  expect(seen.calls[0]).toMatch(/start_session.*"prompt":"Xin chào"/)
  expect(seen.calls[1]).toMatch(new RegExp(`detach_session.*${NEW}`))
  expect(seen.result.result.created).toBe(NEW)
})

test('a refused chat says why', async ($, on) => {
  const seen = await carried($, on, { do: 'create', folder: '/w', text: 'a', title: 'a' }, () => said('No.', true))
  expect(seen.calls.length).toBe(1)
  expect(seen.result.error).toBe('No.')
})

test('a start without a confirmed chat id keeps the Desktop refusal', async ($, on) => {
  const reason = "The user is working over Remote Control, and this turn didn't begin with a message from them"
  const seen = await carried($, on, { do: 'create', folder: '/w', text: 'a', title: 'a' }, () => said(reason))
  expect(seen.calls.length).toBe(1)
  expect(seen.result.error).toBe(reason)
  expect(seen.result.result).toBe(undefined)
})

test('a Desktop refusal includes every returned text block', async ($, on) => {
  const seen = await carried($, on, { do: 'create', folder: '/w', text: 'a', title: 'a' }, () => ({
    value: { isError: true, content: [{ type: 'text', text: 'Claude Desktop refused.' },
      { type: 'text', text: 'This turn did not begin with a message from the user.' }] },
  }))
  expect(seen.calls.length).toBe(1)
  expect(seen.result.error).toBe('Claude Desktop refused.\nThis turn did not begin with a message from the user.')
})

test('an empty start reply cannot close the new-chat form as success', async ($, on) => {
  const seen = await carried($, on, { do: 'create', folder: '/w', text: 'a', title: 'a' }, () => said(''))
  expect(seen.calls.length).toBe(1)
  expect(seen.result.error).toMatch(/Claude Desktop chưa xác nhận tạo chat/)
  expect(seen.result.result).toBe(undefined)
})

test('deleting names only that chat, and does not wait for the person', async ($, on) => {
  const seen = await carried($, on, { do: 'delete', session: NEW }, () => new Promise(() => {}))
  expect(seen.calls.length).toBe(1)
  expect(seen.calls[0]).toMatch(new RegExp(`delete_session.*${NEW}`))
  expect(seen.calls[0].includes('force_worktree_cleanup')).toBe(false)
  expect(seen.result.result.asking).toBe(true)
})
