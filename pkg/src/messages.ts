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

/** A core for the renderer to follow: where it is, and the token it asks for, if it does. */
export interface Core {
  /**
   * The core's address, `http://` or `https://` and its host, such as the page's own origin when
   * the core serves the page.
   */
  readonly endpoint: string
  /** The token of the core's sessions, as a bearer token, when the core asks for one. */
  readonly token?: string
}

/** An entity of the scene, as the renderer tells the page of it. */
export interface SceneEntity {
  readonly id: number
  /** What it is, such as `mesh`. */
  readonly kind: string
}

/** What a snapshot or a batch of changes did to the scene, in all. */
export interface SceneUpdate {
  /** The scene's version. */
  readonly version: number
  /** How many entities it has. */
  readonly entities: number
  /** The entities that joined it. */
  readonly added: readonly SceneEntity[]
  /** The ids of those that left it. */
  readonly removed: readonly number[]
  /** The ids of those whose transform, material or data changed. */
  readonly changed: readonly number[]
}

/**
 * What the worker's chunk fetcher has done, and has (tetera2's ADR-0002, decision 5): it fetches the
 * chunks of the scene's meshes on a socket of its own, by priority, and keeps their clusters on the
 * GPU by their content hashes, once however many entities share them.
 */
export interface ChunkStatistics {
  /** Requests sent to the core. */
  readonly requested: number
  /** Chunks received and decoded. */
  readonly received: number
  /** Requests cancelled, since nothing needed their chunks any more. */
  readonly cancelled: number
  /** Needs met by a chunk that was here, or asked for already: not fetched again. */
  readonly cached: number
  /** Requests not answered yet. */
  readonly inFlight: number
  /** Clusters on the GPU. */
  readonly onGpu: number
  /** Whether the socket it fetches on is open. */
  readonly connected: boolean
}

/** What a frame drew, and what it took. */
export interface FrameStatistics {
  /** Its width, in device pixels. */
  readonly width: number
  /** Its height, in device pixels. */
  readonly height: number
  /** Its time in milliseconds, from the start of its draw until the GPU had finished it. */
  readonly time: number
  /** The triangles it drew. */
  readonly triangles: number
  /**
   * The bytes the renderer has on the GPU: its clusters, its depth buffer and its pass's buffers.
   * The canvas's own textures are the browser's, and aren't counted.
   */
  readonly bytes: number
}

/**
 * Input on the renderer's canvas, which the renderer forwards from the canvas's own events: the
 * worker turns it into orbit, pan and zoom. Positions are in CSS pixels from the canvas's top left
 * corner.
 */
export type Input =
  | {
      /**
       * A pointer went down on the canvas: a mouse's button was pressed, or a pen or a finger
       * touched.
       */
      readonly kind: 'down'
      /** The pointer's id, as the browser numbers pointers. */
      readonly pointer: number
      /** Its button, as the DOM numbers them: 0 the main, 1 the middle, 2 the secondary. */
      readonly button: number
      /** Whether shift was held. */
      readonly shift: boolean
      readonly x: number
      readonly y: number
    }
  | {
      /** A pointer that's down moved. */
      readonly kind: 'move'
      readonly pointer: number
      readonly x: number
      readonly y: number
    }
  | {
      /** A pointer that was down went up, or the browser took it. */
      readonly kind: 'up'
      readonly pointer: number
    }
  | {
      /** A double-click. */
      readonly kind: 'double-click'
    }
  | {
      /** The wheel turned, where the pointer is. */
      readonly kind: 'wheel'
      /** How far, in CSS pixels: more than 0 to scroll down, towards the user. */
      readonly delta: number
      readonly x: number
      readonly y: number
    }
  | {
      /** A key was pressed: one of those the renderer uses, the arrows, `+`, `=` and `-`. */
      readonly kind: 'key'
      /** Its name, as the DOM's `key` has it. */
      readonly key: string
      /** Whether shift was held. */
      readonly shift: boolean
    }

/**
 * A view of the scene that CAD has. The scene's up is +z, and its front faces −y: seen from the
 * front, +x is to the right. From the top, +y is up, and from the bottom, −y. The isometric view
 * is from the front right, above.
 */
export type StandardView = 'front' | 'back' | 'left' | 'right' | 'top' | 'bottom' | 'isometric'

/** A point or a direction in the scene's coordinates: its x, y and z. */
export type Vector = readonly [number, number, number]

/** Where the camera is, and how it looks, in the scene's coordinates. */
export interface CameraState {
  /** Where its eye is. */
  readonly eye: Vector
  /** The point it looks at and turns about: its view's centre. */
  readonly target: Vector
  /** Its up, of length 1, at right angles to the way it looks. */
  readonly up: Vector
  /** Its vertical field of view, in degrees. */
  readonly fieldOfView: number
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
  | ({
      /**
       * Follow this core's scene, from a snapshot: the first core, or another in place of the
       * last.
       */
      readonly type: 'connect'
    } & Core)
  | {
      /** Input on the canvas, which moves the camera. */
      readonly type: 'input'
      readonly input: Input
    }
  | {
      /** Frame the scene from where the camera looks: fit the sphere around it in view. */
      readonly type: 'fit'
    }
  | {
      /** Frame the scene from a standard view. */
      readonly type: 'view'
      readonly view: StandardView
    }
  | {
      /**
       * Stop drawing, and following the core, for good. The worker answers `stopped`, and can then
       * be terminated.
       */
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
  | ({
      /**
       * The GPU has finished a frame. Frames are drawn on demand: none comes while nothing
       * changes.
       */
      readonly type: 'frame'
    } & FrameStatistics)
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
       * Something failed: the wasm didn't load, a start failed, or a frame did; or the core refused
       * the subscription, or sent what can't be read. After a failed start, nothing draws until the
       * next one; after a refusal, nothing is followed until the next connect.
       */
      readonly type: 'error'
      readonly message: string
    }
  | {
      /** Drawing has stopped, and the GPU device is given up. */
      readonly type: 'stopped'
    }
  | {
      /**
       * The worker opens a socket to the core, and subscribes to its scene since this version:
       * `null` for a snapshot.
       */
      readonly type: 'connecting'
      readonly since: number | null
    }
  | {
      /**
       * The core's first answer to a subscription is applied: a snapshot rebuilt the scene, or the
       * subscription resumed with the changes since the last version applied. Changes then come
       * as they're made.
       */
      readonly type: 'following'
      readonly version: number
      readonly snapshot: boolean
    }
  | ({
      /** The scene changed, or only its version. */
      readonly type: 'scene'
    } & SceneUpdate)
  | {
      /**
       * The socket to the core was lost. The worker subscribes again after a pause, since the last
       * version applied.
       */
      readonly type: 'connection-lost'
      readonly message: string
    }
  | {
      /** The chunk fetcher's statistics have changed. */
      readonly type: 'chunks'
      readonly statistics: ChunkStatistics
    }
  | ({
      /** Where the camera is: with the first frame, and with each frame after it moved. */
      readonly type: 'camera'
    } & CameraState)
