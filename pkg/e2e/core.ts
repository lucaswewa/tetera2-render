// The pinned core (pins.toml), for the specs that follow one. Each test starts its own, managed
// as the desktop app starts it, with a data root and a token folder of its own, on a port the
// system picks. The page goes to it through a proxy that the test can cut, as a network that
// drops does, take offline, or have hold what the core sends on data sockets, as a slow network
// does. `cargo xtask e2e` names the core's server and the web root, a copy of the page and the
// package's build, that the core serves the page from.
import { type ChildProcess, spawn } from 'node:child_process'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { connect, createServer, type Server, type Socket } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { test as base, type Locator, type Page } from '@playwright/test'
import { expect, version } from './scene.js'

/** A 4×4 identity, column-major, as the protocol's transforms are. */
export const IDENTITY: readonly number[] = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]

/** The identity, moved `x` along the x axis. */
export function moved(x: number): number[] {
  const transform = [...IDENTITY]
  transform[12] = x
  return transform
}

/**
 * How long the page may take to follow again once the core is back: the worker's pause between
 * tries grows to 5 seconds while the core doesn't answer.
 */
export const RESUMED_WITHIN = 15_000

/** How long a command's invocation may take to end. */
const ENDED_WITHIN = 10_000

/** How the request that opens a data socket starts. */
const DATA_SOCKET = 'GET /content/socket '

