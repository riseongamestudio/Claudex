import { expect, mock, test } from 'claude-code/testing'

const waiting = () => new Promise<any>(() => {})
const reply = (body: any) => ({ value: { ok: true, status: 200, text: JSON.stringify(body) } })

function harness(on: any, stuck?: string) {
  const seen = { id: 'one', reads: 0, samples: {} as Record<string, number>,
    polls: [] as any[], results: [] as any[], turns: [] as any[], ran: 0,
    route: (_: any): any => waiting(), finish: null as any }
  const sample = (stage: string, value: any) => {
    seen.samples[stage] = (seen.samples[stage] ?? 0) + 1
    if (stage === stuck) return new Promise<any>((done) => { seen.finish = () => done({ value }) })
    return { value }
  }
  on('env.get', () => ({ value: '/home/me' }))
  on('fs.read', () => ({ value: '{"url":"http://127.0.0.1:5","token":"t"}' }))
  on('session.id', () => { seen.reads++; return { value: seen.id } })
  on('session.model', () => sample('model', 'claude-opus-5-6'))
  on('session.usage', (_: any, e: any) => sample(e?.breakdown ? 'summary' : 'usage',
    { context: { tokens: 1, window: 2, breakdown: { rawMaxTokens: 3 } } }))
  on('state.get', () => sample('mode', { value: 'bypassPermissions', version: 1 }))
  on('session.start', (_: any, e: any) => ({ cwd: e.cwd }))
  // A pinned load cannot be fabricated by a test hook. Rebinding below changes
  // the authoritative session.id read, followed by a real attach event.
  on('session.load', () => ({ skip: 'fixture keeps the current conversation' }))
  on('session.attach', (_: any, e: any) => ({ clientId: e.clientId }))
  on('session.state', (_: any, e: any) => ({ status: e.status }))
  on('session.end', (_: any, e: any) => ({ sessionId: e.sessionId }))
  on('turn.start', (_: any, e: any) => e)
  on('command.run', () => { seen.ran++; return { value: undefined } })
  on('http.fetch', (_: any, e: any) => {
    const body = JSON.parse(e.body ?? e.init?.body)
    if (e.url.endsWith('/claude/next')) { seen.polls.push(body); return seen.route(body) }
    if (e.url.endsWith('/claude/result')) seen.results.push(body)
    if (e.url.endsWith('/claude/turn')) seen.turns.push(body)
    return reply({})
  })
  return { seen, clock: mock.clock(on) }
}

for (const stage of ['usage', 'model', 'summary', 'mode']) {
  test(`a stuck ${stage} sample cannot block polling, acknowledgement or turn state`, async ($, on) => {
    const { seen, clock } = harness(on, stage)
    seen.route = () => seen.polls.length === 1 ? reply({ n: 7, do: 'compact' }) : waiting()
    await $.session.start({ cwd: '/w' } as any)
    await clock.advance(100)
    expect(seen.polls.length).toBe(2)
    expect(seen.ran).toBe(1)
    expect(seen.results.length).toBe(1)
    expect(seen.results[0].n).toBe(7)
    expect(seen.results[0].error).toBe(undefined)
    await $.turn.start({ turnId: 't1' } as any)
    await clock.advance(10000)
    expect(seen.turns.length).toBe(1)
    expect(seen.samples[stage]).toBe(1)
    expect(seen.results.length).toBe(1)
  })
}

test('an idle fresh plugin load starts once; attach and idle recovery do not duplicate a poll', async ($, on) => {
  const { seen, clock } = harness(on)
  await $.session.start({ cwd: '/w' } as any)
  await clock.settle()
  await $.session.start({ cwd: '/w' } as any)
  await $.session.attach({ clientId: 'desktop', surface: 'desktop' })
  await $.session.state({ status: 'idle' })
  await clock.settle()
  expect(seen.polls.length).toBe(1)
  expect(seen.polls[0].id).toBe('one')
})

test('attach alone bootstraps the current session after a reconnect', async ($, on) => {
  const { seen, clock } = harness(on)
  await $.session.attach({ clientId: 'phone', surface: 'mobile' })
  await clock.settle()
  expect(seen.polls.length).toBe(1)
  expect(seen.polls[0].id).toBe('one')
})

