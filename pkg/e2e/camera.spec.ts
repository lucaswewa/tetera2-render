// The canvas's input moves the camera in the worker (tetera2's plan, R2.6): a drag orbits it about
// the scene's up, a drag with another button or with shift pans it, the wheel zooms about the
// point under the pointer, the keys do each, and a double-click or a standard view frames the
// scene. These drive the input as a user does, and check the camera's state, which the page shows,
// against what the controls in crates/tetera2-render-web/src/controls.rs should make of it. How
// the standard views look, the golden images in crates/tetera2-render-native/tests/goldens/ check.
import type { Page } from '@playwright/test'
import type { CameraState, StandardView, Vector } from '../dist/index.js'
import { expect as sceneExpect, size, still } from './scene.js'
import { type Core, added, cube, following, imported, test } from './core.js'

/** The camera on its turntable, as the specs check it: its angles in degrees. */
interface Pose {
  readonly turn: number
  readonly elevation: number
  readonly distance: number
  readonly target: Vector
}

const expect = sceneExpect.extend({
  /** A camera's pose, within a millionth of each number of the one expected. */
  toBePose(received: Pose, expected: Pose) {
    const numbers = (pose: Pose) => [pose.turn, pose.elevation, pose.distance, ...pose.target]
    const theirs = numbers(expected)
    const pass = numbers(received).every((n, i) => Math.abs(n - (theirs[i] ?? NaN)) <= 1e-6)
    return {
      pass,
      name: 'toBePose',
      expected,
      actual: received,
      message: () =>
        `expected the camera ${JSON.stringify(received)}${pass ? ' not' : ''} to be ` +
        `${JSON.stringify(expected)}, within a millionth`,
    }
  },
})

