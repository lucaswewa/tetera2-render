// @ts-check
// The repository's own page: it starts the renderer from the package's build, as tetera2's
// `viewport/` will, and says how that went. `cargo xtask page` serves and opens it, and
// Playwright's specs, in e2e/, drive it.
import { startRenderer } from '../dist/index.js'

const status = document.querySelector('[data-testid="renderer-status"]')
if (status === null) {
  throw new Error('the page has no renderer-status')
}
try {
  const renderer = await startRenderer()
  status.textContent = `Ready, ${renderer.version}`
} catch (e) {
  status.textContent = `Failed: ${e instanceof Error ? e.message : String(e)}`
}
