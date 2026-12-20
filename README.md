# tetera2-render

The renderer of [tetera2](https://github.com/lucaswewa/tetera2), an experiment in architecture for scientific software with CAD-style interaction. It is Rust on wgpu with WGSL shaders, compiled to WebAssembly and run in a Web Worker on an OffscreenCanvas, drawing with WebGPU in the page. It also builds natively, for golden images on WARP, Windows' software GPU. And it owns the data plane's client: it subscribes to the core's scene and fetches the chunks itself.

It publishes the npm package `@tetera2/render` as a release tarball, which tetera2's `viewport/` uses, and its crates by tag, for native use. It depends on tetera2-protocol and never on the core ([ADR-0003](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0003-repositories-pins-and-deliverables.md)): the page's specs run against the core's release pinned in `pins.toml`. The architecture, its decisions and this repository's plan are in tetera2's [`docs/`](https://github.com/lucaswewa/tetera2/tree/main/docs).

## The crates and the package

Each part exists from R0.1, and starts its real work in the phase of [the plan](https://github.com/lucaswewa/tetera2/blob/main/docs/plan/tetera2-render.md) named beside it.

| Part | Holds | Draws from |
|---|---|---|
| `tetera2-render` | the renderer: the scene and the world drawn from it, the GPU resources cached by content hash, the camera and the passes. No platform code | R2.1 |
| `tetera2-render-web` | the wasm entry: the worker, the OffscreenCanvas surface, the scene subscription and the chunk fetcher | R2.1 |
| `tetera2-render-native` | a headless build, for golden images on WARP; later the escape hatch, in the core's process | R2.2 |
| `pkg/`, `@tetera2/render` | the package: the wasm and wasm-bindgen's module for it, the worker's script, the glue the page calls, and their `.d.ts` | R2.1 |

**The package's interface is messages only** (tetera2's [ADR-0001](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0001-three-tiers-and-the-renderer-in-the-page.md), decision 3), typed in `pkg/src/messages.ts`, and in Rust in `tetera2-render-web`'s `messages.rs`:

- to the worker: `start` with a canvas and its size, `resize`, `connect` with a core's endpoint and token, `input` from the canvas, `fit`, `view` with a standard view, and `stop`;
- from it: `ready`, `started`, `frame` with its statistics, `device-lost`, `error`, `stopped`, for the core's scene `connecting`, `following`, `scene` and `connection-lost`, for its chunks `chunks`, with the fetcher's statistics, and `camera`, where the camera is.

`startRenderer(container)` wraps them. It fills the container with a canvas of its own, which follows the container's size in device pixels. After a lost device it replaces that canvas with a fresh one, because a canvas whose GPU process restarted never shows a frame again.

**Once connected, the worker follows the core's scene itself** (tetera2's [ADR-0002](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0002-the-control-and-data-planes.md), decision 4), on a WebSocket of its own: `subscribe` to the scene, after the token if the core asks for one. A snapshot rebuilds the scene, and each change is applied after it, once, in the version order. A lost socket is subscribed again after a pause, a quarter of a second doubling up to five, since the last version applied; a scene further behind than the core retains is rebuilt from a snapshot. The page is told what each snapshot or batch of changes did: the entities added, removed and changed.

**It fetches the chunks of the scene's meshes itself too** (decision 5), on the core's data socket, `/content/socket`, after the token: each mesh entity's mesh frame, then the clusters it lists, the coarsest level's first. A chunk is asked for once, however many entities share it, and a cluster is uploaded once, to GPU buffers kept by its content hash, until no entity needs it. A request no longer needed is cancelled, and its answer is never decoded, even when it crossed the cancellation. A lost data socket asks again on the next one, after the same pauses as the subscription's. Clusters are fetched only while a device draws: a lost device takes them with it, and they're fetched again for the next. The page is told the fetcher's statistics: the chunks requested, received, cancelled and cached, the requests in flight, the clusters on the GPU, and whether the socket is open.

**It draws the scene's meshes, lit,** each `mesh` entity once its mesh frame is here, with those of its clusters on the GPU: of each mesh one level, the finest whose clusters all are, or until one is, the coarsest. Each is lit by a light at the camera, in its material's colour; opacity waits for R3.7, so meshes are opaque. Until a scene is followed, it draws the test triangle.

