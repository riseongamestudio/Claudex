import { expect, mock, test } from 'claude-code/testing'

// The turn makes way only once the message is in, so that it is read next.
test('a message sent now is in before the turn makes way for it', async ($, on) => {
  const seen = { said: [] as any[], aborted: 0, results: [] as any[], usage: null as any }
  const commands: any[] = [{ do: 'send', message_id: 'message-1', text: 'chào', now: true }, { do: 'now' }]
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => ({ value: 'one' }))
  on('session.model', () => ({ value: 'claude-opus-5-6' }))
  on('session.usage', (_: any, e: any) => ({ value: { context: { tokens: 90, window: 1000000,
    ...(e?.breakdown ? { breakdown: { rawMaxTokens: 300000 } } : {}) } } }))
  on('state.get', () => ({ value: undefined }))
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  on('turn.start', (_: any, e: any) => e)
  on('turn.abort', () => { seen.aborted = seen.said.length; return { value: undefined } })
  on('prompt.submit', (_: any, e: any) => { seen.said.push(e); return { text: e.text } })
  const clock = mock.clock(on)
  on('http.fetch', async (_: any, e: any) => {
    const body = JSON.parse(e.body ?? e.init?.body)
    let said: any = {}
    if (e.url.endsWith('/claude/result')) seen.results.push(body)
    else if (e.url.endsWith('/claude/next')) {
      seen.usage = body.usage
      // The person presses only once the message is waiting.
      if (!commands.length || seen.results.length + commands.length < 1) return new Promise(() => {})
      said = { n: 9 - commands.length, ...commands.shift() }
    }
    return { value: { ok: true, status: 200, text: JSON.stringify(said) } }
  })
  await $.turn.start({ turnId: 't1' } as any)
  await $.session.start({ source: 'startup', cwd: '/w' } as any)
  for (let i = 0; i < 40 && !seen.aborted; i++) await clock.advance(100)
  expect(seen.said.length).toBe(1)
  expect(seen.said[0].text).toBe('chào')
  expect(seen.said[0].wait).toBe(false)
  expect(seen.aborted).toBe(1)
  expect(seen.usage.context.window).toBe(300000)
})
