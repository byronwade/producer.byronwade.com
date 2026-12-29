import { test, expect } from '@playwright/test'

const script = 'Every great idea starts with a little courage.\nRead each thought at your own pace.\nThere is time to breathe and find your voice.\nThen continue with the next sentence.'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(text => localStorage.setItem('cue-studio-v1', JSON.stringify({
    scripts: [{ id: 'ux', title: 'Reading practice', text, updated: 1, color: 'green' }],
    activeId: 'ux', settings: { countdown: 0, follow: 'timed' }, positions: {},
  })), script)
  await page.goto('/')
})

test('phone controls have visible labels and a centered primary action', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const play = await page.getByRole('button', { name: 'Play', exact: true }).boundingBox()
  expect(Math.abs(play.x + play.width / 2 - 195)).toBeLessThan(1)
  for (const label of ['Scripts', 'Edit', 'Voice', 'More']) await expect(page.locator('.reader-actions').getByText(label, { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Script options', exact: true }).click()
  await expect(page.getByRole('menuitem', { name: 'Enter fullscreen', exact: true })).toBeVisible()
})

test('opening settings pauses playback and Done stays reachable', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 })
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  await page.waitForTimeout(400)
  await page.getByRole('button', { name: 'Open reading settings', exact: true }).click()
  const progress = page.getByRole('slider', { name: 'Script progress' })
  const paused = await progress.inputValue()
  await page.waitForTimeout(350)
  await expect(progress).toHaveValue(paused)
  const done = page.getByRole('button', { name: 'Done', exact: true })
  await expect(done).toBeInViewport({ ratio: 1 })
  await page.getByRole('switch', { name: 'Reading guide', exact: true }).scrollIntoViewIfNeeded()
  await expect(done).toBeInViewport({ ratio: 1 })
  await done.click()
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeVisible()
})

