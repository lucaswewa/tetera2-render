import { test } from '@playwright/test'
import { drawing, expect, expectScene } from './scene.js'

test('the worker starts, and draws the triangle over the clear colour', async ({ page }) => {
  const { width, height } = await drawing(page)

  // In a worker of its own, from the package's build, at the canvas's size: the whole page.
  const workers = page.workers().map((worker) => new URL(worker.url()).pathname)
  expect(workers).toContain('/dist/worker.js')
  await expect(page.getByTestId('frame')).toHaveText(`${width} × ${height}`)
  await expectScene(page, width, height)
})

test('a resized canvas is drawn again at its new size', async ({ page }) => {
  await drawing(page)

  await page.setViewportSize({ width: 640, height: 400 })

  await expect(page.getByTestId('frame')).toHaveText('640 × 400')
  await expectScene(page, 640, 400)
})

test('a lost device is reported, and drawn again on a fresh canvas', async ({ page, browser }) => {
  const { width, height } = await drawing(page)
  await expectScene(page, width, height)

  // As a driver reset does: the browser's GPU process ends, and every device with it.
  const cdp = await browser.newBrowserCDPSession()
  await cdp.send('Browser.crashGpuProcess')

  const log = page.getByTestId('log')
  await expect(log).toContainText('Device lost: ')
  await expect(log.getByText('Started', { exact: true })).toHaveCount(2)
  await expect(page.locator('canvas')).toHaveCount(1)
  await expectScene(page, width, height)
})

test('a stopped renderer gives up its worker and its canvas', async ({ page }) => {
  await drawing(page)
  const [worker] = page.workers()
  if (worker === undefined) {
    throw new Error('the renderer has no worker')
  }
  const closed = new Promise((resolve) => worker.once('close', resolve))

  await page.getByTestId('stop').click()

  await expect(page.getByTestId('renderer-status')).toHaveText('Stopped')
  await closed
  await expect(page.locator('canvas')).toHaveCount(0)
})

test('a wasm that fails to load is reported, not waited for', async ({ page }) => {
  await page.route('**/*.wasm', (route) => route.abort())
  await page.goto('/')
  await expect(page.getByTestId('renderer-status')).toHaveText(
    /^Failed: The renderer's worker didn't start: /,
  )
})
