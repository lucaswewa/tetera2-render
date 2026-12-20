//! The camera, and where it puts what it sees: positions relative to the camera, worked out in
//! `f64` before they're cast to the GPU's `f32` (tetera2's plan, R2.5).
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
//! - **The scene's axes:** +z is up.
//! - **Until R2.6 gives the page the camera,** it frames the scene's bounds, from the front right,
//!   above ([`Camera::framing`]).

use tetera2_protocol::scene::Transform;

/// The direction the camera frames the scene from, until R2.6: from the front right, above, as
/// CAD's isometric views look.
const FROM: [f64; 3] = [1.0, -1.0, 1.0];

/// The scene's up.
const UP: [f64; 3] = [0.0, 0.0, 1.0];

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

impl Camera {
    /// A camera that frames `bounds` in a view `aspect` times as wide as it's high: from the front
    /// right, above, at the distance from which the sphere around them fills the narrower of its
    /// two fields of view. With no bounds, it frames the unit sphere around the origin.
    pub fn framing(bounds: Option<&Bounds>, aspect: f64) -> Camera {
        let back = unit(FROM);
        let right = unit(cross(UP, back));
        let up = cross(back, right);
        let (centre, radius) = match bounds {
            Some(bounds) if bounds.radius() > 0.0 => (bounds.centre(), bounds.radius()),
            Some(bounds) => (bounds.centre(), 1.0),
            None => ([0.0; 3], 1.0),
        };
        let half = (FIELD_OF_VIEW / 2.0).tan();
        // The half-angle of the narrower field of view: the vertical, or the horizontal of a view
        // higher than it's wide.
        let narrower = (half * aspect.min(1.0)).atan();
        let distance = radius / narrower.sin();
        Camera {
            eye: [0, 1, 2].map(|axis| centre[axis] + back[axis] * distance),
            axes: [right, up, back],
            field_of_view: FIELD_OF_VIEW,
            near: distance * NEAR,
        }
    }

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

fn unit(a: [f64; 3]) -> [f64; 3] {
    let length = length(a);
    a.map(|x| x / length)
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
        let near = Camera::framing(Some(&cube(-1.0, 1.0)), 1.5);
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
            let camera = Camera::framing(Some(&bounds), aspect);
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
        let camera = Camera::framing(Some(&cube(0.0, 2.0)), 1.0);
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
        let camera = Camera::framing(Some(&cube(-1.0, 1.0)), 1.0);
        let [_, _, back] = camera.axes;
        let along = |distance: f64| [0, 1, 2].map(|axis| camera.eye[axis] - back[axis] * distance);
        let depth = |distance| projected(&camera, 1.0, along(distance))[2];
        assert!((depth(camera.near) - 1.0).abs() < 1e-6);
        assert!(depth(camera.near * 2.0) < depth(camera.near));
        assert!(depth(1.0e30) > 0.0 && depth(1.0e30) < 1e-20);
    }

    #[test]
    fn normals_turn_with_the_entity_and_stay_at_right_angles_to_its_surfaces() {
        let camera = Camera::framing(None, 1.0);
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
        let camera = Camera::framing(Some(&point), 1.0);
        let distance = length([0, 1, 2].map(|n| camera.eye[n] - 5.0));
        let unit = Camera::framing(None, 1.0);
        assert!((distance - length(unit.eye)).abs() < 1e-12);
        assert!(camera.near > 0.0);
    }
}
