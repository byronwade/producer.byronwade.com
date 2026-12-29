import { chromium } from '@playwright/test'
import { mkdir } from 'node:fs/promises'
const browser = await chromium.launch({ channel: 'chrome' })
await mkdir('temp', { recursive: true })
for (const [name, width, height] of [['desktop', 1440, 900], ['mobile', 390, 844], ['small-phone', 360, 640], ['landscape', 844, 390]]) {
  const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 1, isMobile: name !== 'desktop', hasTouch: name !== 'desktop' })
  await page.goto(process.env.CUE_URL || 'http://127.0.0.1:5173')
  await page.evaluate(() => document.fonts.ready)
  await page.waitForFunction(() => !document.querySelector('.play-button').disabled)
  await page.screenshot({ path: `temp/cue-refined-${name}.png`, fullPage: true, animations: 'disabled' })
  console.log(name, await page.evaluate(() => ({ viewport: [innerWidth, innerHeight], document: [document.documentElement.scrollWidth, document.documentElement.scrollHeight], play: document.querySelector('.play-button').getBoundingClientRect().toJSON() })))
  if (name === 'mobile') {
    await page.getByRole('button', { name: 'Open reading settings', exact: true }).click()
    await page.screenshot({ path: 'temp/cue-refined-mobile-settings.png', fullPage: true, animations: 'disabled' })
  }
  await page.close()
}
await browser.close()
