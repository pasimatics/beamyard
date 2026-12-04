//! Fixtures: bodies, DMX evaluation and pan/tilt pose.
//!
//! A fixture body is built from its GDTF geometry tree once the `.gdtf`
//! has loaded (see [`FixtureProfiles`]); until then (or if it fails) a
//! procedural base/yoke/head stand-in is shown. Either way the fixture
//! hangs below its mounting point and its beams leave along −Y in Bevy
//! (= −Z in core/GDTF) at pan = tilt = 0.
//!
//! ```text
//! root (SceneObjectRef, Fixture, FixtureLiveState, FixtureParts)
//! └── geometry tree (GDTF) / base → yoke → head (fallback)
//!     ├── axis entities (FixtureAxis): pan rotates about local +Y, tilt about +X
//!     └── beam entities: lens disc, beam cone (BeamCone), SpotLight
//! ```

use crate::beam::{BeamCone, BeamParams, FixtureLight};
use crate::coords::{quat_to_bevy, vec_to_bevy};
use crate::integration::{
    BodyKind, FixtureProfile, FixtureState, GdtfAsset, GdtfLoader, fixture_asset_path,
};
use crate::model::{ModelBuilder, ModelCache};
use crate::scene_sync::SceneEntities;
use crate::{DmxSource, ObjectBounds, RenderSet, SceneResource};
use bevy::math::Affine3A;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use by_core::{DmxAddress, UNIVERSE_SIZE, UniverseId};
use by_gdtf::{FixtureType, Geometry, GeometryKind, PrimitiveType};
use std::sync::Arc;

/// DMX evaluation and fixture pose.
pub struct FixturePlugin;

impl Plugin for FixturePlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<GdtfAsset>()
            .register_asset_loader(GdtfLoader)
            .init_resource::<FixtureProfiles>()
            .init_resource::<FixtureMeshes>()
            .configure_sets(
                Update,
                (
                    RenderSet::SceneSync,
                    RenderSet::EvaluateFixtures,
                    RenderSet::ApplyFixtures,
                )
                    .chain(),
            )
            .add_systems(Update, poll_fixture_types.before(RenderSet::SceneSync))
            .add_systems(
                Update,
                evaluate_fixtures.in_set(RenderSet::EvaluateFixtures),
            )
            .add_systems(Update, apply_pose.in_set(RenderSet::ApplyFixtures));
    }
}

struct ProfileEntry {
    handle: Option<Handle<GdtfAsset>>,
    profile: Arc<FixtureProfile>,
    done: bool,
}

/// Fixture type + mode → profile. Starts loading the GDTF on first use and
/// swaps the placeholder for the real profile once it has loaded.
#[derive(Resource, Default)]
pub struct FixtureProfiles {
    entries: HashMap<(String, String), ProfileEntry>,
}

impl FixtureProfiles {
    /// Profile for a fixture type id and mode; starts loading its GDTF.
    pub fn get(
        &mut self,
        fixture_type: &str,
        mode: &str,
        server: Option<&AssetServer>,
    ) -> Arc<FixtureProfile> {
        let key = (fixture_type.to_owned(), mode.to_owned());
        let entry = self.entries.entry(key).or_insert_with(|| ProfileEntry {
            handle: None,
            profile: Arc::new(FixtureProfile::placeholder(fixture_type, mode)),
            done: false,
        });
        if entry.handle.is_none()
            && !entry.done
            && let Some(server) = server
        {
            entry.handle = Some(server.load(fixture_asset_path(fixture_type)));
        }
        entry.profile.clone()
    }

    /// Profile if already requested (no loading side effects).
    pub fn peek(&self, fixture_type: &str, mode: &str) -> Option<Arc<FixtureProfile>> {
        self.entries
            .get(&(fixture_type.to_owned(), mode.to_owned()))
            .map(|e| e.profile.clone())
    }

    /// Insert a profile directly (e.g. from a GDTF the user uploaded).
    pub fn insert(&mut self, profile: FixtureProfile) {
        let key = (profile.fixture_type.clone(), profile.mode.clone());
        self.entries.insert(
            key,
            ProfileEntry {
                handle: None,
                profile: Arc::new(profile),
                done: true,
            },
        );
    }

