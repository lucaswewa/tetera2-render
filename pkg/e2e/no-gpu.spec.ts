import { expect, test } from '@playwright/test'

// Edge with its GPU off: WebGPU is there, but it has no adapter. A browser's launch options are
// per file, since they need a browser of their own.
test.use({ launchOptions: { args: ['--disable-gpu'] } })

test('a browser with no GPU adapter is reported, and leaves nothing behind', async ({ page }) => {
  await page.goto('/')

  await expect(page.getByTestId('renderer-status')).toHaveText(
    /^Failed: The renderer couldn't start: The browser has no GPU adapter for WebGPU/,
  )
  await expect(page.locator('canvas')).toHaveCount(0)
  await expect.poll(() => page.workers().length).toBe(0)
})
