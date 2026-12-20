//! The scene as the renderer draws it: its meshes, placed (tetera2-protocol's `docs/protocol.md`,
//! Meshes). It follows the scene's changes, and the worker's chunk fetcher hands it each mesh frame
//! it keeps and lets go; the GPU's cache has their clusters.
//!
//! - **A `mesh` entity is drawn** by its transform, its colour and the mesh frame its data names,
//!   once that's here. The other kinds aren't drawn yet.
//! - **Its colour** is its material's, clamped from 0 to 1 and in linear light. Its opacity waits
//!   for order-independent transparency, R3.7: meshes are opaque.
//! - **One level of each mesh is drawn** ([`level`]): the finest whose clusters are all on the
//!   GPU, or while none is, the coarsest, with those of its clusters that are, since the
//!   coarsest come first. Each level is the whole mesh again, so two are never drawn at once.
//! - **Until a scene is followed,** the test scene is drawn in its place.

use std::collections::{BTreeMap, HashMap};

use tetera2_protocol::mesh::{Level, Mesh};
use tetera2_protocol::scene::{Entity, Transform};
use tetera2_protocol::{EntityId, Handle};

use crate::camera::Bounds;
use crate::scene::{Applied, Scene};
use crate::triangle::linear;

/// The scene's meshes, as the renderer draws them.
#[derive(Debug, Default)]
pub struct World {
    /// Each mesh entity's transform, colour and mesh frame.
    entities: BTreeMap<EntityId, Entry>,
    /// The mesh frames here, with their bounds in their own coordinates.
    meshes: HashMap<Handle, (Mesh, Bounds)>,
    followed: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Entry {
    transform: Transform,
    colour: [f32; 3],
    mesh: Handle,
}

/// A mesh entity whose mesh frame is here, as the pass draws it.
#[derive(Debug, Clone, Copy)]
pub struct Placed<'a> {
    /// Its transform.
    pub transform: &'a Transform,
    /// Its colour, in linear light.
    pub colour: [f32; 3],
    /// Its mesh frame.
    pub mesh: &'a Mesh,
}

impl World {
    /// The scene has changed as `applied` says: whether what's drawn may have. The first scene
    /// followed always changes it, from the test scene.
    pub fn follow(&mut self, scene: &Scene, applied: &Applied) -> bool {
        let mut changed = !self.followed;
        self.followed = true;
        let named = applied
            .added
            .iter()
            .map(|(id, _)| id)
            .chain(&applied.changed);
        for &id in named {
            let entry = scene.get(id).and_then(entry);
            let before = match &entry {
                Some(entry) => self.entities.insert(id, entry.clone()),
                None => self.entities.remove(&id),
            };
            changed |= before != entry;
        }
        for id in &applied.removed {
            changed |= self.entities.remove(id).is_some();
        }
        changed
    }

    /// The mesh frame `handle` is here: `mesh`.
    pub fn keep(&mut self, handle: Handle, mesh: Mesh) {
        let bounds = bounds(&mesh);
        self.meshes.insert(handle, (mesh, bounds));
    }

    /// The mesh frame `handle` isn't here any more.
    pub fn let_go(&mut self, handle: &Handle) {
        self.meshes.remove(handle);
    }

    /// Whether a scene is followed. Until one is, the test scene is drawn.
    pub fn followed(&self) -> bool {
        self.followed
    }

    /// The mesh entities whose mesh frames are here, by id.
    pub fn placed(&self) -> impl Iterator<Item = Placed<'_>> {
        self.entities.values().filter_map(|entry| {
            let (mesh, _) = self.meshes.get(&entry.mesh)?;
            Some(Placed {
                transform: &entry.transform,
                colour: entry.colour,
                mesh,
            })
        })
    }

    /// The box that holds the meshes here, placed: `None` while there are none.
    pub fn bounds(&self) -> Option<Bounds> {
        let placed = self.entities.values().filter_map(|entry| {
            let (_, bounds) = self.meshes.get(&entry.mesh)?;
            Some(bounds.placed(&entry.transform))
        });
        placed.reduce(Bounds::union)
    }
}

/// The mesh frame that `entity` names, if it's a mesh: its data's `mesh`.
pub fn mesh_frame(entity: &Entity) -> Option<Handle> {
    if entity.kind == "mesh" {
        entity.data.get("mesh").copied()
    } else {
        None
    }
}

