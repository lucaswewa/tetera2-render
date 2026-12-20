//! Golden images: the renderer's output, drawn on WARP, compared with the images committed in
//! `goldens/` within a tolerance, which `goldens/compare.rs` gives. They're of the test scene, and
//! of fixture meshes, which `goldens/fixtures.rs` makes, drawn by the mesh pass: framed from the
//! isometric view, as the page frames a scene until its camera is moved, and from each standard
//! view.
//!
//! - **An image that doesn't match** fails its test. What it drew and the difference are saved
//!   beside its golden image, as `<name>.actual.png` and `<name>.diff.png`, which git ignores.
//! - **To change an image on purpose,** draw them all again with `cargo xtask goldens`, then look
//!   at them in git's diff before committing them.

// Beside the images: a file of its own in `tests/` would be a test of its own.
#[path = "goldens/compare.rs"]
mod compare;
#[path = "goldens/fixtures.rs"]
mod fixtures;

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, ErrorKind};
use std::path::{Path, PathBuf};

use compare::{MARK, Mismatch, TOLERANCE, compare};
use fixtures::{STRAIGHT, about_x, about_z, placed};
use tetera2_render::{CLEAR, Cache, Camera, Drawn, Srgb, StandardView, TRIANGLE, Turntable, World};
use tetera2_render_native::{Image, Offscreen};

/// Set by `cargo xtask goldens`: the tests write their images instead of comparing them.
const WRITE: &str = "TETERA2_RENDER_WRITE_GOLDENS";

/// The test scene's size: wider than it is high, so that an image on its side can't match.
const WIDTH: u32 = 320;
const HEIGHT: u32 = 200;

fn draw_test_triangle() -> Image {
    let offscreen = Offscreen::warp().expect("WARP opens");
    offscreen
        .draw_test_triangle(WIDTH, HEIGHT)
        .expect("WARP draws the test triangle")
}

#[test]
fn the_test_triangle() {
    let image = draw_test_triangle();

    // What the page's specs read back from the screen: the triangle over the centre, and the
    // clear colour in the bottom corners.
    let centre = image.pixel(WIDTH / 2, HEIGHT / 2);
    assert!(shows(&centre, TRIANGLE), "the centre is {centre:?}");
    for (x, y) in [(2, HEIGHT - 3), (WIDTH - 3, HEIGHT - 3)] {
        let corner = image.pixel(x, y);
        assert!(shows(&corner, CLEAR), "({x}, {y}) is {corner:?}");
    }
    check("test-triangle", &image);
}

/// The comparison, broken on purpose: the triangle in another colour, as if its colour had
/// changed, fails, and the difference marks the triangle and nothing else.
#[test]
fn a_triangle_of_another_colour_fails_and_its_difference_marks_it() {
    let golden = draw_test_triangle();
    let mut image = golden.clone();
    // Each channel moved by half its range, so that the colour differs whatever the triangle's.
    let recoloured: Vec<bool> = image
        .rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .map(|pixel| {
            let triangle = shows(pixel, TRIANGLE);
            if triangle {
                pixel[..3].iter_mut().for_each(|c| *c ^= 0x80);
            }
            triangle
        })
        .collect();

    let Err(Mismatch::Pixels {
        count, difference, ..
    }) = compare(&golden, &image, TOLERANCE)
    else {
        panic!("a triangle of another colour doesn't match");
    };

    assert_eq!(count, recoloured.iter().filter(|&&r| r).count());
    let marks: Vec<bool> = difference
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| *pixel == MARK)
        .collect();
    assert!(
        marks == recoloured,
        "the difference marks exactly the triangle"
    );
}

/// The core's grey, which it gives the meshes it imports.
const GREY: [f64; 3] = [0.8, 0.8, 0.8];

/// `world` framed from `view`, in an image of the test scene's size.
fn framed(view: StandardView, world: &World) -> Camera {
    let aspect = f64::from(WIDTH) / f64::from(HEIGHT);
    Turntable::framing(view, world.bounds().as_ref(), aspect).camera()
}

