/**
 * The messages between the page and the renderer's worker, which are its whole interface (tetera2's
 * ADR-0001, decision 3). The worker's side is in Rust, in `tetera2-render-web`'s `messages.rs`,
 * with the same messages.
 */

/** A canvas's size in device pixels, with the ratio of device pixels to CSS pixels. */
export interface Size {
  readonly width: number
  readonly height: number
  readonly devicePixelRatio: number
}

/** What the page tells the renderer's worker. */
export type ToRenderer =
  | {
      /**
       * Draw on this canvas: the first, or a fresh one after a lost device. Its control is
       * transferred with the message.
       */
      readonly type: 'start'
      readonly canvas: OffscreenCanvas
      readonly size: Size
    }
  | {
      /** The canvas has a new size, or a new device pixel ratio. */
      readonly type: 'resize'
      readonly size: Size
    }
  | {
      /** Stop drawing, for good. The worker answers `stopped`, and can then be terminated. */
      readonly type: 'stop'
    }

/** What the renderer's worker tells the page. */
export type FromRenderer =
  | {
      /** The wasm is loaded, and the worker waits for a canvas. */
      readonly type: 'ready'
      /** The renderer's version, which its crates and this package share. */
      readonly version: string
    }
  | {
      /** The worker has a GPU device and draws on the canvas. */
      readonly type: 'started'
    }
  | {
      /** A frame is drawn, at this size in device pixels. */
      readonly type: 'frame'
      readonly width: number
      readonly height: number
    }
  | {
      /**
       * The GPU device was lost. Nothing draws until the worker is started again on a fresh
       * canvas: after the browser's GPU process restarts, the old one never shows a frame again.
       */
      readonly type: 'device-lost'
      readonly message: string
    }
  | {
      /**
       * Something failed: the wasm didn't load, a start failed, or a frame did. After a failed
       * start, nothing draws until the next one.
       */
      readonly type: 'error'
      readonly message: string
    }
  | {
      /** Drawing has stopped, and the GPU device is given up. */
      readonly type: 'stopped'
    }
