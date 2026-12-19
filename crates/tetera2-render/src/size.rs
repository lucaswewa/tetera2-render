//! The size a surface draws at.

/// A surface's size in device pixels, with the ratio of device pixels to CSS pixels it was measured
/// at. Drawn at this size, the image matches the screen's pixels one for one, so it stays sharp
/// at any display scale or zoom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// The width, in device pixels.
    pub width: u32,
    /// The height, in device pixels.
    pub height: u32,
    /// Device pixels per CSS pixel: 1.5 on a display scaled to 150 %, and more as a page is zoomed
    /// in.
    pub device_pixel_ratio: f64,
}

impl Size {
    /// The size a texture can have: at least a pixel a side, and at most `largest`, the device's
    /// largest 2D texture.
    pub fn clamped(self, largest: u32) -> Size {
        let largest = largest.max(1);
        Size {
            width: self.width.clamp(1, largest),
            height: self.height.clamp(1, largest),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> Size {
        Size {
            width,
            height,
            device_pixel_ratio: 2.0,
        }
    }

    #[test]
    fn a_size_that_fits_is_kept() {
        assert_eq!(size(1920, 1080).clamped(8192), size(1920, 1080));
    }

    /// A canvas that's hidden, or not yet laid out, measures nothing. A texture needs a pixel.
    #[test]
    fn an_empty_side_takes_a_pixel() {
        assert_eq!(size(0, 300).clamped(8192), size(1, 300));
        assert_eq!(size(300, 0).clamped(8192), size(300, 1));
    }

    #[test]
    fn a_side_larger_than_the_device_allows_is_cut_to_its_largest() {
        assert_eq!(size(20_000, 300).clamped(8192), size(8192, 300));
        assert_eq!(size(300, 20_000).clamped(8192), size(300, 8192));
    }
}
