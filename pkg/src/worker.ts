/**
 * The renderer's worker script: it loads the wasm, then tells the page whether it's ready. R2.1
 * gives it a message loop and a canvas.
 */

import type { FromRenderer } from './messages.js'
// wasm-bindgen's module for `tetera2-render-web`, which the build writes into `dist/wasm/`.
import init, { version } from './wasm/tetera2_render_web.js'

function tell(message: FromRenderer): void {
  postMessage(message)
}

try {
  // The wasm is fetched beside wasm-bindgen's module, from `import.meta.url`.
  await init()
  tell({ type: 'ready', version: version() })
} catch (e) {
  tell({ type: 'error', message: e instanceof Error ? e.message : String(e) })
}
