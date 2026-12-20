//! The camera, and where it puts what it sees: positions relative to the camera, worked out in
//! `f64` before they're cast to the GPU's `f32` (tetera2's plan, R2.5); and the turntable the
//! page's input moves it on (R2.6).
//!
//! - **Positions relative to the camera:** an entity's model-view matrix is worked out here, in
//!   `f64`, with the eye taken from its transform before anything else, and only then cast to
//!   `f32` ([`Camera::relative`]). So the GPU never sees a position in the scene's coordinates,
//!   and a mesh a million units from the origin is drawn as precisely as one at the origin, seen
//!   from as close. A mesh's own positions are `f32` near its origin, as the protocol has them.
//! - **Normals turn by the cofactors** of the model-view's 3 × 3: as its inverse transpose does,
//!   but without dividing by its determinant, which may be 0. A mirrored entity's normals then
//!   point inward, and its triangles' fronts turn clockwise; the pass lights the side it sees, a
//!   back face with its normal flipped, so the two cancel.
//! - **Depth in reversed Z:** the projection puts the near plane at a depth of 1 and infinity at
//!   0, where `f32` is finest, so depth is about as fine far away as close by.
//! - **The scene's axes,** as CAD's: +z is up, and the front faces −y.
//! - **The camera turns on a turntable** about +z, through the point it looks at ([`Turntable`]):
//!   its horizon stays level, and looking straight down or up, its turn says which way is up. It
//!   orbits, pans and zooms about a point, and frames the scene's bounds from where it looks, or
//!   from a standard view ([`StandardView`]).

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use tetera2_protocol::scene::Transform;

/// The camera's vertical field of view, in radians: 45°.
pub const FIELD_OF_VIEW: f64 = std::f64::consts::FRAC_PI_4;

/// The near plane's distance, as a share of the distance to what the camera frames. With depth in
/// reversed Z, a near plane this close costs little of its precision.
const NEAR: f64 = 1.0 / 1024.0;

/// A box in the scene's coordinates: the least and the greatest x, y and z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    /// The least x, y and z.
    pub min: [f64; 3],
    /// The greatest.
    pub max: [f64; 3],
}

impl Bounds {
    /// The box that holds both.
    pub fn union(self, other: Bounds) -> Bounds {
        Bounds {
            min: [0, 1, 2].map(|axis| self.min[axis].min(other.min[axis])),
            max: [0, 1, 2].map(|axis| self.max[axis].max(other.max[axis])),
        }
    }

    /// The box that holds this one once `transform` has placed it: the box of its eight corners,
    /// so a box that turns grows. The transform is affine, as an entity's is: its last row is
    /// left out.
    pub fn placed(&self, transform: &Transform) -> Bounds {
        let corner = |n: usize| {
            let at = [0, 1, 2].map(|axis| match n >> axis & 1 {
                0 => self.min[axis],
                _ => self.max[axis],
            });
            [0, 1, 2].map(|row| {
                let along = (0..3).map(|column| transform[column * 4 + row] * at[column]);
                along.sum::<f64>() + transform[12 + row]
            })
        };
        let first = corner(0);
        (1..8).map(corner).fold(
            Bounds {
                min: first,
                max: first,
            },
            |bounds, at| bounds.union(Bounds { min: at, max: at }),
        )
    }

    /// Its centre.
    pub fn centre(&self) -> [f64; 3] {
        [0, 1, 2].map(|axis| self.min[axis] / 2.0 + self.max[axis] / 2.0)
    }

    /// Half its diagonal: the radius of the sphere around it.
    pub fn radius(&self) -> f64 {
        length([0, 1, 2].map(|axis| self.max[axis] - self.min[axis])) / 2.0
    }
}

/// Where the camera is, and how it sees: in the scene's coordinates, in `f64`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Where it is.
    pub eye: [f64; 3],
    /// Its axes: its right, its up, and its back, away from where it looks. Each is of length 1,
    /// at right angles to the others.
    pub axes: [[f64; 3]; 3],
    /// Its vertical field of view, in radians.
    pub field_of_view: f64,
    /// Its near plane's distance.
    pub near: f64,
}

/// An entity as the GPU draws it: placed relative to the camera, in `f32`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Relative {
    /// From the mesh's coordinates to the camera's, column by column.
    pub model_view: [f32; 16],
    /// What turns its normals into the camera's coordinates, column by column: the cofactors of
    /// the model-view's 3 × 3.
    pub normals: [[f32; 3]; 3],
}

