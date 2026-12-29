import { test, expect } from '@playwright/test'

function mockSpeech() {
  window.voiceEngines = []
  class MockRecognition {
    running = false
    abortCount = 0
    constructor() { window.voiceEngines.push(this) }
    start() { this.running = true; queueMicrotask(() => this.onstart?.()) }
    abort() { this.running = false; this.abortCount++; this.onend?.() }
    stop() { this.abort() }
    emit(text, final = false) { const result = Object.assign([{ transcript: text, confidence: .9 }], { isFinal: final }); this.onresult?.({ resultIndex: 0, results: [result] }) }
    end() { this.running = false; this.onend?.() }
    error(code) { this.onerror?.({ error: code }) }
  }
  window.SpeechRecognition = MockRecognition
  window.webkitSpeechRecognition = MockRecognition
  localStorage.setItem('cue-studio-v1', JSON.stringify({
    scripts: [{ id: 'voice', title: 'Voice test', text: sessionStorage.getItem('voice-test-text') || 'Every great idea starts with a little courage.\nYou do not need all the answers.\nYou just need to begin.', updated: 1, color: 'green' }],
    activeId: 'voice', positions: {}, settings: { countdown: 0, follow: 'timed', speed: 140, mode: 'continuous' },
  }))
}

async function browserEngine(route) {
  const response = await route.fetch()
  const data = await response.json()
  data.localSpeech = { available: false }
  await route.fulfill({ response, json: data })
}
test.beforeEach(async ({ page }) => { await page.route('**/api/network', browserEngine); await page.addInitScript(mockSpeech); await page.goto('/') })
const emit = (page, text, final = false) => page.evaluate(({ text, final }) => window.voiceEngines.at(-1).emit(text, final), { text, final })
const progress = page => page.getByRole('slider', { name: 'Script progress' })
async function startVoice(page) {
  await page.getByRole('button', { name: 'Voice follow', exact: true }).click()
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  await expect(page.locator('.voice-status')).toContainText('Listening')
}

test('voice follows matching words, holds through silence and ignores interim corrections', async ({ page }) => {
  await page.getByRole('button', { name: 'Voice follow', exact: true }).click()
  expect(await page.evaluate(() => window.voiceEngines.length)).toBe(0)
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  await emit(page, 'every great idea')
  await expect(progress(page)).toHaveValue('3')
  await emit(page, 'every great')
  await expect(progress(page)).toHaveValue('3')
  await emit(page, 'every great idea starts with a little courage')
  await expect(progress(page)).toHaveValue('8')
  await page.evaluate(() => window.voiceEngines.at(-1).onspeechend?.())
  await page.waitForTimeout(1300)
  await expect(progress(page)).toHaveValue('8')
  await expect(page.locator('.voice-status')).toContainText('Paused with you')
  await emit(page, 'every great idea starts with a little courage you do not need all the answers')
  await expect(progress(page)).toHaveValue('15')
})

test('pause stops the microphone and stale events; resume and manual seeking are safe', async ({ page }) => {
  await startVoice(page)
  await emit(page, 'every great')
  await expect(progress(page)).toHaveValue('2')
  await page.getByRole('button', { name: 'Pause', exact: true }).click()
  expect(await page.evaluate(() => window.voiceEngines.at(-1).running)).toBe(false)
  await emit(page, 'every great idea starts with a little courage')
  await expect(progress(page)).toHaveValue('2')
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  await emit(page, 'idea starts')
  await expect(progress(page)).toHaveValue('4')
  await page.getByRole('button', { name: 'Next line', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.voiceEngines.at(-1).running)).toBe(false)
})

test('recognition restarts after silence and completes without looping old results', async ({ page }) => {
  await startVoice(page)
  await emit(page, 'every great idea starts with a little courage you do not need all the answers', true)
  await expect(progress(page)).toHaveValue('15')
  await page.evaluate(() => window.voiceEngines.at(-1).end())
  await expect.poll(() => page.evaluate(() => window.voiceEngines.length)).toBe(2)
  await emit(page, 'you just need to begin', true)
  await expect(progress(page)).toHaveValue('20')
  await expect(page.getByRole('button', { name: 'Replay' })).toBeVisible()
  expect(await page.evaluate(() => window.voiceEngines.at(-1).running)).toBe(false)
})

