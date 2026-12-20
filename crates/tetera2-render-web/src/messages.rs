//! The messages between the page and the worker, as Rust sees them. `pkg/src/messages.ts` has the
//! same messages for the page; `worker.rs` turns one into the other.

use tetera2_protocol::Version;
use tetera2_render::{Applied, Size};

use crate::fetcher::Statistics;
use crate::subscription::Core;

/// A message from the page. `C` is the canvas: an `OffscreenCanvas` in the worker, and anything
/// in the tests.
#[derive(Debug)]
pub enum ToRenderer<C> {
    /// Draw on this canvas, which the page has just created, at its size: the first canvas, or a
    /// fresh one after a lost device.
    Start {
        /// The canvas, its control transferred to the worker.
        canvas: C,
        /// Its size.
        size: Size,
    },
    /// The canvas has a new size, or a new device pixel ratio.
    Resize(Size),
    /// Follow this core's scene, from a snapshot: the first core, or another in place of the last.
    Connect(Core),
    /// Stop drawing, and following the core, for good: the page terminates the worker once it's
    /// told.
    Stop,
}

/// A message to the page.
#[derive(Debug, PartialEq)]
pub enum FromRenderer {
    /// The wasm is loaded, and the worker waits for a canvas.
    Ready {
        /// The renderer's version.
        version: String,
    },
    /// The worker has a device and draws on the canvas.
    Started,
    /// The GPU has finished a frame. Frames are drawn on demand: none comes while nothing changes.
    Frame(FrameStatistics),
    /// The GPU device was lost. Nothing draws until the page starts the worker again on a fresh
    /// canvas: after the browser's GPU process restarts, the old one never shows a frame again.
    DeviceLost {
        /// The browser's reason.
        message: String,
    },
    /// Something failed. After a failed start, nothing draws until the next start; after the core
    /// refused the subscription, nothing is followed until the next connect.
    Error {
        /// What failed.
        message: String,
    },
    /// Drawing has stopped, and the device is given up.
    Stopped,
    /// The worker opens a socket to the core, and subscribes to its scene since this version:
    /// `None` for a snapshot.
    Connecting {
        /// The last version applied, if the subscription resumes from it.
        since: Option<Version>,
    },
    /// The core's first answer to a subscription is applied: a snapshot, or the changes since the
    /// last version applied. Changes then come as they're made.
    Following {
        /// The scene's version.
        version: Version,
        /// Whether a snapshot rebuilt the scene, rather than the subscription resuming.
        snapshot: bool,
    },
    /// The scene changed, or only its version: what a snapshot or a batch of changes did, in all.
    Scene {
        /// Its version.
        version: Version,
        /// How many entities it has.
        entities: usize,
        /// What changed.
        applied: Applied,
    },
    /// The socket to the core was lost: the worker subscribes again after a pause, since the last
    /// version applied.
    ConnectionLost {
        /// Why, for people.
        message: String,
    },
    /// The chunk fetcher's statistics have changed.
    Chunks(Statistics),
}

/// What a frame drew, and what it took.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameStatistics {
    /// Its width, in device pixels.
    pub width: u32,
    /// Its height, in device pixels.
    pub height: u32,
    /// Its time in milliseconds, from the start of its draw until the GPU had finished it.
    pub time: f64,
    /// The triangles it drew.
    pub triangles: u64,
    /// The bytes the renderer has on the GPU: its clusters, its depth buffer and its pass's
    /// buffers.
    pub bytes: u64,
}

/// A size from the page, whose numbers are JavaScript's: any number at all. Its pixels are
/// rounded, as the page measures whole ones.
pub fn size_from_page(width: f64, height: f64, device_pixel_ratio: f64) -> Result<Size, String> {
    let pixels = |side: &str, value: f64| {
        if value.is_finite() && (0.0..=f64::from(u32::MAX)).contains(&value) {
            // In range, so the cast is exact once rounded.
            Ok(value.round() as u32)
        } else {
            Err(format!(
                "The canvas's {side} isn't a number of pixels: {value}"
            ))
        }
    };
    if !(device_pixel_ratio.is_finite() && device_pixel_ratio > 0.0) {
        return Err(format!(
            "The canvas's device pixel ratio isn't a ratio: {device_pixel_ratio}"
        ));
    }
    Ok(Size {
        width: pixels("width", width)?,
        height: pixels("height", height)?,
        device_pixel_ratio,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_from_the_page_is_its_pixels_and_its_ratio() {
        let size = size_from_page(600.0, 400.0, 2.0).unwrap();
        assert_eq!(
            size,
            Size {
                width: 600,
                height: 400,
                device_pixel_ratio: 2.0
            }
        );
    }

    #[test]
    fn a_fraction_of_a_pixel_is_rounded() {
        let size = size_from_page(600.4, 399.5, 1.25).unwrap();
        assert_eq!((size.width, size.height), (600, 400));
    }

    #[test]
    fn numbers_that_are_not_pixels_are_refused() {
        for bad in [f64::NAN, f64::INFINITY, -1.0, 1e12] {
            let error = size_from_page(bad, 400.0, 1.0).unwrap_err();
            assert!(error.starts_with("The canvas's width"), "{error}");
            let error = size_from_page(600.0, bad, 1.0).unwrap_err();
            assert!(error.starts_with("The canvas's height"), "{error}");
        }
    }

    #[test]
    fn a_ratio_must_be_more_than_nothing() {
        for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            let error = size_from_page(600.0, 400.0, bad).unwrap_err();
            assert!(error.contains("device pixel ratio"), "{error}");
        }
    }
}
