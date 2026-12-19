# tetera2-render

The renderer of [tetera2](https://github.com/lucaswewa/tetera2), an experiment in architecture for scientific software with CAD-style interaction. It is Rust on wgpu with WGSL shaders, compiled to WebAssembly and run in a Web Worker on an OffscreenCanvas, drawing with WebGPU in the page. It also builds natively, for golden images on WARP, Windows' software GPU. And it owns the data plane's client: it subscribes to the core's scene and fetches the chunks itself.

It publishes the npm package `@tetera2/render` as a release tarball, which tetera2's `viewport/` uses, and its crates by tag, for native use. It depends on tetera2-protocol and never on the core ([ADR-0003](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0003-repositories-pins-and-deliverables.md)). The architecture, its decisions and this repository's plan are in tetera2's [`docs/`](https://github.com/lucaswewa/tetera2/tree/main/docs).

## The crates and the package

Each part exists from R0.1, and starts its real work in the phase of [the plan](https://github.com/lucaswewa/tetera2/blob/main/docs/plan/tetera2-render.md) named beside it.

| Part | Holds | Draws from |
|---|---|---|
| `tetera2-render` | the renderer: the scene, the GPU resources cached by content hash, the passes. No platform code | R2.1 |
| `tetera2-render-web` | the wasm entry: the worker, the OffscreenCanvas surface, the scene subscription and the chunk fetcher | R2.1 |
| `tetera2-render-native` | a headless build, for golden images on WARP; later the escape hatch, in the core's process | R2.2 |
| `pkg/`, `@tetera2/render` | the package: the wasm and wasm-bindgen's module for it, the worker's script, the glue the page calls, and their `.d.ts` | R2.1 |

**The package's interface is messages only** (tetera2's [ADR-0001](https://github.com/lucaswewa/tetera2/blob/main/docs/adr/0001-three-tiers-and-the-renderer-in-the-page.md), decision 3), typed in `pkg/src/messages.ts`. So far `startRenderer()` starts the worker, which loads the wasm and answers `ready` with the renderer's version, or `error`. The messages that start, resize and stop the renderer come in R2.1.

## What's here

```
crates/tetera2-render/         the renderer, with no platform code
crates/tetera2-render-web/     the wasm entry, which the package's worker loads
crates/tetera2-render-native/  the headless native build
pkg/                           the npm package, @tetera2/render: its glue and worker in src/, built into dist/
deny.toml                      cargo-deny's checks: the licences allowed, advisories, the sources of crates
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

4. **wasm-bindgen's CLI,** at the version of the `wasm-bindgen` crate in `Cargo.toml`. It refuses a wasm built with any other:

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

## Working on it

| | |
|---|---|
| `cargo build -p tetera2-render-web --target wasm32-unknown-unknown` | the wasm |
| `cd pkg; npm run build` | the package, into `pkg/dist/`: the wasm in release, wasm-bindgen's module for it, and the glue and worker compiled |
| `cd pkg; npm run lint` | ESLint and Prettier, tetera2's rules |
| `cd pkg; npm run typecheck` | TypeScript, after a build, which writes wasm-bindgen's `.d.ts` |
| `cargo test --workspace` | the tests |
| `npm install ..\tetera2-render\pkg` | in tetera2's `web/`: the package from this checkout, built first, for a while (ADR-0003, decision 9). It is never committed |

CLAUDE.md lists the checks to run before each commit.

## Status

A scaffold: the workspace and its rules, and the package's skeleton (R0.1). The worker loads the wasm and reports the renderer's version; nothing is drawn yet. Local CI and releases come next, in R0.2, then the worker draws in R2.1.