- **Positions are relative to the camera.** Transforms and the camera are in `f64`, and the camera's position is taken from each transform before anything is cast to `f32` for the GPU, so a mesh a million units from the origin is drawn as precisely as one at it. A mesh's own positions are `f32`, near its origin, as the protocol has them.
- **Depth is reversed,** 1 at the near plane falling towards 0 at infinity, in a 32-bit float buffer, so that its precision follows the floats'. There's no far plane.
- **It draws only when something changes** (ADR-0001, decision 2): the scene, the clusters on the GPU, the camera, or the canvas's size, in the next animation frame, which the changes before it share. While nothing changes, nothing is drawn.
- **Each frame's statistics** go to the page in `frame`, once the GPU has finished it: its size, its time from the start of its draw until then, the triangles drawn, and the bytes the renderer has on the GPU.

**The canvas's own input moves the camera, in the worker** (ADR-0001, decision 3): the package forwards the canvas's pointer, wheel and key events as messages, and the worker turns them into orbit, pan and zoom, with no round trip to the core. The camera turns on a turntable about the scene's up, +z, through the point it looks at, so its horizon stays level; the scene's front faces −y, as in CAD.

- **A drag orbits,** half a degree a CSS pixel, the scene turning the way the pointer goes. **A drag with the middle or the secondary button, or with shift held, pans:** the point under the pointer follows it. **The wheel zooms about the point under the pointer,** by a factor of e for each 500 CSS pixels it scrolls, about 1.22 a notch, no nearer than a millionth of the distance that fits the scene and no farther than a thousand times it. **A double-click frames the scene** again, from where the camera looks.
- **Once the canvas has the focus,** from a click or the tab key, the arrows orbit by 15°, with shift they pan by a tenth of the view's height, and `+` and `-` zoom by 1.25.
- **The page can frame the scene too:** `fit()`, from where the camera looks, and `view()`, from a standard view: the front, the back, the left, the right, the top, the bottom, or the isometric view, from the front right, above.
- **Until the camera is first moved, it frames the scene** from the isometric view, as the scene loads. Then it stays where it was put, across changes to the scene, a lost device and a reconnect. The page is told where it is in `camera`: with the first frame, and with each frame after it moved.

## Using a release

Each release is a tag, `v<version>`, with its GitHub release: [`CHANGELOG.md`](CHANGELOG.md) says what each holds.

- **The package,** as the release's tarball, which its `SHA256SUMS` lists. npm records its integrity hash in the lockfile:

  ```powershell
  npm install https://github.com/lucaswewa/tetera2-render/releases/download/v0.1.0/tetera2-render-0.1.0.tgz
  ```

- **The crates,** as git dependencies on the tag:

  ```toml
  [dependencies]
  tetera2-render = { git = "https://github.com/lucaswewa/tetera2-render", tag = "v0.1.0" }
  ```

## What's here

```
crates/tetera2-render/         the renderer, with no platform code
crates/tetera2-render-web/     the wasm entry, which the package's worker loads
crates/tetera2-render-native/  the headless native build, on WARP, and the golden images in tests/goldens/
pkg/                           the npm package, @tetera2/render: its glue and worker in src/, built into dist/
pkg/page/                      the repository's own page, which starts the renderer from the build
pkg/e2e/                       Playwright's specs of the page, in Edge, and against the pinned core
xtask/                         the gate, the package's build, the page's server, the pinned core's fetch, local CI and releases
pins.toml                      the core's release that the specs run against, and its zip's SHA-256
deny.toml                      cargo-deny's checks: the licences allowed, advisories, the sources of crates
CHANGELOG.md                   what each release holds
CLAUDE.md                      the rules for working here: delivering a change, dependencies, tests, checks
```

## Setting up

Windows 11 on x86_64 only (CLAUDE.md).

1. **Visual Studio 2022's C++ build tools**, with the Windows SDK: Rust's MSVC toolchain links with them.
2. **Rust through rustup, on the MSVC host.** The repository pins its toolchain (`rust-toolchain.toml`), tetera2's, but a toolchain file can't name a host, so rustup's default host decides it:

   ```powershell
   rustup set default-host x86_64-pc-windows-msvc
   ```

3. **The wasm target,** which the toolchain file lists:

   ```powershell
   rustup target add wasm32-unknown-unknown --toolchain 1.98.1-x86_64-pc-windows-msvc
   ```

4. **wasm-bindgen's CLI,** at the version of the `wasm-bindgen` crate in `Cargo.toml`. It refuses a wasm built with any other, and the gate checks it:

   ```powershell
   cargo install wasm-bindgen-cli --version 0.2.130 --locked
   ```

5. **Node 24 or later,** with npm. Then install the package's tools from the lock:

   ```powershell
   cd pkg; npm ci
   ```

