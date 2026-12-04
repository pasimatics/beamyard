//! Real 3D model meshes: GDTF `Model` files of fixture geometries and
//! project mesh resources ([`by_core::ObjectKind::Mesh`], e.g. imported MVR
//! `Geometry3D`s).
//!
//! Parsing happens in `by-gdtf` ([`by_gdtf::ModelMesh`], core Z-up axes);
//! this module converts the result into Bevy meshes/materials (Y-up) and
//! caches them:
//!
//! - fixture models per (fixture type, GDTF document, model name), sized to
//!   the GDTF `Model` dimensions ([`by_gdtf::FixtureType::model_mesh`]);
//! - project meshes per resource key and [`MeshResources`] generation.
//!
//! A model that has no file, or whose file fails to parse, is cached as
//! "missing" (with one warning) so callers fall back to procedural shapes.

use crate::coords::arr_to_bevy;
use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageType};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use by_gdtf::model_mesh::{ModelMaterial, ModelPart};
use by_gdtf::{FixtureType, Model, ModelMesh};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Project resources (mesh files) the renderer can draw, keyed like
/// [`by_core::project::Project::resources`]. Set it with [`Self::set`] when
/// a project is opened or imported; objects using changed resources are
/// rebuilt.
#[derive(Resource, Debug, Default, Clone)]
pub struct MeshResources {
    map: Arc<BTreeMap<String, Vec<u8>>>,
    generation: u64,
}

impl MeshResources {
    /// Replace all resources.
    pub fn set(&mut self, map: BTreeMap<String, Vec<u8>>) {
        self.map = Arc::new(map);
        self.generation += 1;
    }

    /// The resources (for saving a project).
    pub fn map(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.map
    }

    /// Bytes of one resource.
    pub fn get(&self, key: &str) -> Option<&[u8]> {
        self.map.get(key).map(Vec::as_slice)
    }

    /// Increases whenever [`Self::set`] is called.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// One drawable part of a model.
#[derive(Clone, Debug)]
pub struct ModelPartAssets {
    pub mesh: Handle<Mesh>,
    /// `None`: the file gives no material, use the caller's default.
    pub material: Option<Handle<StandardMaterial>>,
}

/// A converted model plus its local bounds (Bevy axes).
#[derive(Clone, Debug)]
pub struct ModelAssets {
    pub parts: Vec<ModelPartAssets>,
    pub min: Vec3,
    pub max: Vec3,
}

/// Cache of converted models (`None` = no mesh / failed, already warned).
#[derive(Resource, Default)]
pub struct ModelCache {
    entries: HashMap<String, Option<Arc<ModelAssets>>>,
}

/// Asset stores needed to build models.
pub struct ModelBuilder<'a> {
    pub meshes: &'a mut Assets<Mesh>,
    pub materials: &'a mut Assets<StandardMaterial>,
    pub images: Option<&'a mut Assets<Image>>,
}

impl ModelCache {
    /// Mesh of a GDTF model (sized to the model's dimensions), `None` if
    /// the model has no mesh file or it cannot be read.
    pub fn gdtf_model(
        &mut self,
        fixture_type: &str,
        ft: &Arc<FixtureType>,
        model: &Model,
        b: &mut ModelBuilder,
    ) -> Option<Arc<ModelAssets>> {
        model.file.as_ref()?;
        // The document address distinguishes re-registered types of the
        // same id (e.g. a GDTF imported again).
        let key = format!(
            "gdtf:{fixture_type}:{:x}:{}",
            Arc::as_ptr(ft) as usize,
            model.name
        );
        if let Some(e) = self.entries.get(&key) {
            return e.clone();
        }
        let entry = match ft.model_mesh(model) {
            None => {
                warn!(
                    "{fixture_type}: model {:?} references file {:?}, which is not in the GDTF — using a simple shape",
                    model.name,
                    model.file.as_deref().unwrap_or_default()
                );
                None
            }
            Some(Err(e)) => {
                warn!(
                    "{fixture_type}: model {:?} could not be read ({e}) — using a simple shape",
                    model.name
                );
                None
            }
            Some(Ok(mesh)) => Some(Arc::new(build_model(&mesh, b))),
        };
        self.entries.insert(key, entry.clone());
        entry
    }

