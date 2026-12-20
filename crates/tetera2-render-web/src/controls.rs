//! The camera, and the input that moves it (tetera2's plan, R2.6): the pointer, the wheel and the
//! keys on the canvas, which the page forwards, turned into orbit, pan and zoom on a turntable
//! about the scene's up; and the camera's commands, fit and the standard views.
//!
//! - **Until it's first moved, the camera frames the scene** from the isometric view, as the scene
//!   changes, so that a scene is framed as it loads. Then it stays where it was put: a change to
//!   the scene doesn't move it, and a double-click frames the scene again, from where it looks.
//! - **A drag with the main button orbits:** across, about +z through the camera's target, and up
//!   or down, lowering or raising the camera, half a degree a CSS pixel. The scene turns the way
//!   the pointer goes.
//! - **A drag with the middle or the secondary button, or with shift held, pans:** the point under
//!   the pointer, on the plane through the target that faces the camera, follows it.
//! - **The wheel zooms about the point under the pointer,** which stays under it: by a factor of e
//!   for each 500 CSS pixels it scrolls, about 1.22 a notch. The camera comes no nearer than a
//!   millionth of the distance that fits the scene, and goes no farther than a thousand times it.
//! - **The keys:** the arrows orbit by 15°, as a drag that way does; with shift held, they pan by
//!   a tenth of the view's height; `+` and `=` zoom in by 1.25, about the view's centre, and `-`
//!   out.
//! - **One drag at a time,** by the pointer that started it: another pointer's input is ignored
//!   until it ends.

use tetera2_render::{Bounds, Camera, FIELD_OF_VIEW, Size, StandardView, Turntable};

use crate::messages::{CameraState, Input};

/// A drag's orbit, in radians a CSS pixel: half a degree.
const ORBIT: f64 = 0.5_f64.to_radians();

/// An arrow key's orbit: 15°.
const STEP: f64 = 15.0_f64.to_radians();

/// The wheel's zoom, as the logarithm of its factor for each CSS pixel it scrolls.
const WHEEL: f64 = 1.0 / 500.0;

/// Shift and an arrow key pan by this share of the view's height.
const NUDGE: f64 = 0.1;

/// The zoom of `+` and `-`.
const ZOOM: f64 = 1.25;

/// The nearest the camera zooms, and the farthest, as shares of the distance that fits the scene.
const NEAREST: f64 = 1e-6;
const FARTHEST: f64 = 1e3;

/// The camera, and the drag that's moving it, if one is.
#[derive(Debug, Default)]
pub struct Controls {
    /// The camera, once it has been moved: until then, the scene's framing.
    turntable: Option<Turntable>,
    drag: Option<Drag>,
    /// The camera last drawn from.
    drawn: Option<Turntable>,
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    pointer: i64,
    /// Whether it pans, rather than orbits.
    pans: bool,
    /// Where its pointer was last.
    at: [f64; 2],
}

/// The canvas's size in CSS pixels: at least a device pixel a side, as it's drawn.
#[derive(Debug, Clone, Copy)]
struct View {
    width: f64,
    height: f64,
}

impl View {
    fn of(size: Size) -> View {
        let size = size.clamped(u32::MAX);
        let ratio = size.device_pixel_ratio;
        View {
            width: f64::from(size.width) / ratio,
            height: f64::from(size.height) / ratio,
        }
    }

    fn aspect(self) -> f64 {
        self.width / self.height
    }

    /// `at`, in CSS pixels from the top left corner, from −1 at the view's left and bottom to 1
    /// at its right and top.
    fn normalised(self, at: [f64; 2]) -> (f64, f64) {
        (
            2.0 * at[0] / self.width - 1.0,
            1.0 - 2.0 * at[1] / self.height,
        )
    }
}

impl Controls {
    /// The camera to draw from at `size`, with the scene's meshes in `bounds`; and where it is, if
    /// the page hasn't been told: for the first frame, and after it moved.
    pub fn camera(&mut self, bounds: Option<&Bounds>, size: Size) -> (Camera, Option<CameraState>) {
        let turntable = self.now(bounds, View::of(size));
        let moved = self.drawn.replace(turntable) != Some(turntable);
        (turntable.camera(), moved.then(|| state(&turntable)))
    }

