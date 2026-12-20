// The worker follows the core's scene: each change applied in the core's order, a lost socket
// resumed since the last version applied, and a scene too far behind rebuilt from a snapshot.
// What the core can't be made to do on cue, such as `resync` or a change the scene disagrees
// with, crates/tetera2-render-web/src/subscription.rs tests.
import { expect } from './scene.js'
import { line, moved, RESUMED_WITHIN, test, versions, following } from './core.js'

/** A mesh to import: a tetrahedron, in ASCII PLY. */
const TETRAHEDRON = `ply
format ascii 1.0
comment The renderer's spec of an import: a tetrahedron.
element vertex 4
property float x
property float y
property float z
element face 4
property list uchar int vertex_indices
end_header
0 0 0
1 0 0
0 1 0
0 0 1
3 0 2 1
3 0 1 3
3 0 3 2
3 1 2 3
`

test('the scene follows the core, each change in the order the core made it', async ({
  page,
  core,
}) => {
  const a = await core.add('a')
  await following(page, core)
  const scene = page.getByTestId('scene')
  await expect(page.getByTestId('subscription')).toHaveText(
    `following, from a snapshot at version ${a.version}`,
  )
  await expect(scene).toHaveText(`version ${a.version}, 1 entity`)
  await expect(line(page, `Version ${a.version}: entity ${a.id} added (marker)`)).toBeVisible()

  // One at a time.
  const b = await core.add('b')
  await expect(line(page, `Version ${b.version}: entity ${b.id} added (marker)`)).toBeVisible()
  const move = await core.command('set_transform', {
    key: 'move',
    base: 0,
    id: b.id,
    transform: moved(2),
  })
  await expect(line(page, `Version ${move.version}: entity ${b.id} changed`)).toBeVisible()
  const removed = await core.command('remove_entity', { key: 'remove', base: 0, id: a.id })
  await expect(line(page, `Version ${removed.version}: entity ${a.id} removed`)).toBeVisible()
  await expect(scene).toHaveText(`version ${removed.version}, 1 entity`)

  // An import is a job, whose finish adds the mesh.
  const upload = await core.upload(TETRAHEDRON)
  await core.command('import', { key: 'import', base: 0, upload, format: 'ply' })
  await expect(line(page, /^Version \d+: entity \d+ added \(mesh\)$/)).toBeVisible()
  await expect(scene).toHaveText(/^version \d+, 2 entities$/)

  // Fifty more, as fast as the core makes them: each said once, in order.
  let last = 0
  for (let i = 0; i < 50; i++) {
    const command = { key: `burst-${i}`, base: 0, id: b.id, transform: moved(i) }
    last = (await core.command('set_transform', command)).version
  }
  await expect(scene).toHaveText(`version ${last}, 2 entities`)
  const seen = await versions(page)
  expect(seen).toEqual([...new Set(seen)].sort((x, y) => x - y))
  expect(seen.at(-1)).toBe(last)
})

test('a lost socket is subscribed again since the last version applied, without a snapshot', async ({
  page,
  core,
}) => {
  await core.add('a')
  await following(page, core)
  const b = await core.add('b')
  const scene = page.getByTestId('scene')
  await expect(scene).toHaveText(`version ${b.version}, 2 entities`)

  // Cut, and kept off while the core changes.
  core.offline = true
  core.cut()
  await expect(line(page, /^Connection lost: /).first()).toBeVisible()
  const c = await core.add('c')
  const removed = await core.command('remove_entity', { key: 'remove', base: 0, id: b.id })
  core.offline = false

  await expect(scene).toHaveText(`version ${removed.version}, 2 entities`, {
    timeout: RESUMED_WITHIN,
  })
  await expect(line(page, `Following at version ${b.version}, resumed`)).toHaveCount(1)
  await expect(
    line(page, `Version ${removed.version}: entity ${c.id} added (marker); entity ${b.id} removed`),
  ).toBeVisible()

  // Cut again, with nothing missed: resumed at once, since the last version.
  core.cut()
  await expect(line(page, `Following at version ${removed.version}, resumed`)).toHaveCount(1, {
    timeout: RESUMED_WITHIN,
  })
  await expect(line(page, `Connecting, since version ${removed.version}`).first()).toBeVisible()
  await expect(line(page, /from a snapshot$/)).toHaveCount(1)
})

test('a scene further behind than the core retains is rebuilt from a snapshot', async ({
  page,
  core,
}) => {
  const a = await core.add('a')
  await following(page, core)
  await expect(page.getByTestId('scene')).toHaveText(`version ${a.version}, 1 entity`)

  core.offline = true
  core.cut()
  await expect(line(page, /^Connection lost: /).first()).toBeVisible()
  await core.command('remove_entity', { key: 'remove', base: 0, id: a.id })
  const c = await core.add('c')
  // The core retains the last 1,000 changes: the page's version is no longer among them.
  const last = await core.moves(c.id, 1_000)
  core.offline = false

  await expect(page.getByTestId('subscription')).toHaveText(
    `following, from a snapshot at version ${last}`,
    { timeout: RESUMED_WITHIN },
  )
  await expect(line(page, `Connecting, since version ${a.version}`).first()).toBeVisible()
  await expect(page.getByTestId('scene')).toHaveText(`version ${last}, 1 entity`)
  await expect(
    line(page, `Version ${last}: entity ${c.id} added (marker); entity ${a.id} removed`),
  ).toBeVisible()
})
