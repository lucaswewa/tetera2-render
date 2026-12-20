# @tetera2/render

tetera2's renderer in the page: Rust on wgpu, compiled to wasm, drawing with WebGPU in a Web Worker of its own. It is built from [tetera2-render](https://github.com/lucaswewa/tetera2-render), and in tetera2 only `viewport/` uses it.

```ts
import { startRenderer } from '@tetera2/render'

// It fills the element with a canvas of its own, so give the element a size.
const renderer = await startRenderer(element, {
  frame: ({ triangles, time }) => console.log(`${triangles} triangles, in ${time} ms`),
  scene: ({ version, entities }) => console.log(`at version ${version}, ${entities} entities`),
  camera: ({ eye, target }) => console.log(`from ${eye.join(', ')}, at ${target.join(', ')}`),
  deviceLost: (message) => console.warn(`device lost, starting again: ${message}`),
  error: (message) => console.error(message),
})
console.log(renderer.version) // '0.1.0'

// The worker follows the core's scene, and fetches its meshes' chunks, itself: here a core that
// serves the page. Give it the core's token too, when the core asks for one.
renderer.connect({ endpoint: location.origin })
renderer.view('isometric') // or fit(), from where the camera looks
await renderer.stop() // the worker ends, and the canvas goes
```

`startRenderer` resolves once the worker draws, and rejects if the worker can't load its script or its wasm, or the GPU can't be opened. After a lost device, the renderer starts again by itself, on a fresh canvas.

The canvas takes its own input: a drag orbits the camera, a drag with the middle or the secondary button, or with shift, pans it, the wheel zooms about the point under the pointer, and a double-click frames the scene. Once the canvas has the focus, the arrows orbit, with shift they pan, and `+` and `-` zoom.

Its interface is messages only, typed as `ToRenderer` and `FromRenderer`. It is installed from its release's tarball, `tetera2-render-<version>.tgz`, never from a registry: [`CHANGELOG.md`](https://github.com/lucaswewa/tetera2-render/blob/main/CHANGELOG.md) says what each release holds.
