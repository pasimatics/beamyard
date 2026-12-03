//! Keeps Bevy entities in sync with the [`SceneResource`].
//!
//! Whenever the scene resource changes, every object is diffed against the
//! spawned entities: new objects are spawned, removed ones despawned,
//! changed ones updated (transform, name, patch) or rebuilt (kind changed).
//!
//! Object transforms are **world** transforms in core coordinates; the
//! `parent` of a scene object only groups objects and does not affect
//! rendering.

use crate::coords::transform_to_bevy;
use crate::fixture::{
    BodyBuilder, Fixture, FixtureLiveState, FixtureMeshes, FixtureProfiles, spawn_fixture_body,
};
use crate::library::{LibraryAssets, LibraryCatalog};
use crate::{ObjectBounds, RenderSet, SceneObjectRef, SceneResource, Selection};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use by_core::{ObjectId, ObjectKind, SceneObject};

/// Scene → entity synchronisation.
pub struct SceneSyncPlugin;

impl Plugin for SceneSyncPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SceneEntities>().add_systems(
            Update,
            sync_scene
                .run_if(resource_changed::<SceneResource>)
                .in_set(RenderSet::SceneSync),
        );
    }
}

/// Map from scene object id to its root entity.
#[derive(Resource, Default, Debug)]
pub struct SceneEntities {
    pub map: HashMap<ObjectId, Entity>,
}

/// What an entity was built from; a change triggers a rebuild.
#[derive(Component, Clone, Debug, PartialEq)]
struct SpawnedFrom {
    /// Geometry-relevant part of the kind (fixture type + mode, or item id).
    shape: Shape,
}

#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Fixture { fixture_type: String, mode: String },
    Item(String),
    Group,
}

fn shape_of(kind: &ObjectKind) -> Shape {
    match kind {
        ObjectKind::Fixture {
            fixture_type, mode, ..
        } => Shape::Fixture {
            fixture_type: fixture_type.clone(),
            mode: mode.clone(),
        },
        ObjectKind::LibraryItem { item } => Shape::Item(item.clone()),
        ObjectKind::Group => Shape::Group,
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_scene(
    mut commands: Commands,
    scene: Res<SceneResource>,
    mut entities: ResMut<SceneEntities>,
    mut selection: ResMut<Selection>,
    spawned: Query<&SpawnedFrom>,
    mut fixtures: Query<&mut Fixture>,
    catalog: Res<LibraryCatalog>,
    mut lib_assets: ResMut<LibraryAssets>,
    mut profiles: ResMut<FixtureProfiles>,
    mut fixture_meshes: ResMut<FixtureMeshes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    server: Option<Res<AssetServer>>,
) {
    let present: HashSet<ObjectId> = scene.0.objects.iter().map(|o| o.id).collect();

    // Objects to (re)build.
    let mut rebuild: HashSet<ObjectId> = HashSet::default();
    for obj in &scene.0.objects {
        let want = SpawnedFrom {
            shape: shape_of(&obj.kind),
        };
        match entities.map.get(&obj.id).and_then(|e| spawned.get(*e).ok()) {
            Some(have) if have.shape == want.shape => {}
            _ => {
                rebuild.insert(obj.id);
            }
        }
    }
    let removed: Vec<ObjectId> = entities
        .map
        .keys()
        .filter(|id| !present.contains(*id))
        .copied()
        .collect();

    let doomed: HashSet<ObjectId> = removed.iter().chain(rebuild.iter()).copied().collect();
    for id in &doomed {
        if let Some(e) = entities.map.remove(id) {
            commands.entity(e).despawn();
        }
    }
    if selection.ids().iter().any(|s| !present.contains(s)) {
        selection.retain(|s| present.contains(s));
    }

    // Spawn / update.
    for obj in &scene.0.objects {
        let transform = transform_to_bevy(&obj.transform);
        match entities.map.get(&obj.id) {
            Some(&e) => {
                commands
                    .entity(e)
                    .insert((transform, Name::new(obj.name.clone())));
                if let ObjectKind::Fixture { address, .. } = &obj.kind
                    && let Ok(mut f) = fixtures.get_mut(e)
                    && f.address != *address
                {
                    f.address = *address;
                }
            }
            None => {
                let e = spawn_object(
                    &mut commands,
                    obj,
                    transform,
                    &catalog,
                    &mut lib_assets,
                    &mut profiles,
                    &mut fixture_meshes,
                    &mut meshes,
                    &mut materials,
                    server.as_deref(),
                );
                entities.map.insert(obj.id, e);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_object(
    commands: &mut Commands,
    obj: &SceneObject,
    transform: Transform,
    catalog: &LibraryCatalog,
    lib_assets: &mut LibraryAssets,
    profiles: &mut FixtureProfiles,
    fixture_meshes: &mut FixtureMeshes,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    server: Option<&AssetServer>,
) -> Entity {
    let root = commands
        .spawn((
            Name::new(obj.name.clone()),
            SceneObjectRef(obj.id),
            transform,
            Visibility::default(),
            SpawnedFrom {
                shape: shape_of(&obj.kind),
            },
        ))
        .id();
    match &obj.kind {
        ObjectKind::LibraryItem { item } => {
            match lib_assets.item(&catalog.0, item, meshes, materials) {
                Some(assets) => {
                    commands.entity(root).insert(ObjectBounds {
                        min: assets.bounds.0,
                        max: assets.bounds.1,
                    });
                    commands.entity(root).with_children(|c| {
                        for part in &assets.parts {
                            c.spawn((
                                Mesh3d(part.mesh.clone()),
                                MeshMaterial3d(part.material.clone()),
                                Transform::IDENTITY,
                            ));
                        }
                    });
                }
                None => {
                    warn!("unknown library item {item:?} for {:?}", obj.name);
                    commands.entity(root).insert(ObjectBounds {
                        min: Vec3::splat(-0.25),
                        max: Vec3::splat(0.25),
                    });
                }
            }
        }
        ObjectKind::Fixture {
            fixture_type,
            mode,
            address,
            ..
        } => {
            let profile = profiles.get(fixture_type, mode, server);
            let mut builder = BodyBuilder {
                shared: fixture_meshes,
                meshes,
                materials,
            };
            let (parts, bounds) = spawn_fixture_body(commands, root, &profile, &mut builder);
            commands.entity(root).insert((
                Fixture {
                    fixture_type: fixture_type.clone(),
                    mode: mode.clone(),
                    address: *address,
                    profile,
                },
                FixtureLiveState::default(),
                parts,
                bounds,
            ));
        }
        ObjectKind::Group => {}
    }
    root
}
