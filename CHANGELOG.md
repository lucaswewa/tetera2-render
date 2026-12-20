# Changelog

All notable changes to tetera2-render are recorded here, in the format of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). The crates and the package, `@tetera2/render`, share one version, which follows [Semantic Versioning](https://semver.org/): while it's 0.x, a new minor may break, and a patch doesn't.

## [Unreleased]

## [0.1.0] - 2026-12-20

The first release, milestone 2's renderer. In a Web Worker of its own, it draws with WebGPU on its canvas. It follows a core's scene and fetches its meshes' chunks itself, draws the meshes lit, only when something changes, and turns the canvas's input into orbit, pan and zoom. It speaks tetera2-protocol 0.1, from the protocol's release 0.1.1, and its specs run against tetera2-core 0.2.0, as `pins.toml` pins it. It runs on Windows 11 on x86_64 only, as tetera2 does; its specs run in Edge.

- **The package** is the release's tarball, `tetera2-render-0.1.0.tgz`, which `SHA256SUMS` lists: ES modules with their types, the worker's script and the wasm. In tetera2, only `viewport/` uses it.
- **The crates** are git dependencies on the tag `v0.1.0`: `tetera2-render`, the renderer with no platform code; `tetera2-render-web`, the wasm entry; and `tetera2-render-native`, a headless build on WARP.

### Added

- **`startRenderer(container, events)`** fills the container with a canvas of its own, at the container's size in device pixels, and starts the worker, which draws on it with WebGPU through an OffscreenCanvas.
  - It resolves once the worker draws. It rejects, with the worker stopped and the canvas removed, when the worker's script or its wasm can't be loaded, or the GPU can't be opened.
  - After a lost device, the renderer starts again by itself, on a fresh canvas.
  - `stop()` stops drawing and following the core, gives up the GPU device, and removes the canvas.
- **Its interface is messages only,** typed as `ToRenderer` and `FromRenderer` in its `.d.ts` ([ADR-0001](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0001-three-tiers-and-the-renderer-in-the-page.md), decision 3). `startRenderer`'s events are the worker's messages: `started`, `frame`, `deviceLost`, `error`, `connecting`, `following`, `scene`, `connectionLost`, `chunks` and `camera`.
- **Following a core's scene,** with `connect(core)`, on a WebSocket of its own ([ADR-0002](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0002-the-control-and-data-planes.md), decision 4): a snapshot, then each change once, in the version order.
  - A lost socket subscribes again after a pause, a quarter of a second doubling up to five, from the last version applied. A scene further behind than the core retains is rebuilt from a snapshot.
  - `scene` tells the page what each snapshot or batch of changes did: the entities added, removed and changed.
- **The meshes' chunks,** fetched on the core's data socket, `/content/socket` (decision 5): each mesh entity's mesh frame, then its clusters, the coarsest level's first.
  - A chunk is asked for once, however many entities share it. A cluster is uploaded once, to GPU buffers kept by its content hash, until no entity needs it.
  - A request no longer needed is cancelled, and its answer is never decoded, even when it crossed the cancellation.
  - `chunks` gives the fetcher's statistics: the chunks requested, received, cancelled and cached, the requests in flight, the clusters on the GPU, and whether the socket is open.
- **Meshes, drawn lit** by a light at the camera, each in its material's colour. Of each mesh, one level is drawn: the finest whose clusters are all on the GPU, or until one is, the coarsest. Until the worker follows a scene, it draws a test triangle.
  - **Positions are relative to the camera,** worked out in `f64` before the cast to `f32`: a mesh a million units from the origin is drawn as precisely as one at it.
  - **Depth is in reversed Z,** in a 32-bit float buffer, with no far plane.
  - **A frame is drawn only when something changes** (ADR-0001, decision 2): the scene, the clusters on the GPU, the camera, or the canvas's size. `frame` gives each frame's size, its time, the triangles drawn, and the bytes on the GPU.
- **The camera,** which the canvas's own input moves in the worker (ADR-0001, decision 3), on a turntable about the scene's up, +z:
  - a drag orbits; a drag with the middle or the secondary button, or with shift held, pans; the wheel zooms about the point under the pointer; a double-click frames the scene from where the camera looks;
  - once the canvas has the focus, the arrows orbit by 15°, with shift they pan, and `+` and `-` zoom;
  - `fit()` frames the scene from where the camera looks, and `view()` from a standard view: the front, the back, the left, the right, the top, the bottom or the isometric view;
  - until it's first moved, the camera frames the scene from the isometric view as the scene loads. `camera` tells the page where it is.
- **The native build,** `tetera2-render-native`, draws offscreen on WARP, Windows' software GPU. Its golden images are of the test triangle, of meshes at the origin and a million units from it, and of the standard views.

### Known limits

- **Meshes only, and opaque:** other kinds of entity aren't drawn, and a material's opacity waits for order-independent transparency (R3.7).
- **Every mesh entity is drawn:** there's no visibility yet, as the protocol carries none.
- **The level of a mesh drawn** is the finest on the GPU, not the one its size on screen asks for.
- **No picking or selection** until milestone 3.
- **The page can't set the camera,** only ask for a fit or a standard view. The wheel zooms about the point under the pointer on the plane through the target, not about the surface under it.
- **One drag at a time:** no pinch, and no gesture of two fingers.
- **The bytes on the GPU** that `frame` gives are the renderer's own: its clusters, its depth buffer and its pass's buffers. The canvas's textures are the browser's, and aren't counted.

[Unreleased]: https://github.com/lucaswewa/tetera2-render/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/lucaswewa/tetera2-render/releases/tag/v0.1.0
