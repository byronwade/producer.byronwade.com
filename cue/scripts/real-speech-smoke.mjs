import { chromium } from '@playwright/test'
import { resolve } from 'node:path'
import assert from 'node:assert/strict'
import { writeFile } from 'node:fs/promises'

// Uses only a generated audio fixture, never the user's microphone.
const browser = await chromium.launch({ channel: 'chrome', args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream', `--use-file-for-fake-audio-capture=${resolve('temp/voice-fixture.wav')}%noloop`] })
const context = await browser.newContext({ permissions: ['microphone'] })
const page = await context.newPage()
const speech = []
let started = 0
page.on('websocket', socket => socket.on('framereceived', event => {
  try { speech.push({ time: Date.now() - started, ...JSON.parse(event.payload) }) } catch { /* only JSON speech responses */ }
}))
page.on('pageerror', error => console.log('Page error:', error.message))
await page.addInitScript(() => {
  const capture = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices)
  navigator.mediaDevices.getUserMedia = async (...args) => {
    const stream = await capture(...args)
    window.syntheticMicStream = stream
    return stream
  }
})
await page.addInitScript(() => localStorage.setItem('cue-studio-v1', JSON.stringify({ scripts: [{ id: 'synthetic', title: 'Synthetic audio test', text: 'Every great idea starts with a little courage. You do not need all the answers. You just need to begin.', color: 'green', updated: 1 }], activeId: 'synthetic', settings: { countdown: 0, follow: 'timed' }, positions: {} })))
await page.goto('http://127.0.0.1:5173')
await page.getByRole('button', { name: 'Voice follow' }).click()
await page.getByRole('button', { name: 'Play', exact: true }).click()
started = Date.now()
let result
const samples = []
do {
  await page.waitForTimeout(200)
  result = await page.evaluate(() => ({ words: Number(document.querySelector('[aria-label="Script progress"]').value), total: Number(document.querySelector('[aria-label="Script progress"]').max), status: document.querySelector('.voice-status').textContent, error: document.querySelector('.voice-status').classList.contains('has-error'), y: new DOMMatrix(document.querySelector('.lyric-track').style.transform).m42 }))
  samples.push({ ...result, time: Date.now() - started })
} while (!result.error && result.words < result.total && Date.now() - started < 22_000)
let maxHoldMs = 0, holdStart = 0, heldSamples = []
for (let i = 1; i < samples.length; i++) {
  if (samples[i].words !== samples[i - 1].words) holdStart = i
  if (samples[i].words >= 5 && samples[i].words < samples[i].total && samples[i].time - samples[holdStart].time > maxHoldMs) {
    maxHoldMs = samples[i].time - samples[holdStart].time
    heldSamples = samples.slice(holdStart, i + 1).filter(sample => sample.time - samples[holdStart].time > 1200)
  }
}
const pauseDriftPx = heldSamples.length ? Math.max(...heldSamples.map(sample => sample.y)) - Math.min(...heldSamples.map(sample => sample.y)) : Infinity
await page.waitForFunction(() => window.syntheticMicStream?.getTracks().every(track => track.readyState === 'ended'), null, { timeout: 2000 })
const released = await page.evaluate(() => window.syntheticMicStream.getTracks().every(track => track.readyState === 'ended'))
console.log(JSON.stringify({ ...result, elapsedMs: Date.now() - started, maxHoldMs, pauseDriftPx, microphoneReleased: released, input: 'generated WAV with a 3-second pause; no live microphone' }))
if (process.env.CUE_SPEECH_TRACE) await writeFile(resolve('temp/voice-flow-trace.json'), JSON.stringify({ speech, samples }, null, 2))
await browser.close()
assert.equal(result.error, false)
assert.equal(result.words, result.total, 'real local transcription should reach the end of the script')
assert.ok(maxHoldMs >= 1000, 'the reader should hold during the spoken-audio pause')
assert.ok(pauseDriftPx < .5, 'the text must settle and hold visually during a spoken pause')
assert.equal(released, true, 'microphone tracks should stop after completing the script')