/// A view of the scene that CAD has: from the front, the back, the left, the right, the top or the
/// bottom, or the isometric view, from the front right, above. Seen from the front, the top or the
/// bottom, +x is to the right; from the top, +y is up, and from the bottom, −y.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandardView {
    /// From −y, looking along +y.
    Front,
    /// From +y.
    Back,
    /// From −x.
    Left,
    /// From +x.
    Right,
    /// From +z, looking down.
    Top,
    /// From −z, looking up.
    Bottom,
    /// From the front right, above: along (1, −1, 1), each axis as far from the view's centre.
    Isometric,
}

impl StandardView {
    /// Each of them.
    pub const ALL: [StandardView; 7] = [
        StandardView::Front,
        StandardView::Back,
        StandardView::Left,
        StandardView::Right,
        StandardView::Top,
        StandardView::Bottom,
        StandardView::Isometric,
    ];

    /// Its turn and its elevation on the turntable, in radians. The top and the bottom are the
    /// front's turn, tilted.
    fn angles(self) -> (f64, f64) {
        match self {
            StandardView::Front => (-FRAC_PI_2, 0.0),
            StandardView::Back => (FRAC_PI_2, 0.0),
            StandardView::Left => (PI, 0.0),
            StandardView::Right => (0.0, 0.0),
            StandardView::Top => (-FRAC_PI_2, FRAC_PI_2),
            StandardView::Bottom => (-FRAC_PI_2, -FRAC_PI_2),
            // (1, −1, 1)'s elevation: its z over its length across, √2.
            StandardView::Isometric => (-FRAC_PI_4, std::f64::consts::FRAC_1_SQRT_2.atan()),
        }
    }
}

/// The camera on a turntable: it turns about +z, the scene's up, through the point it looks at,
/// from a distance. In `f64`, as the camera is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turntable {
    /// The point it looks at, and turns about: its view's centre.
    pub target: [f64; 3],
    /// How far its eye is from the target: more than 0.
    pub distance: f64,
    /// Its turn about +z, in radians: the angle from +x to the eye's direction from the target,
    /// counterclockwise seen from above.
    pub turn: f64,
    /// Its elevation, in radians: the angle of the eye's direction from the target above the
    /// target's horizon, from −π/2, straight below it, to π/2, straight above.
    pub elevation: f64,
}

impl Turntable {
    /// `view` of `bounds`, fitted in a view `aspect` times as wide as it's high.
    pub fn framing(view: StandardView, bounds: Option<&Bounds>, aspect: f64) -> Turntable {
        let (turn, elevation) = view.angles();
        let turntable = Turntable {
            target: [0.0; 3],
            distance: 1.0,
            turn,
            elevation,
        };
        turntable.fitted(bounds, aspect)
    }

    /// The same view of `bounds`, fitted in a view `aspect` times as wide as it's high: its target
    /// at their centre, at the distance from which the sphere around them fills the narrower of
    /// its two fields of view. With no bounds, it fits the unit sphere around the origin, and
    /// with bounds of no size, the unit sphere around them.
    pub fn fitted(self, bounds: Option<&Bounds>, aspect: f64) -> Turntable {
        let (target, radius) = match bounds {
            Some(bounds) if bounds.radius() > 0.0 => (bounds.centre(), bounds.radius()),
            Some(bounds) => (bounds.centre(), 1.0),
            None => ([0.0; 3], 1.0),
        };
        let half = (FIELD_OF_VIEW / 2.0).tan();
        // The half-angle of the narrower field of view: the vertical, or the horizontal of a view
        // higher than it's wide.
        let narrower = (half * aspect.min(1.0)).atan();
        Turntable {
            target,
            distance: radius / narrower.sin(),
            ..self
        }
    }

    /// Its axes: its right, which stays level, its up, and its back, away from where it looks.
    pub fn axes(&self) -> [[f64; 3]; 3] {
        let (sin_turn, cos_turn) = self.turn.sin_cos();
        let (sin_elevation, cos_elevation) = self.elevation.sin_cos();
        let right = [-sin_turn, cos_turn, 0.0];
        let up = [
            -sin_elevation * cos_turn,
            -sin_elevation * sin_turn,
            cos_elevation,
        ];
        let back = [
            cos_elevation * cos_turn,
            cos_elevation * sin_turn,
            sin_elevation,
        ];
        [right, up, back]
    }

    /// Where its eye is: back from the target, by its distance.
    pub fn eye(&self) -> [f64; 3] {
        let [_, _, back] = self.axes();
        [0, 1, 2].map(|axis| self.target[axis] + back[axis] * self.distance)
    }

