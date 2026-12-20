// @ts-check
// The repository's own page: it starts the renderer from the package's build, as tetera2's
// `viewport/` will, and shows what it reports. `cargo xtask page` serves and opens it, and
// Playwright's specs, in e2e/, drive it.
//
// Connect follows a core's scene. A core must serve the page itself, with `--web-root`, since it
// answers only its own pages and the desktop app's: `cargo xtask page --core` does, and opens the
// page with `?connect`, which connects to the page's own origin at once.
import { startRenderer } from '../dist/index.js'

/** @param {string} id */
function element(id) {
  const found = document.querySelector(`[data-testid="${id}"]`)
  if (!(found instanceof HTMLElement)) {
    throw new Error(`the page has no ${id}`)
  }
  return found
}

const viewport = element('viewport')
const status = element('renderer-status')
const frame = element('frame')
const drawn = element('drawn')
const frames = element('frames')
const stop = element('stop')
const log = element('log')
const core = element('core')
const endpoint = element('endpoint')
const token = element('token')
const connect = element('connect')
const subscription = element('subscription')
const scene = element('scene')
const chunks = element('chunks')
const camera = element('camera')
const fit = element('fit')
const views = [...element('views').querySelectorAll('[data-view]')]

/** The lines the log keeps, the last ones. */
const LINES = 500

/** @param {string} line */
function note(line) {
  const item = document.createElement('li')
  item.textContent = line
  log.append(item)
  while (log.childElementCount > LINES) {
    log.firstElementChild?.remove()
  }
}

/** @param {number} n */
function entities(n) {
  return n === 1 ? '1 entity' : `${n} entities`
}

/** @param {number} n */
function triangles(n) {
  return n === 1 ? '1 triangle' : `${n} triangles`
}

/** @param {number} bytes */
function mebibytes(bytes) {
  return `${(bytes / 2 ** 20).toFixed(1)} MiB`
}

/**
 * A point, to two decimals, without a sign on 0.
 * @param {import('../dist/index.js').Vector} vector
 */
function point(vector) {
  return `(${vector.map((x) => (Math.abs(x) < 0.005 ? 0 : x).toFixed(2)).join(', ')})`
}

/** The times the frames came at, in the last second, and how many came in all. */
const recent = /** @type {number[]} */ ([])
let framesDrawn = 0

/** Shows how many frames came, in all and in the last second. */
function countFrames() {
  const since = performance.now() - 1000
  while (recent.length > 0 && (recent[0] ?? 0) <= since) {
    recent.shift()
  }
  frames.textContent = `${framesDrawn} drawn, ${recent.length} in the last second`
}

/**
 * What a snapshot or a batch of changes did, in a line.
 * @param {import('../dist/index.js').SceneUpdate} update
 */
function changed(update) {
  const parts = [
    ...update.added.map(({ id, kind }) => `entity ${id} added (${kind})`),
    ...update.removed.map((id) => `entity ${id} removed`),
    ...update.changed.map((id) => `entity ${id} changed`),
  ]
  return `Version ${update.version}: ${parts.length === 0 ? 'no entity changed' : parts.join('; ')}`
}

/** Whether the chunk fetcher's socket was open, as its statistics last said. */
let fetching = false

if (endpoint instanceof HTMLInputElement) {
  endpoint.value = location.origin
}

try {
  const renderer = await startRenderer(viewport, {
    started: () => note('Started'),
    frame: (statistics) => {
      frame.textContent = `${statistics.width} × ${statistics.height}`
      drawn.textContent =
        `${triangles(statistics.triangles)}, ${mebibytes(statistics.bytes)} on the GPU, ` +
        `in ${statistics.time.toFixed(1)} ms`
      framesDrawn += 1
      recent.push(performance.now())
      countFrames()
    },
    deviceLost: (message) => note(`Device lost: ${message}`),
    error: (message) => note(`Error: ${message}`),
    connecting: (since) => {
      const line =
        since === null ? 'Connecting, for a snapshot' : `Connecting, since version ${since}`
      subscription.textContent = line.toLowerCase()
      note(line)
    },
    following: (version, snapshot) => {
      const how = snapshot ? 'from a snapshot' : 'resumed'
      subscription.textContent = `following, ${how} at version ${version}`
      note(`Following at version ${version}, ${how}`)
    },
    scene: (update) => {
      scene.textContent = `version ${update.version}, ${entities(update.entities)}`
      note(changed(update))
    },
    connectionLost: (message) => {
      subscription.textContent = `lost: ${message}`
      note(`Connection lost: ${message}`)
    },
    chunks: (statistics) => {
      const { requested, received, cancelled, cached, inFlight, onGpu, connected } = statistics
      chunks.textContent =
        `${requested} requested, ${received} received, ${cancelled} cancelled, ` +
        `${cached} cached; ${inFlight} in flight, ${onGpu} on the GPU`
      if (connected !== fetching) {
        fetching = connected
        note(connected ? 'Data socket open' : 'Data socket closed')
      }
    },
    camera: (state) => {
      camera.textContent = `from ${point(state.eye)}, at ${point(state.target)}`
      // In full, for the specs.
      camera.dataset['state'] = JSON.stringify({
        eye: state.eye,
        target: state.target,
        up: state.up,
        fieldOfView: state.fieldOfView,
      })
    },
  })
  status.textContent = `Drawing, ${renderer.version}`
  // The page's own clock, which the renderer doesn't see: the count falls to 0 once frames stop.
  setInterval(countFrames, 250)
  stop.removeAttribute('disabled')
  connect.removeAttribute('disabled')
  fit.removeAttribute('disabled')
  fit.addEventListener('click', () => {
    renderer.fit()
  })
  for (const button of views) {
    button.removeAttribute('disabled')
    button.addEventListener('click', () => {
      const view = /** @type {import('../dist/index.js').StandardView} */ (
        button.getAttribute('data-view')
      )
      renderer.view(view)
    })
  }
  core.addEventListener('submit', (event) => {
    event.preventDefault()
    /** @param {HTMLElement} field */
    const typed = (field) => (field instanceof HTMLInputElement ? field.value.trim() : '')
    renderer.connect({ endpoint: typed(endpoint), token: typed(token) || undefined })
  })
  if (new URLSearchParams(location.search).has('connect')) {
    renderer.connect({ endpoint: location.origin })
  }
  stop.addEventListener(
    'click',
    async () => {
      stop.setAttribute('disabled', '')
      await renderer.stop()
      for (const button of [connect, fit, ...views]) {
        button.setAttribute('disabled', '')
      }
      status.textContent = 'Stopped'
    },
    { once: true },
  )
} catch (e) {
  status.textContent = `Failed: ${e instanceof Error ? e.message : String(e)}`
}
