import { test } from 'node:test'
import assert from 'node:assert/strict'
import { alignSpeech, normalizeSpeech, speechScript } from '../src/speechAlignment.ts'
import { parseMarkdown, layoutMarkdown } from '../src/markdown.ts'
import { readingOffset, followOffset, followVoiceOffset } from '../src/scrolling.ts'

const script = speechScript('Every great idea starts with a little courage. You do not need all the answers. You just need to begin.')

test('spoken matching advances through interim results and ignores unrelated speech', () => {
  assert.equal(alignSpeech(script, 'every great', 0), 2)
  assert.equal(alignSpeech(script, 'every great idea starts', 2), 4)
  assert.equal(alignSpeech(script, 'the weather is nice today', 0), null)
  assert.equal(alignSpeech(script, 'the and a', 0), null)
  assert.equal(alignSpeech(script, '', 4), null)
})

test('matching tolerates skipped words and filler but does not rewind', () => {
  assert.equal(alignSpeech(script, 'every idea starts with a little courage', 0), 8)
  assert.equal(alignSpeech(script, 'um every great idea starts', 0), 4)
  assert.equal(alignSpeech(script, 'every great idea', 8), null)
  assert.equal(alignSpeech(script, 'you dont need all the answers', 8), 15)
})

test('contractions, accents, punctuation and numbers preserve script positions', () => {
  assert.deepEqual(normalizeSpeech("We're ready for 21 café visitors."), ['we', 'are', 'ready', 'for', 'twenty', 'one', 'cafe', 'visitors'])
  const words = speechScript("We're ready for 21 café visitors.")
  assert.equal(alignSpeech(words, 'we are ready for twenty one cafe visitors', 0), 6)
})

test('repeated phrases prefer the nearby position rather than a later occurrence', () => {
  const words = speechScript('We begin together and then we take a breath. We begin together and now finish.')
  assert.equal(alignSpeech(words, 'we begin together', 0), 3)
  assert.equal(alignSpeech(words, 'we begin together and then we take a breath', 3), 9)
  assert.equal(alignSpeech(words, 'we begin together', 9), 12)
})

test('growing transcripts stay on the current occurrence of repeated phrases', () => {
  const text = 'We begin together. We begin together. We begin together. Then we take a breath.'
  const script = speechScript(text)
  const words = text.split(/\s+/)
  let anchor = 0
  for (let count = 1; count <= words.length; count++) {
    anchor = alignSpeech(script, words.slice(0, count).join(' '), anchor) ?? anchor
    assert.ok(anchor <= count, `heard ${count} words but jumped to ${anchor}`)
    if (count > 1) assert.equal(anchor, count)
  }
})

test('filler after a repeated phrase cannot advance into its next occurrence', () => {
  const script = speechScript('We begin together. We begin together. Now we can finish.')
  assert.equal(alignSpeech(script, 'we begin together um', 3), null)
  assert.equal(alignSpeech(script, 'we begin together um well', 3), null)
})

test('continuous targets do not reverse or jump at different line heights', () => {
  const lines = layoutMarkdown(parseMarkdown('# One\n\nTwo three four five.'), 800, 52, 1.55, (run, size) => run.text.length * size * .5)
  const before = readingOffset(lines, .99999, 600, true)
  const after = readingOffset(lines, 1, 600, true)
  assert.ok(after <= before)
  assert.ok(Math.abs(after - before) < .1)
  assert.equal(readingOffset(lines, 5, 600, true), readingOffset(lines, 6, 600, true))
})

test('pixel following is monotonic, time-based and settles without oscillation', () => {
  let value = 100
  for (let i = 0; i < 120; i++) {
    const next = followOffset(value, -200, 1 / 60)
    assert.ok(next <= value && next >= -200)
    value = next
  }
  assert.equal(value, -200)
})

test('voice motion retains velocity across updates without a burst or overshoot', () => {
  let position = 0, velocity = 0
  const first = followVoiceOffset(position, velocity, -100, 1 / 60)
  assert.ok(first.position > -1, 'a transcript update must ease into motion')
  for (let frame = 0; frame < 180; frame++) {
    const next = followVoiceOffset(position, velocity, -100, 1 / 60)
    assert.ok(next.position <= position && next.position >= -100)
    position = next.position; velocity = next.velocity
  }
  assert.equal(position, -100)
  assert.equal(velocity, 0)
})