    /// Input on the canvas at `size`, with the scene's meshes in `bounds`: whether the camera
    /// moved.
    pub fn input(&mut self, input: &Input, bounds: Option<&Bounds>, size: Size) -> bool {
        let view = View::of(size);
        match *input {
            Input::Down {
                pointer,
                button,
                shift,
                at,
            } => {
                // The same pointer down again went up unseen: its drag ends with this one's start.
                if self.drag.is_some_and(|drag| drag.pointer != pointer) {
                    return false;
                }
                let pans = match button {
                    0 => Some(shift),
                    1 | 2 => Some(true),
                    _ => None,
                };
                self.drag = pans.map(|pans| Drag { pointer, pans, at });
                false
            }
            Input::Move { pointer, at } => {
                let Some(drag) = self.drag.as_mut().filter(|drag| drag.pointer == pointer) else {
                    return false;
                };
                let (x, y) = (at[0] - drag.at[0], at[1] - drag.at[1]);
                drag.at = at;
                if drag.pans {
                    self.pan(x, y, bounds, view)
                } else {
                    self.orbit(-x * ORBIT, y * ORBIT, bounds, view)
                }
            }
            Input::Up { pointer } => {
                if self.drag.is_some_and(|drag| drag.pointer == pointer) {
                    self.drag = None;
                }
                false
            }
            Input::DoubleClick => self.fit(bounds, size),
            Input::Wheel { delta, at } => {
                let (x, y) = view.normalised(at);
                self.zoom((delta * WHEEL).exp(), x, y, bounds, view)
            }
            Input::Key { ref key, shift } => self.key(key, shift, bounds, view),
        }
    }

    /// Frames the scene's meshes, in `bounds`, from where the camera looks: whether it moved.
    pub fn fit(&mut self, bounds: Option<&Bounds>, size: Size) -> bool {
        let view = View::of(size);
        self.moving(bounds, view, |turntable| {
            *turntable = turntable.fitted(bounds, view.aspect());
        })
    }

    /// Frames the scene's meshes, in `bounds`, from `standard`: whether the camera moved.
    pub fn view(&mut self, standard: StandardView, bounds: Option<&Bounds>, size: Size) -> bool {
        let view = View::of(size);
        self.moving(bounds, view, |turntable| {
            *turntable = Turntable::framing(standard, bounds, view.aspect());
        })
    }

    /// Ends the drag, if one is: the canvas it was on has gone.
    pub fn cancel(&mut self) {
        self.drag = None;
    }

    /// The camera now: where it was put, or the scene's framing.
    fn now(&self, bounds: Option<&Bounds>, view: View) -> Turntable {
        self.turntable.unwrap_or_else(|| framing(bounds, view))
    }

    /// Moves the camera as `moves` does: whether it moved. The first move takes it from the
    /// scene's framing.
    fn moving(
        &mut self,
        bounds: Option<&Bounds>,
        view: View,
        moves: impl FnOnce(&mut Turntable),
    ) -> bool {
        let before = self.now(bounds, view);
        let mut after = before;
        moves(&mut after);
        if after == before {
            return false;
        }
        self.turntable = Some(after);
        true
    }

    fn orbit(&mut self, turn: f64, elevation: f64, bounds: Option<&Bounds>, view: View) -> bool {
        self.moving(bounds, view, |turntable| turntable.orbit(turn, elevation))
    }

    /// Pans as a drag of `x` by `y` CSS pixels does, `y` down: the scene follows the pointer.
    fn pan(&mut self, x: f64, y: f64, bounds: Option<&Bounds>, view: View) -> bool {
        self.moving(bounds, view, |turntable| {
            // The scene's units for each CSS pixel, on the plane through the target.
            let units = 2.0 * turntable.half_height() / view.height;
            turntable.pan(-x * units, y * units);
        })
    }

    /// Zooms by `factor` about the point at `x` and `y` in the view, from −1 to 1, up to the
    /// nearest and the farthest. Past either, as after the scene has grown or shrunk, it zooms
    /// back, and no further.
    fn zoom(&mut self, factor: f64, x: f64, y: f64, bounds: Option<&Bounds>, view: View) -> bool {
        let fits = framing(bounds, view).distance;
        self.moving(bounds, view, |turntable| {
            let distance = turntable.distance;
            let wanted = distance * factor;
            let allowed = if factor < 1.0 {
                wanted.max((fits * NEAREST).min(distance))
            } else {
                wanted.min((fits * FARTHEST).max(distance))
            };
            if allowed != distance {
                let about = turntable.under(x, y, view.aspect());
                turntable.zoom(allowed / distance, about);
            }
        })
    }