test('voice settings omit inactive timing controls and show actual word progress', async ({ page }) => {
  await page.getByRole('button', { name: 'Voice follow', exact: true }).click()
  await expect(page.locator('.timeline')).toContainText('0%')
  await expect(page.locator('.timeline')).toContainText('words')
  await page.getByRole('button', { name: 'Open reading settings', exact: true }).click()
  await expect(page.getByRole('slider', { name: 'Reading speed', exact: true })).toHaveCount(0)
  await expect(page.getByRole('switch', { name: /Natural pacing/ })).toHaveCount(0)
  await expect(page.getByLabel('Start countdown', { exact: true })).toHaveCount(0)
  await expect(page.getByRole('slider', { name: 'Text size', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Set pace', exact: true }).click()
  await expect(page.getByRole('slider', { name: 'Reading speed', exact: true })).toBeVisible()
})

test('a phone can enter and leave focus mode without a keyboard', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.getByRole('button', { name: 'Script options', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Focus mode', exact: false }).click()
  await expect(page.locator('.topbar')).toBeHidden()
  const exit = page.getByRole('button', { name: 'Exit focus mode', exact: true })
  await expect(exit).toHaveText('Exit')
  await expect(exit).toBeInViewport({ ratio: 1 })
  await exit.click()
  await expect(page.locator('.topbar')).toBeVisible()
})

test('dismissing unsaved edits preserves them until the user saves or discards', async ({ page }) => {
  await page.getByRole('button', { name: 'Edit script', exact: true }).click()
  const field = page.getByLabel('Your script', { exact: true })
  await field.fill('A changed script with **emphasis**.')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog', { name: 'Discard your changes?', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Keep editing', exact: true })).toBeFocused()
  await page.getByRole('button', { name: 'Keep editing', exact: true }).click()
  await expect(field).toHaveValue('A changed script with **emphasis**.')
  await expect(field).toBeFocused()
  await page.getByRole('button', { name: 'Cancel', exact: true }).click()
  await page.getByRole('button', { name: 'Discard changes', exact: true }).click()
  await page.getByRole('button', { name: 'Edit script', exact: true }).click()
  await expect(field).toHaveValue(script)
})

test('editor tabs support arrow keys and imported file errors stay with the form', async ({ page }) => {
  await page.getByRole('button', { name: 'Edit script', exact: true }).click()
  await page.getByRole('tab', { name: 'Write', exact: true }).focus()
  await page.keyboard.press('ArrowRight')
  await expect(page.getByRole('tab', { name: 'Preview', exact: true })).toBeFocused()
  await expect(page.getByRole('tabpanel', { name: 'Preview', exact: true })).toBeVisible()
  await page.keyboard.press('ArrowLeft')
  await expect(page.getByRole('tab', { name: 'Write', exact: true })).toBeFocused()
  await page.locator('input[type="file"]').setInputFiles({ name: 'unsupported.pdf', mimeType: 'application/pdf', buffer: Buffer.from('fixture') })
  await expect(page.getByRole('alert')).toContainText('.txt or .md')
  await expect(page.getByLabel('Your script', { exact: true })).toHaveValue(script)
})

test('opening reading options releases voice capture', async ({ page }) => {
  await page.route('**/api/network', async route => {
    const response = await route.fetch()
    const info = await response.json()
    await route.fulfill({ response, json: { ...info, localSpeech: { available: false } } })
  })
  await page.addInitScript(() => {
    window.SpeechRecognition = class {
      start() { window.voiceRunning = true; queueMicrotask(() => this.onstart?.()) }
      abort() { window.voiceRunning = false }
      stop() { this.abort() }
    }
  })
  await page.reload()
  await page.getByRole('button', { name: 'Voice follow', exact: true }).click()
  await page.getByRole('button', { name: 'Play', exact: true }).click()
  await expect.poll(() => page.evaluate(() => window.voiceRunning)).toBe(true)
  await page.getByRole('button', { name: 'Open reading settings', exact: true }).click()
  await expect.poll(() => page.evaluate(() => window.voiceRunning)).toBe(false)
  await page.getByRole('button', { name: 'Done', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeVisible()
})

test('the options menu supports arrow navigation and restores focus without changing the pace', async ({ page }) => {
  const button = page.getByRole('button', { name: 'Script options', exact: true })
  await button.focus()
  await page.keyboard.press('Enter')
  await expect(button).toHaveAttribute('aria-expanded', 'true')
  await expect(page.getByRole('menuitem', { name: 'Open on another device' })).toBeFocused()
  await page.keyboard.press('ArrowDown')
  await expect(page.getByRole('menuitem', { name: /Focus mode/ })).toBeFocused()
  await page.keyboard.press('End')
  await expect(page.getByRole('menuitem', { name: 'Delete script', exact: true })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(button).toBeFocused()
  await expect(button).toHaveAttribute('aria-expanded', 'false')
  await expect(page.locator('.pace-button')).toContainText('140')
})

test('library search can be cleared and the active script is identified', async ({ page }) => {
  await page.getByRole('button', { name: 'Script library', exact: true }).click()
  await expect(page.locator('.library-card-main[aria-current="true"]')).toContainText('Current')
  await page.getByRole('textbox', { name: 'Search your library' }).fill('no matching script')
  await expect(page.locator('.library-empty')).toHaveText('No matching scripts.')
  await page.getByRole('button', { name: 'Clear search', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Reading practice' })).toBeVisible()
})

test('the editor does not overlap its text or actions in a phone keyboard viewport', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.getByRole('button', { name: 'Edit script', exact: true }).click()
  await page.setViewportSize({ width: 390, height: 320 })
  const field = page.getByLabel('Your script', { exact: true })
  const save = page.getByRole('button', { name: 'Save changes', exact: true })
  await expect(save).toBeInViewport({ ratio: 1 })
  const textBounds = await field.boundingBox()
  const saveBounds = await save.boundingBox()
  expect(textBounds.height).toBeGreaterThan(50)
  expect(textBounds.y + textBounds.height).toBeLessThanOrEqual(saveBounds.y)
  await page.setViewportSize({ width: 390, height: 844 })
  await page.locator('.optional-name summary').click()
  await page.getByLabel('Library name', { exact: true }).focus()
  await page.setViewportSize({ width: 390, height: 320 })
  await expect(page.getByLabel('Library name', { exact: true })).toBeInViewport({ ratio: 1 })
  await expect(save).toBeInViewport({ ratio: 1 })
})
