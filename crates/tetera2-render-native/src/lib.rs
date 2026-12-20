//! The renderer, headless and native (tetera2's ADR-0001, decision 3). It draws offscreen on wgpu's
//! DX12 backend, with WARP, Windows' software GPU, as its adapter, and reads the image back. The
//! golden-image tests, in `tests/goldens.rs`, check the renderer's output with it, with no GPU:
//! the test scene, and fixture meshes drawn by the mesh pass as the page draws them. Later it is
//! the escape hatch, the renderer in the core's process.

mod offscreen;

pub use offscreen::{Image, Offscreen};

/// The renderer's version, which this build reports.
pub use tetera2_render::VERSION;

#[cfg(test)]
mod tests {
    use super::*;

    /// One tag releases the renderer and its native build, so they have one version.
    #[test]
    fn the_version_is_the_renderers() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
    }
}
