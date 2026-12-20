//! The renderer's wasm entry, which the package's worker loads (tetera2's ADR-0001, decision 2): the
//! worker's side of the message API, the OffscreenCanvas it draws on with WebGPU, on demand, the
//! camera the canvas's input moves, its subscription to the core's scene (ADR-0002, decision 4),
//! and its chunk fetcher (decision 5).
//!
//! - `messages`, `lifecycle`, `controls`, `subscription` and `fetcher` are the worker's logic. They
//!   have no platform, so they build natively too, for their tests.
//! - `worker` is the message loop itself, with the world drawn and the animation frames, `gpu` the
//!   device, the canvas and the frame's statistics, and `socket` the subscription's and the
//!   fetcher's sockets, fetches and pauses. They build only for the wasm, which the gate's wasm32
//!   clippy checks, and the page's specs test.

// Natively, only their tests use them.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod controls;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod fetcher;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod lifecycle;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod messages;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod subscription;

#[cfg(target_arch = "wasm32")]
mod gpu;
#[cfg(target_arch = "wasm32")]
mod socket;
#[cfg(target_arch = "wasm32")]
mod worker;

use wasm_bindgen::prelude::wasm_bindgen;

/// The renderer's version, which the worker reports to the page in its `ready` message.
#[wasm_bindgen]
pub fn version() -> String {
    tetera2_render::VERSION.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The value of a `package.json`'s first `"version"` field. npm writes the package's own first,
    /// after its name.
    fn package_version(json: &str) -> Option<&str> {
        let (_, rest) = json.split_once("\"version\":")?;
        let (_, rest) = rest.split_once('"')?;
        let (version, _) = rest.split_once('"')?;
        Some(version)
    }

    /// One tag, `v<version>`, releases the crates and the package's tarball.
    #[test]
    fn the_package_has_the_crates_version() {
        let package = include_str!("../../../pkg/package.json");
        assert_eq!(package_version(package), Some(version().as_str()));
    }
}
