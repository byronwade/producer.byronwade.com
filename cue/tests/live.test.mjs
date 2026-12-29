import test, { mock } from 'node:test'
import assert from 'node:assert/strict'
import { LiveSession } from '../src/live.ts'

const text = 'One two three four five six seven eight nine ten'
const play = { seq: 1, pos: 0, at: 0, playing: false, speed: 60, natural: false, loop: false }

/** The other end of the line: a clock that only moves when told, and a server that a test speaks for. */
function world(role, { delay = 0, works = true } = {}) {
  mock.timers.enable({ apis: ['setTimeout'] })
  let time = 0
  const sockets = []
  const outside = {
    clock: () => time,
    works: async () => outside.answer,
    answer: works,
    open: () => { const s = { readyState: 1, sent: [], send: m => s.sent.push(JSON.parse(m)), close() {} }; sockets.push(s); return s },
  }
  const session = new LiveSession('k', outside)
  const tell = news => sockets.at(-1).onmessage({ data: JSON.stringify({ now: time, ...news }) })
  const doc = { epoch: 5, rev: 0, script: 's', title: 'Show', text }
  const hello = more => tell({ t: 'hello', id: 1, role, seen: 0, doc, play, delay, people: [], ...more })
  const pass = ms => { for (let left = ms; left > 0; left -= 10) { time += 10; mock.timers.tick(10) } }
  return { session, tell, hello, pass, outside, doc, sockets, now: () => time, sent: kind => sockets.at(-1).sent.filter(m => m.t === kind), end() { session.close(); mock.timers.reset() } }
}

test('every screen works out the same place, and stops at the end', () => {
  const w = world('reader')
  w.hello()
  w.tell({ t: 'play', who: 9, play: { ...play, at: w.now() + 2000, playing: true } })
  assert.equal(w.session.countdown(), 2)
  w.pass(5000)
  assert.ok(Math.abs(w.session.position() - 3) < .02)
  w.pass(8000)
  assert.equal(w.session.position(), 10)
  assert.equal(w.session.state.play.playing, false)
  w.end()
})

test('a delayed reader sees everything that much later', () => {
  const w = world('reader', { delay: 3 })
  w.hello()
  w.pass(1000)
  w.tell({ t: 'play', who: 9, play: { ...play, at: w.now(), playing: true } })
  w.tell({ t: 'op', who: 9, n: 1, rev: 1, at: 0, del: 3, ins: 'Eleven' })
  w.pass(2900)
  assert.equal(w.session.state.play.playing, false)
  assert.equal(w.session.state.text, text)
  w.pass(2100)
  assert.ok(Math.abs(w.session.position() - 2) < .03, String(w.session.position()))
  assert.ok(w.session.state.text.startsWith('Eleven'))
  w.session.waitLonger(1)
  assert.ok(Math.abs(w.session.position() - 1) < .03)
  w.end()
})

test('changes above the reading place do not move the words that are being read', () => {
  const w = world('editor')
  w.hello({ play: { ...play, pos: 4, playing: true } })
  w.session.edit(`Zero ${text}`)
  assert.equal(Math.floor(w.session.position()), 5)
  assert.deepEqual(w.sent('op').map(({ at, del, ins }) => ({ at, del, ins })), [{ at: 0, del: 0, ins: 'Zero ' }])
  // Typing goes on while the first change is on its way. It waits, as one change.
  w.session.edit(`Zero ${text}!`)
  w.session.edit(`Zero ${text}!!`)
  assert.equal(w.sent('op').length, 1)
  const moves = []
  w.session.onText(changes => moves.push(changes))
  w.tell({ t: 'op', who: 9, n: 4, rev: 1, at: 0, del: 0, ins: 'Go. ' })
  assert.equal(w.session.state.text, `Go. Zero ${text}!!`)
  assert.equal(moves.length, 1)
  w.tell({ t: 'op', who: 1, n: 1, rev: 2, at: 4, del: 0, ins: 'Zero ' })
  assert.deepEqual(w.sent('op').at(-1), { t: 'op', n: 2, epoch: 5, base: 2, at: `Go. Zero ${text}`.length, del: 0, ins: '!!' })
  w.end()
})

test('typing without a line arrives once, when the line is back', async () => {
  const w = world('editor')
  w.hello()
  w.session.edit(`${text} A`)
  w.sockets.at(-1).onclose()
  w.session.edit(`${text} A B`)
  await new Promise(setImmediate)
  w.pass(500)
  assert.equal(w.sockets.length, 2)
  // The first change got through before the line was lost, and someone else wrote too.
  w.hello({ seen: 1, doc: { ...w.doc, rev: 2, text: `Oh. ${text} A` } })
  assert.equal(w.session.state.text, `Oh. ${text} A B`)
  assert.deepEqual(w.sent('op'), [{ t: 'op', n: 2, epoch: 5, base: 2, at: `Oh. ${text} A`.length, del: 0, ins: ' B' }])
  w.end()
})

test('a link that ended says so, and a pause of Producer does not end it', async () => {
  const w = world('reader', { works: null })
  w.hello()
  w.sockets.at(-1).onclose()
  await new Promise(setImmediate)
  assert.equal(w.session.state.status, 'off')
  assert.equal(w.session.state.text, text)
  w.pass(500)
  w.outside.answer = false
  w.sockets.at(-1).onclose()
  await new Promise(setImmediate)
  assert.equal(w.session.state.status, 'ended')
  w.end()
})

test('a reader cannot change anything', () => {
  const w = world('reader')
  w.hello()
  w.session.edit('Mine')
  w.session.control({ pos: 4, playing: true })
  assert.equal(w.session.state.text, text)
  assert.equal(w.sent('op').length + w.sent('play').length, 0)
  w.end()
})