    /// Mesh of a project resource (glTF in meters; 3DS in millimeters as
    /// in MVR), `None` if missing or unreadable.
    pub fn resource_model(
        &mut self,
        resources: &MeshResources,
        key: &str,
        b: &mut ModelBuilder,
    ) -> Option<Arc<ModelAssets>> {
        let cache_key = format!("res:{}:{key}", resources.generation());
        if let Some(e) = self.entries.get(&cache_key) {
            return e.clone();
        }
        let entry = match resources.get(key) {
            None => {
                warn!("mesh resource {key:?} is missing from the project");
                None
            }
            Some(bytes) => match ModelMesh::from_mvr_file(key, bytes) {
                Ok(mesh) => Some(Arc::new(build_model(&mesh, b))),
                Err(e) => {
                    warn!("mesh resource {key:?} could not be read: {e}");
                    None
                }
            },
        };
        self.entries.insert(cache_key, entry.clone());
        entry
    }
}

/// Convert a model (core axes) into Bevy meshes and materials.
pub fn build_model(mesh: &ModelMesh, b: &mut ModelBuilder) -> ModelAssets {
    let mut images: HashMap<usize, Option<Handle<Image>>> = HashMap::default();
    let mut parts = Vec::new();
    for part in &mesh.parts {
        if part.indices.is_empty() {
            continue;
        }
        let material = part.material.as_ref().map(|m| {
            let texture = m.base_color_texture.and_then(|ix| {
                images
                    .entry(ix)
                    .or_insert_with(|| {
                        let img = mesh.images.get(ix)?;
                        let store = b.images.as_deref_mut()?;
                        decode_image(img).map(|i| store.add(i))
                    })
                    .clone()
            });
            b.materials.add(material_to_bevy(m, texture))
        });
        parts.push(ModelPartAssets {
            mesh: b.meshes.add(part_to_bevy(part)),
            material,
        });
    }
    let (min, max) = match mesh.bounds() {
        Some((lo, hi)) => {
            let a = Vec3::from_array(arr_to_bevy(lo.to_array()));
            let c = Vec3::from_array(arr_to_bevy(hi.to_array()));
            (a.min(c), a.max(c))
        }
        None => (Vec3::ZERO, Vec3::ZERO),
    };
    ModelAssets { parts, min, max }
}

fn decode_image(img: &by_gdtf::model_mesh::ModelImage) -> Option<Image> {
    if img.data.is_empty() {
        return None;
    }
    let ty = if img.mime_type.is_empty() {
        ImageType::Extension("png")
    } else {
        ImageType::MimeType(&img.mime_type)
    };
    match Image::from_buffer(
        &img.data,
        ty,
        CompressedImageFormats::NONE,
        true,
        ImageSampler::default(),
        RenderAssetUsages::RENDER_WORLD,
    ) {
        Ok(i) => Some(i),
        Err(e) => {
            warn!("model texture ({}) not decoded: {e}", img.mime_type);
            None
        }
    }
}

/// PBR material of a model part.
pub fn material_to_bevy(m: &ModelMaterial, texture: Option<Handle<Image>>) -> StandardMaterial {
    let [r, g, bl, a] = m.base_color;
    StandardMaterial {
        base_color: Color::linear_rgba(r, g, bl, a),
        base_color_texture: texture,
        metallic: m.metallic.clamp(0.0, 1.0),
        perceptual_roughness: m.roughness.clamp(0.045, 1.0),
        emissive: LinearRgba::rgb(m.emissive[0], m.emissive[1], m.emissive[2]),
        double_sided: m.double_sided,
        cull_mode: if m.double_sided {
            None
        } else {
            Some(bevy::render::render_resource::Face::Back)
        },
        alpha_mode: if m.blend || a < 1.0 {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        },
        ..default()
    }
}

