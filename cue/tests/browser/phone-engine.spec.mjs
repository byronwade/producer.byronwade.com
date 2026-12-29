import { test, expect } from '@playwright/test'

test('WebKit phone can read, adjust settings, create and restore a script', async ({ page }) => {
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeInViewport({ ratio: 1 })
  await page.getByRole('button', { name: 'Open reading settings', exact: true }).click()
  await page.getByRole('switch', { name: 'Mirror text', exact: true }).click()
  await expect(page.locator('.mirror-layer')).toHaveCSS('transform', 'matrix(-1, 0, 0, 1, 0, 0)')
  await page.getByRole('button', { name: 'Close settings' }).click()
  await page.getByRole('button', { name: 'Script library', exact: true }).click()
  await page.getByRole('button', { name: 'New script', exact: true }).click()
  await page.locator('.optional-name summary').click()
  await page.getByLabel('Library name').fill('My phone recording')
  await page.getByLabel('Your script', { exact: true }).fill('Take a breath.\nFind your pace.\nThis is your moment.')
  await page.getByRole('button', { name: 'Create script', exact: true }).click()
  await expect(page.locator('.lyric-stage')).toContainText('Take a breath.')
  await page.reload()
  await expect(page.locator('.lyric-stage')).toContainText('Take a breath.')
  await page.setViewportSize({ width: 844, height: 390 })
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeInViewport({ ratio: 1 })
  expect(errors).toEqual([])
})
