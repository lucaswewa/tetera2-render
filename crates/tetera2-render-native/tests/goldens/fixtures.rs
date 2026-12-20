//! The golden images' fixture meshes, made here: a cube, a sphere and a torus, each of one cluster,
//! as the core's import would send them; and the worlds that place them.

use std::f32::consts::{PI, TAU};

use tetera2_protocol::mesh::{ClusterBox, Contents, Level, Mesh, Vertex};
use tetera2_protocol::scene::{Change, Data, Entity, Material, Operation, Transform};
use tetera2_protocol::{EntityId, Handle, Version};
use tetera2_render::{Cache, Scene, World};

/// A mesh: its frame, and its one cluster.
pub struct Fixture {
    /// Its mesh frame's handle.
    pub handle: Handle,
    pub mesh: Mesh,
    /// Its cluster's handle, and its contents.
    pub cluster: (Handle, Contents),
}

/// A mesh named `n`, whose triangles join `vertices`, each a position and a normal.
fn fixture(n: u8, vertices: &[([f32; 3], [f32; 3])], indices: Vec<u32>) -> Fixture {
    let (mut min, mut max) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for (position, _) in vertices {
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
    }
    let vertices = vertices.iter();
    let contents = Contents {
        vertices: vertices
            .flat_map(|&(position, normal)| Vertex::new(position, normal).to_bytes())
            .collect(),
        indices,
    };
    let cluster = Handle::from_bytes([n; Handle::LENGTH]);
    Fixture {
        handle: Handle::from_bytes([n | 0x80; Handle::LENGTH]),
        mesh: Mesh {
            levels: vec![Level {
                error: 0.0,
                clusters: vec![ClusterBox {
                    handle: cluster,
                    min,
                    max,
                }],
            }],
        },
        cluster: (cluster, contents),
    }
}

/// A cube from −1 to 1, its faces flat: 12 triangles.
pub fn cube(n: u8) -> Fixture {
    let unit = |axis: usize| {
        let mut unit = [0.0; 3];
        unit[axis] = 1.0;
        unit
    };
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for axis in 0..3 {
        for sign in [-1.0, 1.0] {
            let normal = unit(axis).map(|x| x * sign);
            // Two axes across the face, whose cross product is its normal, so that its corners
            // go counterclockwise seen from outside.
            let (u, v) = (unit((axis + 1) % 3), unit((axis + 2) % 3));
            let (u, v) = if sign > 0.0 { (u, v) } else { (v, u) };
            let first = vertices.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = [0, 1, 2].map(|i| normal[i] + a * u[i] + b * v[i]);
                vertices.push((corner, normal));
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|corner| first + corner));
        }
    }
    fixture(n, &vertices, indices)
}

/// The sphere's rings, from +z to −z, and its segments around z.
const RINGS: u32 = 24;
const SEGMENTS: u32 = 48;

/// A sphere of radius 1, smooth: 2,208 triangles.
pub fn sphere(n: u8) -> Fixture {
    let mut vertices = Vec::new();
    for ring in 0..=RINGS {
        let down = PI * ring as f32 / RINGS as f32;
        for segment in 0..=SEGMENTS {
            let around = TAU * segment as f32 / SEGMENTS as f32;
            let at = [
                down.sin() * around.cos(),
                down.sin() * around.sin(),
                down.cos(),
            ];
            vertices.push((at, at));
        }
    }
    let mut indices = Vec::new();
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            // A corner, and the one below it on the next ring: each square of the grid in two
            // triangles, counterclockwise seen from outside, with those of no area at the poles
            // left out.
            let corner = ring * (SEGMENTS + 1) + segment;
            let below = corner + SEGMENTS + 1;
            if ring + 1 < RINGS {
                indices.extend([corner, below, below + 1]);
            }
            if ring > 0 {
                indices.extend([corner, below + 1, corner + 1]);
            }
        }
    }
    fixture(n, &vertices, indices)
}

/// The torus's squares around z, and around its tube.
const AROUND: u32 = 48;
const TUBE: u32 = 24;

/// A torus around z: a tube of radius 0.35 around a circle of radius 1, smooth: 2,304 triangles.
pub fn torus(n: u8) -> Fixture {
    let mut vertices = Vec::new();
    for step in 0..=AROUND {
        let around = TAU * step as f32 / AROUND as f32;
        for tube in 0..=TUBE {
            let across = TAU * tube as f32 / TUBE as f32;
            let normal = [
                across.cos() * around.cos(),
                across.cos() * around.sin(),
                across.sin(),
            ];
            let out = 1.0 + 0.35 * across.cos();
            let at = [out * around.cos(), out * around.sin(), 0.35 * across.sin()];
            vertices.push((at, normal));
        }
    }
    let mut indices = Vec::new();
    for step in 0..AROUND {
        for tube in 0..TUBE {
            let corner = step * (TUBE + 1) + tube;
            let next = corner + TUBE + 1;
            indices.extend([corner, next, next + 1, corner, next + 1, corner + 1]);
        }
    }
    fixture(n, &vertices, indices)
}

/// The transform that scales by `scale`, then turns by `turn`, a rotation's columns, then moves
/// to `at`.
pub fn placed(scale: [f64; 3], turn: [[f64; 3]; 3], at: [f64; 3]) -> Transform {
    let mut transform = [0.0; 16];
    for column in 0..3 {
        for row in 0..3 {
            transform[column * 4 + row] = turn[column][row] * scale[column];
        }
    }
    transform[12..15].copy_from_slice(&at);
    transform[15] = 1.0;
    transform
}

/// No turn.
pub const STRAIGHT: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// A turn about x, by `degrees`.
pub fn about_x(degrees: f64) -> [[f64; 3]; 3] {
    let (s, c) = degrees.to_radians().sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]]
}

/// A turn about z, by `degrees`.
pub fn about_z(degrees: f64) -> [[f64; 3]; 3] {
    let (s, c) = degrees.to_radians().sin_cos();
    [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// A world of `entities`, each a fixture placed by its transform, in its colour in sRGB, as the
/// page follows a scene; and its clusters, uploaded to `device`.
pub fn world(
    device: &wgpu::Device,
    entities: &[(&Fixture, Transform, [f64; 3])],
) -> (World, Cache) {
    let operations = entities
        .iter()
        .zip(1..)
        .map(|((fixture, transform, colour), n)| {
            let entity = Entity {
                id: EntityId::new(n).unwrap(),
                kind: "mesh".into(),
                transform: *transform,
                material: Material {
                    color: *colour,
                    opacity: 1.0,
                },
                data: Data::from([("mesh".to_owned(), fixture.handle)]),
            };
            Operation::EntityAdded { entity }
        });
    let change = Change {
        version: Version::new(1).unwrap(),
        session: "goldens".into(),
        command: "fixtures".into(),
        operations: operations.collect(),
        job: None,
    };
    let mut scene = Scene::default();
    scene
        .apply(&change)
        .expect("the fixtures' entities are new");
    let applied = scene.applied();
    let mut world = World::default();
    world.follow(&scene, &applied);
    let mut cache = Cache::default();
    for (fixture, ..) in entities {
        world.keep(fixture.handle, fixture.mesh.clone());
        let (handle, contents) = &fixture.cluster;
        cache.upload(device, *handle, contents);
    }
    (world, cache)
}