    /// DMX footprint of a type + mode (placeholder guess until loaded).
    pub fn footprint(&self, fixture_type: &str, mode: &str) -> usize {
        self.peek(fixture_type, mode)
            .map(|p| p.footprint)
            .unwrap_or_else(|| FixtureProfile::placeholder(fixture_type, mode).footprint)
    }
}

/// Swaps in loaded GDTF profiles and rebuilds the affected fixtures.
fn poll_fixture_types(
    mut commands: Commands,
    mut profiles: ResMut<FixtureProfiles>,
    assets: Res<Assets<GdtfAsset>>,
    server: Res<AssetServer>,
    fixtures: Query<(Entity, &Fixture)>,
    mut entities: ResMut<SceneEntities>,
    mut scene: ResMut<SceneResource>,
) {
    let mut changed = Vec::new();
    for (key, entry) in profiles.entries.iter_mut() {
        if entry.done {
            continue;
        }
        let Some(handle) = &entry.handle else {
            continue;
        };
        if let Some(asset) = assets.get(handle) {
            entry.profile = Arc::new(FixtureProfile::from_gdtf(&key.0, &key.1, asset.0.clone()));
            entry.done = true;
            changed.push(key.clone());
            info!("loaded fixture type {} ({})", key.0, key.1);
        } else if server.load_state(handle.id()).is_failed() {
            warn!(
                "could not load fixture type {} — using a placeholder body",
                key.0
            );
            entry.done = true;
        }
    }
    if changed.is_empty() {
        return;
    }
    let mut any = false;
    for (e, f) in &fixtures {
        if changed
            .iter()
            .any(|(t, m)| *t == f.fixture_type && *m == f.mode)
        {
            commands.entity(e).despawn();
            entities.map.retain(|_, v| *v != e);
            any = true;
        }
    }
    if any {
        scene.set_changed();
    }
}

/// A fixture scene object.
#[derive(Component, Clone, Debug)]
pub struct Fixture {
    pub fixture_type: String,
    pub mode: String,
    pub address: Option<DmxAddress>,
    pub profile: Arc<FixtureProfile>,
}

/// Current evaluated state of a fixture (updated every frame from DMX).
#[derive(Component, Clone, Debug, Default)]
pub struct FixtureLiveState(pub FixtureState);

/// Which attribute drives an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisAttribute {
    /// Rotates about the axis' local +Y (core +Z).
    Pan,
    /// Rotates about the axis' local +X.
    Tilt,
}

/// A rotating geometry of a fixture.
#[derive(Component, Debug, Clone, Copy)]
pub struct FixtureAxis {
    pub attribute: AxisAttribute,
    /// Rest rotation (from the geometry tree).
    pub base: Quat,
}

/// One beam of a fixture.
#[derive(Debug, Clone)]
pub struct BeamPart {
    pub cone: Entity,
    pub light: Entity,
    pub lens: Entity,
    /// GDTF instance path (e.g. `"Body/Cell 1/Beam"`), matched against
    /// `CellState::beams` for multi-instance fixtures.
    pub path: String,
}

/// Entities making up a fixture.
#[derive(Component, Clone, Debug, Default)]
pub struct FixtureParts {
    pub axes: Vec<Entity>,
    pub beams: Vec<BeamPart>,
}

/// Shared meshes/materials for fixture bodies.
#[derive(Resource, Default)]
pub struct FixtureMeshes {
    pub unit_cube: Handle<Mesh>,
    pub unit_cylinder: Handle<Mesh>,
    pub lens_disc: Handle<Mesh>,
    /// Proxy mesh of the volumetric beam (see `beam_material::beam_volume_mesh`).
    pub beam_cone: Handle<Mesh>,
    /// Unit quad (normal +Y) for gobo projections.
    pub beam_quad: Handle<Mesh>,
    pub body: Handle<StandardMaterial>,
    initialized: bool,
}

