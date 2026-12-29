import test, { mock } from 'node:test'
import assert from 'node:assert/strict'
import { LiveSession } from '../src/live.ts'

const text = 'One two three four five six seven eight nine ten'
const play = { seq: 1, pos: 0, at: 0, playing: false, speed: 60, natural: false, loop: false }

/** The other end of the line: a clock that only moves when told, and a server that a test speaks for. */
function world(role, { delay = 0, works = true } = {}) {
  mock.timers.enable({ apis: ['setTimeout'] })
  let time = 0, saved = []
  const sockets = [], drafts = []
  const outside = {
    clock: () => time,
    works: async () => outside.answer,
    answer: works,
    keep: (all, writing) => {
      drafts.splice(0, drafts.length, ...all)
      saved = writing ? [...all, writing] : [...all]
      return true
    },
    kept: () => [...saved],
    open: () => { const s = { readyState: 1, sent: [], send: m => s.sent.push(JSON.parse(m)), close() {} }; sockets.push(s); return s },
  }
  const session = new LiveSession('k', outside)
  const tell = news => sockets.at(-1).onmessage({ data: JSON.stringify({ now: time, ...news }) })
  const doc = { epoch: 5, rev: 0, script: 's', title: 'Show', text }
  const hello = more => tell({ t: 'hello', id: 1, role, seen: 0, doc, play, delay, people: [], ...more })
  const pass = ms => { for (let left = ms; left > 0; left -= 10) { time += 10; mock.timers.tick(10) } }
  return { session, tell, hello, pass, outside, doc, sockets, drafts, now: () => time, sent: kind => sockets.at(-1).sent.filter(m => m.t === kind), end() { session.close(); mock.timers.reset() } }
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
  w.hello({ missed: [{ at: text.length, del: 0, ins: ' A', n: 1 }, { at: 0, del: 0, ins: 'Oh. ', n: null }], doc: { ...w.doc, rev: 2, text: `Oh. ${text} A` } })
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

const lose = async w => { w.sockets.at(-1).onclose(); await new Promise(setImmediate); w.pass(500) }

test('an offline guest can recover the last words and title after reload without overwriting the show', async t => {
  const w = world('editor', { works: null })
  t.after(() => w.end())
  w.hello()
  await lose(w)
  w.session.edit('First attempt')
  w.session.rename('My take')
  w.session.edit('My latest words')
  assert.deepEqual(w.session.state.drafts, [])
  // The backup must exist before any close or unload event runs.
  const reopened = new LiveSession('k', w.outside)
  t.after(() => reopened.close())
  assert.deepEqual(reopened.state.drafts.map(({title, text}) => [title, text]), [['My take', 'My latest words']])
  w.hello({ doc: { ...w.doc, text: 'Someone else kept writing' } })
  assert.equal(reopened.state.text, 'Someone else kept writing')
  assert.equal(w.sent('op').length + w.sent('title').length, 0)
  reopened.dropDraft(reopened.state.drafts[0].id)
  assert.deepEqual(w.outside.kept(), [])
})

test('only unconfirmed edits need a reload backup, including a rename waiting for its own reply', t => {
  const w = world('editor')
  t.after(() => w.end())
  w.hello()
  w.session.edit(text + '!')
  w.session.rename('One more')
  assert.equal(w.outside.kept().length, 1)
  w.tell({ t: 'op', who: 1, n: 1, rev: 1, at: text.length, del: 0, ins: '!' })
  assert.equal(w.outside.kept()[0].title, 'One more')
  w.tell({ t: 'title', who: 1, n: 1, title: 'One more' })
  assert.deepEqual(w.outside.kept(), [])
  assert.deepEqual(w.session.state.drafts, [])
})

test('a deletion made without a line survives changes on both sides of it', async () => {
  const w = world('editor')
  const doc = { ...w.doc, text: 'abc' }
  w.hello({ doc })
  w.sockets.at(-1).onclose()
  w.session.edit('ac')
  await new Promise(setImmediate)
  w.pass(500)
  w.hello({ doc: { ...doc, rev: 2, text: 'XabcY' }, missed: [{ at: 0, del: 0, ins: 'X', n: null }, { at: 4, del: 0, ins: 'Y', n: null }] })
  assert.equal(w.session.state.text, 'XacY')
  assert.deepEqual(w.sent('op').map(({ base, at, del, ins }) => ({ base, at, del, ins })), [{ base: 2, at: 2, del: 1, ins: '' }])
  assert.equal(w.drafts.length, 0)
  w.end()
})

test('words that can no longer go into the script are kept for whoever wrote them', async () => {
  const w = world('editor')
  w.hello()
  // Producer forgot what happened since.
  w.sockets.at(-1).onclose()
  w.session.edit(`${text} mine`)
  await new Promise(setImmediate)
  w.pass(500)
  w.hello({ missed: null, doc: { ...w.doc, rev: 900, text: 'All new' } })
  assert.equal(w.session.state.text, 'All new')
  assert.deepEqual(w.session.state.drafts.map(({ title, text }) => ({ title, text })), [{ title: 'Show', text: `${text} mine` }])
  assert.equal(w.sent('op').length, 0)
  // Another script comes while a change is on its way.
  w.session.edit('All new things')
  w.tell({ t: 'doc', doc: { ...w.doc, epoch: 6, script: 'other', text: 'Other' }, play })
  w.tell({ t: 'doc', refused: 'old', n: 2, doc: { ...w.doc, epoch: 6, script: 'other', text: 'Other' }, play })
  assert.equal(w.session.state.text, 'Other')
  assert.deepEqual(w.drafts.map(draft => draft.text), [`${text} mine`, 'All new things'])
  w.session.dropDraft(w.drafts[0].id)
  assert.equal(w.drafts.length, 1)
  // The next change is a normal one again.
  w.session.edit('Other!')
  assert.equal(w.sent('op').at(-1).epoch, 6)
  w.end()
})

test('another script waits for the words of this one, also without a line', async () => {
  const w = world('host')
  w.hello()
  w.session.edit(`${text} A`)
  w.session.edit(`${text} A B`)
  w.session.load({ id: 'next', title: 'Next', text: 'Next' })
  assert.equal(w.sent('load').length, 0)
  w.tell({ t: 'op', who: 1, n: 1, rev: 1, at: text.length, del: 0, ins: ' A' })
  assert.equal(w.sent('load').length, 0)
  w.tell({ t: 'op', who: 1, n: 2, rev: 2, at: text.length + 2, del: 0, ins: ' B' })
  assert.deepEqual(w.sent('load'), [{ t: 'load', script: 'next', title: 'Next', text: 'Next', pos: 0 }])
  await lose(w)
  w.hello({ missed: [], doc: { ...w.doc, rev: 2, text: `${text} A B` } })
  assert.equal(w.sent('load').length, 1)
  assert.equal(w.session.settled, false)
  w.tell({ t: 'doc', doc: { ...w.doc, epoch: 6, script: 'next', title: 'Next', text: 'Next' }, play })
  assert.equal(w.session.settled, true)
  assert.equal(w.drafts.length, 0)
  w.end()
})

test('choosing the script that is open does not put an older copy over it', async () => {
  const w = world('host')
  w.hello()
  w.sockets.at(-1).onclose()
  w.session.edit(`${text} A`)
  // The library has only what Producer had: the text without A.
  w.session.load({ id: 's', title: 'Show', text })
  await new Promise(setImmediate)
  w.pass(500)
  w.hello({ missed: [] })
  w.tell({ t: 'op', who: 1, n: 1, rev: 1, at: text.length, del: 0, ins: ' A' })
  assert.equal(w.sent('load').length, 0)
  assert.equal(w.session.state.text, `${text} A`)
  assert.equal(w.session.settled, true)
  // Another one, and then back to this one before it came.
  w.session.edit(`${text} A B`)
  w.session.load({ id: 'next', title: 'Next', text: 'Next' })
  w.session.load({ id: 's', title: 'Show', text })
  w.tell({ t: 'op', who: 1, n: 2, rev: 2, at: text.length + 2, del: 0, ins: ' B' })
  assert.equal(w.sent('load').length, 0)
  // It is on its way already, so this one has to be asked for.
  w.session.load({ id: 'next', title: 'Next', text: 'Next' })
  w.session.load({ id: 's', title: 'Old', text })
  assert.equal(w.sent('load').length, 1)
  w.tell({ t: 'op', who: 9, n: 1, rev: 3, at: 0, del: 0, ins: 'Oh. ' })
  w.tell({ t: 'doc', doc: { ...w.doc, epoch: 6, script: 'next', title: 'Next', text: 'Next' }, play })
  assert.deepEqual(w.sent('load').map(({ script, title, text }) => [script, title, text]), [['next', 'Next', 'Next'], ['s', 'Show', `Oh. ${text} A B`]])
  w.tell({ t: 'doc', doc: { ...w.doc, epoch: 7, text: `Oh. ${text} A B` }, play })
  assert.equal(w.session.settled, true)
  // The line is lost before the other one was heard. This one just stays.
  w.session.load({ id: 'next', title: 'Next', text: 'Next' })
  w.session.load({ id: 's', title: 'Old', text })
  await lose(w)
  w.hello({ missed: [], doc: { ...w.doc, epoch: 7, text: `Oh. ${text} A B` } })
  assert.equal(w.sent('load').length, 0)
  assert.equal(w.session.settled, true)
  w.end()
})

test('a name given without a line arrives later', async () => {
  const w = world('editor')
  w.hello()
  w.sockets.at(-1).onclose()
  w.session.rename('Late show ')
  await new Promise(setImmediate)
  w.pass(500)
  w.hello()
  assert.equal(w.session.state.title, 'Late show ')
  assert.deepEqual(w.sent('title'), [{ t: 'title', n: 2, epoch: 5, title: 'Late show ' }])
  // Someone else was a moment earlier. This name comes after theirs.
  w.tell({ t: 'title', who: 9, n: 1, title: 'Theirs' })
  assert.equal(w.session.state.title, 'Late show ')
  w.tell({ t: 'title', who: 1, n: 2, title: 'Late show' })
  assert.equal(w.session.settled, true)
  w.end()
})

test('a change whose answer was lost too long ago does not stop the next one', async () => {
  const w = world('editor')
  w.hello()
  w.session.edit(`${text} mine`)
  await lose(w)
  // Others put the old words back meanwhile, so the text alone tells nothing.
  w.hello({ missed: null, doc: { ...w.doc, rev: 900 } })
  assert.equal(w.sent('op').length, 0)
  assert.equal(w.drafts[0].text, `${text} mine`)
  w.session.edit(`${text}!`)
  assert.deepEqual(w.sent('op').map(({ base, ins }) => ({ base, ins })), [{ base: 900, ins: '!' }])
  w.end()
})

test('a new name for a script that is gone is kept with it', () => {
  const w = world('editor')
  w.hello()
  w.session.rename('Mine')
  w.tell({ t: 'doc', doc: { ...w.doc, epoch: 6, script: 'other', title: 'Other', text: 'Other' }, play })
  assert.equal(w.session.state.title, 'Other')
  assert.deepEqual(w.drafts.map(({ title, text }) => ({ title, text })), [{ title: 'Mine', text }])
  assert.equal(w.session.settled, true)
  w.end()
})

test('no draft is dropped, and it is said when they do not last', () => {
  const w = world('editor')
  w.outside.keep = () => false
  w.hello()
  for (let i = 1; i <= 25; i++) {
    w.session.edit(`Mine ${i}`)
    assert.equal(w.session.state.draftsKept, false)
    w.tell({ t: 'doc', doc: { ...w.doc, epoch: 5 + i }, play })
  }
  assert.equal(w.session.state.drafts.length, 25)
  assert.equal(w.session.state.draftsKept, false)
  w.end()
})

test('Producer is sure only when the last words of others are here too', async () => {
  const w = world('host')
  w.hello()
  let done = null
  const wait = w.session.settle(2000, { epoch: 5, rev: 1 }).then(ok => { done = ok })
  await new Promise(setImmediate)
  assert.equal(done, null)
  w.tell({ t: 'op', who: 9, n: 1, rev: 1, at: 0, del: 0, ins: 'Oh. ' })
  w.pass(40)
  await wait
  assert.equal(done, true)
  w.end()
})

test('a delayed screen holds back a bounded amount and still ends with the right words', () => {
  const w = world('reader', { delay: 60 })
  w.hello()
  let now = text, rev = 0
  const big = 'word '.repeat(39_000)
  for (let i = 0; i < 60; i++) {
    const ins = `${i} ${big}`
    w.tell({ t: 'op', who: 9, n: i, rev: ++rev, at: 0, del: now.length, ins })
    now = ins
    if (i === 30) { now = 'New'; rev = 0; w.tell({ t: 'doc', doc: { epoch: 6, rev, script: 'n', title: 'New', text: now }, play: { ...play, seq: 2 } }) }
    if (i === 40) w.tell({ t: 'play', who: 9, play: { ...play, seq: 3, speed: 200 } })
    if (i === 35) w.tell({ t: 'title', who: 9, n: 1, title: 'Newer' })
    const held = w.session.late.reduce((sum, news) => sum + (news.ins?.length || news.doc?.text.length || 0), 0)
    assert.ok(held <= 1_600_000, String(held))
    w.pass(100)
  }
  assert.equal(w.session.state.text, text)
  w.pass(61_000)
  assert.equal(w.session.state.text, now)
  assert.deepEqual([w.session.state.epoch, w.session.state.title, w.session.state.play.speed], [6, 'Newer', 200])
  assert.equal(w.session.heavy, 0)
  w.end()
})

test('many controls do not pile up, and the place is the last one', () => {
  const w = world('reader', { delay: 60 })
  w.hello()
  for (let i = 0; i < 20_000; i++) w.tell({ t: 'play', who: 9, play: { ...play, seq: i + 2, pos: i % 9 } })
  assert.ok(w.session.late.length < 8100, String(w.session.late.length))
  // Two words come before the place while the steps are made.
  w.tell({ t: 'play', who: 9, play: { ...play, seq: 30_000, pos: 4 } })
  w.tell({ t: 'op', who: 9, n: 1, rev: 1, at: 0, del: 0, ins: 'Go on ' })
  w.session.squash()
  assert.equal(w.session.late.length, 4)
  w.pass(61_000)
  assert.equal(w.session.state.text, `Go on ${text}`)
  assert.equal(w.session.position(), 6)
  w.end()
})

test('changes on both sides of the reading place, taken together, leave it at its word', () => {
  const at = (from, pos, ...changes) => {
    const w = world('reader', { delay: 60 })
    w.hello({ doc: { ...w.doc, text: from }, play: { ...play, pos } })
    changes.forEach(([at, del, ins], i) => w.tell({ t: 'op', who: 9, n: i + 1, rev: i + 1, at, del, ins }))
    // Four steps are made, so with these all changes come into the first one.
    for (let i = 0; i < 12; i++) w.tell({ t: 'title', who: 9, n: i + 1, title: 'Show' })
    w.session.squash()
    assert.equal(w.session.late.length, 4)
    w.pass(61_000)
    const place = w.session.position()
    w.end()
    return place
  }
  assert.equal(at('A B C D', 2, [0, 0, 'X '], [9, 0, ' Y']), 3)
  assert.equal(at('A B C D', 2.5, [0, 2, ''], [5, 0, ' Y']), 1.5)
  // Marks and the address of a link are not words.
  assert.equal(at('# A\n\n- **B** [see](https://a.b/c) C D', 3, [2, 0, 'X '], [38, 0, ' Y']), 4)
  assert.equal(at('A B C', 1, [1, 2, '']), 1)
  assert.equal(at('A B C', 1.5, [2, 2, '']), 1.5)
  // The mark of a heading or a list is not the word before it.
  assert.equal(at('# B C D', 0, [1, 2, '']), 0)
  assert.equal(at('A\n\n- B C\n- D', 1, [4, 2, '']), 1)
  assert.equal(at('A\n\n- B C\n- D', 2, [6, 2, '']), 2)
  // The last word goes away, so everything has been read.
  assert.equal(at('A B C', 2, [3, 2, '']), 2)
  assert.equal(at('A B C\n', 2, [3, 2, '']), 2)
  // The word itself becomes another one, and there are words after the end.
  assert.equal(at('A B C D', 2, [0, 0, 'X '], [6, 1, 'Z'], [9, 0, ' Y']), 3)
  assert.equal(at('A B', 2, [0, 0, 'X '], [5, 0, ' Y']), 3)
})

test('the library hears only of words that Producer has', () => {
  const w = world('host')
  w.hello()
  w.session.edit(`${text} A`)
  w.session.rename('Mine')
  assert.deepEqual(w.session.state.agreed, { title: 'Show', text })
  w.tell({ t: 'op', who: 9, n: 1, rev: 1, at: 0, del: 0, ins: 'Oh. ' })
  assert.deepEqual(w.session.state.agreed, { title: 'Show', text: `Oh. ${text}` })
  assert.equal(w.session.state.text, `Oh. ${text} A`)
  w.tell({ t: 'op', who: 1, n: 1, rev: 2, at: `Oh. ${text}`.length, del: 0, ins: ' A' })
  w.tell({ t: 'title', who: 1, n: 1, title: 'Mine' })
  assert.deepEqual(w.session.state.agreed, { title: 'Mine', text: `Oh. ${text} A` })
  w.end()
})

test('an ended link keeps what was not sent', async () => {
  const w = world('editor')
  w.hello()
  w.session.edit('Mine')
  w.tell({ t: 'bye', why: 'links' })
  assert.equal(w.session.state.status, 'ended')
  assert.equal(w.drafts[0].text, 'Mine')
  w.end()
})