/// Draws `world` from `camera`, in an image of the test scene's size.
fn draw(offscreen: &Offscreen, world: &World, cache: &Cache, camera: &Camera) -> (Image, Drawn) {
    offscreen
        .draw(world, cache, WIDTH, HEIGHT, camera)
        .expect("WARP draws the meshes")
}

#[test]
fn a_lit_cube() {
    let offscreen = Offscreen::warp().expect("WARP opens");
    let cube = fixtures::cube(1);
    let at_the_origin = placed([1.0; 3], STRAIGHT, [0.0; 3]);
    let (world, cache) = fixtures::world(offscreen.device(), &[(&cube, at_the_origin, GREY)]);

    let camera = framed(StandardView::Isometric, &world);
    let (image, drawn) = draw(&offscreen, &world, &cache, &camera);

    assert_eq!(drawn, Drawn { triangles: 12 });
    let centre = image.pixel(WIDTH / 2, HEIGHT / 2);
    assert!(!shows(&centre, CLEAR), "the cube is over the centre");
    for (x, y) in [(2, 2), (WIDTH - 3, HEIGHT - 3)] {
        let corner = image.pixel(x, y);
        assert!(shows(&corner, CLEAR), "({x}, {y}) is {corner:?}");
    }
    check("cube", &image);
}

/// Meshes that hide each other, and themselves, in part: a sphere; a torus through it, scaled
/// unevenly and turned; and a cube, mirrored, in front of them. All moved `away` from the origin.
fn meshes(away: [f64; 3]) -> (Image, Drawn) {
    let offscreen = Offscreen::warp().expect("WARP opens");
    let (sphere, torus, cube) = (fixtures::sphere(1), fixtures::torus(2), fixtures::cube(3));
    let at = |x: f64, y: f64, z: f64| [x + away[0], y + away[1], z + away[2]];
    let entities = [
        (
            &sphere,
            placed([1.0; 3], STRAIGHT, at(0.0, 0.0, 0.0)),
            [0.30, 0.55, 0.85],
        ),
        (
            &torus,
            placed([1.5, 1.5, 1.2], about_x(-35.0), at(0.0, 0.0, 0.0)),
            [0.90, 0.55, 0.20],
        ),
        (
            &cube,
            placed([-0.4, 0.4, 0.4], about_z(30.0), at(1.0, -1.2, 0.0)),
            [0.35, 0.75, 0.40],
        ),
    ];
    let (world, cache) = fixtures::world(offscreen.device(), &entities);
    let camera = framed(StandardView::Isometric, &world);
    draw(&offscreen, &world, &cache, &camera)
}

/// The plan's test of precision: the same meshes a million units from the origin, seen from as
/// close, match the golden image of those at the origin. Placed in `f32` before the camera's eye
/// was taken from them, their vertices would snap to sixteenths of a unit.
#[test]
fn meshes_in_depth_scaled_unevenly_and_mirrored_at_the_origin_and_a_million_units_from_it() {
    let (image, drawn) = meshes([0.0; 3]);
    let triangles = 2_208 + 2_304 + 12;
    assert_eq!(drawn, Drawn { triangles });
    check("meshes", &image);

    let (far, drawn) = meshes([1.0e6, -1.0e6, 1.0e6]);
    assert_eq!(drawn, Drawn { triangles });
    matches("meshes", "meshes-far-away", &far);
}

/// The plan's golden images of the standard views: a grey cube at the origin, and a sphere along
/// each axis, red along +x, green along +y and blue along +z. Each view shows them where CAD's
/// does: from the front, red is to the right and blue above, and green hidden; from the top, red
/// is to the right, and green above, and so on.
#[test]
fn the_standard_views() {
    let offscreen = Offscreen::warp().expect("WARP opens");
    let (cube, sphere) = (fixtures::cube(1), fixtures::sphere(2));
    let ball = |at: [f64; 3]| placed([0.35; 3], STRAIGHT, at);
    let entities = [
        (&cube, placed([0.5; 3], STRAIGHT, [0.0; 3]), GREY),
        (&sphere, ball([1.4, 0.0, 0.0]), [0.85, 0.25, 0.20]),
        (&sphere, ball([0.0, 1.4, 0.0]), [0.25, 0.70, 0.30]),
        (&sphere, ball([0.0, 0.0, 1.4]), [0.25, 0.45, 0.90]),
    ];
    let (world, cache) = fixtures::world(offscreen.device(), &entities);
    for view in StandardView::ALL {
        let (image, drawn) = draw(&offscreen, &world, &cache, &framed(view, &world));
        assert_eq!(
            drawn,
            Drawn {
                triangles: 12 + 3 * 2_208
            }
        );
        let name = format!("view-{view:?}").to_lowercase();
        check(&name, &image);
    }
}

