import { expect, mock, test } from 'claude-code/testing'

function fixture(on: any) {
  const seen = { commands: [] as any[], results: [] as any[], held: [] as any[], said: [] as any[], aborted: 0 }
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => ({ value: 'one' }))
  on('session.model', () => ({ value: 'claude-opus-5-6' }))
  on('session.usage', () => ({ value: { context: { tokens: 1, window: 2 } } }))
  on('state.get', () => ({ value: undefined }))
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  on('turn.start', (_: any, e: any) => e)
  on('turn.complete', (_: any, e: any) => ({ text: e.text ?? '' }))
  on('turn.abort', () => { seen.aborted++; return { value: undefined } })
  on('prompt.submit', (_: any, e: any) => { seen.said.push(e); return { text: e.text } })
  const clock = mock.clock(on)
  on('http.fetch', async (_: any, e: any) => {
    const body = JSON.parse(e.body ?? e.init?.body)
    let reply: any = {}
    if (e.url.endsWith('/claude/held')) seen.held.push(body.held)
    if (e.url.endsWith('/claude/result')) seen.results.push(body)
    if (e.url.endsWith('/claude/next')) {
      // A bounded empty long poll permits the test to enqueue the next command.
      if (!seen.commands.length) await clock.sleep(100)
      reply = seen.commands.shift() ?? {}
    }
    return { value: { ok: true, status: 200, text: JSON.stringify(reply) } }
  })
  let serial = 0
  const command = async (value: any) => {
    const n = ++serial
    seen.commands.push({ n, ...value })
    for (let i = 0; i < 30 && !seen.results.some((r) => r.n === n); i++) await clock.advance(100)
    const result = seen.results.find((r) => r.n === n)
    expect(result !== undefined).toBe(true)
    return result
  }
  return { seen, clock, command }
}

test('identical quoted messages are withdrawn by delivery ID, never by suffix', async ($, on) => {
  const { seen, command } = fixture(on)
  await $.turn.start({ turnId: 't1' } as any)
  const text = '> câu đã chọn\n\ntrả lời giống nhau'
  await command({ do: 'send', message_id: 'first', text, now: true })
  await command({ do: 'send', message_id: 'second', text, now: true })
  const legacy = await command({ do: 'unsend', text })
  expect(legacy.result.queue_status).toBe('already_delivered')
  expect(legacy.held.ids.join(',')).toBe('first,second')
  const removed = await command({ do: 'unsend', message_id: 'first' })
  expect(removed.result.queue_status).toBe('removed')
  expect(removed.held.ids.join(',')).toBe('second')
  await command({ do: 'now' })
  expect(seen.said.length).toBe(1)
  expect(seen.said[0].text).toBe(text)
  expect(seen.held.at(-1).ids.length).toBe(0)
})

test('pictures with the same filename retain independent delivery IDs', async ($, on) => {
  const { seen, command } = fixture(on)
  await $.turn.start({ turnId: 't1' } as any)
  const picture = (folder: string) => `# Files mentioned by the user:\n## ảnh.png: /images/${folder}/ảnh.png\n\n## My request:\n`
  await command({ do: 'send', message_id: 'picture-a', text: picture('a'), now: true })
  await command({ do: 'send', message_id: 'picture-b', text: picture('b'), now: true })
  await command({ do: 'unsend', message_id: 'picture-b' })
  await command({ do: 'now' })
  expect(seen.said.length).toBe(1)
  expect(seen.said[0].text).toBe(picture('a'))
})

test('release clears held IDs before acknowledgement; a late unsend is neutral', async ($, on) => {
  const { seen, command } = fixture(on)
  await $.turn.start({ turnId: 't1' } as any)
  const held = await command({ do: 'send', message_id: 'race', text: 'gửi một lần', now: true })
  expect(held.result.queue_status).toBe('held')
  expect(held.held.ids.join(',')).toBe('race')
  const released = await command({ do: 'now' })
  expect(released.held.ids.length).toBe(0)
  const late = await command({ do: 'unsend', message_id: 'race' })
  expect(late.error).toBe(undefined)
  expect(late.result.queue_status).toBe('already_delivered')
  const again = await command({ do: 'now' })
  expect(again.result.queue_status).toBe('already_delivered')
  expect(seen.said.length).toBe(1)
  expect(seen.aborted).toBe(1)
  expect(released.held.revision > held.held.revision).toBe(true)
})

test('retrying a held delivery ID does not enqueue a duplicate', async ($, on) => {
  const { seen, command } = fixture(on)
  await $.turn.start({ turnId: 't1' } as any)
  await command({ do: 'send', message_id: 'same', text: 'một lần', now: true })
  const duplicate = await command({ do: 'send', message_id: 'same', text: 'một lần', now: true })
  expect(duplicate.held.ids.join(',')).toBe('same')
  await command({ do: 'now' })
  expect(seen.said.length).toBe(1)
})

test('a natural turn completion withdraws queued controls without Send now', async ($, on) => {
  const { seen, clock, command } = fixture(on)
  await $.turn.start({ turnId: 't1' } as any)
  await command({ do: 'send', message_id: 'natural', text: 'tiếp tục', now: true })
  const ending = $.turn.complete({ turnId: 't1', answer: 'xong', durationMs: 1, isAborted: false, reason: 'answer' } as any)
  await clock.advance(200)
  await ending
  expect(seen.said.length).toBe(1)
  expect(seen.held.at(-1).ids.length).toBe(0)
  const late = await command({ do: 'unsend', message_id: 'natural' })
  expect(late.result.queue_status).toBe('already_delivered')
  expect(late.error).toBe(undefined)
})
