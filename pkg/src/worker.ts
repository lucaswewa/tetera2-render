/**
 * The renderer's worker script: it loads the wasm, whose message loop then answers the page. Only
 * a wasm that fails to load is reported from here.
 */

import type { FromRenderer } from './messages.js'
// wasm-bindgen's module for `tetera2-render-web`, which the build writes into `dist/wasm/`.
import init, { run } from './wasm/tetera2_render_web.js'

/** Loads the wasm, or tells the page why it couldn't, which then terminates the worker. */
async function load(): Promise<boolean> {
  try {
    // The wasm is fetched beside wasm-bindgen's module, from `import.meta.url`.
    await init()
    return true
  } catch (e) {
    const message: FromRenderer = {
      type: 'error',
      message: e instanceof Error ? e.message : String(e),
    }
    postMessage(message)
    return false
  }
}

if (await load()) {
  // The wasm takes over the worker's messages, and says `ready`.
  run()
}
