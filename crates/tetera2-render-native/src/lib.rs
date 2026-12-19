//! The renderer, headless and native (tetera2's ADR-0001, decision 3). It will draw scenes offscreen
//! on wgpu's DX12 backend, with WARP as its adapter, for golden-image tests that need no GPU (R2.2);
//! later it is the escape hatch, the renderer in the core's process. For now it only has the
//! renderer's version.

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