test('idle alone recovers without a prompt, and a subagent turn cannot bind the inbox', async ($, on) => {
  const { seen, clock } = harness(on)
  await $.turn.start({ turnId: 'child-turn', agentId: 'child' } as any)
  await clock.settle()
  expect(seen.reads).toBe(0)
  expect(seen.polls.length).toBe(0)
  await $.session.state({ status: 'idle' })
  await clock.settle()
  expect(seen.polls.length).toBe(1)
  expect(seen.polls[0].id).toBe('one')
})

test('a response for the previous session neither executes nor restarts its poll', async ($, on) => {
  const { seen, clock } = harness(on)
  let old: any
  seen.route = (body) => body.id === 'one'
    ? new Promise((done) => { old = () => done(reply({ n: 8, do: 'compact' })) })
    : waiting()
  await $.session.start({ cwd: '/w' } as any)
  await clock.settle()
  seen.id = 'two'
  await $.session.attach({ clientId: 'desktop', surface: 'desktop' })
  await clock.settle()
  old()
  await clock.advance(10000)
  expect(seen.polls.map((p) => p.id).join(',')).toBe('one,two')
  expect(seen.ran).toBe(0)
  expect(seen.results.length).toBe(0)
})

test('session changes do not accumulate telemetry RPCs behind a stuck one', async ($, on) => {
  const { seen, clock } = harness(on, 'usage')
  await $.session.start({ cwd: '/w' } as any)
  await clock.settle()
  seen.id = 'two'
  await $.session.attach({ clientId: 'desktop', surface: 'desktop' })
  await clock.settle()
  seen.id = 'three'
  await $.session.attach({ clientId: 'desktop', surface: 'desktop' })
  await clock.advance(10000)
  expect(seen.samples.usage).toBe(1)
  seen.finish()
  await clock.settle()
  // The expired result of session one must not issue more RPCs in session three.
  expect(seen.samples.model ?? 0).toBe(0)
  expect(seen.polls.map((p) => p.id).join(',')).toBe('one,two,three')
})

test('an old failed poll is not retried after rebinding the session', async ($, on) => {
  const { seen, clock } = harness(on)
  let fail: any
  seen.route = (body) => body.id === 'one'
    ? new Promise((_, failed) => { fail = () => failed(new Error('old transport closed')) })
    : waiting()
  await $.session.start({ cwd: '/w' } as any)
  await clock.settle()
  seen.id = 'two'
  await $.session.attach({ clientId: 'desktop', surface: 'desktop' })
  await clock.settle()
  fail()
  await clock.advance(10000)
  expect(seen.polls.map((p) => p.id).join(',')).toBe('one,two')
})

test('a vetoed load restores one inbox for the unchanged session', async ($, on) => {
  const { seen, clock } = harness(on)
  await $.session.start({ cwd: '/w' } as any)
  await clock.settle()
  await $.session.load({ id: 'not-loaded' })
  await clock.settle()
  expect(seen.polls.map((p) => p.id).join(',')).toBe('one')
  await $.session.state({ status: 'idle' })
  await clock.settle()
  expect(seen.polls.length).toBe(1)
})

test('a stalled fetch recovers while idle and a late response cannot run twice', async ($, on) => {
  const { seen, clock } = harness(on)
  let finish: any
  seen.route = () => seen.polls.length === 1
    ? new Promise((done) => { finish = () => done(reply({ n: 99, do: 'compact' })) })
    : waiting()
  await $.session.start({ cwd: '/w' } as any)
  await clock.advance(36000)
  expect(seen.polls.length).toBe(2)
  finish()
  await clock.settle()
  expect(seen.ran).toBe(0)
  expect(seen.polls[0].held.instance).toBe(seen.polls[1].held.instance)
  await $.session.end({ reason: 'clear', sessionId: 'one', resume: { id: 'one' } } as any)
  await clock.advance(45000)
  expect(seen.polls.length).toBe(2)
})

test('ending the session cancels a queued poll', async ($, on) => {
  const { seen, clock } = harness(on)
  await $.session.start({ cwd: '/w' } as any)
  await $.session.end({ reason: 'clear', sessionId: 'one', resume: { id: 'one' } } as any)
  await clock.advance(10000)
  expect(seen.polls.length).toBe(0)
})
