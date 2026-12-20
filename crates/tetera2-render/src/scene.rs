//! The scene the worker follows: the core's entities, as of the last version applied
//! (tetera2-protocol's `docs/protocol.md`, The subscription). Nothing here draws yet.
//!
//! - **A change is applied only after the last one,** by its version: one at or below the version
//!   applied is passed over, since it's in the scene already. Versions skip, so a gap is no error.
//! - **A change is applied all or none.** One that adds an entity the scene has, or names one it
//!   hasn't, is refused whole: the scene and the core disagree, and only a snapshot settles it.
//! - **A snapshot rebuilds the scene,** whatever its version.
//! - **The scene keeps what it was before each entity was touched,** so that it can say what a
//!   batch of changes did in all, once, however often each entity changed in it ([`Scene::applied`]).

use std::collections::BTreeMap;
use std::fmt;

use tetera2_protocol::scene::{Change, Entity, Operation};
use tetera2_protocol::subscription::Snapshot;
use tetera2_protocol::{EntityId, Version};

/// The core's entities, at the version last applied.
#[derive(Debug, Default)]
pub struct Scene {
    /// `None` until a change or a snapshot is applied.
    version: Option<Version>,
    entities: BTreeMap<EntityId, Entity>,
    /// Each entity touched since [`Scene::applied`] was last called, as it was before: `None` if
    /// the scene hadn't it.
    before: BTreeMap<EntityId, Option<Entity>>,
}

/// What the changes or the snapshot applied since the last [`Scene::applied`] did, in all.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Applied {
    /// The entities that joined the scene, by id, with their kinds.
    pub added: Vec<(EntityId, String)>,
    /// The entities that left it.
    pub removed: Vec<EntityId>,
    /// The entities still in it whose transform, material or data are not what they were.
    pub changed: Vec<EntityId>,
}

impl Applied {
    /// Whether nothing changed.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

/// A change that the scene refused: it adds an entity that the scene has, or names one it hasn't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disagreement {
    /// The change's version.
    pub version: Version,
    /// The entity.
    pub entity: EntityId,
    /// Whether the change adds it, rather than naming one that isn't there.
    pub adds: bool,
}

impl fmt::Display for Disagreement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (version, entity) = (self.version, self.entity);
        if self.adds {
            write!(
                f,
                "the change at version {version} adds entity {entity}, which the scene has already"
            )
        } else {
            write!(
                f,
                "the change at version {version} names entity {entity}, which the scene hasn't"
            )
        }
    }
}

impl Scene {
    /// The version last applied: `None` until the first change or snapshot.
    pub fn version(&self) -> Option<Version> {
        self.version
    }

    /// How many entities the scene has.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Whether the scene has no entities.
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// The entity `id`, if the scene has it.
    pub fn get(&self, id: EntityId) -> Option<&Entity> {
        self.entities.get(&id)
    }

    /// The entities, by id.
    pub fn entities(&self) -> impl Iterator<Item = &Entity> {
        self.entities.values()
    }

    /// Applies `change` if it comes after the version applied: `Ok(false)` if it doesn't, and is
    /// passed over. A change the scene disagrees with is refused whole, and changes nothing.
    pub fn apply(&mut self, change: &Change) -> Result<bool, Disagreement> {
        if self
            .version
            .is_some_and(|applied| change.version <= applied)
        {
            return Ok(false);
        }
        self.check(change)?;
        for operation in &change.operations {
            let id = target(operation);
            self.before
                .entry(id)
                .or_insert_with(|| self.entities.get(&id).cloned());
            match operation {
                Operation::EntityAdded { entity } => {
                    self.entities.insert(id, entity.clone());
                }
                Operation::EntityRemoved { .. } => {
                    self.entities.remove(&id);
                }
                Operation::TransformChanged { transform, .. } => {
                    self.present(id).transform = *transform;
                }
                Operation::MaterialChanged { material, .. } => {
                    self.present(id).material = material.clone();
                }
                Operation::DataChanged { data, .. } => {
                    self.present(id).data = data.clone();
                }
            }
        }
        self.version = Some(change.version);
        Ok(true)
    }

    /// Replaces the scene with `snapshot`'s entities, at its version.
    pub fn rebuild(&mut self, snapshot: Snapshot) {
        for (id, entity) in std::mem::take(&mut self.entities) {
            self.before.entry(id).or_insert(Some(entity));
        }
        for entity in snapshot.entities {
            self.before.entry(entity.id).or_insert(None);
            self.entities.insert(entity.id, entity);
        }
        self.version = Some(snapshot.version);
    }

    /// What the changes and snapshots applied since it was last called did, in all: an entity
    /// added then changed is added, and one added then removed is nothing.
    pub fn applied(&mut self) -> Applied {
        let mut applied = Applied::default();
        for (id, before) in std::mem::take(&mut self.before) {
            match (before, self.entities.get(&id)) {
                (None, Some(now)) => applied.added.push((id, now.kind.clone())),
                (Some(_), None) => applied.removed.push(id),
                (Some(before), Some(now)) if before != *now => applied.changed.push(id),
                _ => {}
            }
        }
        applied
    }

