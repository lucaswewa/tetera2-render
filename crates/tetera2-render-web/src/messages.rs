//! The messages between the page and the worker, as Rust sees them. `pkg/src/messages.ts` has the
//! same messages for the page; `worker.rs` turns one into the other.

use tetera2_protocol::Version;
use tetera2_render::{Applied, Size, StandardView};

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
    /// Input on the canvas, which moves the camera.
    Input(Input),
    /// Frame the scene from where the camera looks: fit the sphere around it in view.
    Fit,
    /// Frame the scene from a standard view.
    View(StandardView),
    /// Stop drawing, and following the core, for good: the page terminates the worker once it's
    /// told.
    Stop,
}

/// Input on the canvas, as the page forwards it from the canvas's events. Its positions are in CSS
/// pixels from the canvas's top left corner.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A pointer went down: a mouse's button was pressed, or a pen or a finger touched.
    Down {
        /// The pointer's id, as the browser numbers pointers.
        pointer: i64,
        /// Its button, as the DOM numbers them: 0 the main, 1 the middle, 2 the secondary.
        button: i64,
        /// Whether shift was held.
        shift: bool,
        /// Where.
        at: [f64; 2],
    },
    /// A pointer that's down moved.
    Move {
        /// Its id.
        pointer: i64,
        /// Where to.
        at: [f64; 2],
    },
    /// A pointer that was down went up, or the browser took it.
    Up {
        /// Its id.
        pointer: i64,
    },
    /// A double-click.
    DoubleClick,
    /// The wheel turned.
    Wheel {
        /// How far, in CSS pixels: more than 0 to scroll down, towards the user.
        delta: f64,
        /// Where the pointer is.
        at: [f64; 2],
    },
    /// A key was pressed.
    Key {
        /// Its name, as the DOM's `key` has it: `ArrowLeft`, `+` or `-`, say.
        key: String,
        /// Whether shift was held.
        shift: bool,
    },
}

/// The standard view the page names `name`: `front`, `back`, `left`, `right`, `top`, `bottom` or
/// `isometric`.
pub fn view_from_page(name: &str) -> Option<StandardView> {
    let view = match name {
        "front" => StandardView::Front,
        "back" => StandardView::Back,
        "left" => StandardView::Left,
        "right" => StandardView::Right,
        "top" => StandardView::Top,
        "bottom" => StandardView::Bottom,
        "isometric" => StandardView::Isometric,
        _ => return None,
    };
    Some(view)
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
    /// Where the camera is: with the first frame, and with each frame after it moved.
    Camera(CameraState),
}

/// Where the camera is, and how it looks, in the scene's coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraState {
    /// Where its eye is.
    pub eye: [f64; 3],
    /// The point it looks at and turns about: its view's centre.
    pub target: [f64; 3],
    /// Its up, of length 1, at right angles to the way it looks.
    pub up: [f64; 3],
    /// Its vertical field of view, in degrees.
    pub field_of_view: f64,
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
    fn each_standard_view_has_the_name_the_page_gives_it() {
        let names = [
            "front",
            "back",
            "left",
            "right",
            "top",
            "bottom",
            "isometric",
        ];
        let views: Vec<_> = names.iter().map(|&name| view_from_page(name)).collect();
        assert_eq!(views, StandardView::ALL.map(Some));
        assert_eq!(view_from_page("Front"), None);
    }

    #[test]
    fn a_ratio_must_be_more_than_nothing() {
        for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            let error = size_from_page(600.0, 400.0, bad).unwrap_err();
            assert!(error.contains("device pixel ratio"), "{error}");
        }
    }
}