6. **cargo-deny,** which the checks run:

   ```powershell
   cargo install cargo-deny --version 0.20.2 --locked
   ```

7. **Edge** comes with Windows 11. The page's specs run in the installed Edge, so Playwright downloads no browser.

## Working on it

| | |
|---|---|
| `cargo xtask gate` | every check on the working tree: nothing from a local checkout in the lockfiles, formatting, clippy (native, and wasm32 for the page's crates), the Rust tests, cargo-deny, wasm-bindgen's version, then the package's lint, build and typecheck. `--e2e` adds the page's specs. Run it before each commit |
| `cargo xtask ci` | CI, on this machine ([ADR-0006](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0006-local-ci-and-releases.md)): every check and the page's specs, on a fresh clone of the last commit after `npm ci`. Its summary, in `target/ci/runs/`, goes in the pull request |
| `cargo xtask package` | the package, into `pkg/dist/`: the wasm in release, wasm-bindgen's module for it, and the glue and the worker compiled. `cd pkg; npm run build` runs it too |
| `cargo xtask page` | the package, built, then the repository's page, served on a port the system picks and opened in the browser: the test triangle, which stays sharp as the window is resized or the page zoomed. The page shows the last frame's size in device pixels, what it drew, how many frames were drawn, in all and in the last second, where the camera is, and a log of what the renderer reported. Its buttons frame the scene, from where the camera looks or from each standard view |
| `cargo xtask page --core` | the same page, served by the pinned core on a port the system picks, with a data root of its own, and following its scene. It prints the `curl.exe` lines that upload and import a mesh, such as an ASCII PLY: the page then draws it, to orbit, pan and zoom, its log shows its entity added, and its chunks' statistics what was fetched. Ctrl+C stops both |
| `cargo xtask e2e` | the page's specs: Playwright drives the worker in Edge, against the last build. The specs of the subscription and of the chunks start the pinned core, one for each, managed, behind a proxy that cuts the page's sockets, or holds what the core sends on data sockets |
| `cargo xtask fetch` | the pinned core's server, `tetera2-server.exe`: its release's zip downloaded into `target/xtask/`, checked against the SHA-256 in `pins.toml`, and unpacked. It's fetched again only if it's missing or its bytes changed; `e2e` and `page --core` fetch it first |
| `cargo test -p tetera2-render-native` | the golden images: the renderer's output drawn on WARP, Windows' software GPU, and compared with the committed images within a tolerance: the test scene, and fixture meshes, the same at the origin and a million units from it, and from each standard view. An image that doesn't match fails, and saves what it drew and the difference beside its golden image, as `<name>.actual.png` and `<name>.diff.png`. With them, the mesh shader's decoding of normals, against the protocol's |
| `cargo xtask goldens` | the golden images, drawn again and written over the committed ones, for a change to the renderer's output made on purpose. Look at them in git's diff before committing them |
| `cargo xtask release v0.1.0` | a release, on this machine: `ci`'s checks on a fresh clone of the tag, then the package's tarball, `tetera2-render-0.1.0.tgz`, and `SHA256SUMS`, into `dist/v0.1.0/`, for the owner to publish |
| `cargo build -p tetera2-render-web --target wasm32-unknown-unknown` | the wasm alone |
| `npm install ..\tetera2-render\pkg` | in tetera2's `web/`: the package from this checkout, built first, for a while (ADR-0003, decision 9). It is never committed |

CLAUDE.md says when to run which.

## Status

The workspace and its rules (R0.1), local CI and releases (R0.2), the worker and its surface (R2.1), golden images on WARP (R2.2), the scene client (R2.3), the chunk fetcher and the GPU cache (R2.4), meshes (R2.5), orbit, pan and zoom (R2.6), then the first release, 0.1.0 (R2.7). The worker draws with WebGPU on its canvas, at the canvas's size in device pixels, and starts again on a fresh canvas after a lost device. Connected to a core, it follows its scene, and resumes after a lost connection; it fetches its meshes' chunks, uploads their clusters to the GPU, and draws the meshes lit, relative to the camera, only when something changes, and tells the page each frame's statistics. The canvas's input orbits, pans and zooms the camera in the worker, and the page can frame the scene from where the camera looks or from a standard view. Until it follows a scene, it draws a test triangle. Natively, the test triangle and fixture meshes are drawn on WARP and checked against committed images, the meshes the same a million units from the origin, and from each standard view. Spike 2, the renderer's performance, comes next, in R2.8, after tetera2's v0.2.0 (T2.8).