impl FixtureMeshes {
    fn ensure(&mut self, meshes: &mut Assets<Mesh>, materials: &mut Assets<StandardMaterial>) {
        if self.initialized {
            return;
        }
        self.unit_cube = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
        self.unit_cylinder = meshes.add(Cylinder::new(0.5, 1.0));
        self.lens_disc = meshes.add(Cylinder::new(0.5, 0.01));
        self.beam_cone = meshes.add(crate::beam_material::beam_volume_mesh(32));
        self.beam_quad = meshes.add(Plane3d::default().mesh().size(1.0, 1.0));
        self.body = materials.add(StandardMaterial {
            base_color: Color::srgb(0.035, 0.035, 0.04),
            metallic: 0.2,
            perceptual_roughness: 0.55,
            ..default()
        });
        self.initialized = true;
    }
}

/// Context for spawning bodies.
pub struct BodyBuilder<'a> {
    pub shared: &'a mut FixtureMeshes,
    pub meshes: &'a mut Assets<Mesh>,
    pub materials: &'a mut Assets<StandardMaterial>,
    /// Cache of GDTF model meshes.
    pub models: &'a mut ModelCache,
    /// For model textures (`None`: textures are skipped).
    pub images: Option<&'a mut Assets<Image>>,
}

impl BodyBuilder<'_> {
    /// Spawn lens, cone and spot light as children of `parent` at the
    /// local origin (beam along −Y).
    ///
    /// With `glow_only` (the fixture has a real model with its own lens)
    /// the lens disc is drawn additively: invisible while dark, glowing in
    /// the beam colour when on.
    fn spawn_beam(
        &mut self,
        c: &mut ChildSpawnerCommands,
        lens_radius: f32,
        path: String,
        glow_only: bool,
    ) -> BeamPart {
        let lens_mat = self.materials.add(StandardMaterial {
            base_color: Color::BLACK,
            emissive: LinearRgba::BLACK,
            perceptual_roughness: if glow_only { 1.0 } else { 0.1 },
            // No specular either, so the additive disc is truly invisible
            // while dark.
            reflectance: if glow_only { 0.0 } else { 0.5 },
            alpha_mode: if glow_only {
                AlphaMode::Add
            } else {
                AlphaMode::Opaque
            },
            ..default()
        });
        let lens = c
            .spawn((
                Mesh3d(self.shared.lens_disc.clone()),
                MeshMaterial3d(lens_mat),
                Transform::from_xyz(0.0, -0.006, 0.0).with_scale(Vec3::new(
                    2.0 * lens_radius,
                    1.0,
                    2.0 * lens_radius,
                )),
            ))
            .id();
        // Mesh and material are added by `beam::init_beam_visuals`.
        let cone = c
            .spawn((
                BeamCone { lens_radius },
                BeamParams::default(),
                Transform::from_xyz(0.0, -0.022, 0.0),
                Visibility::Hidden,
                bevy::light::NotShadowCaster,
                bevy::light::NotShadowReceiver,
            ))
            .id();
        let light = c
            .spawn((
                FixtureLight,
                SpotLight {
                    intensity: 0.0,
                    range: 40.0,
                    radius: lens_radius * 0.5,
                    shadow_maps_enabled: false,
                    ..default()
                },
                Transform::from_xyz(0.0, -0.03, 0.0).looking_to(Vec3::NEG_Y, Vec3::Z),
                Visibility::Hidden,
            ))
            .id();
        BeamPart {
            cone,
            light,
            lens,
            path,
        }
    }
}

