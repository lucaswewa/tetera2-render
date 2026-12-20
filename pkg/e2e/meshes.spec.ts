// The worker draws the scene it follows, its meshes lit, from a camera that frames them, and only
// when something changes (tetera2's ADR-0001, decision 2). How meshes look, near the origin and far
// from it, the golden images in crates/tetera2-render-native/tests/goldens/ check; these, that the
// page draws what the core imports, and stops drawing while nothing changes.
import type { Page } from '@playwright/test'
import { CLEAR, expect, pixel } from './scene.js'
import { added, following, imported, test } from './core.js'

/** A cube of `side` with its corner at `at` on each axis, 12 triangles, in ASCII PLY. */
function cube(at: number, side = 1): string {
  const corners = [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [1, 1, 1],
    [0, 1, 1],
  ].map((corner) => corner.map((c) => at + c * side).join(' '))
  // Counterclockwise, seen from outside.
  const faces = [
    [0, 2, 1],
    [0, 3, 2],
    [4, 5, 6],
    [4, 6, 7],
    [0, 1, 5],
    [0, 5, 4],
    [3, 7, 6],
    [3, 6, 2],
    [0, 4, 7],
    [0, 7, 3],
    [1, 2, 6],
    [1, 6, 5],
  ].map((face) => `3 ${face.join(' ')}`)
  const header = [
    'ply',
    'format ascii 1.0',
    `element vertex ${corners.length}`,
    'property double x',
    'property double y',
    'property double z',
    `element face ${faces.length}`,
    'property list uchar int vertex_indices',
    'end_header',
  ]
  return [...header, ...corners, ...faces, ''].join('\n')
}

/** The page's size, in CSS pixels. */
function size(page: Page): { width: number; height: number } {
  const size = page.viewportSize()
  if (size === null) {
    throw new Error('the page has no viewport')
  }
  return size
}

/**
 * The colours on screen, from one screenshot, at points over the right half of the page, which its
 * panel never covers: 8 across and 6 down.
 */
async function colours(page: Page): Promise<number[][]> {
  const { width, height } = size(page)
  const points: [number, number][] = []
  for (let down = 0; down < 6; down++) {
    for (let across = 0; across < 8; across++) {
      points.push([width * (0.5 + (across + 0.5) / 16), height * ((down + 0.5) / 6)])
    }
  }
  const png = await page.screenshot()
  return page.evaluate(
    async ({ base64, points }) => {
      const response = await fetch(`data:image/png;base64,${base64}`)
      const image = await createImageBitmap(await response.blob())
      const context = new OffscreenCanvas(image.width, image.height).getContext('2d')
      if (context === null) {
        throw new Error('no 2D context to read the pixels with')
      }
      context.drawImage(image, 0, 0)
      const scale = image.width / innerWidth
      return points.map(([x, y]) => {
        const at = context.getImageData(Math.floor(x * scale), Math.floor(y * scale), 1, 1)
        return [...at.data.slice(0, 3)]
      })
    },
    { base64: png.toString('base64'), points },
  )
}

/** Waits until no frame has come for a second, the page's own count says. */
async function still(page: Page): Promise<void> {
  await expect(page.getByTestId('frames')).toHaveText(/^\d+ drawn, 0 in the last second$/)
}

test('an imported mesh is drawn lit, and nothing is drawn while nothing changes', async ({
  page,
  core,
}) => {
  await following(page, core)
  const { width, height } = size(page)
  const centre = () => pixel(page, width / 2, height / 2)
  const drawn = page.getByTestId('drawn')
  // The scene followed has nothing in it, so the test triangle has gone.
  await expect.poll(centre).toBeColour(CLEAR)
  await expect(drawn).toHaveText(/^0 triangles, /)

  await imported(core, 'cube', await core.upload(cube(0)))

  const id = await added(page, 0)
  await expect(drawn).toHaveText(/^12 triangles, \d+\.\d MiB on the GPU, in \d+\.\d ms$/)
  await expect.poll(centre).not.toBeColour(CLEAR)
  // Its faces seen from three sides, each lit differently: the camera looks down at a corner.
  const shades = new Set((await colours(page)).map((colour) => colour.join()))
  expect(shades.size).toBeGreaterThanOrEqual(3)

  // While nothing changes, no frame is drawn: none in a whole second.
  await still(page)

  await core.command('remove_entity', { key: 'remove', base: 0, id })

  await expect(drawn).toHaveText(/^0 triangles, /)
  await expect.poll(centre).toBeColour(CLEAR)
})

test('a mesh a million units from the origin is drawn as one at it', async ({ page, core }) => {
  await following(page, core)
  const drawn = page.getByTestId('drawn')
  await imported(core, 'near', await core.upload(cube(0)))
  const near = await added(page, 0)
  await expect(drawn).toHaveText(/^12 triangles, /)
  await still(page)
  const seen = await colours(page)

  await core.command('remove_entity', { key: 'remove', base: 0, id: near })
  await expect(drawn).toHaveText(/^0 triangles, /)
  // The core moves an import to its own origin, and its entity's transform takes it back: in f64,
  // which the renderer subtracts its camera from before anything is in f32.
  await imported(core, 'far', await core.upload(cube(1_000_000)))
  await added(page, 1)
  await expect(drawn).toHaveText(/^12 triangles, /)
  await still(page)

  const far = await colours(page)
  far.forEach((colour, i) => {
    expect(colour).toBeColour(seen[i] ?? [])
  })
})
