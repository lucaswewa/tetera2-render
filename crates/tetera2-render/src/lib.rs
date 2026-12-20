//! tetera2's renderer: the scene, the GPU resources cached by content hash, and the passes that
//! draw them, on wgpu (tetera2's ADR-0001). It has no platform code, so it builds for the page and
//! natively: `tetera2-render-web` runs it in a Web Worker on WebGPU, and `tetera2-render-native`
//! headless on WARP.
//!
//! - **The scene** the worker follows, the core's ([`Scene`]), and the meshes it draws of it
//!   ([`World`]).
//! - **The clusters of its meshes on the GPU,** by their content hashes ([`Cache`]).
//! - **The mesh pass** ([`MeshPass`]): the meshes lit, placed relative to the camera, with depth
//!   in reversed Z ([`Camera`]).
//! - **The camera's turntable** ([`Turntable`]), which orbits, pans and zooms, and frames the
//!   scene from where it looks or from a standard view ([`StandardView`]).
//! - **The test scene,** a clear and a triangle ([`TestTriangle`]), until a scene is followed.

mod cache;
mod camera;
mod mesh;
mod scene;
mod size;
mod triangle;
mod world;

pub use cache::{Cache, ClusterBuffers};
pub use camera::{Bounds, Camera, FIELD_OF_VIEW, Relative, StandardView, Turntable};
pub use mesh::{DEPTH, Depth, Drawn, MeshPass};
pub use scene::{Applied, Disagreement, Scene};
pub use size::Size;
pub use triangle::{CLEAR, Srgb, TRIANGLE, TestTriangle};
pub use world::{Placed, World, level, mesh_frame};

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