    /// The camera it holds.
    pub fn camera(&self) -> Camera {
        Camera {
            eye: self.eye(),
            axes: self.axes(),
            field_of_view: FIELD_OF_VIEW,
            near: self.distance * NEAR,
        }
    }

    /// Turns it about +z by `turn`, and raises it by `elevation`, in radians. Its elevation stops
    /// straight above the target, and straight below.
    pub fn orbit(&mut self, turn: f64, elevation: f64) {
        self.turn += turn;
        self.elevation = (self.elevation + elevation).clamp(-FRAC_PI_2, FRAC_PI_2);
    }

    /// Moves it and its target by `right` along its right, and `up` along its up.
    pub fn pan(&mut self, right: f64, up: f64) {
        let [along, above, _] = self.axes();
        self.target =
            [0, 1, 2].map(|axis| self.target[axis] + along[axis] * right + above[axis] * up);
    }

    /// Brings it and its target `factor` times as far from `about` as they were, nearer for a
    /// factor below 1. `about` stays where it was in its view.
    pub fn zoom(&mut self, factor: f64, about: [f64; 3]) {
        self.target =
            [0, 1, 2].map(|axis| about[axis] + (self.target[axis] - about[axis]) * factor);
        self.distance *= factor;
    }

    /// Half the height of its view at the target.
    pub fn half_height(&self) -> f64 {
        self.distance * (FIELD_OF_VIEW / 2.0).tan()
    }

    /// The point at `x` and `y` in a view `aspect` times as wide as it's high, on the plane through
    /// the target that faces it. `x` and `y` are from −1 at the view's left and bottom to 1 at
    /// its right and top, as the GPU's coordinates are.
    pub fn under(&self, x: f64, y: f64, aspect: f64) -> [f64; 3] {
        let [right, up, _] = self.axes();
        let half = self.half_height();
        [0, 1, 2].map(|axis| self.target[axis] + (right[axis] * x * aspect + up[axis] * y) * half)
    }
}

impl Camera {
    /// The entity whose transform is `model`, as the GPU draws it: relative to the camera.
    ///
    /// The eye is taken from the transform first, in `f64`. For an entity near the camera, the
    /// two are close, however far both are from the origin, so their difference is small, and
    /// `f64` keeps it as exactly as they were. The camera's rotation follows, then the cast to
    /// `f32`, of numbers as small as the entity is near.
    pub fn relative(&self, model: &Transform) -> Relative {
        let columns: [[f64; 4]; 4] =
            std::array::from_fn(|c| std::array::from_fn(|r| model[c * 4 + r]));
        // The eye's translation, then the rotation: each column's x, y and z along the camera's
        // axes. Its last row stays as it was, (0, 0, 0, 1) for an affine transform.
        let seen = columns.map(|column| {
            let moved = [0, 1, 2].map(|row| column[row] - self.eye[row] * column[3]);
            let [x, y, z] = self.axes.map(|axis| dot(axis, moved));
            [x, y, z, column[3]]
        });
        let [a, b, c] = [0, 1, 2].map(|n| [seen[n][0], seen[n][1], seen[n][2]]);
        let cofactors = [cross(b, c), cross(c, a), cross(a, b)];
        Relative {
            model_view: std::array::from_fn(|n| seen[n / 4][n % 4] as f32),
            normals: cofactors.map(|column| column.map(|x| x as f32)),
        }
    }