    /// Refuses a change that adds an entity the scene has, or names one it hasn't, by then.
    fn check(&self, change: &Change) -> Result<(), Disagreement> {
        // Whether each entity named so far is there, after the operations before.
        let mut there: BTreeMap<EntityId, bool> = BTreeMap::new();
        for operation in &change.operations {
            let id = target(operation);
            let is = *there
                .entry(id)
                .or_insert_with(|| self.entities.contains_key(&id));
            let adds = matches!(operation, Operation::EntityAdded { .. });
            if adds == is {
                return Err(Disagreement {
                    version: change.version,
                    entity: id,
                    adds,
                });
            }
            match operation {
                Operation::EntityAdded { .. } => there.insert(id, true),
                Operation::EntityRemoved { .. } => there.insert(id, false),
                _ => None,
            };
        }
        Ok(())
    }

    /// The entity `id`, which [`Scene::check`] has found there.
    fn present(&mut self, id: EntityId) -> &mut Entity {
        self.entities
            .get_mut(&id)
            .expect("a change is checked before it's applied")
    }
}

/// The entity an operation is about.
fn target(operation: &Operation) -> EntityId {
    match operation {
        Operation::EntityAdded { entity } => entity.id,
        Operation::EntityRemoved { id }
        | Operation::TransformChanged { id, .. }
        | Operation::MaterialChanged { id, .. }
        | Operation::DataChanged { id, .. } => *id,
    }
}

#[cfg(test)]
mod tests {
    use tetera2_protocol::scene::{Data, Material, Transform};
    use tetera2_protocol::subscription::Topic;

    use super::*;

    const IDENTITY: Transform = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    fn id(n: u64) -> EntityId {
        EntityId::new(n).unwrap()
    }

    fn version(n: u64) -> Version {
        Version::new(n).unwrap()
    }

    fn entity(n: u64, kind: &str) -> Entity {
        Entity {
            id: id(n),
            kind: kind.into(),
            transform: IDENTITY,
            material: Material {
                color: [1.0, 1.0, 1.0],
                opacity: 1.0,
            },
            data: Data::new(),
        }
    }

    fn added(n: u64) -> Operation {
        Operation::EntityAdded {
            entity: entity(n, "mesh"),
        }
    }

    fn removed(n: u64) -> Operation {
        Operation::EntityRemoved { id: id(n) }
    }

    fn moved(n: u64, x: f64) -> Operation {
        let mut transform = IDENTITY;
        transform[12] = x;
        Operation::TransformChanged {
            id: id(n),
            transform,
        }
    }

    fn change(v: u64, operations: Vec<Operation>) -> Change {
        Change {
            version: version(v),
            session: "s".into(),
            command: format!("c{v}"),
            operations,
            job: None,
        }
    }

    fn ids(scene: &Scene) -> Vec<u64> {
        scene.entities().map(|e| e.id.get()).collect()
    }

    #[test]
    fn a_change_is_applied_only_after_the_version_applied() {
        let mut scene = Scene::default();
        assert_eq!(scene.version(), None);
        assert_eq!(scene.apply(&change(1, vec![added(1)])), Ok(true));
        assert_eq!(scene.apply(&change(2, vec![added(2)])), Ok(true));

        // Again, or older: in the scene already, so passed over, even one it would refuse.
        assert_eq!(scene.apply(&change(2, vec![added(3)])), Ok(false));
        assert_eq!(scene.apply(&change(1, vec![removed(9)])), Ok(false));
        assert_eq!(
            (scene.version(), ids(&scene)),
            (Some(version(2)), vec![1, 2])
        );

        // Versions skip what a topic doesn't show.
        assert_eq!(scene.apply(&change(7, vec![removed(1)])), Ok(true));
        assert_eq!((scene.version(), ids(&scene)), (Some(version(7)), vec![2]));
    }

    #[test]
    fn a_change_is_applied_all_or_none() {
        let mut scene = Scene::default();
        scene.apply(&change(1, vec![added(1)])).unwrap();

        let refused = scene.apply(&change(2, vec![added(2), moved(1, 5.0), moved(9, 1.0)]));
        assert_eq!(
            refused,
            Err(Disagreement {
                version: version(2),
                entity: id(9),
                adds: false
            })
        );
        assert_eq!((scene.version(), ids(&scene)), (Some(version(1)), vec![1]));
        assert_eq!(scene.get(id(1)).unwrap().transform, IDENTITY);
    }

