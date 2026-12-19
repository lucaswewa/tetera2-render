import { test } from '@playwright/test'
import { expect, expectScene } from './scene.js'

// A display scaled to 150 %, as Windows' settings scale one: each CSS pixel is 1.5 device pixels.
// A zoom changes the ratio as the page runs, which Playwright can't do: DevTools' emulated ratio
// leaves the device-pixel box in CSS pixels, and Ctrl+= never reaches the browser.
test.use({ launchOptions: { args: ['--force-device-scale-factor=1.5'] } })

test('a scaled display is drawn in its device pixels, as it starts and as it resizes', async ({
  page,
}) => {
  await page.goto('/')
  await expect(page.getByTestId('renderer-status')).toHaveText(/^Drawing, /)
  await expect(page.getByTestId('frame')).toHaveText('1920 × 1080')

  await page.setViewportSize({ width: 640, height: 400 })

  await expect(page.getByTestId('frame')).toHaveText('960 × 600')
  await expectScene(page, 640, 400)
})
