# @tetera2/render

tetera2's renderer in the page: Rust on wgpu, compiled to wasm, drawing with WebGPU in a Web Worker of its own. It is built from [tetera2-render](https://github.com/lucaswewa/tetera2-render), and in tetera2 only `viewport/` uses it.

```ts
import { startRenderer } from '@tetera2/render'

// It fills the element with a canvas of its own, so give the element a size.
const renderer = await startRenderer(element, {
  frame: (width, height) => console.log(`drawn at ${width} × ${height} device pixels`),
  deviceLost: (message) => console.warn(`device lost, starting again: ${message}`),
  error: (message) => console.error(message),
})
console.log(renderer.version) // '0.0.0'
await renderer.stop() // the worker ends, and the canvas goes
```

`startRenderer` resolves once the first frame is drawn, and rejects if the worker can't load its wasm or the browser has no GPU adapter for WebGPU. After a lost device, the renderer starts again by itself, on a fresh canvas.

Its interface is messages only, typed as `ToRenderer` and `FromRenderer`. It is installed from its release's tarball, `tetera2-render-<version>.tgz`, never from a registry.
