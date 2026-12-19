// @ts-check
// The repository's own page: it starts the renderer from the package's build, as tetera2's
// `viewport/` will, and shows what it reports. `cargo xtask page` serves and opens it, and
// Playwright's specs, in e2e/, drive it.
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
const stop = element('stop')
const log = element('log')

/** @param {string} line */
function note(line) {
  const item = document.createElement('li')
  item.textContent = line
  log.append(item)
}

try {
  const renderer = await startRenderer(viewport, {
    started: () => note('Started'),
    frame: (width, height) => {
      frame.textContent = `${width} × ${height}`
    },
    deviceLost: (message) => note(`Device lost: ${message}`),
    error: (message) => note(`Error: ${message}`),
  })
  status.textContent = `Drawing, ${renderer.version}`
  stop.removeAttribute('disabled')
  stop.addEventListener(
    'click',
    async () => {
      stop.setAttribute('disabled', '')
      await renderer.stop()
      status.textContent = 'Stopped'
    },
    { once: true },
  )
} catch (e) {
  status.textContent = `Failed: ${e instanceof Error ? e.message : String(e)}`
}