test('repeated sentences, filler and resuming keep the correct place', async ({ page }) => {
  await page.evaluate(() => {
    sessionStorage.setItem('voice-test-text', 'We begin together. We begin together. We begin together. Then we can finish.')
  })
  await page.reload()
  await startVoice(page)
  await emit(page, 'we begin')
  await expect(progress(page)).toHaveValue('2')
  await emit(page, 'we begin together')
  await expect(progress(page)).toHaveValue('3')
  await emit(page, 'we begin together um')
  await expect(progress(page)).toHaveValue('3')
  await emit(page, 'we begin together we')
  await expect(progress(page)).toHaveValue('4')
  await page.getByRole('button', { name: 'Pause', exact: true }).click()
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  await emit(page, 'begin together')
  await expect(progress(page)).toHaveValue('6')
  await emit(page, 'begin together we begin together')
  await expect(progress(page)).toHaveValue('9')
  await emit(page, 'begin together we begin together then we can finish')
  await expect(progress(page)).toHaveValue('13')
})

test('permission and network errors stop cleanly and can be retried', async ({ page }) => {
  await startVoice(page)
  await page.evaluate(() => window.voiceEngines.at(-1).error('not-allowed'))
  await expect(page.locator('.voice-status')).toContainText('Microphone access was not allowed')
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  await emit(page, 'every great idea')
  await expect(progress(page)).toHaveValue('3')
  await page.evaluate(() => window.voiceEngines.at(-1).error('network'))
  await expect(page.locator('.voice-status')).toContainText('could not connect')
  await page.waitForTimeout(600)
  expect(await page.evaluate(() => window.voiceEngines.length)).toBe(2)
  await expect(progress(page)).toHaveValue('3')
})

test('plain LAN HTTP explains microphone restrictions and offers secure setup', async ({ page }) => {
  const info = await (await page.request.get('/api/network')).json()
  await page.goto(info.urls[0])
  expect(await page.evaluate(() => isSecureContext)).toBe(false)
  await page.getByRole('button', { name: 'Voice follow', exact: true }).click()
  await expect(page.locator('.voice-status')).toContainText('secure Cue link')
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  expect(await page.evaluate(() => window.voiceEngines.length)).toBe(0)
  await page.getByRole('button', { name: 'Set up phone voice' }).click()
  await expect(page.getByRole('dialog', { name: 'Voice on your phone' })).toBeVisible()
  await expect(page.getByRole('link', { name: 'Open secure Cue' })).toHaveAttribute('href', info.secureUrls[0])
})

test('secure phone endpoint supports the same voice controls and valid certificate download', async ({ browser, request }) => {
  const info = await (await request.get('/api/network')).json()
  const certificate = await request.get(info.certificateUrl)
  expect(certificate.status()).toBe(200)
  expect(certificate.headers()['content-type']).toBe('application/x-x509-ca-cert')
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, ignoreHTTPSErrors: true })
  await context.route('**/api/network', browserEngine)
  await context.addInitScript(mockSpeech)
  const page = await context.newPage()
  await page.goto(info.secureUrls[0])
  expect(await page.evaluate(() => isSecureContext)).toBe(true)
  await startVoice(page)
  await emit(page, 'every great idea')
  await expect(progress(page)).toHaveValue('3')
  await expect(page.getByRole('button', { name: 'Pause', exact: true })).toBeInViewport({ ratio: 1 })
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390)
  await context.close()
})