    fn key(&mut self, key: &str, shift: bool, bounds: Option<&Bounds>, view: View) -> bool {
        // The way each arrow goes, as a drag would: y is down.
        let way = match key {
            "ArrowLeft" => Some((-1.0, 0.0)),
            "ArrowRight" => Some((1.0, 0.0)),
            "ArrowUp" => Some((0.0, -1.0)),
            "ArrowDown" => Some((0.0, 1.0)),
            _ => None,
        };
        match (way, key) {
            (Some((x, y)), _) if shift => {
                let nudge = NUDGE * view.height;
                self.pan(x * nudge, y * nudge, bounds, view)
            }
            (Some((x, y)), _) => self.orbit(-x * STEP, y * STEP, bounds, view),
            (None, "+" | "=") => self.zoom(1.0 / ZOOM, 0.0, 0.0, bounds, view),
            (None, "-") => self.zoom(ZOOM, 0.0, 0.0, bounds, view),
            (None, _) => false,
        }
    }
}

/// The scene's meshes, in `bounds`, framed from the isometric view.
fn framing(bounds: Option<&Bounds>, view: View) -> Turntable {
    Turntable::framing(StandardView::Isometric, bounds, view.aspect())
}

fn state(turntable: &Turntable) -> CameraState {
    let [_, up, _] = turntable.axes();
    CameraState {
        eye: turntable.eye(),
        target: turntable.target,
        up,
        field_of_view: FIELD_OF_VIEW.to_degrees(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A canvas of 600 by 400 CSS pixels, at a device pixel ratio of 2.
    const SIZE: Size = Size {
        width: 1200,
        height: 800,
        device_pixel_ratio: 2.0,
    };

    const CUBE: Bounds = Bounds {
        min: [0.0; 3],
        max: [1.0; 3],
    };

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|axis| close(a[axis], b[axis]))
    }

    struct Test {
        controls: Controls,
        bounds: Option<Bounds>,
    }

    impl Test {
        /// The controls with nothing moved yet, and a cube in the scene.
        fn new() -> Test {
            Test {
                controls: Controls::default(),
                bounds: Some(CUBE),
            }
        }

        fn input(&mut self, input: Input) -> bool {
            self.controls.input(&input, self.bounds.as_ref(), SIZE)
        }

        /// The camera, as the next frame draws it.
        fn now(&self) -> Turntable {
            self.controls.now(self.bounds.as_ref(), View::of(SIZE))
        }

        fn down(&mut self, pointer: i64, button: i64, shift: bool, at: [f64; 2]) -> bool {
            self.input(Input::Down {
                pointer,
                button,
                shift,
                at,
            })
        }

        fn to(&mut self, pointer: i64, at: [f64; 2]) -> bool {
            self.input(Input::Move { pointer, at })
        }

        fn up(&mut self, pointer: i64) -> bool {
            self.input(Input::Up { pointer })
        }

        /// A drag with `button` from `from` to `to`: whether the camera moved.
        fn drag(&mut self, button: i64, shift: bool, from: [f64; 2], to: [f64; 2]) -> bool {
            assert!(
                !self.down(1, button, shift, from),
                "a pointer down moves nothing"
            );
            let moved = self.to(1, to);
            assert!(!self.up(1), "a pointer up moves nothing");
            moved
        }

        fn key(&mut self, key: &str, shift: bool) -> bool {
            let key = key.to_owned();
            self.input(Input::Key { key, shift })
        }

        /// The point under `at`, in CSS pixels, on the plane through the target.
        fn under(&self, at: [f64; 2]) -> [f64; 3] {
            let view = View::of(SIZE);
            let (x, y) = view.normalised(at);
            self.now().under(x, y, view.aspect())
        }
    }

    #[test]
    fn until_it_is_moved_the_camera_frames_the_scene_as_it_changes() {
        let mut t = Test::new();
        let isometric =
            |bounds: Option<&Bounds>| Turntable::framing(StandardView::Isometric, bounds, 1.5);
        assert_eq!(t.now(), isometric(Some(&CUBE)));
        t.bounds = None;
        assert_eq!(t.now(), isometric(None));

        t.bounds = Some(CUBE);
        assert!(t.drag(0, false, [300.0, 200.0], [310.0, 200.0]));
        let moved = t.now();
        t.bounds = None;
        assert_eq!(t.now(), moved, "a change to the scene doesn't move it");
    }

    #[test]
    fn the_page_is_told_where_the_camera_is_with_the_first_frame_and_after_it_moved() {
        let mut t = Test::new();
        let (camera, told) = t.controls.camera(Some(&CUBE), SIZE);
        let first = told.expect("the first frame tells it");
        assert_eq!(camera.eye, first.eye);
        assert_eq!(first.target, CUBE.centre());
        assert_eq!(first.field_of_view, 45.0);
        assert_eq!(t.controls.camera(Some(&CUBE), SIZE).1, None);

        assert!(t.key("ArrowLeft", false));
        let (camera, told) = t.controls.camera(Some(&CUBE), SIZE);
        let moved = told.expect("a frame after a move tells it");
        assert_eq!((camera.eye, moved.up), (t.now().eye(), t.now().axes()[1]));
        // At another size, it's where it was.
        let wider = Size {
            width: 2400,
            ..SIZE
        };
        assert_eq!(t.controls.camera(Some(&CUBE), wider).1, None);
    }

    #[test]
    fn a_drag_with_the_main_button_turns_the_scene_the_way_the_pointer_goes() {
        let mut t = Test::new();
        let before = t.now();
        // To the right: the camera goes round clockwise, seen from above, so the scene turns
        // counterclockwise, its front to the right.
        assert!(t.drag(0, false, [300.0, 200.0], [390.0, 200.0]));
        let across = t.now();
        assert!(close(across.turn, before.turn - 45.0_f64.to_radians()));
        assert_eq!(
            (across.elevation, across.target, across.distance),
            (before.elevation, before.target, before.distance)
        );
        // Down: the camera rises, and the scene's top tilts towards it.
        assert!(t.drag(0, false, [300.0, 200.0], [300.0, 260.0]));
        assert!(close(
            t.now().elevation,
            before.elevation + 30.0_f64.to_radians()
        ));
        // Up, by far more than half a turn: it stops straight below the target.
        assert!(t.drag(0, false, [300.0, 200.0], [300.0, -1000.0]));
        assert_eq!(t.now().elevation, -std::f64::consts::FRAC_PI_2);
        assert!(!t.drag(0, false, [300.0, 200.0], [300.0, 150.0]));
    }

    #[test]
    fn a_drag_with_the_other_buttons_or_shift_pans_the_scene_with_the_pointer() {
        for (button, shift) in [(1, false), (2, false), (0, true), (2, true)] {
            let mut t = Test::new();
            let (from, to) = ([350.0, 150.0], [420.0, 260.0]);
            let under = t.under(from);
            let before = t.now();
            assert!(t.drag(button, shift, from, to));
            assert!(near(t.under(to), under), "{button}, {shift}");
            let after = t.now();
            assert_eq!(after.axes(), before.axes());
            assert_eq!(after.distance, before.distance);
        }
        // The buttons past the secondary don't drag.
        let mut t = Test::new();
        assert!(!t.drag(3, false, [350.0, 150.0], [420.0, 260.0]));
    }

    #[test]
    fn one_drag_goes_on_at_a_time_by_the_pointer_that_started_it() {
        let mut t = Test::new();
        t.down(1, 0, false, [300.0, 200.0]);
        t.down(2, 2, false, [100.0, 100.0]);
        assert!(
            !t.to(2, [150.0, 100.0]),
            "another pointer's moves are ignored"
        );
        t.up(2);
        assert!(t.to(1, [310.0, 200.0]), "it still orbits");
        t.up(1);
        assert!(
            !t.to(1, [320.0, 200.0]),
            "once it's up, its moves are ignored"
        );

        // A pointer down again, its up lost: its new drag replaces the old one.
        t.down(1, 0, false, [300.0, 200.0]);
        t.down(1, 2, false, [300.0, 200.0]);
        let before = t.now();
        assert!(t.to(1, [330.0, 200.0]));
        assert_eq!(t.now().turn, before.turn, "it pans");

        // A canvas gone ends its drag.
        t.controls.cancel();
        assert!(!t.to(1, [340.0, 200.0]));
    }

    #[test]
    fn the_wheel_zooms_about_the_point_under_the_pointer() {
        for delta in [100.0, -100.0, -12.5] {
            let mut t = Test::new();
            let at = [450.0, 100.0];
            let (under, before) = (t.under(at), t.now());
            assert!(t.input(Input::Wheel { delta, at }));
            let factor: f64 = (delta / 500.0_f64).exp();
            assert!(close(t.now().distance, before.distance * factor));
            assert!(near(t.under(at), under));
        }
        let mut t = Test::new();
        let at = [450.0, 100.0];
        assert!(!t.input(Input::Wheel { delta: 0.0, at }));
    }

    #[test]
    fn the_camera_zooms_no_nearer_than_the_nearest_nor_farther_than_the_farthest() {
        let mut t = Test::new();
        let fits = t.now().distance;
        let wheel = |delta| Input::Wheel {
            delta,
            at: [450.0, 100.0],
        };
        while t.input(wheel(-500.0)) {}
        assert!(close(t.now().distance / fits, NEAREST));
        while t.input(wheel(500.0)) {}
        assert!(close(t.now().distance / fits, FARTHEST));

        // Past the nearest, as when the scene has grown, it zooms out, but not in.
        t.input(wheel(-50_000.0));
        t.bounds = Some(Bounds {
            min: [0.0; 3],
            max: [1e9; 3],
        });
        assert!(!t.input(wheel(-100.0)));
        assert!(t.input(wheel(100.0)));
    }

    #[test]
    fn the_arrows_orbit_and_with_shift_pan_and_plus_and_minus_zoom() {
        let mut t = Test::new();
        let before = t.now();
        assert!(t.key("ArrowLeft", false));
        assert!(close(t.now().turn, before.turn + STEP));
        assert!(t.key("ArrowRight", false));
        assert!(t.key("ArrowDown", false));
        assert!(close(t.now().elevation, before.elevation + STEP));
        assert!(t.key("ArrowUp", false));
        assert!(near(t.now().eye(), before.eye()));

        // Shift and right: the scene moves right by a tenth of the view's height.
        let centre = [300.0, 200.0];
        let under = t.under(centre);
        assert!(t.key("ArrowRight", true));
        assert!(near(t.under([340.0, 200.0]), under));
        assert!(t.key("ArrowDown", true));
        assert!(near(t.under([340.0, 240.0]), under));

        let target = t.now().target;
        for (key, factor) in [("+", 1.0 / ZOOM), ("=", 1.0 / ZOOM), ("-", ZOOM)] {
            let distance = t.now().distance;
            assert!(t.key(key, false));
            assert!(close(t.now().distance, distance * factor), "{key}");
            assert!(near(t.now().target, target), "about the view's centre");
        }
        for key in ["a", "Enter", "Home"] {
            assert!(!t.key(key, false), "{key}");
        }
    }

    #[test]
    fn a_double_click_frames_the_scene_from_where_the_camera_looks() {
        let mut t = Test::new();
        // While it frames the scene, a double-click leaves it as it is.
        assert!(!t.input(Input::DoubleClick));

        let framed = t.now();
        t.drag(0, false, [300.0, 200.0], [350.0, 230.0]);
        t.drag(2, false, [300.0, 200.0], [250.0, 100.0]);
        t.input(Input::Wheel {
            delta: -300.0,
            at: [500.0, 300.0],
        });
        let moved = t.now();
        assert!(t.input(Input::DoubleClick));
        let fitted = t.now();
        assert_eq!(
            (fitted.turn, fitted.elevation),
            (moved.turn, moved.elevation)
        );
        assert_eq!(fitted.target, CUBE.centre());
        assert!(close(fitted.distance, framed.distance));
    }

    #[test]
    fn a_standard_view_frames_the_scene_from_it() {
        let mut t = Test::new();
        assert!(!t.controls.view(StandardView::Isometric, Some(&CUBE), SIZE));
        for view in [StandardView::Top, StandardView::Left] {
            assert!(t.controls.view(view, Some(&CUBE), SIZE));
            assert_eq!(t.now(), Turntable::framing(view, Some(&CUBE), 1.5));
        }
        assert!(t.controls.fit(None, SIZE));
        assert_eq!(t.now().target, [0.0; 3]);
    }
}
