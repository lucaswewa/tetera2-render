/**
 * `@tetera2/render`: tetera2's renderer, which runs in a Web Worker of its own and draws with WebGPU
 * on an OffscreenCanvas (tetera2's ADR-0001). The page and the worker talk only in messages
 * (`messages.ts`), and in tetera2 only `viewport/` uses this package (ADR-0005).
 *
 * The renderer makes its own canvas, in an element that the page gives it. A canvas hands its
 * control to a worker only once, and after the browser's GPU process restarts, the canvas it drew
 * on never shows a frame again. So after a lost device, the renderer replaces its canvas with a
 * fresh one, and starts again on that.
 *
 * Once connected to a core, the worker follows the core's scene itself, on a WebSocket of its own
 * (ADR-0002, decision 4): it resumes after a lost connection, and the page is told what changed. It
 * fetches the chunks of the scene's meshes on another (decision 5), and the page is told how many.
 * It draws them lit, and until then, a test scene.
 *
 * The canvas takes its own input, which moves the camera in the worker (ADR-0001, decision 3): a
 * drag orbits it about the scene's up, and a drag with the middle or the secondary button, or with
 * shift held, pans; the wheel zooms about the point under the pointer, and a double-click frames
 * the scene. Once the canvas has the focus, from a click or the tab key, the arrows orbit, with
 * shift they pan, and `+` and `-` zoom. Until the camera is first moved, it frames the scene as it
 * loads.
 *
 * It draws only when something changes (ADR-0001, decision 2): the scene, the chunks on the GPU,
 * the camera, or the canvas's size. While nothing does, no frame is drawn, and the page is told of
 * none.
 */

import type {
  CameraState,
  ChunkStatistics,
  Core,
  FrameStatistics,
  FromRenderer,
  Input,
  SceneUpdate,
  Size,
  StandardView,
  ToRenderer,
} from './messages.js'

export type {
  CameraState,
  ChunkStatistics,
  Core,
  FrameStatistics,
  FromRenderer,
  Input,
  SceneEntity,
  SceneUpdate,
  Size,
  StandardView,
  ToRenderer,
  Vector,
} from './messages.js'

/** What the renderer tells the page as it draws. Each is optional. */
export interface RendererEvents {
  /** Drawing has started: first before `startRenderer` resolves, then on each fresh canvas. */
  readonly started?: () => void
  /** The GPU has finished a frame: what it drew, and what it took. */
  readonly frame?: (frame: FrameStatistics) => void
  /** The GPU device was lost. The renderer starts again on a fresh canvas. */
  readonly deviceLost?: (message: string) => void
  /**
   * Something failed after the start. When it was a start again, nothing draws; when the core
   * refused the subscription, nothing is followed until the next connect.
   */
  readonly error?: (message: string) => void
  /** The worker subscribes to the core's scene, since this version: `null` for a snapshot. */
  readonly connecting?: (since: number | null) => void
  /**
   * The core's first answer is applied, at this version: a snapshot rebuilt the scene, or the
   * subscription resumed.
   */
  readonly following?: (version: number, snapshot: boolean) => void
  /** The scene changed, or only its version. */
  readonly scene?: (update: SceneUpdate) => void
  /** The socket to the core was lost. The worker subscribes again after a pause. */
  readonly connectionLost?: (message: string) => void
  /** The chunk fetcher's statistics have changed. */
  readonly chunks?: (statistics: ChunkStatistics) => void
  /**
   * Where the camera is: with the first frame, and with each frame after it moved. The camera is
   * the renderer's, and stays where it is across a lost device and a reconnect.
   */
  readonly camera?: (camera: CameraState) => void
}

/** A renderer, drawing on its canvas. */
export interface Renderer {
  /** The renderer's version, as its worker reported it. */
  readonly version: string
  /**
   * Follows `core`'s scene: from a snapshot, then each change as it's made. Another connect
   * replaces it, from a snapshot of its own.
   */
  connect(core: Core): void
  /**
   * Frames the scene from where the camera looks: fits the sphere around its meshes in view, as a
   * double-click on the canvas does.
   */
  fit(): void
  /** Frames the scene from a standard view. */
  view(view: StandardView): void
  /** Stops drawing and following the core, gives up the GPU device, and removes the canvas. */
  stop(): Promise<void>
}

/**
 * Starts the renderer in `container`, which it fills with a canvas. Give the container a size of
 * its own: the canvas takes it, in device pixels, so that it stays sharp at any zoom.
 *
 * It resolves once the worker draws: its first frame follows, in the next animation frame. It
 * rejects, with the worker stopped and the canvas removed, when the worker's script or its wasm
 * can't be loaded, or the GPU can't be opened.
 */
