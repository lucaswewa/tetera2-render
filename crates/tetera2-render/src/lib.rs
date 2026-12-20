//! tetera2's renderer: the scene, the GPU resources cached by content hash, and the passes that
//! draw them, on wgpu (tetera2's ADR-0001). It has no platform code, so it builds for the page and
//! natively: `tetera2-render-web` runs it in a Web Worker on WebGPU, and `tetera2-render-native`
//! headless on WARP.
//!
//! So far it draws a test scene, a clear and a triangle, on any view the platform gives it. It keeps
//! the core's scene, which the worker follows ([`Scene`]), and the clusters of its meshes on the
//! GPU, by their content hashes ([`Cache`]), without drawing them yet.

mod cache;
mod scene;
mod size;
mod triangle;

pub use cache::{Cache, ClusterBuffers};
pub use scene::{Applied, Disagreement, Scene};
pub use size::Size;
pub use triangle::{CLEAR, Srgb, TRIANGLE, TestTriangle};

/// The renderer's version: the workspace's, which every crate and the package share, and which the
/// release's tag names, `v<version>`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_the_workspaces() {
        let manifest = include_str!("../../../Cargo.toml");
        let (_, table) = manifest
            .split_once("[workspace.package]")
            .expect("the workspace's manifest has a [workspace.package] table");
        let version = table
            .lines()
            .find_map(|line| line.strip_prefix("version = "))
            .expect("[workspace.package] has a version");
        assert_eq!(version.trim_matches('"'), VERSION);
    }
}
