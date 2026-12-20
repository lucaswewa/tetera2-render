// The worker fetches the chunks of the scene's meshes on a data socket of its own (tetera2's
// ADR-0002, decision 5): asked for once however many entities share them, cancelled when no longer
// needed, and asked for again on the next socket when one is lost. What the core can't be made to
// do on cue, such as a response to nothing or a lost device, crates/tetera2-render-web's
// fetcher.rs tests.
import type { Page } from '@playwright/test'
import { expect } from './scene.js'
import { type Core, following, line, RESUMED_WITHIN, TETRAHEDRON, test } from './core.js'

/** A grid of `n` × `n` squares, each two triangles, in ASCII PLY. */
function grid(n: number): string {
  const vertices: string[] = []
  for (let y = 0; y <= n; y++) {
    for (let x = 0; x <= n; x++) {
      vertices.push(`${x} ${y} 0`)
    }
  }
  const faces: string[] = []
  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      const corner = y * (n + 1) + x
      const above = corner + n + 1
      faces.push(`3 ${corner} ${corner + 1} ${above + 1}`, `3 ${corner} ${above + 1} ${above}`)
    }
  }
  const header = [
    'ply',
    'format ascii 1.0',
    `element vertex ${vertices.length}`,
    'property float x',
    'property float y',
    'property float z',
    `element face ${faces.length}`,
    'property list uchar int vertex_indices',
    'end_header',
  ]
  return [...header, ...vertices, ...faces, ''].join('\n')
}

/** Imports the upload `upload`, a PLY file, by the command `key`. Its job adds the entity. */
async function imported(core: Core, key: string, upload: string): Promise<void> {
  await core.command('import', { key, base: 0, upload, format: 'ply' })
}

/** Waits for the page to say that the scene's `n`th mesh, from 0, was added: its entity's id. */
async function added(page: Page, n: number): Promise<number> {
  const said = line(page, /^Version \d+: entity \d+ added \(mesh\)$/).nth(n)
  await expect(said).toBeVisible()
  return Number(/entity (\d+)/.exec((await said.textContent()) ?? '')?.[1])
}

test('a mesh two entities share is fetched and uploaded once', async ({ page, core }) => {
  await following(page, core)
  const chunks = page.getByTestId('chunks')
  // 20,000 triangles: the core cuts them into three clusters, of at most 8,192 each.
  const upload = await core.upload(grid(100))
  await imported(core, 'first', upload)
  const first = await added(page, 0)
  await expect(chunks).toHaveText(
    '4 requested, 4 received, 0 cancelled, 0 cached; 0 in flight, 3 on the GPU',
  )

  // The same content, imported again, is the same mesh: its chunks are here.
  await imported(core, 'second', upload)
  const second = await added(page, 1)
  await expect(chunks).toHaveText(
    '4 requested, 4 received, 0 cancelled, 1 cached; 0 in flight, 3 on the GPU',
  )

  // Once no entity needs them, the clusters leave the GPU.
  await core.command('remove_entity', { key: 'remove-first', base: 0, id: first })
  await core.command('remove_entity', { key: 'remove-second', base: 0, id: second })
  await expect(chunks).toHaveText(
    '4 requested, 4 received, 0 cancelled, 1 cached; 0 in flight, 0 on the GPU',
  )
})

test('a request cancelled before its answer comes is never decoded', async ({ page, core }) => {
  await following(page, core)
  const chunks = page.getByTestId('chunks')
  const upload = await core.upload(TETRAHEDRON)

  // The core's answer is held on its way, and the entity goes before it comes.
  core.holding = true
  await imported(core, 'import', upload)
  const id = await added(page, 0)
  await expect.poll(() => core.held).toBeGreaterThan(0)
  await core.command('remove_entity', { key: 'remove', base: 0, id })
  await expect(chunks).toHaveText(
    '1 requested, 0 received, 1 cancelled, 0 cached; 1 in flight, 0 on the GPU',
  )
  core.holding = false
  await expect(chunks).toHaveText(
    '1 requested, 0 received, 1 cancelled, 0 cached; 0 in flight, 0 on the GPU',
  )

  // Needed again, it's asked for again, on the same socket, which the answer that crossed the
  // cancellation didn't trouble.
  await imported(core, 'again', upload)
  await expect(chunks).toHaveText(
    '3 requested, 2 received, 1 cancelled, 0 cached; 0 in flight, 1 on the GPU',
  )
  await expect(line(page, 'Data socket open')).toHaveCount(1)
  await expect(line(page, 'Data socket closed')).toHaveCount(0)
})

test('what a lost data socket was fetching is asked for again on the next', async ({
  page,
  core,
}) => {
  await following(page, core)
  const chunks = page.getByTestId('chunks')
  const upload = await core.upload(TETRAHEDRON)

  // Cut while the core's answer is held: it's lost with its socket.
  core.holding = true
  await imported(core, 'import', upload)
  await expect.poll(() => core.held).toBeGreaterThan(0)
  core.cut()
  core.holding = false
  await expect(line(page, 'Data socket closed')).toBeVisible()

  await expect(chunks).toHaveText(
    '3 requested, 2 received, 0 cancelled, 0 cached; 0 in flight, 1 on the GPU',
    { timeout: RESUMED_WITHIN },
  )
  await expect(line(page, 'Data socket open')).toHaveCount(2)
})

test('a stopped renderer says its clusters went with its device', async ({ page, core }) => {
  await following(page, core)
  const chunks = page.getByTestId('chunks')
  await imported(core, 'import', await core.upload(TETRAHEDRON))
  await expect(chunks).toHaveText(
    '2 requested, 2 received, 0 cancelled, 0 cached; 0 in flight, 1 on the GPU',
  )

  await page.getByTestId('stop').click()
  await expect(page.getByTestId('renderer-status')).toHaveText('Stopped')
  await expect(line(page, 'Data socket closed')).toBeVisible()
  await expect(chunks).toHaveText(
    '2 requested, 2 received, 0 cancelled, 0 cached; 0 in flight, 0 on the GPU',
  )
})