/// Triangle list (core axes) → Bevy mesh (Y-up).
pub fn part_to_bevy(p: &ModelPart) -> Mesh {
    let positions: Vec<[f32; 3]> = p.positions.iter().map(|v| arr_to_bevy(*v)).collect();
    let normals: Vec<[f32; 3]> = if p.normals.len() == p.positions.len() {
        p.normals.iter().map(|n| arr_to_bevy(*n)).collect()
    } else {
        vec![[0.0, 1.0, 0.0]; positions.len()]
    };
    let uvs: Vec<[f32; 2]> = if p.uvs.len() == p.positions.len() {
        p.uvs.clone()
    } else {
        vec![[0.0, 0.0]; positions.len()]
    };
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(p.indices.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    fn generic(name: &str) -> Arc<FixtureType> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/library/fixtures/generic")
            .join(format!("{name}.gdtf"));
        Arc::new(FixtureType::from_gdtf_bytes(&std::fs::read(path).unwrap()).unwrap())
    }

    #[test]
    fn gdtf_models_convert_with_matching_bounds() {
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut cache = ModelCache::default();
        let ft = generic("generic-moving-spot");
        let mut b = ModelBuilder {
            meshes: &mut meshes,
            materials: &mut materials,
            images: None,
        };
        let head = ft.model("Head").unwrap().clone();
        let a = cache
            .gdtf_model("generic/generic-moving-spot", &ft, &head, &mut b)
            .unwrap();
        // Bevy axes: X = length, Y = height, Z = width.
        let size = a.max - a.min;
        assert!((size - Vec3::new(head.length, head.height, head.width)).length() < 1e-3);
        assert!(a.parts.iter().all(|p| p.material.is_some()));
        // Lens side (core −Z) is Bevy −Y.
        assert!(a.min.y < -0.19);
        // Cached: same Arc.
        let again = cache
            .gdtf_model("generic/generic-moving-spot", &ft, &head, &mut b)
            .unwrap();
        assert!(Arc::ptr_eq(&a, &again));
        // Beam model has no file → None (procedural lens instead).
        let beam = ft.model("Beam").unwrap().clone();
        assert!(cache.gdtf_model("x", &ft, &beam, &mut b).is_none());
        let m = meshes.get(&a.parts[0].mesh).unwrap();
        assert!(matches!(
            m.attribute(Mesh::ATTRIBUTE_NORMAL),
            Some(VertexAttributeValues::Float32x3(_))
        ));
    }

    #[test]
    fn broken_model_file_falls_back() {
        let mut ft = (*generic("generic-led-par")).clone();
        ft.resources.insert(
            "models/gltf/generic_par_body.glb".into(),
            b"glTFbroken".to_vec(),
        );
        let ft = Arc::new(ft);
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut b = ModelBuilder {
            meshes: &mut meshes,
            materials: &mut materials,
            images: None,
        };
        let mut cache = ModelCache::default();
        let body = ft.model("Body").unwrap().clone();
        assert!(cache.gdtf_model("p", &ft, &body, &mut b).is_none());
    }

    #[test]
    fn resource_models_follow_generation() {
        let lib = by_library::primitives::cuboid(Vec3::ZERO, Vec3::new(2.0, 1.0, 0.5));
        let glb = by_gdtf::glb::write_glb(
            &[by_gdtf::glb::GlbMesh {
                positions: &lib.positions,
                normals: &lib.normals,
                indices: &lib.indices,
                color: None,
                metallic_roughness: None,
            }],
            "t",
        )
        .unwrap();
        let mut res = MeshResources::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut b = ModelBuilder {
            meshes: &mut meshes,
            materials: &mut materials,
            images: None,
        };
        let mut cache = ModelCache::default();
        assert!(cache.resource_model(&res, "a.glb", &mut b).is_none());
        res.set(BTreeMap::from([("a.glb".to_string(), glb)]));
        let a = cache.resource_model(&res, "a.glb", &mut b).unwrap();
        // Core (2, 1, 0.5) → Bevy x 2, y 0.5, z −1.
        assert!((a.max - Vec3::new(2.0, 0.5, 0.0)).length() < 1e-5);
        assert!((a.min - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
        assert!(a.parts[0].material.is_none());
    }
}
