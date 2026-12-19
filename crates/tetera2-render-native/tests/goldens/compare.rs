//! An image compared with its golden one, and the tolerance the comparison allows.

use std::fmt;

use tetera2_render_native::Image;

/// How far an image may be from its golden one and still match it.
///
/// WARP draws the same image every time on one version of Windows, so today nothing differs at
/// all. The tolerance is for another version of WARP, which may round a colour differently or
/// put a pixel on the other side of an edge, and for later scenes, which blend and filter. It's
/// tight enough that a change anyone would see fails: a channel off by more than 2 of 255, in
/// more than one pixel in a thousand.
pub const TOLERANCE: Tolerance = Tolerance {
    channel: 2,
    pixels: 0.001,
};

/// How far an image may be from its golden one.
#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    /// The most that a channel of a pixel may differ by, of 255.
    pub channel: u8,
    /// The share of the pixels that may differ by more, from 0 to 1.
    pub pixels: f64,
}

/// In a difference image, a pixel that differs by more than the tolerance: magenta.
pub const MARK: [u8; 4] = [255, 0, 255, 255];

/// How an image fails to match its golden one.
#[derive(Debug)]
pub enum Mismatch {
    /// The sizes differ, so nothing else is compared.
    Size {
        /// The golden image's width and height.
        expected: (u32, u32),
        /// The image's.
        actual: (u32, u32),
    },
    /// More pixels differ than the tolerance allows.
    Pixels {
        /// The pixels with a channel that differs by more than the tolerance's.
        count: usize,
        /// How many may.
        allowed: usize,
        /// The largest difference in any channel of any pixel, of 255.
        largest: u8,
        /// The golden image, dimmed, with each pixel that differs in [`MARK`].
        difference: Image,
    },
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mismatch::Size { expected, actual } => write!(
                f,
                "it's {} × {} pixels, and its golden image {} × {}",
                actual.0, actual.1, expected.0, expected.1
            ),
            Mismatch::Pixels {
                count,
                allowed,
                largest,
                ..
            } => write!(
                f,
                "{count} pixels differ by more than {} of 255, where {allowed} may, by up to \
                 {largest}",
                TOLERANCE.channel
            ),
        }
    }
}

/// Compares `actual` with its golden image, `expected`, within `tolerance`.
pub fn compare(expected: &Image, actual: &Image, tolerance: Tolerance) -> Result<(), Mismatch> {
    if (expected.width, expected.height) != (actual.width, actual.height) {
        return Err(Mismatch::Size {
            expected: (expected.width, expected.height),
            actual: (actual.width, actual.height),
        });
    }
    let (goldens, pixels) = (
        expected.rgba.as_chunks::<4>().0,
        actual.rgba.as_chunks::<4>().0,
    );
    // Rounded down, so that a tolerance of a pixel in a thousand allows none in a smaller image.
    let allowed = (goldens.len() as f64 * tolerance.pixels) as usize;
    let mut count = 0;
    let mut largest = 0;
    let mut difference = Vec::with_capacity(expected.rgba.len());
    for (golden, pixel) in goldens.iter().zip(pixels) {
        let worst = (0..4)
            .map(|c| golden[c].abs_diff(pixel[c]))
            .max()
            .unwrap_or(0);
        largest = largest.max(worst);
        if worst > tolerance.channel {
            count += 1;
            difference.extend_from_slice(&MARK);
        } else {
            // Dimmed to a third, so that the scene shows, but no mark could be taken for it.
            difference.extend(golden[..3].iter().map(|c| c / 3));
            difference.push(255);
        }
    }
    if count <= allowed {
        return Ok(());
    }
    Err(Mismatch::Pixels {
        count,
        allowed,
        largest,
        difference: Image {
            width: expected.width,
            height: expected.height,
            rgba: difference,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of one colour.
    fn plain(width: u32, height: u32, colour: [u8; 4]) -> Image {
        Image {
            width,
            height,
            rgba: colour.repeat((width * height) as usize),
        }
    }

    /// Sets the pixel at index `at`, counted along the rows.
    fn set(image: &mut Image, at: usize, colour: [u8; 4]) {
        image.rgba[at * 4..at * 4 + 4].copy_from_slice(&colour);
    }

    const GREY: [u8; 4] = [100, 100, 100, 255];

    /// Only the channel's tolerance: no pixel may differ by more.
    const CHANNEL_ONLY: Tolerance = Tolerance {
        channel: 2,
        pixels: 0.0,
    };

    #[test]
    fn an_image_matches_itself() {
        let image = plain(40, 25, GREY);
        assert!(compare(&image, &image, TOLERANCE).is_ok());
    }

    #[test]
    fn a_channel_may_differ_by_the_tolerance_and_no_more() {
        let golden = plain(40, 25, GREY);
        let mut image = golden.clone();

        set(&mut image, 7, [102, 98, 100, 255]);
        assert!(compare(&golden, &image, CHANNEL_ONLY).is_ok());

        set(&mut image, 7, [103, 100, 100, 255]);
        let Err(Mismatch::Pixels { count, largest, .. }) = compare(&golden, &image, CHANNEL_ONLY)
        else {
            panic!("a channel off by 3 doesn't match");
        };
        assert_eq!((count, largest), (1, 3));
    }

    /// A thousand pixels, of which the tolerance allows one to differ.
    #[test]
    fn as_many_pixels_may_differ_as_the_tolerance_allows_and_no_more() {
        let golden = plain(40, 25, GREY);
        let mut image = golden.clone();

        set(&mut image, 0, [0, 0, 0, 255]);
        assert!(compare(&golden, &image, TOLERANCE).is_ok());

        set(&mut image, 999, [0, 0, 0, 255]);
        let Err(Mismatch::Pixels { count, allowed, .. }) = compare(&golden, &image, TOLERANCE)
        else {
            panic!("two pixels in a thousand don't match");
        };
        assert_eq!((count, allowed), (2, 1));
    }

    #[test]
    fn an_image_on_its_side_never_matches() {
        let golden = plain(40, 25, GREY);
        let image = plain(25, 40, GREY);

        let Err(Mismatch::Size { expected, actual }) = compare(&golden, &image, TOLERANCE) else {
            panic!("the sizes differ");
        };
        assert_eq!((expected, actual), ((40, 25), (25, 40)));
    }

    #[test]
    fn the_difference_marks_each_pixel_that_differs_on_the_golden_image_dimmed() {
        let golden = plain(4, 2, GREY);
        let mut image = golden.clone();
        set(&mut image, 1, [0, 0, 0, 255]);
        set(&mut image, 6, [100, 100, 255, 255]);

        let Err(Mismatch::Pixels { difference, .. }) = compare(&golden, &image, CHANNEL_ONLY)
        else {
            panic!("two pixels differ");
        };

        let dimmed = [33, 33, 33, 255];
        let expected = [dimmed, MARK, dimmed, dimmed, dimmed, dimmed, MARK, dimmed].concat();
        assert_eq!(difference.rgba, expected);
        assert_eq!((difference.width, difference.height), (4, 2));
    }
}