    /// The projection, column by column, for a view `aspect` times as wide as it's high:
    /// perspective, with no far plane, and depth in reversed Z. A point on the near plane goes to
    /// a depth of 1, and one at infinity to 0.
    pub fn projection(&self, aspect: f64) -> [f32; 16] {
        let f = 1.0 / (self.field_of_view / 2.0).tan();
        let projection = [
            [f / aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            // A point's depth is near / distance, and its w its distance, along -z.
            [0.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, self.near, 0.0],
        ];
        std::array::from_fn(|n| projection[n / 4][n % 4] as f32)
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: Transform = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    /// The identity, moved to `at`.
    fn at(at: [f64; 3]) -> Transform {
        let mut transform = IDENTITY;
        transform[12..15].copy_from_slice(&at);
        transform
    }

    fn cube(min: f64, max: f64) -> Bounds {
        Bounds {
            min: [min; 3],
            max: [max; 3],
        }
    }

    /// The camera that frames `bounds` from the isometric view, as the page's does until it's
    /// moved.
    fn framing(bounds: Option<&Bounds>, aspect: f64) -> Camera {
        Turntable::framing(StandardView::Isometric, bounds, aspect).camera()
    }

    fn close(a: [f64; 3], b: [f64; 3], within: f64) -> bool {
        (0..3).all(|axis| (a[axis] - b[axis]).abs() <= within)
    }

    /// A turntable away from the origin, turned and raised by angles no standard view has.
    fn askew() -> Turntable {
        Turntable {
            target: [3.0, -2.0, 5.0],
            distance: 7.0,
            turn: 0.4,
            elevation: -0.3,
        }
    }

    /// `point`, in the scene's coordinates, as the GPU draws it: relative to the camera, then
    /// projected. Its clip coordinates, divided by their w.
    fn projected(camera: &Camera, aspect: f64, point: [f64; 3]) -> [f64; 3] {
        let relative = camera.relative(&at(point));
        let p = camera.projection(aspect).map(f64::from);
        let seen = [12, 13, 14].map(|n| f64::from(relative.model_view[n]));
        let clip: [f64; 4] = std::array::from_fn(|row| {
            (0..3)
                .map(|column| p[column * 4 + row] * seen[column])
                .sum::<f64>()
                + p[12 + row]
        });
        [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]]
    }

    /// The review's start: an entity a million units from the origin, seen from as close, is
    /// placed as precisely as one at the origin. Cast to `f32` before the eye was taken from it,
    /// its translation would be off by as much as an eighth of a unit.
    #[test]
    fn an_entity_far_from_the_origin_is_placed_as_precisely_as_one_at_it() {
        let near = framing(Some(&cube(-1.0, 1.0)), 1.5);
        let far_away = [1.0e6, -2.0e6, 3.0e6];
        let moved = |at: [f64; 3]| [0, 1, 2].map(|axis| at[axis] + far_away[axis]);
        let far = Camera {
            eye: moved(near.eye),
            ..near
        };
        for point in [[0.0; 3], [0.3, -0.7, 0.9], [1.0, 1.0, -1.0]] {
            let (here, there) = (near.relative(&at(point)), far.relative(&at(moved(point))));
            for (here, there) in here.model_view.iter().zip(there.model_view) {
                assert!((here - there).abs() <= 1e-6, "{here} and {there}");
            }
            assert_eq!(here.normals, there.normals);
        }
    }

    #[test]
    fn the_whole_box_is_in_view_and_fills_its_narrower_side() {
        let bounds = Bounds {
            min: [-3.0, 10.0, 0.0],
            max: [5.0, 12.0, 1.0],
        };
        for aspect in [0.5, 1.0, 2.5] {
            let camera = framing(Some(&bounds), aspect);
            let corners = (0..8).map(|n| {
                [0, 1, 2].map(|axis| match n >> axis & 1 {
                    0 => bounds.min[axis],
                    _ => bounds.max[axis],
                })
            });
            for corner in corners {
                let [x, y, depth] = projected(&camera, aspect, corner);
                assert!(
                    x.abs() <= 1.0 && y.abs() <= 1.0,
                    "{corner:?} is at {x}, {y}"
                );
                assert!(
                    (0.0..1.0).contains(&depth),
                    "{corner:?} has a depth of {depth}"
                );
            }
            // The centre is in the middle, and the sphere around the box just fits.
            let [x, y, _] = projected(&camera, aspect, bounds.centre());
            assert!(x.abs() < 1e-6 && y.abs() < 1e-6);
            let distance = length([0, 1, 2].map(|n| camera.eye[n] - bounds.centre()[n]));
            let half = (FIELD_OF_VIEW / 2.0).tan() * aspect.min(1.0);
            assert!((bounds.radius() / distance - half.atan().sin()).abs() < 1e-12);
        }
    }

    #[test]
    fn the_scene_is_seen_from_the_front_right_above_with_z_up() {
        let camera = framing(Some(&cube(0.0, 2.0)), 1.0);
        let [right, up, back] = camera.axes;
        let s = 3.0_f64.sqrt();
        let expected = [1.0 / s, -1.0 / s, 1.0 / s];
        for axis in 0..3 {
            assert!((back[axis] - expected[axis]).abs() < 1e-12);
        }
        assert_eq!(right[2], 0.0, "the view is level");
        assert!(up[2] > 0.0, "+z is up");
        // A right-handed frame: right × up is back.
        let crossed = cross(right, up);
        assert!((0..3).all(|axis| (crossed[axis] - back[axis]).abs() < 1e-12));
    }

    #[test]
    fn depth_is_reversed_from_1_at_the_near_plane_towards_0_at_infinity() {
        let camera = framing(Some(&cube(-1.0, 1.0)), 1.0);
        let [_, _, back] = camera.axes;
        let along = |distance: f64| [0, 1, 2].map(|axis| camera.eye[axis] - back[axis] * distance);
        let depth = |distance| projected(&camera, 1.0, along(distance))[2];
        assert!((depth(camera.near) - 1.0).abs() < 1e-6);
        assert!(depth(camera.near * 2.0) < depth(camera.near));
        assert!(depth(1.0e30) > 0.0 && depth(1.0e30) < 1e-20);
    }

    #[test]
    fn normals_turn_with_the_entity_and_stay_at_right_angles_to_its_surfaces() {
        let camera = framing(None, 1.0);
        // Stretched along x, a plane at 45° between x and y keeps its normal at right angles to
        // it only if the normal turns by the inverse transpose, as the cofactors do.
        let mut stretched = IDENTITY;
        stretched[0] = 4.0;
        let relative = camera.relative(&stretched);
        let turn = |m: &[f32; 16], v: [f64; 3]| {
            [0, 1, 2].map(|r| (0..3).map(|c| f64::from(m[c * 4 + r]) * v[c]).sum::<f64>())
        };
        let normal = |v: [f64; 3]| {
            [0, 1, 2].map(|r| {
                (0..3)
                    .map(|c| f64::from(relative.normals[c][r]) * v[c])
                    .sum::<f64>()
            })
        };
        let along = turn(&relative.model_view, [1.0, -1.0, 0.0]);
        let across = turn(&relative.model_view, [0.0, 0.0, 1.0]);
        let n = normal([1.0, 1.0, 0.0]);
        assert!(dot(n, along).abs() < 1e-5 && dot(n, across).abs() < 1e-5);

        // Mirrored in x, the face at +x goes to −x, and faces −x, but its normal is still +x's:
        // the cofactors turn a mirrored entity's normals inward. Its fronts turn clockwise too,
        // and the pass's flip of a back face puts them back.
        let mut mirrored = IDENTITY;
        mirrored[0] = -1.0;
        let inward = camera.relative(&mirrored).normals[0];
        let unmirrored = camera.relative(&IDENTITY).normals[0];
        assert_eq!(inward, unmirrored);
    }

    #[test]
    fn a_box_placed_holds_its_corners_where_they_went() {
        // A quarter turn about z, then a move.
        let mut turned = at([10.0, 0.0, 0.0]);
        turned[0..2].copy_from_slice(&[0.0, 1.0]);
        turned[4..6].copy_from_slice(&[-1.0, 0.0]);
        let placed = Bounds {
            min: [0.0, 0.0, 0.0],
            max: [2.0, 1.0, 3.0],
        }
        .placed(&turned);
        assert_eq!(
            placed,
            Bounds {
                min: [9.0, 0.0, 0.0],
                max: [10.0, 2.0, 3.0]
            }
        );
        assert_eq!(cube(0.0, 1.0).union(cube(-1.0, 0.5)), cube(-1.0, 1.0));
    }

    #[test]
    fn a_box_of_no_size_is_framed_as_the_unit_sphere_around_it() {
        let point = Bounds {
            min: [5.0; 3],
            max: [5.0; 3],
        };
        let camera = framing(Some(&point), 1.0);
        let distance = length([0, 1, 2].map(|n| camera.eye[n] - 5.0));
        let unit = framing(None, 1.0);
        assert!((distance - length(unit.eye)).abs() < 1e-12);
        assert!(camera.near > 0.0);
    }

    #[test]
    fn each_standard_view_looks_along_its_axis_with_its_up() {
        let (s, t) = (3.0_f64.sqrt(), 6.0_f64.sqrt());
        let expected = |view| match view {
            // Its back, away from where it looks, and its up.
            StandardView::Front => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0]),
            StandardView::Back => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            StandardView::Left => ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            StandardView::Right => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            StandardView::Top => ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            StandardView::Bottom => ([0.0, 0.0, -1.0], [0.0, -1.0, 0.0]),
            StandardView::Isometric => ([1.0 / s, -1.0 / s, 1.0 / s], [-1.0 / t, 1.0 / t, 2.0 / t]),
        };
        for view in StandardView::ALL {
            let [right, up, back] = Turntable::framing(view, None, 1.0).axes();
            let (want_back, want_up) = expected(view);
            assert!(
                close(back, want_back, 1e-15),
                "{view:?} looks back along {back:?}"
            );
            assert!(close(up, want_up, 1e-15), "{view:?} has {up:?} up");
            assert!(
                close(cross(right, up), back, 1e-15),
                "{view:?} is right-handed"
            );
        }
        // From the front, the top and the bottom, +x is to the right.
        for view in [StandardView::Front, StandardView::Top, StandardView::Bottom] {
            let [right, ..] = Turntable::framing(view, None, 1.0).axes();
            assert!(
                close(right, [1.0, 0.0, 0.0], 1e-15),
                "{view:?} has {right:?} right"
            );
        }
    }

    /// What zooming and panning about the pointer rest on: the point under a position in the view
    /// is drawn at that position.
    #[test]
    fn the_point_under_a_position_in_the_view_is_drawn_there() {
        for aspect in [0.5, 1.0, 2.5] {
            let turntable = askew();
            let camera = turntable.camera();
            for (x, y) in [(0.0, 0.0), (0.6, -0.3), (-1.0, 1.0), (0.25, 0.9)] {
                let [seen_x, seen_y, _] = projected(&camera, aspect, turntable.under(x, y, aspect));
                assert!((seen_x - x).abs() < 1e-6 && (seen_y - y).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn an_orbit_turns_about_the_up_through_the_target_and_stops_at_the_poles() {
        let before = askew();
        let mut turned = before;
        turned.orbit(1.1, 0.0);
        assert_eq!(
            (turned.target, turned.distance),
            (before.target, before.distance)
        );
        // Turned about +z: the eye is as high as it was, and its horizon level.
        assert!((turned.eye()[2] - before.eye()[2]).abs() < 1e-12);
        assert_eq!(turned.axes()[0][2], 0.0);

        let mut raised = before;
        raised.orbit(0.0, 10.0);
        assert_eq!(raised.elevation, FRAC_PI_2);
        // Straight above the target, its axes are still at right angles, and its turn says which
        // way is up.
        let [right, up, back] = raised.axes();
        assert!(close(back, [0.0, 0.0, 1.0], 1e-15));
        assert!(close(cross(right, up), back, 1e-15));
        assert!(close(
            up,
            [-before.turn.cos(), -before.turn.sin(), 0.0],
            1e-15
        ));
        raised.orbit(0.0, -20.0);
        assert_eq!(raised.elevation, -FRAC_PI_2);
    }

    #[test]
    fn a_pan_moves_the_eye_and_the_target_alike_across_the_view() {
        let before = askew();
        let mut panned = before;
        panned.pan(2.0, -0.5);
        let [right, up, _] = before.axes();
        let moved =
            |at: [f64; 3]| [0, 1, 2].map(|axis| at[axis] + right[axis] * 2.0 - up[axis] * 0.5);
        assert!(close(panned.target, moved(before.target), 1e-12));
        assert!(close(panned.eye(), moved(before.eye()), 1e-12));
        assert_eq!(panned.axes(), before.axes());
    }

    #[test]
    fn a_zoom_keeps_its_point_where_it_was_in_the_view() {
        let aspect = 1.6;
        for factor in [0.5, 1.25] {
            let mut zoomed = askew();
            let about = zoomed.under(0.6, -0.3, aspect);
            zoomed.zoom(factor, about);
            assert!((zoomed.distance - askew().distance * factor).abs() < 1e-12);
            let [x, y, _] = projected(&zoomed.camera(), aspect, about);
            assert!((x - 0.6).abs() < 1e-6 && (y + 0.3).abs() < 1e-6, "{x}, {y}");
        }
        // About its target, only its distance changes.
        let mut zoomed = askew();
        zoomed.zoom(0.5, zoomed.target);
        assert_eq!(zoomed.target, askew().target);
    }

    #[test]
    fn a_fit_frames_the_bounds_from_where_it_looks() {
        let bounds = Bounds {
            min: [-3.0, 10.0, 0.0],
            max: [5.0, 12.0, 1.0],
        };
        let fitted = askew().fitted(Some(&bounds), 1.5);
        assert_eq!(
            (fitted.turn, fitted.elevation),
            (askew().turn, askew().elevation)
        );
        assert_eq!(fitted.target, bounds.centre());
        let isometric = Turntable::framing(StandardView::Isometric, Some(&bounds), 1.5);
        assert_eq!(fitted.distance, isometric.distance);
    }
}
