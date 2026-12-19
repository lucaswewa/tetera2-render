# @tetera2/render

tetera2's renderer in the page: Rust on wgpu, compiled to wasm, drawing with WebGPU in a Web Worker of its own. It is built from [tetera2-render](https://github.com/lucaswewa/tetera2-render), and in tetera2 only `viewport/` uses it.

```ts
import { startRenderer } from '@tetera2/render'

const renderer = await startRenderer() // once the worker has loaded the wasm
console.log(renderer.version) // '0.0.0'
renderer.terminate()
```

Its interface is messages only, typed as `FromRenderer`. It is installed from its release's tarball, `tetera2-render-<version>.tgz`, never from a registry.