/** A mesh to import: a tetrahedron, in ASCII PLY. */
export const TETRAHEDRON = `ply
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

/**
 * A cube of `side`, 12 triangles, in ASCII PLY: its least corner at `at`, or at `at` on each axis.
 */
export function cube(at: number | readonly [number, number, number], side = 1): string {
  const least = typeof at === 'number' ? [at, at, at] : at
  const corners = [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [1, 1, 1],
    [0, 1, 1],
  ].map((corner) => corner.map((c, axis) => (least[axis] ?? 0) + c * side).join(' '))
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

/** A command's acknowledgement: the version it made, and for an `add_entity`, the entity's id. */
export interface Acknowledged {
  readonly version: number
  readonly id: number
}

/** The ready line that a core on `--managed` prints. */
interface Ready {
  readonly ready: true
  readonly port: number
  readonly token: string
}

/** A core of the test's own, and the proxy in front of it. */
export class Core {
  readonly #process: ChildProcess
  readonly #folder: string
  readonly #direct: string
  readonly #proxy: Proxy
  readonly #log: string[]
  /** The bearer token its sessions need. */
  readonly token: string

  private constructor(
    process: ChildProcess,
    folder: string,
    port: number,
    token: string,
    proxy: Proxy,
    log: string[],
  ) {
    this.#process = process
    this.#folder = folder
    this.#direct = `http://127.0.0.1:${port}`
    this.token = token
    this.#proxy = proxy
    this.#log = log
  }

  /** Starts a core, managed, with folders of its own. */
  static async start(): Promise<Core> {
    const server = process.env.TETERA2_RENDER_CORE
    const webRoot = process.env.TETERA2_RENDER_WEB_ROOT
    if (server === undefined || webRoot === undefined) {
      throw new Error('TETERA2_RENDER_CORE is unset: run the specs with `cargo xtask e2e`')
    }
    const folder = await mkdtemp(join(tmpdir(), 'tetera2-render-e2e-'))
    const core = spawn(
      server,
      ['--managed', '--web-root', webRoot, '--data-root', join(folder, 'data')],
      // The token goes into %LOCALAPPDATA%\tetera2\tokens\: the test's own.
      { env: { ...process.env, LOCALAPPDATA: join(folder, 'local') }, stdio: 'pipe' },
    )
    const log: string[] = []
    core.stderr.setEncoding('utf8').on('data', (chunk: string) => log.push(chunk))
    const ready = await new Promise<Ready>((resolve, reject) => {
      const lines = createInterface({ input: core.stdout })
      lines.once('line', (line) => resolve(JSON.parse(line) as Ready))
      core.once('exit', (code) => reject(new Error(`the core stopped (${code}): ${log.join('')}`)))
    })
    const token = (await readFile(ready.token, 'utf8')).trim()
    const proxy = await Proxy.start(ready.port)
    return new Core(core, folder, ready.port, token, proxy, log)
  }

  /** The page, served by the core, through the proxy. */
  get page(): string {
    return `${this.#proxy.origin}/page/`
  }

  /** What the core logged. */
  get log(): string {
    return this.#log.join('')
  }

  /** Sends the `document` Thing's command `name`, and waits for its acknowledgement. */
  async command(name: string, input: Record<string, unknown>): Promise<Acknowledged> {
    const posted = await fetch(`${this.#direct}/document/${name}`, {
      method: 'POST',
      headers: { ...this.#authorization, 'Content-Type': 'application/json' },
      body: JSON.stringify(input),
    })
    if (posted.status !== 201) {
      throw new Error(`${name}: ${posted.status} ${await posted.text()}`)
    }
    const { id } = (await posted.json()) as { id: string }
    const deadline = Date.now() + ENDED_WITHIN
    for (;;) {
      const answer = await fetch(`${this.#direct}/action_invocations/${id}`, {
        headers: this.#authorization,
      })
      const invocation = (await answer.json()) as { status: string; output: Acknowledged }
      if (invocation.status === 'completed') {
        return invocation.output
      }
      if (!['pending', 'running'].includes(invocation.status) || Date.now() > deadline) {
        throw new Error(`${name}: ${JSON.stringify(invocation)}`)
      }
    }
  }

  /** Adds a marker, by the command `key`. */
  add(key: string): Promise<Acknowledged> {
    const material = { color: [1, 0.5, 0], opacity: 1 }
    return this.command('add_entity', {
      key,
      base: 0,
      kind: 'marker',
      transform: IDENTITY,
      material,
    })
  }

  /** Moves entity `id` `count` times, 16 commands at once: the last version they made. */
  async moves(id: number, count: number): Promise<number> {
    let next = 0
    let last = 0
    const mover = async () => {
      while (next < count) {
        const i = next++
        const transform = moved(i)
        const { version } = await this.command('set_transform', {
          key: `move-${i}`,
          base: 0,
          id,
          transform,
        })
        last = Math.max(last, version)
      }
    }
    await Promise.all(Array.from({ length: 16 }, mover))
    return last
  }

  /** Uploads `bytes` as content, for a command: its handle. */
  async upload(bytes: string): Promise<string> {
    const answer = await fetch(`${this.#direct}/content/upload`, {
      method: 'POST',
      headers: { ...this.#authorization, 'Content-Type': 'application/octet-stream' },
      body: bytes,
    })
    if (!answer.ok) {
      throw new Error(`upload: ${answer.status} ${await answer.text()}`)
    }
    return ((await answer.json()) as { handle: string }).handle
  }

  /** Cuts every connection through the proxy, as a network that drops does. */
  cut(): void {
    this.#proxy.cut()
  }

  /** Refuses new connections through the proxy, or accepts them again. */
  set offline(offline: boolean) {
    this.#proxy.offline = offline
  }

  /**
   * Holds what the core sends on the page's data sockets after each one's upgrade, as a slow
   * network does, or lets it go on, in order.
   */
  set holding(holding: boolean) {
    this.#proxy.holding = holding
  }

  /** How many bytes of what the core sent on data sockets were held, in all. */
  get held(): number {
    return this.#proxy.held
  }

  /** Stops the core, as the desktop app does, and removes its folders. */
  async stop(): Promise<void> {
    await this.#proxy.close()
    const exited = new Promise((resolve) => this.#process.once('exit', resolve))
    if (this.#process.exitCode === null) {
      this.#process.stdin?.end()
      await exited
    }
    await rm(this.#folder, { recursive: true, force: true })
  }

  get #authorization(): Record<string, string> {
    return { Authorization: `Bearer ${this.token}` }
  }
}

/** A TCP proxy to the core, on a port of its own. */
class Proxy {
  readonly #server: Server
  readonly #sockets = new Set<Socket>()
  /** What each data socket's page end waits for, while the proxy holds it. */
  readonly #waiting = new Map<Socket, Buffer[]>()
  #holding = false
  #held = 0
  offline = false

  private constructor(server: Server) {
    this.#server = server
  }

  static async start(target: number): Promise<Proxy> {
    const proxy = new Proxy(createServer())
    proxy.#server.on('connection', (client) => proxy.#forward(client, target))
    await new Promise<void>((resolve) => proxy.#server.listen(0, '127.0.0.1', resolve))
    return proxy
  }

  get origin(): string {
    const address = this.#server.address()
    if (address === null || typeof address === 'string') {
      throw new Error('the proxy has no port')
    }
    return `http://127.0.0.1:${address.port}`
  }

  get held(): number {
    return this.#held
  }

  set holding(holding: boolean) {
    this.#holding = holding
    if (!holding) {
      for (const [page, chunks] of this.#waiting) {
        chunks.forEach((chunk) => page.write(chunk))
      }
      this.#waiting.clear()
    }
  }

  /** Cuts every connection, and what was held for them with them. */
  cut(): void {
    this.#waiting.clear()
    for (const socket of this.#sockets) {
      socket.destroy()
    }
  }

  close(): Promise<void> {
    this.offline = true
    this.cut()
    return new Promise((resolve) => this.#server.close(() => resolve()))
  }

  #forward(client: Socket, target: number): void {
    if (this.offline) {
      client.destroy()
      return
    }
    const core = connect(target, '127.0.0.1')
    for (const [from, to] of [
      [client, core],
      [core, client],
    ] as const) {
      this.#sockets.add(from)
      // A cut connection's reset is what the test asked for.
      from.on('error', () => from.destroy())
      from.on('close', () => {
        this.#sockets.delete(from)
        this.#waiting.delete(from)
        to.destroy()
      })
    }
    // The page speaks first: what it asks for says whether the connection is a data socket.
    client.once('data', (request: Buffer) => {
      if (request.toString('latin1').startsWith(DATA_SOCKET)) {
        core.on('data', this.#upgraded(client))
      } else {
        core.pipe(client)
      }
    })
    client.pipe(core)
  }

  /**
   * What the core sends on a data socket, for its page end: the upgrade's response at once, and
   * the frames after it held while the proxy holds them.
   */
  #upgraded(page: Socket): (chunk: Buffer) => void {
    let head = Buffer.alloc(0)
    let upgraded = false
    return (chunk) => {
      let frames = chunk
      if (!upgraded) {
        head = Buffer.concat([head, chunk])
        const end = head.indexOf('\r\n\r\n')
        if (end < 0) {
          page.write(chunk)
          return
        }
        upgraded = true
        const rest = head.length - (end + 4)
        page.write(chunk.subarray(0, chunk.length - rest))
        frames = chunk.subarray(chunk.length - rest)
      }
      if (frames.length === 0) {
        return
      }
      if (this.#holding) {
        this.#held += frames.length
        const waiting = this.#waiting.get(page) ?? []
        waiting.push(frames)
        this.#waiting.set(page, waiting)
      } else {
        page.write(frames)
      }
    }
  }
}

/** The specs' `test`, with a core of each test's own. */
export const test = base.extend<{ core: Core }>({
  // Playwright reads a fixture's dependencies from its first parameter's pattern: here, none.
  // eslint-disable-next-line no-empty-pattern
  core: async ({}, use, testInfo) => {
    const core = await Core.start()
    try {
      await use(core)
    } finally {
      await core.stop()
      if (testInfo.status !== testInfo.expectedStatus) {
        await testInfo.attach('the core log', { body: core.log, contentType: 'text/plain' })
      }
    }
  },
})

/** Opens the page on the core, and connects it with the core's token. */
export async function following(page: Page, core: Core): Promise<void> {
  await page.goto(core.page)
  await expect(page.getByTestId('renderer-status')).toHaveText(`Drawing, ${version}`)
  await page.getByTestId('token').fill(core.token)
  await page.getByTestId('connect').click()
  await expect(page.getByTestId('subscription')).toHaveText(/^following, from a snapshot/)
}

/** The page's log line `text`, exactly. */
export function line(page: Page, text: string | RegExp): Locator {
  return page.getByTestId('log').getByText(text, { exact: true })
}

/** Imports the upload `upload`, a PLY file, by the command `key`. Its job adds the entity. */
export async function imported(core: Core, key: string, upload: string): Promise<void> {
  await core.command('import', { key, base: 0, upload, format: 'ply' })
}

/** Waits for the page to say that the scene's `n`th mesh, from 0, was added: its entity's id. */
export async function added(page: Page, n: number): Promise<number> {
  const said = line(page, /^Version \d+: entity \d+ added \(mesh\)$/).nth(n)
  await expect(said).toBeVisible()
  return Number(/entity (\d+)/.exec((await said.textContent()) ?? '')?.[1])
}

/** The versions of the scene in the page's log, in the order they came. */
export async function versions(page: Page): Promise<number[]> {
  const lines = await page.getByTestId('log').locator('li').allTextContents()
  return lines.flatMap((text) => {
    const match = /^Version (\d+): /.exec(text)
    return match === null ? [] : [Number(match[1])]
  })
}