export async function startRenderer(
  container: HTMLElement,
  events: RendererEvents = {},
): Promise<Renderer> {
  // The form that bundlers such as Vite recognise, so they build the worker and its wasm too.
  const worker = new Worker(new URL('./worker.js', import.meta.url), {
    type: 'module',
    name: 'tetera2-render',
  })
  const version = await ready(worker)
  const renderer = new WorkerRenderer(worker, version, container, events)
  try {
    await renderer.firstStart
  } catch (e) {
    await renderer.stop()
    throw e
  }
  return renderer
}

/** Waits for the worker's `ready`. It rejects, with the worker terminated, if it doesn't load. */
function ready(worker: Worker): Promise<string> {
  return new Promise((resolve, reject) => {
    // Until the worker is ready: its later messages and errors are the renderer's.
    const loading = new AbortController()
    const fail = (reason: string) => {
      loading.abort()
      worker.terminate()
      reject(new Error(`The renderer's worker didn't start: ${reason}`))
    }
    worker.addEventListener(
      'message',
      (event: MessageEvent<FromRenderer>) => {
        const message = event.data
        if (message.type === 'ready') {
          loading.abort()
          resolve(message.version)
        } else if (message.type === 'error') {
          fail(message.message)
        }
      },
      { signal: loading.signal },
    )
    // A script that can't be fetched or parsed is an `Event`; an exception it throws an
    // `ErrorEvent`.
    worker.addEventListener(
      'error',
      (event: Event) => {
        fail(event instanceof ErrorEvent ? event.message : 'its script could not be loaded')
      },
      { signal: loading.signal },
    )
  })
}

class WorkerRenderer implements Renderer {
  readonly version: string
  /** Settles on the first `started`, or the first start's `error`. */
  readonly firstStart: Promise<void>
  readonly #worker: Worker
  readonly #container: HTMLElement
  readonly #events: RendererEvents
  #canvas: Canvas
  /** While the first start runs: it settles `firstStart`. */
  #starting: { resolve: () => void; reject: (error: Error) => void } | undefined
  #stopping: Promise<void> | undefined
  #stopped: (() => void) | undefined
  /** The worker threw: its wasm can't be trusted to answer, even `stop`. */
  #broken = false

  constructor(worker: Worker, version: string, container: HTMLElement, events: RendererEvents) {
    this.version = version
    this.#worker = worker
    this.#container = container
    this.#events = events
    this.firstStart = new Promise((resolve, reject) => {
      this.#starting = { resolve, reject }
    })
    worker.addEventListener('message', (event: MessageEvent<FromRenderer>) => {
      this.#receive(event.data)
    })
    // An exception the worker didn't catch: the wasm panicked, say, after its own message.
    worker.addEventListener('error', (event: ErrorEvent) => {
      this.#broken = true
      this.#fail(`The renderer's worker failed: ${event.message}`)
      this.#stopped?.()
    })
    this.#canvas = this.#newCanvas()
  }

  connect(core: Core): void {
    this.#post({ type: 'connect', endpoint: core.endpoint, token: core.token })
  }

  fit(): void {
    this.#post({ type: 'fit' })
  }

  view(view: StandardView): void {
    this.#post({ type: 'view', view })
  }

  stop(): Promise<void> {
    this.#stopping ??= new Promise<void>((resolve) => {
      if (this.#broken) {
        resolve()
      } else {
        this.#stopped = resolve
        this.#post({ type: 'stop' })
      }
    }).then(() => {
      this.#worker.terminate()
      this.#canvas.remove()
    })
    return this.#stopping
  }

  /** A canvas in the container, whose first size starts the worker on it. */
  #newCanvas(): Canvas {
    return new Canvas(this.#container, (message, transfer) => {
      this.#post(message, transfer)
    })
  }

  #post(message: ToRenderer, transfer: Transferable[] = []): void {
    this.#worker.postMessage(message, transfer)
  }

  #receive(message: FromRenderer): void {
    switch (message.type) {
      case 'started':
        this.#starting?.resolve()
        this.#starting = undefined
        this.#events.started?.()
        break
      case 'frame':
        this.#events.frame?.(message)
        break
      case 'device-lost':
        this.#events.deviceLost?.(message.message)
        if (this.#stopping === undefined) {
          this.#canvas.remove()
          this.#canvas = this.#newCanvas()
        }
        break
      case 'error':
        this.#fail(message.message)
        break
      case 'stopped':
        this.#stopped?.()
        break
      case 'connecting':
        this.#events.connecting?.(message.since)
        break
      case 'following':
        this.#events.following?.(message.version, message.snapshot)
        break
      case 'scene':
        this.#events.scene?.(message)
        break
      case 'connection-lost':
        this.#events.connectionLost?.(message.message)
        break
      case 'chunks':
        this.#events.chunks?.(message.statistics)
        break
      case 'camera':
        this.#events.camera?.(message)
        break
      case 'ready':
        break
    }
  }

  #fail(message: string): void {
    if (this.#starting === undefined) {
      this.#events.error?.(message)
    } else {
      this.#starting.reject(new Error(`The renderer couldn't start: ${message}`))
      this.#starting = undefined
    }
  }
}

