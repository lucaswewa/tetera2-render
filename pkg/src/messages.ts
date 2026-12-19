/**
 * The messages between the page and the renderer's worker, which are its whole interface (tetera2's
 * ADR-0001, decision 3). The worker only says whether it started, so far; R2.1 brings the first
 * messages the page sends: start, resize and stop.
 */

/** What the renderer's worker tells the page. */
export type FromRenderer =
  | {
      /** The wasm is loaded, and the renderer is ready. */
      readonly type: 'ready'
      /** The renderer's version, which its crates and this package share. */
      readonly version: string
    }
  | {
      /** The renderer couldn't start: its wasm failed to load. */
      readonly type: 'error'
      readonly message: string
    }
