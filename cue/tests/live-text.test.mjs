import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { apply, difference, join, moved, rebase, samePlace, under } from '../src/liveText.ts'

let seed = 7
const random = n => (seed = (seed * 48271) % 2147483647) % n
const letters = n => Array.from({ length: n }, () => 'abcdefgh \n'[random(10)]).join('')
const change = text => { const at = random(text.length + 1); return { at, del: random(Math.min(5, text.length - at) + 1), ins: letters(random(4)) } }

test('the same cases as the server', () => {
  for (const { mine, theirs, want } of JSON.parse(readFileSync(new URL('./live-cases.json', import.meta.url), 'utf8')))
    assert.deepEqual(rebase(mine, theirs), want)
})

test('a change means the same before and after unsent typing', () => {
  for (let i = 0; i < 40_000; i++) {
    const text = letters(random(14)), theirs = change(text), pending = []
    let here = text
    for (let n = random(4); n >= 0; n--) { const one = change(here); pending.push(one); here = apply(here, one) }
    const result = under(theirs, pending)
    const server = result.pending.reduce(apply, apply(text, theirs))
    assert.equal(result.seen.reduce(apply, here), server, JSON.stringify({ text, theirs, pending }))
  }
})

test('three people and one server end with the same words', () => {
  for (let round = 0; round < 400; round++) {
    let server = letters(20)
    const line = [], done = []
    const people = Array.from({ length: 3 }, () => ({ base: server, rev: 0, pending: [], sent: false }))
    const send = p => { line.push({ base: p.rev, op: p.pending[0], by: p }); p.sent = true }
    const type = p => {
      const op = change(p.pending.reduce(apply, p.base)), last = p.pending.at(-1)
      const joined = last && !(p.sent && p.pending.length === 1) && join(last, op)
      if (joined) p.pending[p.pending.length - 1] = joined
      else p.pending.push(op)
      if (!p.sent) send(p)
    }
    const serve = () => {
      const next = line.shift()
      if (!next) return
      const op = done.slice(next.base).reduce((mine, { op }) => rebase(mine, op), next.op)
      assert.ok(op.at + op.del <= server.length)
      server = apply(server, op)
      done.push({ op, by: next.by })
    }
    const hear = p => {
      const next = done[p.rev]
      if (!next) return
      p.rev++
      p.base = apply(p.base, next.op)
      if (next.by === p) { p.pending.shift(); p.sent = false; if (p.pending.length) send(p) }
      else p.pending = under(next.op, p.pending).pending
    }
    for (let i = 0; i < 60; i++) { const p = people[random(3)]; [() => type(p), serve, () => hear(p)][random(3)]() }
    while (line.length || people.some(p => p.rev < done.length)) { serve(); people.forEach(hear) }
    for (const p of people) assert.equal(p.pending.reduce(apply, p.base), server)
  }
})

test('differences keep whole characters', () => {
  const from = 'Hi 😀 there', to = 'Hi 😁 there', found = difference(from, to)
  assert.deepEqual(found, { at: 3, del: 2, ins: '😁' })
  assert.equal(apply(from, found), to)
  assert.equal(difference('a', 'a'), null)
  for (let i = 0; i < 3000; i++) {
    const a = letters(random(9)), b = letters(random(9)), c = difference(a, b)
    assert.equal(c ? apply(a, c) : a, b)
  }
})

test('typing joins, and carets stay with their words', () => {
  assert.deepEqual(join({ at: 3, del: 0, ins: 'ab' }, { at: 5, del: 0, ins: 'c' }), { at: 3, del: 0, ins: 'abc' })
  assert.equal(join({ at: 3, del: 0, ins: 'ab' }, { at: 9, del: 0, ins: 'c' }), null)
  assert.equal(moved(4, { at: 2, del: 0, ins: 'xx' }), 6)
  assert.equal(moved(1, { at: 2, del: 0, ins: 'xx' }), 1)
  assert.equal(moved(4, { at: 2, del: 5, ins: 'x' }), 3)
})

test('reading stays at the same words when the script changes around it', () => {
  const words = 'one two three four five'.split(' ')
  assert.equal(samePlace(2.5, words, ['zero', ...words]), 3.5)
  assert.equal(samePlace(2.5, words, [...words, 'six']), 2.5)
  assert.equal(samePlace(2.5, words, ['one', 'two', 'four', 'five']), 2)
  assert.equal(samePlace(5, words, [...words, 'six']), 5)
  assert.equal(samePlace(5, words, ['zero', ...words]), 6)
  assert.equal(samePlace(2.5, words, []), 0)
})