/// Build the fixture body under `root`: from the GDTF geometry tree when
/// available, else procedurally. Returns the parts and local bounds.
pub fn spawn_fixture_body(
    commands: &mut Commands,
    root: Entity,
    profile: &FixtureProfile,
    b: &mut BodyBuilder,
) -> (FixtureParts, ObjectBounds) {
    b.shared.ensure(b.meshes, b.materials);
    if let (Some(ft), Some(eval)) = (&profile.gdtf, &profile.evaluator)
        && let Some(mode) = ft.mode(eval.mode())
        && let Some(geo) = ft.mode_root(mode)
    {
        let mut parts = FixtureParts::default();
        let mut bounds = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let pan = eval.pan_axis().map(str::to_owned);
        let tilt = eval.tilt_axis().map(str::to_owned);
        let mut ctx = GdtfSpawn {
            fixture_type: &profile.fixture_type,
            ft,
            any_model: false,
            pan,
            tilt,
            parts: &mut parts,
            bounds: &mut bounds,
        };
        commands.entity(root).with_children(|c| {
            ctx.spawn(c, b, geo, Affine3A::IDENTITY, String::new(), 0);
        });
        if bounds.0.x > bounds.1.x {
            bounds = (Vec3::splat(-0.2), Vec3::splat(0.2));
        }
        return (
            parts,
            ObjectBounds {
                min: bounds.0,
                max: bounds.1,
            },
        );
    }
    spawn_procedural_body(commands, root, profile, b)
}

struct GdtfSpawn<'a> {
    fixture_type: &'a str,
    ft: &'a Arc<FixtureType>,
    /// A real model mesh has been used (lenses become glow-only).
    any_model: bool,
    pan: Option<String>,
    tilt: Option<String>,
    parts: &'a mut FixtureParts,
    bounds: &'a mut (Vec3, Vec3),
}

/// Core (Z-up) affine → Bevy transform.
fn affine_to_bevy(a: &Affine3A) -> Transform {
    let (scale, rot, trans) = a.to_scale_rotation_translation();
    Transform {
        translation: vec_to_bevy(trans),
        rotation: quat_to_bevy(rot),
        scale: Vec3::new(scale.x, scale.z, scale.y),
    }
}

