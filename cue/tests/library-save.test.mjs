import test, { mock } from 'node:test'
import assert from 'node:assert/strict'
import { LibrarySave } from '../src/librarySave.ts'

const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve() }

test('the unload snapshot has a later sequence than an outstanding save', async t => {
  mock.timers.enable({ apis: ['setTimeout'] })
  t.after(() => mock.timers.reset())
  const writes = []
  const save = new LibrarySave((body, last, _signal, sequence) => new Promise(done => {
    writes.push({ body, last, sequence, done })
  }))
  save.save('old')
  mock.timers.tick(300)
  save.save('new')
  save.leave()
  assert.deepEqual(writes.map(w => [JSON.parse(w.body), w.last, w.sequence]), [['old', false, 1], ['new', true, 2]])
  writes[1].done(null)
  writes[0].done({ error: 'Out of date.', final: true })
  await settle()
  mock.timers.tick(300)
  assert.equal(writes[2].body, '"new"')
  assert.equal(writes[2].sequence, 3)
  writes[2].done(null)
  await settle()
  assert.equal(save.state.kind, 'saved')
})

test('only the newest scripts go out, and it says saved when they are', async t => {
  mock.timers.enable({ apis: ['setTimeout'] })
  t.after(() => mock.timers.reset())
  const sent = []
  let answer
  const save = new LibrarySave(body => { sent.push(JSON.parse(body)); return new Promise(done => { answer = done }) })
  save.save(1); save.save(2)
  assert.equal(save.state.kind, 'saving')
  mock.timers.tick(300)
  save.save(3)
  answer(null)
  await settle()
  assert.equal(save.state.kind, 'saving')
  mock.timers.tick(300)
  answer(null)
  await settle()
  assert.deepEqual(sent, [2, 3])
  assert.equal(save.state.kind, 'saved')
  save.save(3)
  mock.timers.tick(5000)
  assert.equal(sent.length, 2)
})

test('a refusal is told, kept, and tried again', async t => {
  mock.timers.enable({ apis: ['setTimeout'] })
  t.after(() => mock.timers.reset())
  let refusal = { error: 'No room.', final: false }, tries = 0
  const save = new LibrarySave(async () => { tries++; return refusal })
  save.save('a')
  assert.equal(await save.sure(), false)
  assert.deepEqual(save.state, { kind: 'failed', error: 'No room.' })
  refusal = null
  mock.timers.tick(4000)
  await settle()
  assert.equal(save.state.kind, 'saved')
  assert.equal(await save.sure(), true)
  // Too large stays too large, until the scripts change.
  refusal = { error: 'Full.', final: true }
  tries = 0
  save.save('b')
  assert.equal(await save.sure(), false)
  mock.timers.tick(60_000)
  await settle()
  assert.equal(tries, 1)
  refusal = null
  save.save('c')
  assert.equal(await save.sure(), true)
})

test('an answer that never comes does not stop the next try', async () => {
  let tries = 0
  const save = new LibrarySave((body, last, stop) => tries++ ? Promise.resolve(null) : new Promise((_, fail) => stop.addEventListener('abort', () => fail(stop.reason))), 30)
  save.save('a')
  assert.equal(await save.sure(), false)
  assert.equal(save.state.kind, 'failed')
  assert.equal(save.holds('a'), false)
  assert.equal(await save.sure(), true)
  assert.equal(save.holds('a'), true)
})

test('asking to be sure waits for a save that is on its way', async () => {
  const done = []
  const save = new LibrarySave(body => new Promise(ok => setTimeout(() => { done.push(body); ok(null) }, 20)))
  save.save('a')
  const first = save.sure()
  save.save('b')
  assert.equal(await first && await save.sure(), true)
  assert.deepEqual(done, ['"a"', '"b"'])
})
