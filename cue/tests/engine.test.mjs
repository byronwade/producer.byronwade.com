import { test } from 'node:test'
import assert from 'node:assert/strict'
import { advanceWord, countWords, formatTime, lineAtWord, wrapScript } from '../src/engine.mjs'

test('word timing scales with elapsed time and speed, and clamps at the end', () => {
  assert.equal(advanceWord(0, 30, 120, 100), 60)
  assert.equal(advanceWord(10, 0.5, 240, 100), 12)
  assert.equal(advanceWord(98, 5, 120, 100), 100)
  assert.equal(advanceWord(10, -1, 120, 100), 10)
})

test('word wrapping preserves authored breaks and every word exactly once', () => {
  const text = 'A little courage goes a long way.\nTake a breath.\n\nYou are ready.'
  const lines = wrapScript(text, 18, text => text.length)
  assert.equal(lines.map(line => line.text).join(' '), text.replace(/\s+/g, ' '))
  assert.equal(lines.reduce((sum, line) => sum + line.count, 0), countWords(text))
  assert.ok(lines.some(line => line.paragraphEnd))
  for (let word = 0; word < countWords(text); word++) {
    const line = lines[lineAtWord(lines, word)]
    assert.ok(line.start <= word && line.start + line.count > word)
  }
  assert.equal(lineAtWord(lines, countWords(text)), lines.length - 1)
})

test('empty scripts and time formatting have stable boundaries', () => {
  assert.equal(countWords(' \n\t'), 0)
  assert.deepEqual(wrapScript('', 100, text => text.length), [])
  assert.equal(countWords('Here’s a well-paced sentence.\nAnother line.'), 6)
  assert.equal(formatTime(0), '0:00')
  assert.equal(formatTime(125.9), '2:05')
  assert.equal(formatTime(-5), '0:00')
  assert.equal(formatTime(Infinity), '0:00')
})