/// The level of `mesh` to draw, when the clusters on the GPU are those `here`: the finest whose
/// clusters all are, or while none is, the coarsest. `None` only for a mesh with no levels, which
/// no decoded mesh frame is.
pub fn level(mesh: &Mesh, here: impl Fn(&Handle) -> bool) -> Option<&Level> {
    let mut levels = mesh.levels.iter();
    let complete = levels.find(|level| level.clusters.iter().all(|c| here(&c.handle)));
    complete.or(mesh.levels.last())
}

/// What the world keeps of `entity`, if it's a mesh.
fn entry(entity: &Entity) -> Option<Entry> {
    Some(Entry {
        transform: entity.transform,
        colour: entity
            .material
            .color
            .map(|channel| linear(channel.clamp(0.0, 1.0)) as f32),
        mesh: mesh_frame(entity)?,
    })
}

/// The box that holds all of `mesh`'s clusters, in its own coordinates.
fn bounds(mesh: &Mesh) -> Bounds {
    let clusters = mesh.levels.iter().flat_map(|level| &level.clusters);
    let boxes = clusters.map(|cluster| Bounds {
        min: cluster.min.map(f64::from),
        max: cluster.max.map(f64::from),
    });
    boxes.reduce(Bounds::union).unwrap_or(Bounds {
        min: [0.0; 3],
        max: [0.0; 3],
    })
}

#[cfg(test)]
mod tests {
    use tetera2_protocol::Version;
    use tetera2_protocol::mesh::ClusterBox;
    use tetera2_protocol::scene::{Change, Data, Material, Operation};

    use super::*;

    const IDENTITY: Transform = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    fn handle(n: u8) -> Handle {
        Handle::from_bytes([n; Handle::LENGTH])
    }

    fn id(n: u64) -> EntityId {
        EntityId::new(n).unwrap()
    }

    /// Entity `n`, of `kind`, whose data names mesh frame `mesh`, moved `x` along x.
    fn entity(n: u64, kind: &str, mesh: u8, x: f64) -> Entity {
        let mut transform = IDENTITY;
        transform[12] = x;
        Entity {
            id: id(n),
            kind: kind.into(),
            transform,
            material: Material {
                color: [1.0, 0.5, 0.0],
                opacity: 1.0,
            },
            data: Data::from([("mesh".to_owned(), handle(mesh))]),
        }
    }

    /// A mesh frame whose levels, finest first, list these clusters, each of the unit box.
    fn mesh(levels: &[&[u8]]) -> Mesh {
        let levels = levels.iter().zip(0_u8..).map(|(clusters, n)| Level {
            error: f32::from(n),
            clusters: clusters
                .iter()
                .map(|&cluster| ClusterBox {
                    handle: handle(cluster),
                    min: [0.0; 3],
                    max: [1.0; 3],
                })
                .collect(),
        });
        Mesh {
            levels: levels.collect(),
        }
    }

    /// A scene, and the world following it.
    #[derive(Default)]
    struct Test {
        scene: Scene,
        world: World,
        version: u64,
    }

    impl Test {
        /// Applies `operations` as one change: whether the world says what's drawn changed.
        fn apply(&mut self, operations: Vec<Operation>) -> bool {
            self.version += 1;
            let change = Change {
                version: Version::new(self.version).unwrap(),
                session: "s".into(),
                command: "c".into(),
                operations,
                job: None,
            };
            self.scene.apply(&change).unwrap();
            let applied = self.scene.applied();
            self.world.follow(&self.scene, &applied)
        }

        fn add(&mut self, entity: Entity) -> bool {
            self.apply(vec![Operation::EntityAdded { entity }])
        }

        /// The entities placed, each by its transform's x.
        fn placed(&self) -> Vec<f64> {
            self.world
                .placed()
                .map(|placed| placed.transform[12])
                .collect()
        }
    }

