// What the specs share: the page's renderer, and its test scene read back from the screen.
import { readFileSync } from 'node:fs'
import { expect as baseExpect, type Page } from '@playwright/test'

/** The package's version, which the worker reports: the package and its crates share it. */
export const { version } = JSON.parse(
  readFileSync(new URL('../package.json', import.meta.url), 'utf8'),
) as {
  version: string
}

/** The test scene's colours, as `CLEAR` and `TRIANGLE` in crates/tetera2-render/src/triangle.rs. */
export const CLEAR = [24, 28, 36]
const TRIANGLE = [240, 140, 40]

export const expect = baseExpect.extend({
  /** A colour on screen, within the GPU's rounding of the one expected. */
  toBeColour(received: number[], expected: readonly number[]) {
    const pass =
      received.length === 3 && received.every((c, i) => Math.abs(c - (expected[i] ?? NaN)) <= 2)
    return {
      pass,
      name: 'toBeColour',
      expected,
      actual: received,
      message: () =>
        `expected rgb(${received.join(', ')})${pass ? ' not' : ''} to be rgb(${expected.join(', ')}), within 2`,
    }
  },
})

/** The colour on screen at a point of the page, in CSS pixels. */
export async function pixel(page: Page, x: number, y: number): Promise<number[]> {
  const png = await page.screenshot({ clip: { x, y, width: 1, height: 1 } })
  return page.evaluate(async (base64) => {
    const response = await fetch(`data:image/png;base64,${base64}`)
    const image = await createImageBitmap(await response.blob())
    const context = new OffscreenCanvas(1, 1).getContext('2d')
    if (context === null) {
      throw new Error('no 2D context to read the pixel with')
    }
    context.drawImage(image, 0, 0)
    return [...context.getImageData(0, 0, 1, 1).data.slice(0, 3)]
  }, png.toString('base64'))
}

/**
 * Waits for the scene on a page of `width` by `height` CSS pixels: the triangle over the centre,
 * and the clear colour in the bottom corners, which the page's panel doesn't cover.
 */
export async function expectScene(page: Page, width: number, height: number): Promise<void> {
  await expect.poll(() => pixel(page, width / 2, height / 2)).toBeColour(TRIANGLE)
  await expect.poll(() => pixel(page, 4, height - 4)).toBeColour(CLEAR)
  await expect.poll(() => pixel(page, width - 4, height - 4)).toBeColour(CLEAR)
}

/** Opens the page, and waits for the renderer to draw. Returns the page's size, in CSS pixels. */
export async function drawing(page: Page): Promise<{ width: number; height: number }> {
  await page.goto('/')
  await expect(page.getByTestId('renderer-status')).toHaveText(`Drawing, ${version}`)
  return size(page)
}

/** The page's size, in CSS pixels. */
export function size(page: Page): { width: number; height: number } {
  const size = page.viewportSize()
  if (size === null) {
    throw new Error('the page has no viewport')
  }
  return size
}

/** Waits until no frame has come for a second, the page's own count says. */
export async function still(page: Page): Promise<void> {
  await expect(page.getByTestId('frames')).toHaveText(/^\d+ drawn, 0 in the last second$/)
}
