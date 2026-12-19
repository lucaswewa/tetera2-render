/**
 * `@tetera2/render`: tetera2's renderer, which runs in a Web Worker of its own and draws with WebGPU
 * on an OffscreenCanvas (tetera2's ADR-0001). The page and the worker talk only in messages
 * (`messages.ts`), and in tetera2 only `viewport/` uses this package (ADR-0005).
 */

import type { FromRenderer } from './messages.js'

export type { FromRenderer } from './messages.js'

/** A renderer whose worker has started, with its wasm loaded. */
export interface Renderer {
  /** The renderer's version, as its worker reported it. */
  readonly version: string
  /** Stops the worker, and with it the renderer. */
  terminate(): void
}

/**
 * Starts the renderer's worker, and resolves once its wasm is loaded. It rejects, with the worker
 * stopped, when the worker's script or its wasm can't be fetched or compiled.
 */
export function startRenderer(): Promise<Renderer> {
  // The form that bundlers such as Vite recognise, so they build the worker and its wasm too.
  const worker = new Worker(new URL('./worker.js', import.meta.url), {
    type: 'module',
    name: 'tetera2-render',
  })
  return new Promise((resolve, reject) => {
    // Until the worker has started: later messages and errors belong to the renderer's own loop.
    const starting = new AbortController()
    const fail = (reason: string) => {
      starting.abort()
      worker.terminate()
      reject(new Error(`The renderer's worker didn't start: ${reason}`))
    }
    worker.addEventListener(
      'message',
      (event: MessageEvent<FromRenderer>) => {
        const message = event.data
        if (message.type === 'ready') {
          starting.abort()
          resolve({ version: message.version, terminate: () => worker.terminate() })
        } else {
          fail(message.message)
        }
      },
      { signal: starting.signal },
    )
    // A script that can't be fetched or parsed is an `Event`; an exception it throws an
    // `ErrorEvent`.
    worker.addEventListener(
      'error',
      (event: Event) => {
        fail(event instanceof ErrorEvent ? event.message : 'its script could not be loaded')
      },
      { signal: starting.signal },
    )
  })
}
