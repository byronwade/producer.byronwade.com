import { test } from 'node:test'
import assert from 'node:assert/strict'
import { parseMarkdown, markdownText, markdownWordCount, layoutMarkdown, scriptName } from '../src/markdown.ts'
import { makeReadingTempo, clockAtWord, wordAtClock } from '../src/pacing.ts'
import { lineAtWord } from '../src/engine.mjs'

test('spoken words exclude Markdown syntax, destinations and HTML', () => {
  const text = '# A quiet start\n\nTake a **slow breath**, then *begin*.\n\n- First thought\n- Second thought\n\n> Speak to one person.\n\nUse `clear words`, not ~~filler~~.\n\n[Keep going](https://example.com).\n\n<script>window.bad = true</script>'
  assert.equal(markdownWordCount(text), 24)
  assert.equal(scriptName(text), 'A quiet start')
  assert.ok(!markdownText(text).includes('https://'))
  assert.ok(!markdownText(text).includes('<script>'))
  const blocks = parseMarkdown(text)
  assert.equal(blocks.filter(b => b.kind === 'list').length, 2)
  assert.ok(blocks.some(b => b.runs.some(run => run.bold)))
  assert.ok(blocks.some(b => b.runs.some(run => run.italic)))
  assert.ok(blocks.some(b => b.runs.some(run => run.strike)))
})

test('rich wrapping preserves inline styles, exact word positions and readable long words', () => {
  const longWord = 'avery'.repeat(12)
  const blocks = parseMarkdown(`Keep **these important words** together.\n\nAn un**break**able word.\n\n${longWord}`)
  const lines = layoutMarkdown(blocks, 13, 10, 1.5, run => run.text.length)
  assert.equal(lines.map(l => l.text).join(' '), `Keep these important words together. An unbreakable word. ${longWord}`)
  assert.equal(lines.reduce((sum, line) => sum + line.count, 0), 9)
  assert.ok(lines.some(l => l.runs.some(r => r.bold && r.text === 'important')))
  for (let word = 0; word < 9; word++) {
    const line = lines[lineAtWord(lines, word)]
    assert.ok(line.start <= word && line.start + line.count > word)
  }
  assert.ok(lines.at(-1).fontSize < 10)
})

test('punctuation and paragraph pauses keep the selected overall word rate', () => {
  const blocks = parseMarkdown('Hello, brave world.\n\nNext line.')
  const tempo = makeReadingTempo(blocks)
  assert.equal(tempo.total, 5)
  assert.ok(Math.abs(tempo.ends.at(-1) - 5) < 1e-10)
  assert.ok(tempo.weights[0] > tempo.weights[1])
  assert.ok(tempo.weights[2] > tempo.weights[0])
  assert.equal(wordAtClock(tempo.scale * 1.1, tempo), .999999)
  assert.equal(wordAtClock(tempo.scale * 1.2, tempo), .999999)
  assert.ok(wordAtClock(tempo.scale * 1.3, tempo) > 1)
  assert.equal(wordAtClock(5, tempo), 5)
  assert.equal(clockAtWord(5, tempo), 5)
})

test('phone wrapping avoids orphan words while preserving emphasis and authored breaks', () => {
  const measure = run => run.text.length * 6
  const lines = layoutMarkdown(parseMarkdown('Every **great** idea *starts*'), 105, 10, 1.5, measure)
  assert.deepEqual(lines.map(line => line.text), ['Every great', 'idea starts'])
  assert.deepEqual(lines.map(line => [line.start, line.count]), [[0, 2], [2, 2]])
  assert.ok(lines[0].runs.some(run => run.bold && run.text === 'great'))
  assert.ok(lines[1].runs.some(run => run.italic && run.text === 'starts'))
  const authored = layoutMarkdown(parseMarkdown('Every great\nidea\nstarts'), 105, 10, 1.5, measure)
  assert.deepEqual(authored.map(line => line.text), ['Every great', 'idea', 'starts'])
})

test('steady mode and abbreviations do not introduce false sentence pauses', () => {
  const blocks = parseMarkdown('Dr. Lee reads clearly.\n\nOne more sentence.')
  const natural = makeReadingTempo(blocks)
  assert.equal(natural.weights[0], 1)
  const steady = makeReadingTempo(blocks, false)
  assert.ok(steady.weights.every(weight => weight === 1))
  assert.equal(wordAtClock(2.5, steady), 2.5)
  assert.equal(clockAtWord(2.5, steady), 2.5)
  assert.equal(clockAtWord(-5, steady), 0)
})

