//! The renderer's wasm entry, which the package's worker loads (tetera2's ADR-0001, decision 2). It
//! will hold the worker's side of the message API, the OffscreenCanvas surface, the scene
//! subscription and the chunk fetcher. For now it only tells the worker the renderer's version.
//!
//! It builds natively too, so that the workspace's checks and tests cover it: there, wasm-bindgen's
//! exports are plain functions.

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
