import { test } from 'node:test'
import assert from 'node:assert/strict'
import { VoicePace } from '../src/voicePace.ts'

test('voice pacing waits for a real match and never changes confirmed progress', () => {
  const pace = new VoicePace(5)
  assert.equal(pace.sample(1000, true), 5)
  pace.confirm(6, 1100)
  assert.ok(pace.sample(1200, true) > 6)
  assert.equal(pace.confirmed, 6)
})

test('interpolation is bounded and holds through silence or stale recognition', () => {
  const pace = new VoicePace(0)
  pace.confirm(1, 100)
  pace.confirm(2, 400)
  const moving = pace.sample(500, true)
  assert.ok(moving > 2 && moving <= 3.5)
  assert.equal(pace.sample(550, false), moving)
  assert.equal(pace.sample(2000, true), moving)
  pace.confirm(4, 2200)
  for (let time = 2200; time < 4000; time += 50) assert.ok(pace.sample(time, true) <= 5.5)
  assert.equal(pace.confirmed, 4)
})

test('interim corrections never rewind the visible reading position', () => {
  const pace = new VoicePace(8)
  pace.confirm(9, 100)
  const moving = pace.sample(300, true)
  pace.confirm(8, 350)
  assert.ok(pace.sample(400, false) >= moving)
  assert.equal(pace.confirmed, 9)
})

test('visual compensation adapts when a speaker speeds up and slows down', () => {
  const pace = new VoicePace(0)
  let now = 0, word = 0
  const read = interval => {
    now += interval; word++
    pace.confirm(word, now)
    return pace.sample(now, true) - word
  }
  let slow = 0, fast = 0, relaxed = 0
  for (let index = 0; index < 8; index++) slow = read(600)
  for (let index = 0; index < 8; index++) fast = read(250)
  for (let index = 0; index < 8; index++) relaxed = read(600)
  assert.ok(fast > slow + .4)
  assert.ok(relaxed < fast - .4)
  assert.ok(fast <= 1.5)
})