test('steady spoken phrases move at a steady readable pace instead of lurching on each result', async ({ page }) => {
  await page.evaluate(() => {
    sessionStorage.setItem('voice-test-text', 'Every great idea starts with a little courage. You do not need all the answers. You just need to begin. Take a breath and let each sentence come naturally. There is plenty of time to tell your story. Keep your eyes on the words and speak at your own comfortable pace.')
  })
  await page.reload()
  await startVoice(page)
  const motion = await page.evaluate(async () => {
    const text = JSON.parse(localStorage.getItem('cue-studio-v1')).scripts[0].text.split(/\s+/)
    const samples = []
    const started = performance.now()
    let count = 0
    const timer = setInterval(() => {
      count += 3
      window.voiceEngines.at(-1).emit(text.slice(0, count).join(' '))
    }, 750)
    await new Promise(resolve => {
      const sample = time => {
        samples.push({ time: time - started, y: new DOMMatrix(document.querySelector('.lyric-track').style.transform).m42 })
        if (time - started < 4800) requestAnimationFrame(sample)
        else resolve()
      }
      requestAnimationFrame(sample)
    })
    clearInterval(timer)
    const stable = samples.filter(sample => sample.time > 1600 && sample.time < 4600)
    // A rolling 100 ms window avoids amplifying sub-millisecond frame timestamps.
    const velocities = stable.flatMap(sample => {
      const before = stable.find(previous => previous.time >= sample.time - 120 && previous.time <= sample.time - 100)
      return before ? [(before.y - sample.y) / ((sample.time - before.time) / 1000)] : []
    })
    return { peak: Math.max(...velocities), mean: (stable[0].y - stable.at(-1).y) / ((stable.at(-1).time - stable[0].time) / 1000), backwards: Math.min(...velocities) }
  })
  console.log('Spoken phrase motion:', motion)
  expect(motion.backwards).toBeGreaterThanOrEqual(-.1)
  expect(motion.mean).toBeGreaterThan(5)
  expect(motion.peak / motion.mean, 'transcription batches should not produce a burst of scrolling followed by a stall').toBeLessThan(2.8)
})

test('voice reading compensates for recognition delay without running away during a pause', async ({ page }) => {
  await page.evaluate(() => sessionStorage.setItem('voice-test-text', 'Every great idea starts with a little courage. You do not need all the answers. You just need to begin. Take a breath and let each sentence come naturally. There is plenty of time to tell your story.'))
  await page.reload()
  await startVoice(page)
  const result = await page.evaluate(async () => {
    const words = JSON.parse(localStorage.getItem('cue-studio-v1')).scripts[0].text.split(/\s+/)
    const engine = window.voiceEngines.at(-1)
    engine.onspeechstart?.()
    let start = 0, confirmed = 0
    const lag = []
    let wordStart = 0
    const lines = [...document.querySelectorAll('.lyric-line')].map(line => {
      const item = { center: parseFloat(line.style.top) + parseFloat(line.style.height) / 2, start: wordStart, count: line.innerText.trim().split(/\s+/).length }
      wordStart += item.count
      return item
    })
    const visibleWord = () => {
      const target = document.querySelector('.lyric-stage').clientHeight * .36 - new DOMMatrix(document.querySelector('.lyric-track').style.transform).m42
      const index = Math.max(0, lines.findLastIndex(line => line.center <= target))
      const line = lines[index], next = lines[index + 1]
      return line.start + (next ? (target - line.center) / (next.center - line.center) * line.count : 0)
    }
    await new Promise(resolve => {
      const tick = now => {
        if (!start) start = now
        const elapsed = now - start
        // The real speaker completes a word every 300 ms; recognition arrives 350 ms later.
        const received = Math.max(0, Math.floor((elapsed - 350) / 300))
        if (received > confirmed) { confirmed = received; engine.emit(words.slice(0, confirmed).join(' ')) }
        if (elapsed > 1800) lag.push(elapsed / 300 - visibleWord())
        if (elapsed < 4800) requestAnimationFrame(tick)
        else resolve()
      }
      requestAnimationFrame(tick)
    })
    engine.onspeechend?.()
    await new Promise(resolve => setTimeout(resolve, 1200))
    const held = visibleWord()
    await new Promise(resolve => setTimeout(resolve, 500))
    return { meanLag: lag.reduce((a, b) => a + b, 0) / lag.length, maxLead: -Math.min(...lag), pauseDrift: Math.abs(visibleWord() - held), confirmed }
  })
  console.log('Voice reading latency:', result)
  expect(result.meanLag, 'the visible reading position should stay within about one word of the live reader').toBeLessThan(1.5)
  expect(result.maxLead).toBeLessThan(1)
  expect(result.pauseDrift).toBeLessThan(.05)
})