/**
 * The keys the renderer uses, as its controls have them: the browser's default for each is
 * prevented.
 */
const KEYS = new Set(['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', '+', '=', '-'])

/** A line the wheel scrolls, in CSS pixels, for a browser that scrolls by lines. */
const LINE = 16

/**
 * A canvas that fills its container, whose control goes to the worker. Its first size goes with it,
 * in `start`, and each size after that in `resize`. Its input goes in `input`.
 */
class Canvas {
  readonly #element: HTMLCanvasElement
  readonly #observer: ResizeObserver

  constructor(
    container: HTMLElement,
    post: (message: ToRenderer, transfer?: Transferable[]) => void,
  ) {
    const element = document.createElement('canvas')
    element.style.display = 'block'
    element.style.width = '100%'
    element.style.height = '100%'
    // Focusable, for its keys; and its touches are its own drags, which don't pan or zoom the page.
    element.tabIndex = 0
    element.style.touchAction = 'none'
    forwardInput(element, (input) => {
      post({ type: 'input', input })
    })
    container.append(element)
    let offscreen: OffscreenCanvas | undefined = element.transferControlToOffscreen()
    // The device-pixel box is the canvas's size in the screen's own pixels, whatever the display's
    // scale or the page's zoom; the observer reports it again when either changes.
    this.#observer = new ResizeObserver(([entry]) => {
      const box = entry?.devicePixelContentBoxSize[0]
      if (box === undefined) {
        return
      }
      const size: Size = {
        width: box.inlineSize,
        height: box.blockSize,
        devicePixelRatio: window.devicePixelRatio,
      }
      if (offscreen === undefined) {
        post({ type: 'resize', size })
      } else {
        post({ type: 'start', canvas: offscreen, size }, [offscreen])
        offscreen = undefined
      }
    })
    this.#observer.observe(element, { box: 'device-pixel-content-box' })
    this.#element = element
  }

  remove(): void {
    this.#observer.disconnect()
    this.#element.remove()
  }
}

/**
 * Forwards the input on `element`: its pointers, each captured while it's down, so that a drag goes
 * on beyond the canvas; its double-clicks; the wheel; and the keys the renderer uses. The browser's
 * default for each is prevented: a scroll, the context menu, or a middle-click's autoscroll.
 */
function forwardInput(element: HTMLCanvasElement, forward: (input: Input) => void): void {
  element.addEventListener('pointerdown', (event) => {
    element.setPointerCapture(event.pointerId)
    const { pointerId: pointer, button, shiftKey: shift, offsetX: x, offsetY: y } = event
    forward({ kind: 'down', pointer, button, shift, x, y })
  })
  element.addEventListener('pointermove', (event) => {
    if (element.hasPointerCapture(event.pointerId)) {
      forward({ kind: 'move', pointer: event.pointerId, x: event.offsetX, y: event.offsetY })
    }
  })
  // After the pointer's up or its cancel. When the canvas goes, the browser tells the document
  // instead, and the worker ends the drag as the fresh canvas starts.
  element.addEventListener('lostpointercapture', (event) => {
    forward({ kind: 'up', pointer: event.pointerId })
  })
  element.addEventListener('dblclick', () => {
    forward({ kind: 'double-click' })
  })
  element.addEventListener(
    'wheel',
    (event) => {
      event.preventDefault()
      const pixels =
        event.deltaMode === WheelEvent.DOM_DELTA_LINE
          ? LINE
          : event.deltaMode === WheelEvent.DOM_DELTA_PAGE
            ? element.clientHeight
            : 1
      forward({ kind: 'wheel', delta: event.deltaY * pixels, x: event.offsetX, y: event.offsetY })
    },
    { passive: false },
  )
  element.addEventListener('keydown', (event) => {
    if (KEYS.has(event.key) && !event.ctrlKey && !event.altKey && !event.metaKey) {
      event.preventDefault()
      forward({ kind: 'key', key: event.key, shift: event.shiftKey })
    }
  })
  element.addEventListener('contextmenu', (event) => {
    event.preventDefault()
  })
  element.addEventListener('mousedown', (event) => {
    if (event.button === 1) {
      event.preventDefault()
    }
  })
}