/// Whether `pixel` shows `colour`, within the tolerance of a channel.
fn shows(pixel: &[u8], colour: Srgb) -> bool {
    pixel[..3]
        .iter()
        .zip(colour.0)
        .all(|(p, c)| p.abs_diff(c) <= TOLERANCE.channel)
}

/// Compares `image` with the golden image `name`, or writes it there for `cargo xtask goldens`.
/// When it doesn't match, it saves the image and the difference beside the golden one, and
/// fails.
fn check(name: &str, image: &Image) {
    if std::env::var_os(WRITE).is_some() {
        let golden = beside(name, "png");
        write(&golden, image);
        println!("wrote {}", golden.display());
        return;
    }
    matches(name, name, image);
}

/// Compares `image` with the golden image `name`, even for `cargo xtask goldens`: an image that
/// must match another test's, `drawn`. When it doesn't match, it saves the image and the
/// difference beside the golden one, by `drawn`, and fails.
fn matches(name: &str, drawn: &str, image: &Image) {
    let golden = beside(name, "png");
    let actual = beside(drawn, "actual.png");
    let diff = beside(drawn, "diff.png");
    // An earlier failure's are out of date, whatever happens now.
    for stale in [&actual, &diff] {
        match fs::remove_file(stale) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                panic!("{} can't be removed: {e}", stale.display())
            }
            _ => {}
        }
    }

    let expected = read(&golden).unwrap_or_else(|e| {
        panic!(
            "{name} has no golden image to compare with, {}: {e}. Draw it with `cargo xtask \
             goldens`.",
            golden.display()
        )
    });
    if let Err(mismatch) = compare(&expected, image, TOLERANCE) {
        write(&actual, image);
        let mut saved = format!("What it drew is in {}", actual.display());
        if let Mismatch::Pixels { difference, .. } = &mismatch {
            write(&diff, difference);
            saved += &format!(", and the difference in {}", diff.display());
        }
        panic!(
            "{drawn} doesn't match its golden image, {}: {mismatch}. {saved}. If the change is \
             meant, draw the golden images again with `cargo xtask goldens`.",
            golden.display()
        );
    }
}

/// The file `<name>.<suffix>` in `goldens/`.
fn beside(name: &str, suffix: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join(format!("{name}.{suffix}"))
}

fn write(path: &Path, image: &Image) {
    let file = File::create(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut encoder = png::Encoder::new(BufWriter::new(file), image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let written = encoder
        .write_header()
        .and_then(|mut writer| {
            writer.write_image_data(&image.rgba)?;
            writer.finish()
        })
        .map_err(|e| format!("{}: {e}", path.display()));
    written.unwrap_or_else(|e| panic!("{e}"));
}

fn read(path: &Path) -> Result<Image, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mut reader = png::Decoder::new(BufReader::new(file))
        .read_info()
        .map_err(|e| e.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or("the image is too large to read")?;
    let mut rgba = vec![0; size];
    let frame = reader.next_frame(&mut rgba).map_err(|e| e.to_string())?;
    if (frame.color_type, frame.bit_depth) != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return Err(format!(
            "it's {:?} at {:?}, not RGBA at eight bits a channel",
            frame.color_type, frame.bit_depth
        ));
    }
    rgba.truncate(frame.buffer_size());
    Ok(Image {
        width: frame.width,
        height: frame.height,
        rgba,
    })
}