    #[test]
    fn a_mesh_entity_is_drawn_once_its_mesh_frame_is_here() {
        let mut t = Test::default();
        t.add(entity(1, "mesh", 7, 10.0));
        t.add(entity(2, "marker", 7, 20.0));
        assert_eq!(t.placed(), [] as [f64; 0], "its mesh frame isn't here");
        assert_eq!(t.world.bounds(), None);

        t.world.keep(handle(7), mesh(&[&[1]]));

        assert_eq!(t.placed(), [10.0], "only the mesh is drawn");
        let placed = t.world.placed().next().unwrap();
        assert_eq!(placed.colour, [1.0, linear(0.5) as f32, 0.0]);
        assert_eq!(placed.mesh, &mesh(&[&[1]]));
        let bounds = Bounds {
            min: [10.0, 0.0, 0.0],
            max: [11.0, 1.0, 1.0],
        };
        assert_eq!(t.world.bounds(), Some(bounds));

        t.world.let_go(&handle(7));
        assert_eq!(t.placed(), [] as [f64; 0]);
    }

    #[test]
    fn the_bounds_hold_every_mesh_placed() {
        let mut t = Test::default();
        t.add(entity(1, "mesh", 7, -5.0));
        t.add(entity(2, "mesh", 7, 3.0));
        t.add(entity(3, "mesh", 8, 0.0));
        t.world.keep(handle(7), mesh(&[&[1]]));

        let bounds = Bounds {
            min: [-5.0, 0.0, 0.0],
            max: [4.0, 1.0, 1.0],
        };
        assert_eq!(t.world.bounds(), Some(bounds), "8 isn't here");
    }

    #[test]
    fn what_changes_what_is_drawn_says_so() {
        let mut t = Test::default();
        assert!(!t.world.followed());
        assert!(t.apply(vec![]), "the first scene replaces the test scene");
        assert!(t.world.followed());
        assert!(!t.apply(vec![]), "a version alone changes nothing");
        assert!(!t.add(entity(1, "marker", 7, 0.0)), "markers aren't drawn");
        assert!(t.add(entity(2, "mesh", 7, 0.0)));

        let moved = Operation::TransformChanged {
            id: id(2),
            transform: entity(2, "mesh", 7, 1.0).transform,
        };
        assert!(t.apply(vec![moved]));
        let coloured = Operation::MaterialChanged {
            id: id(2),
            material: Material {
                color: [0.0; 3],
                opacity: 1.0,
            },
        };
        assert!(t.apply(vec![coloured]));
        let unmeshed = Operation::DataChanged {
            id: id(2),
            data: Data::new(),
        };
        assert!(t.apply(vec![unmeshed]), "it's a mesh no more");
        assert_eq!(t.placed(), [] as [f64; 0]);
        assert!(!t.apply(vec![Operation::EntityRemoved { id: id(2) }]));
        assert!(!t.apply(vec![Operation::EntityRemoved { id: id(1) }]));
    }

    #[test]
    fn a_removed_mesh_is_drawn_no_more() {
        let mut t = Test::default();
        t.add(entity(1, "mesh", 7, 0.0));
        t.add(entity(2, "mesh", 7, 2.0));
        t.world.keep(handle(7), mesh(&[&[1]]));

        assert!(t.apply(vec![Operation::EntityRemoved { id: id(1) }]));
        assert_eq!(t.placed(), [2.0]);
    }

    #[test]
    fn the_level_drawn_is_the_finest_whose_clusters_are_all_here_or_the_coarsest() {
        // Finest first: 1 and 2, then 3, then 4.
        let mesh = mesh(&[&[1, 2], &[3], &[4]]);
        let drawn = |here: &[u8]| {
            let level = level(&mesh, |handle| {
                here.iter().any(|&n| handle == &self::handle(n))
            });
            level.unwrap().error
        };
        assert_eq!(drawn(&[]), 2.0, "the coarsest, while none is here");
        assert_eq!(drawn(&[4]), 2.0);
        assert_eq!(drawn(&[1, 4]), 2.0, "the finest isn't all here");
        assert_eq!(drawn(&[1, 3, 4]), 1.0);
        assert_eq!(drawn(&[1, 2, 3]), 0.0);
        assert!(level(&Mesh { levels: vec![] }, |_| true).is_none());
    }

    #[test]
    fn a_colour_past_0_or_1_is_clamped() {
        let mut t = Test::default();
        let mut bright = entity(1, "mesh", 7, 0.0);
        bright.material.color = [1.5, -0.5, 0.25];
        t.add(bright);
        t.world.keep(handle(7), mesh(&[&[1]]));

        let colour = t.world.placed().next().unwrap().colour;
        assert_eq!(colour, [1.0, 0.0, linear(0.25) as f32]);
    }
}