    #[test]
    fn a_change_that_adds_an_entity_twice_or_names_one_that_isnt_there_is_refused() {
        let mut scene = Scene::default();
        scene.apply(&change(1, vec![added(1)])).unwrap();

        let twice = scene.apply(&change(2, vec![added(1)])).unwrap_err();
        assert!(twice.adds);
        assert_eq!(
            twice.to_string(),
            "the change at version 2 adds entity 1, which the scene has already"
        );
        let missing = scene.apply(&change(2, vec![removed(4)])).unwrap_err();
        assert_eq!(
            missing.to_string(),
            "the change at version 2 names entity 4, which the scene hasn't"
        );
        let gone = scene.apply(&change(2, vec![removed(1), moved(1, 1.0)]));
        assert_eq!(gone.unwrap_err().entity, id(1));

        // Each operation is checked against the scene as the ones before leave it.
        assert_eq!(
            scene.apply(&change(2, vec![removed(1), added(1)])),
            Ok(true)
        );
        assert_eq!(
            scene.apply(&change(3, vec![added(4), moved(4, 2.0)])),
            Ok(true)
        );
        assert_eq!(scene.get(id(4)).unwrap().transform[12], 2.0);
    }

    #[test]
    fn every_operation_changes_its_entity() {
        let mut scene = Scene::default();
        scene.apply(&change(1, vec![added(1)])).unwrap();
        let material = Material {
            color: [0.5, 0.25, 0.0],
            opacity: 0.5,
        };
        let data = Data::from([("mesh".to_owned(), "ab".repeat(32).parse().unwrap())]);
        let operations = vec![
            moved(1, 3.0),
            Operation::MaterialChanged {
                id: id(1),
                material: material.clone(),
            },
            Operation::DataChanged {
                id: id(1),
                data: data.clone(),
            },
        ];
        scene.apply(&change(2, operations)).unwrap();

        let entity = scene.get(id(1)).unwrap();
        assert_eq!(
            (entity.transform[12], &entity.material, &entity.data),
            (3.0, &material, &data)
        );
    }

    #[test]
    fn what_changes_did_is_said_once_in_all() {
        let mut scene = Scene::default();
        scene
            .apply(&change(1, vec![added(1), added(2), added(3)]))
            .unwrap();
        assert_eq!(
            scene.applied().added,
            [
                (id(1), "mesh".into()),
                (id(2), "mesh".into()),
                (id(3), "mesh".into())
            ]
        );
        assert!(scene.applied().is_empty(), "said once");

        // A thousand moves are one change; a move back is none; an entity that came and went is
        // nothing.
        for v in 2..1002 {
            scene.apply(&change(v, vec![moved(1, v as f64)])).unwrap();
        }
        scene.apply(&change(1002, vec![moved(2, 1.0)])).unwrap();
        scene.apply(&change(1003, vec![moved(2, 0.0)])).unwrap();
        scene
            .apply(&change(1004, vec![added(4), moved(4, 1.0)]))
            .unwrap();
        scene
            .apply(&change(1005, vec![removed(4), removed(3)]))
            .unwrap();
        scene.apply(&change(1006, vec![added(5)])).unwrap();

        let applied = scene.applied();
        assert_eq!(applied.added, [(id(5), "mesh".into())]);
        assert_eq!(applied.removed, [id(3)]);
        assert_eq!(applied.changed, [id(1)]);
    }

    #[test]
    fn a_snapshot_rebuilds_the_scene_at_its_version() {
        let mut scene = Scene::default();
        scene
            .apply(&change(3, vec![added(1), added(2), added(3)]))
            .unwrap();
        scene.applied();

        let mut moved_two = entity(2, "mesh");
        moved_two.transform[12] = 4.0;
        let snapshot = Snapshot {
            topic: Topic::Scene,
            version: version(10),
            entities: vec![moved_two, entity(3, "mesh"), entity(4, "points")],
            jobs: None,
        };
        scene.rebuild(snapshot);

        assert_eq!(
            (scene.version(), ids(&scene)),
            (Some(version(10)), vec![2, 3, 4])
        );
        let applied = scene.applied();
        assert_eq!(applied.added, [(id(4), "points".into())]);
        assert_eq!(applied.removed, [id(1)]);
        assert_eq!(applied.changed, [id(2)], "3 is as it was");

        // The changes after it are checked against it.
        assert_eq!(scene.apply(&change(9, vec![removed(2)])), Ok(false));
        assert_eq!(scene.apply(&change(11, vec![removed(2)])), Ok(true));
    }

    #[test]
    fn an_older_snapshot_still_rebuilds_the_scene() {
        // The core is the truth: one that lost its last versions is followed as it is.
        let mut scene = Scene::default();
        scene.apply(&change(8, vec![added(1)])).unwrap();
        assert_eq!(scene.applied().added.len(), 1);
        let snapshot = Snapshot {
            topic: Topic::Scene,
            version: version(5),
            entities: vec![],
            jobs: None,
        };
        scene.rebuild(snapshot);
        assert_eq!((scene.version(), scene.len()), (Some(version(5)), 0));
        assert!(scene.is_empty());
        assert_eq!(scene.applied().removed, [id(1)]);
    }
}
