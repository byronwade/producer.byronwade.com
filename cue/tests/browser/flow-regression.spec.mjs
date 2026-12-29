import { test, expect } from '@playwright/test'

test('automatic scrolling never reverses at a heading-to-paragraph boundary', async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem('cue-studio-v1', JSON.stringify({
      scripts: [{ id: 'flow', title: 'Flow test', text: '# One\n\nTwo three four five six seven eight nine ten eleven twelve thirteen fourteen.', updated: 1, color: 'green' }],
      activeId: 'flow', positions: {},
      settings: { speed: 60, fontSize: 52, spacing: 1.55, countdown: 0, mode: 'continuous', natural: false },
    }))
  })
  await page.goto('/')
  await page.evaluate(() => document.fonts.ready)
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  const movement = await page.evaluate(async () => {
    const values = []
    const track = document.querySelector('.lyric-track')
    const start = performance.now()
    await new Promise(resolve => {
      const frame = () => {
        values.push(new DOMMatrix(track.style.transform).m42)
        if (performance.now() - start < 1600) requestAnimationFrame(frame)
        else resolve()
      }
      requestAnimationFrame(frame)
    })
    return values.slice(1).map((value, index) => value - values[index])
  })
  expect(Math.min(...movement)).toBeLessThan(-1)
  expect(Math.max(...movement), 'reader moved backwards at a line boundary').toBeLessThanOrEqual(.5)
})