impl GdtfSpawn<'_> {
    fn spawn(
        &mut self,
        c: &mut ChildSpawnerCommands,
        b: &mut BodyBuilder,
        geo: &Geometry,
        parent_world: Affine3A,
        parent_path: String,
        depth: usize,
    ) {
        if depth > 16 {
            return;
        }
        let local = affine_to_bevy(&geo.position);
        let world = parent_world
            * Affine3A::from_scale_rotation_translation(
                local.scale,
                local.rotation,
                local.translation,
            );
        let path = if parent_path.is_empty() {
            geo.name.clone()
        } else {
            format!("{parent_path}/{}", geo.name)
        };
        let axis = if Some(&geo.name) == self.pan.as_ref() {
            Some(AxisAttribute::Pan)
        } else if Some(&geo.name) == self.tilt.as_ref() {
            Some(AxisAttribute::Tilt)
        } else {
            None
        };
        let mut e = c.spawn((local, Visibility::default(), Name::new(geo.name.clone())));
        if let Some(attribute) = axis {
            e.insert(FixtureAxis {
                attribute,
                base: local.rotation,
            });
            self.parts.axes.push(e.id());
        }
        // Model: real mesh from the GDTF if available, else box/cylinder.
        let model = geo.model.as_deref().and_then(|m| self.ft.model(m));
        let mut children: Vec<(Mesh3d, Transform, Option<Handle<StandardMaterial>>)> = Vec::new();
        let is_beam = matches!(geo.kind, GeometryKind::Beam(_));
        let real = match model {
            Some(m) if !is_beam => {
                let mut mb = ModelBuilder {
                    meshes: b.meshes,
                    materials: b.materials,
                    images: b.images.as_deref_mut(),
                };
                b.models.gdtf_model(self.fixture_type, self.ft, m, &mut mb)
            }
            _ => None,
        };
        if let Some(assets) = real {
            self.any_model = true;
            for part in &assets.parts {
                children.push((
                    Mesh3d(part.mesh.clone()),
                    Transform::IDENTITY,
                    part.material.clone(),
                ));
            }
            for corner in crate::camera::corners(assets.min, assets.max) {
                let p = world.transform_point3(corner);
                self.bounds.0 = self.bounds.0.min(p);
                self.bounds.1 = self.bounds.1.max(p);
            }
        } else if let Some(m) = model
            && m.length > 0.0
            && m.width > 0.0
            && m.height > 0.0
            && !is_beam
        {
            // Model dims: length = X, width = Y, height = Z (core).
            let size = Vec3::new(m.length, m.height, m.width);
            let cube = b.shared.unit_cube.clone();
            let cyl = b.shared.unit_cylinder.clone();
            let mut shapes: Vec<(Mesh3d, Transform)> = Vec::new();
            match m.primitive_type {
                // U-shaped yoke: two arms and a bridge at the top.
                PrimitiveType::Yoke => {
                    let arm = Vec3::new(0.06f32.min(size.x * 0.2), size.y, size.z.min(0.14));
                    for sx in [-0.5f32, 0.5] {
                        shapes.push((
                            Mesh3d(cube.clone()),
                            Transform::from_xyz(sx * (size.x - arm.x), 0.0, 0.0).with_scale(arm),
                        ));
                    }
                    let bridge = Vec3::new(size.x, 0.05f32.min(size.y * 0.2), arm.z);
                    shapes.push((
                        Mesh3d(cube),
                        Transform::from_xyz(0.0, 0.5 * (size.y - bridge.y), 0.0).with_scale(bridge),
                    ));
                }
                // Barrel along the beam axis.
                PrimitiveType::Head | PrimitiveType::Cylinder | PrimitiveType::Conventional => {
                    shapes.push((Mesh3d(cyl), Transform::from_scale(size)));
                }
                _ => shapes.push((Mesh3d(cube), Transform::from_scale(size))),
            }
            children.extend(shapes.into_iter().map(|(m, t)| (m, t, None)));
            for corner in crate::camera::corners(-size * 0.5, size * 0.5) {
                let p = world.transform_point3(corner);
                self.bounds.0 = self.bounds.0.min(p);
                self.bounds.1 = self.bounds.1.max(p);
            }
        }
        let body = b.shared.body.clone();
        let mut beam_part = None;
        e.with_children(|cc| {
            for (mesh, t, mat) in children {
                cc.spawn((mesh, MeshMaterial3d(mat.unwrap_or_else(|| body.clone())), t));
            }
            if let GeometryKind::Beam(beam) = &geo.kind {
                let r = if beam.beam_radius > 0.0 {
                    beam.beam_radius
                } else {
                    0.05
                };
                beam_part = Some(b.spawn_beam(cc, r, path.clone(), self.any_model));
            }
            for child in &geo.children {
                self.spawn(cc, b, child, world, path.clone(), depth + 1);
            }
            if let GeometryKind::Reference { geometry, .. } = &geo.kind
                && let Some(target) = self.ft.top_level_geometry(geometry)
            {
                // Instance of a top-level geometry: its children appear here.
                for child in &target.children {
                    self.spawn(cc, b, child, world, path.clone(), depth + 1);
                }
            }
        });
        if let Some(bp) = beam_part {
            self.parts.beams.push(bp);
        }
    }
}

