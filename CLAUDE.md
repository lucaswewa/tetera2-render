# Working on tetera2-render

`tetera2-render` is tetera2's renderer: Rust on wgpu with WGSL shaders, compiled to wasm and run in a Web Worker on an OffscreenCanvas, on WebGPU, and built natively for golden images on WARP. It also owns the data plane's client. It publishes the npm package `@tetera2/render` as a release tarball, and its crates by tag; [tetera2](https://github.com/lucaswewa/tetera2) uses its releases, pinned in its `web/package.json` ([ADR-0003](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0003-repositories-pins-and-deliverables.md)).

- **The architecture** is in tetera2's [`docs/architecture.md`](https://github.com/lucaswewa/tetera2/blob/main/docs/architecture.md), and its decisions in tetera2's [`docs/adr/`](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/README.md). Checked out side by side, they are in `..\tetera2\docs\`.
- **The plan,** this repository's phases, is tetera2's [`docs/plan/tetera2-render.md`](https://github.com/lucaswewa/tetera2/blob/main/docs/plan/tetera2-render.md), and [how phases work](https://github.com/lucaswewa/tetera2/blob/main/docs/plan/README.md#how-phases-work).
- **A decision that changes the architecture** gets an ADR first, in tetera2's template's format, with the status "Proposed" until the owner accepts it: in tetera2's `docs/adr/` when it spans the repositories, otherwise in this repository's `docs/adr/`.

## Delivering a change

- **One branch and one pull request per change.** The owner approves every pull request before it is merged.
  - Never merge without that approval.
  - Never push to `main`, and never create a tag, without the owner's word.
  - **A phase of the plan** is one such change: the branch `r2.3-short-name`, the title `R2.3: <title>`, its description as [how phases work](https://github.com/lucaswewa/tetera2/blob/main/docs/plan/README.md#how-phases-work) says.
- **A change across repositories lands bottom-up:** the protocol first, then the renderer, then tetera2's pins.
- **Nothing from a local checkout is committed:** no `[patch]` to a path in `Cargo.lock`, and no `file:` package in `pkg/package-lock.json`. The gate refuses both. A `[patch]` table in `C:\repos\.cargo\config.toml` works on two repositories at once, and stays out of every commit.

## Rules

- **Platforms.** Windows 11 on x86_64, natively; in the page, WebView2, Chrome and Edge (tetera2's ADR-0001, decision 7).
- **CI and releases run on the owner's machine,** not on GitHub (tetera2's [ADR-0006](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0006-local-ci-and-releases.md)). GitHub runs no workflow; don't add one.
- **Line endings.** The repository stores LF.
- **Unsafe code** is forbidden in the workspace (`unsafe_code = "forbid"`).
- **The crates** (README.md):
  - `tetera2-render` has no platform code, and builds for both targets;
  - `tetera2-render-web` is the only entry for the page, and `tetera2-render-native` the only native one;
  - the renderer never depends on the core (ADR-0003): the page's specs run against the core's release pinned in `pins.toml`, which `cargo xtask fetch` downloads and checks against the zip's SHA-256 there. A pull request that pins another release says so.
- **The package's interface is messages only** (tetera2's ADR-0001, decision 3). Their types are in `pkg/src/messages.ts`, and in Rust in `tetera2-render-web`'s `messages.rs`; a change to them is a change to tetera2's `viewport/`, its only user.
- **GPU memory is freed with `destroy()`:** a buffer or a texture the renderer is done with is destroyed, not only dropped, since on the web wgpu's drop leaves its memory to the browser's garbage collector (the GPU cache, `cache.rs`).
- **No absolute position reaches the GPU.** Transforms and the camera stay in `f64`, and the camera's position is taken from a transform before anything is cast to `f32` (`camera.rs`), so meshes far from the origin don't jitter. The golden image of meshes a million units from the origin checks it.
- **Frames are drawn on demand** (tetera2's ADR-0001, decision 2): what changes what's drawn says so to the lifecycle (`changed()` in `worker.rs`), which asks for an animation frame. Nothing draws in a loop, and the page's specs check that no frame comes while nothing changes.
- **The camera moves in the worker** (tetera2's ADR-0001): the package's canvas forwards its own input as messages, and `controls.rs` turns it into orbit, pan and zoom. The page never moves the camera itself, only asks with `fit()` or `view()`, and nothing about it goes to the core.
- **Tests:**
  - wait for a condition, never a fixed time;
  - give each test its own folder and port: port 0, or a temporary directory. A spec that follows a core starts its own (`pkg/e2e/core.ts`);
  - **golden images:** the renderer's output is drawn on WARP and compared with the images committed in `crates/tetera2-render-native/tests/goldens/`. A test that fails saves what it drew and the difference beside its golden image, which git ignores. A change to the output made on purpose is drawn again with `cargo xtask goldens`, and the images are looked at in the diff before they're committed.

## Dependencies

- **Licences** must be on deny.toml's list: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, CC0-1.0 or Unlicense. Anything else, MPL-2.0 included, needs the owner's decision, recorded under `exceptions` in deny.toml for the one crate that needs it.
- **Use versions at least two weeks old.**
  - npm, in `pkg/`: `npm install --before=<the date two weeks ago>`.
  - Cargo: `cargo update -p <crate> --precise <version>` back to the newest version old enough, for each crate that is newer.
  - An advisory that only a newer version fixes goes to the owner: wait, or take the newer version.
- **wasm-bindgen** is pinned exactly (`=`) in the workspace's `Cargo.toml`, because the package's build runs wasm-bindgen's CLI at the same version (README.md, Setting up), and the gate checks it. The two change together, in one pull request.
- **tetera2-protocol** is a git dependency by tag, added to `allow-git` in deny.toml.
- **Name each new dependency** in the pull request, with what it is for.

## Checks

tetera2's [ADR-0006](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0006-local-ci-and-releases.md). The two commands run the same checks:

- **Before each commit,** on the working tree; it stops at the first failure:

  ```powershell
  cargo xtask gate
  ```

  `--e2e` adds the page's specs, in Edge.

- **Before opening a pull request, and again on its last commit,** on a fresh clone of the commit, with a clean install of the package's tools and the page's specs:

  ```powershell
  cargo xtask ci
  ```

  It checks the commit, not the working tree, so commit first. Paste its `summary.md`, from `target/ci/runs/`, into the pull request's description. A pull request is merged only with a passing summary for its head commit.

## Releases

tetera2's ADR-0006.

- **A release's phase** is a pull request like any other. It moves the version in `Cargo.toml` and in `pkg/package.json`, with `npm version <version> --no-git-tag-version`: a test in `tetera2-render-web` holds them together. It gives `CHANGELOG.md` the version's section, dated.
- **Then, only with the owner's word, at each step:**

1. The owner tags the commit `v<version>`: the workspace's version in `Cargo.toml`, which `pkg/package.json` shares and `CHANGELOG.md` dates.
2. Build and check the release on a fresh clone of the tag:

   ```powershell
   cargo xtask release v0.1.0
   ```

   The package's tarball, `tetera2-render-0.1.0.tgz`, and `SHA256SUMS` go to `dist/v0.1.0/`, and its summary to `target/ci/runs/`.
3. The owner pushes the tag and makes the GitHub release from those files, with the summary as its notes. The crates need no asset: Cargo takes them by the tag.