const minus = (a: Vector, b: Vector): Vector => [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
const plus = (a: Vector, b: Vector): Vector => [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
const times = (a: Vector, k: number): Vector => [a[0] * k, a[1] * k, a[2] * k]
const length = (a: Vector) => Math.hypot(...a)
const cross = (a: Vector, b: Vector): Vector => [
  a[1] * b[2] - a[2] * b[1],
  a[2] * b[0] - a[0] * b[2],
  a[0] * b[1] - a[1] * b[0],
]
const degrees = (radians: number) => (radians * 180) / Math.PI

/** Half the field of view's tangent, which is the controls': 45°. */
const HALF = Math.tan(Math.PI / 8)

/** The camera's state, as the page last showed it. */
async function camera(page: Page): Promise<CameraState> {
  const state = await page.getByTestId('camera').getAttribute('data-state')
  if (state === null) {
    throw new Error('the page has shown no camera yet')
  }
  return JSON.parse(state) as CameraState
}

function pose({ eye, target }: CameraState): Pose {
  const back = minus(eye, target)
  const distance = length(back)
  return {
    turn: degrees(Math.atan2(back[1], back[0])),
    elevation: degrees(Math.asin(back[2] / distance)),
    distance,
    target,
  }
}

/** Waits for the page to show the camera at `expected`. */
async function expectPose(page: Page, expected: Pose): Promise<void> {
  await expect.poll(async () => pose(await camera(page))).toBePose(expected)
}

/** The camera's right and up. */
function axes({ eye, target, up }: CameraState): { right: Vector; up: Vector } {
  const back = minus(eye, target)
  return { right: times(cross(up, back), 1 / length(back)), up }
}

/** The point at `x` and `y`, in CSS pixels on the page, on the plane through the target. */
function under(page: Page, state: CameraState, x: number, y: number): Vector {
  const { width, height } = size(page)
  const { right, up } = axes(state)
  const half = length(minus(state.eye, state.target)) * HALF
  const across = ((2 * x) / width - 1) * (width / height) * half
  const above = (1 - (2 * y) / height) * half
  return plus(state.target, plus(times(right, across), times(up, above)))
}

/** Imports a cube from the origin to (1, 1, 1), and waits for the camera to frame it. */
async function framedCube(page: Page, core: Core): Promise<CameraState> {
  await following(page, core)
  await imported(core, 'cube', await core.upload(cube(0)))
  await added(page, 0)
  await expect.poll(async () => (await camera(page)).target).toEqual([0.5, 0.5, 0.5])
  return camera(page)
}

/** A point in the right half of the page, which its panel never covers. */
function right(page: Page): { x: number; y: number } {
  const { width, height } = size(page)
  return { x: Math.round(width * 0.7), y: Math.round(height * 0.5) }
}

/** Drags from `from` by `x` and `y` CSS pixels, with `button`, and with shift held if `shift`. */
async function drag(
  page: Page,
  from: { x: number; y: number },
  x: number,
  y: number,
  {
    button = 'left',
    shift = false,
  }: { button?: 'left' | 'middle' | 'right'; shift?: boolean } = {},
): Promise<void> {
  await page.mouse.move(from.x, from.y)
  if (shift) {
    await page.keyboard.down('Shift')
  }
  await page.mouse.down({ button })
  await page.mouse.move(from.x + x, from.y + y, { steps: 5 })
  await page.mouse.up({ button })
  if (shift) {
    await page.keyboard.up('Shift')
  }
}

/** The camera after a pan by a drag of `x` and `y` CSS pixels: the scene follows the pointer. */
function panned(page: Page, state: CameraState, x: number, y: number): Pose {
  const { height } = size(page)
  const { right, up } = axes(state)
  const units = (2 * length(minus(state.eye, state.target)) * HALF) / height
  const target = plus(state.target, plus(times(right, -x * units), times(up, y * units)))
  return { ...pose(state), target }
}

/** The camera after a zoom by `factor` about the point at `x` and `y` on the page. */
function zoomed(page: Page, state: CameraState, factor: number, x: number, y: number): Pose {
  const about = under(page, state, x, y)
  const before = pose(state)
  const target = plus(about, times(minus(state.target, about), factor))
  return { ...before, distance: before.distance * factor, target }
}

test('a drag orbits the scene about its up, and frames stop when it does', async ({
  page,
  core,
}) => {
  const before = pose(await framedCube(page, core))
  // Framed from the isometric view: from the front right, above.
  expect(before.turn).toBeCloseTo(-45, 9)
  expect(before.elevation).toBeCloseTo(degrees(Math.atan(Math.SQRT1_2)), 9)

  // Across, by 90 pixels: half a degree a pixel, the scene turning the way the pointer goes.
  await drag(page, right(page), 90, 0)
  await expectPose(page, { ...before, turn: -90 })
  // Down: the camera rises.
  await drag(page, right(page), 0, 60)
  await expectPose(page, { ...before, turn: -90, elevation: before.elevation + 30 })

  await still(page)
})

test('a drag with the other buttons, or with shift, pans the scene with the pointer', async ({
  page,
  core,
}) => {
  await framedCube(page, core)
  const drags = [
    { button: 'right', shift: false },
    { button: 'middle', shift: false },
    { button: 'left', shift: true },
  ] as const
  for (const how of drags) {
    const before = await camera(page)
    await drag(page, right(page), 80, -30, how)
    await expectPose(page, panned(page, before, 80, -30))
  }
})

test('the wheel zooms about the point under the pointer', async ({ page, core }) => {
  await framedCube(page, core)
  const { width, height } = size(page)

  // At the view's centre, about the target: e to the power of a 500th of its 100 pixels.
  let before = await camera(page)
  await page.mouse.move(width / 2, height / 2)
  await page.mouse.wheel(0, -100)
  await expectPose(page, zoomed(page, before, Math.exp(-0.2), width / 2, height / 2))

  // Away from it, the point under the pointer stays under it.
  const { x, y } = right(page)
  before = await camera(page)
  await page.mouse.move(x, y - 100)
  await page.mouse.wheel(0, 100)
  await expectPose(page, zoomed(page, before, Math.exp(0.2), x, y - 100))
})

test('with the focus, the arrows orbit, with shift they pan, and + and − zoom', async ({
  page,
  core,
}) => {
  const framed = await framedCube(page, core)
  const before = pose(framed)
  const { x, y } = right(page)
  // A click gives it the focus, and moves nothing.
  await page.mouse.click(x, y)

  await page.keyboard.press('ArrowLeft')
  await expectPose(page, { ...before, turn: before.turn + 15 })
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press('ArrowDown')
  await expectPose(page, { ...before, elevation: before.elevation + 15 })
  await page.keyboard.press('ArrowUp')
  await expectPose(page, before)

  // As a drag by a tenth of the view's height.
  await page.keyboard.press('Shift+ArrowRight')
  await expectPose(page, panned(page, framed, size(page).height / 10, 0))

  const zoom = async (key: string, factor: number) => {
    const state = await camera(page)
    await page.keyboard.press(key)
    await expectPose(page, { ...pose(state), distance: pose(state).distance * factor })
  }
  await zoom('NumpadAdd', 1 / 1.25)
  await zoom('Equal', 1 / 1.25)
  await zoom('Minus', 1.25)
})

test('a moved camera stays as the scene changes, and a double-click frames the scene', async ({
  page,
  core,
}) => {
  const framed = pose(await framedCube(page, core))
  await drag(page, right(page), -40, 20)
  await drag(page, right(page), 60, 30, { button: 'right' })
  await page.mouse.wheel(0, -300)
  // The wheel's zoom, the last of the input, before the frames stop: until it has come, the count
  // of frames in the last second may still be the framing's.
  await expect
    .poll(async () => pose(await camera(page)).distance)
    .toBeCloseTo(framed.distance * Math.exp(-0.6), 6)
  await still(page)
  const moved = await camera(page)

  // Another cube, from (3, 0, 0) to (4, 1, 1): it's drawn, and the camera stays.
  await imported(core, 'another', await core.upload(cube([3, 0, 0])))
  await added(page, 1)
  await expect(page.getByTestId('drawn')).toHaveText(/^24 triangles, /)
  expect(await camera(page)).toEqual(moved)

  const { x, y } = right(page)
  await page.mouse.dblclick(x, y)
  // The sphere around both cubes, from (0, 0, 0) to (4, 1, 1), fills the view's height.
  const radius = Math.hypot(4, 1, 1) / 2
  await expectPose(page, {
    ...pose(moved),
    target: [2, 0.5, 0.5],
    distance: radius / Math.sin(Math.PI / 8),
  })
})

test('each standard view frames the scene, and Fit does from where the camera looks', async ({
  page,
  core,
}) => {
  await framedCube(page, core)
  // Each view's back, away from where it looks, and its up.
  const views: [StandardView, Vector, Vector][] = [
    ['front', [0, -1, 0], [0, 0, 1]],
    ['back', [0, 1, 0], [0, 0, 1]],
    ['left', [-1, 0, 0], [0, 0, 1]],
    ['right', [1, 0, 0], [0, 0, 1]],
    ['top', [0, 0, 1], [0, 1, 0]],
    ['bottom', [0, 0, -1], [0, -1, 0]],
    ['isometric', times([1, -1, 1], 1 / Math.sqrt(3)), times([-1, 1, 2], 1 / Math.sqrt(6))],
  ]
  const rounded = (v: Vector) => v.map((x) => Math.round(x * 1e6) / 1e6 + 0)
  for (const [view, back, up] of views) {
    await page.locator(`[data-view="${view}"]`).click()
    await expect
      .poll(async () => {
        const state = await camera(page)
        const direction = minus(state.eye, state.target)
        return [rounded(times(direction, 1 / length(direction))), rounded(state.up)]
      }, view)
      .toEqual([rounded(back), rounded(up)])
    expect((await camera(page)).target).toEqual([0.5, 0.5, 0.5])
  }

  const isometric = await camera(page)
  await drag(page, right(page), 100, 0, { button: 'right' })
  await expect.poll(async () => (await camera(page)).target).not.toEqual(isometric.target)
  await page.getByTestId('fit').click()
  await expectPose(page, pose(isometric))
})