fn spawn_procedural_body(
    commands: &mut Commands,
    root: Entity,
    profile: &FixtureProfile,
    b: &mut BodyBuilder,
) -> (FixtureParts, ObjectBounds) {
    let [w, d, h] = profile.body_size;
    let body = b.shared.body.clone();
    let cube = b.shared.unit_cube.clone();
    let cyl = b.shared.unit_cylinder.clone();
    let (base_h, yoke_y, head_y, head_r, head_len) = match profile.body {
        BodyKind::MovingHead => (0.22 * h, -0.22 * h, -0.5 * h, 0.36 * w.min(d), 0.55 * h),
        BodyKind::Par => (0.05 * h, -0.05 * h, -0.25 * h, 0.45 * w.min(d), 0.6 * h),
    };
    let mut parts = FixtureParts::default();
    commands.entity(root).with_children(|c| {
        c.spawn((
            Mesh3d(cube.clone()),
            MeshMaterial3d(body.clone()),
            Transform::from_xyz(0.0, -base_h * 0.5, 0.0).with_scale(Vec3::new(w, base_h, d * 0.8)),
        ));
        let mut yoke = c.spawn((Transform::from_xyz(0.0, yoke_y, 0.0), Visibility::default()));
        if profile.body == BodyKind::MovingHead {
            yoke.insert(FixtureAxis {
                attribute: AxisAttribute::Pan,
                base: Quat::IDENTITY,
            });
            parts.axes.push(yoke.id());
        }
        yoke.with_children(|y| {
            if profile.body == BodyKind::MovingHead {
                let arm_len = (head_y - yoke_y).abs() + 0.05;
                for sx in [-1.0f32, 1.0] {
                    y.spawn((
                        Mesh3d(cube.clone()),
                        MeshMaterial3d(body.clone()),
                        Transform::from_xyz(sx * (head_r + 0.03), -arm_len * 0.5, 0.0)
                            .with_scale(Vec3::new(0.04, arm_len, 0.1)),
                    ));
                }
                y.spawn((
                    Mesh3d(cube.clone()),
                    MeshMaterial3d(body.clone()),
                    Transform::from_xyz(0.0, -0.02, 0.0).with_scale(Vec3::new(
                        2.0 * head_r + 0.1,
                        0.04,
                        0.1,
                    )),
                ));
            }
            let mut head = y.spawn((
                Transform::from_xyz(0.0, head_y - yoke_y, 0.0),
                Visibility::default(),
            ));
            if profile.body == BodyKind::MovingHead {
                head.insert(FixtureAxis {
                    attribute: AxisAttribute::Tilt,
                    base: Quat::IDENTITY,
                });
                parts.axes.push(head.id());
            }
            head.with_children(|hd| {
                hd.spawn((
                    Mesh3d(cyl.clone()),
                    MeshMaterial3d(body.clone()),
                    Transform::from_scale(Vec3::new(2.0 * head_r, head_len, 2.0 * head_r)),
                ));
                hd.spawn((
                    Transform::from_xyz(0.0, -head_len * 0.5, 0.0),
                    Visibility::default(),
                ))
                .with_children(|lens| {
                    parts
                        .beams
                        .push(b.spawn_beam(lens, head_r * 0.85, "Beam".into(), false));
                });
            });
        });
    });
    let half = 0.5 * w.max(d).max(2.0 * head_r + 0.1);
    let bounds = ObjectBounds {
        min: Vec3::new(-half, head_y - head_len * 0.5 - 0.02, -half),
        max: Vec3::new(half, 0.0, half),
    };
    (parts, bounds)
}

/// Reads DMX snapshots and evaluates every patched fixture.
pub fn evaluate_fixtures(
    dmx: Res<DmxSource>,
    mut fixtures: Query<(&Fixture, &mut FixtureLiveState)>,
    mut cache: Local<HashMap<UniverseId, Option<[u8; UNIVERSE_SIZE]>>>,
) {
    cache.clear();
    for (fixture, mut state) in &mut fixtures {
        let new = match fixture.address {
            Some(addr) => {
                let snap = cache
                    .entry(addr.universe)
                    .or_insert_with(|| dmx.0.snapshot(addr.universe));
                match snap {
                    Some(data) => fixture.profile.evaluate(data, addr.slot()),
                    None => FixtureState::dark(),
                }
            }
            None => FixtureState::dark(),
        };
        if state.0 != new {
            state.0 = new;
        }
    }
}

/// Applies pan/tilt to the fixture axes.
pub fn apply_pose(
    fixtures: Query<(&FixtureLiveState, &FixtureParts), Changed<FixtureLiveState>>,
    mut axes: Query<(&FixtureAxis, &mut Transform)>,
) {
    for (state, parts) in &fixtures {
        for &e in &parts.axes {
            if let Ok((axis, mut t)) = axes.get_mut(e) {
                let r = match axis.attribute {
                    AxisAttribute::Pan => Quat::from_rotation_y(state.0.pan_deg.to_radians()),
                    AxisAttribute::Tilt => Quat::from_rotation_x(state.0.tilt_deg.to_radians()),
                };
                t.rotation = axis.base * r;
            }
        }
    }
}
