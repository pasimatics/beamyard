//! Library items (`by-library`) → Bevy meshes and materials.

use crate::coords::arr_to_bevy;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use by_library::{Catalog, MaterialHint, MeshData};

/// Registers the catalog and the mesh/material caches.
pub struct LibraryPlugin;

impl Plugin for LibraryPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LibraryCatalog>()
            .init_resource::<LibraryAssets>();
    }
}

/// The library catalog used to resolve `ObjectKind::LibraryItem` ids.
#[derive(Resource)]
pub struct LibraryCatalog(pub Catalog);

impl Default for LibraryCatalog {
    fn default() -> Self {
        Self(Catalog::builtin())
    }
}

/// One renderable part of a library item.
#[derive(Clone)]
pub struct ItemPart {
    pub mesh: Handle<Mesh>,
    pub material: Handle<StandardMaterial>,
}

/// Built meshes of a library item plus its local bounds (Bevy axes).
#[derive(Clone)]
pub struct ItemAssets {
    pub parts: Vec<ItemPart>,
    pub bounds: (Vec3, Vec3),
}

/// Cache: item id → meshes, material hint → material.
#[derive(Resource, Default)]
pub struct LibraryAssets {
    items: HashMap<String, ItemAssets>,
    materials: HashMap<MaterialHint, Handle<StandardMaterial>>,
}

impl LibraryAssets {
    /// Shared material for a hint.
    pub fn material(
        &mut self,
        hint: MaterialHint,
        materials: &mut Assets<StandardMaterial>,
    ) -> Handle<StandardMaterial> {
        self.materials
            .entry(hint)
            .or_insert_with(|| materials.add(material_for_hint(hint)))
            .clone()
    }

    /// Meshes for a library item, building and caching them on first use.
    pub fn item(
        &mut self,
        catalog: &Catalog,
        id: &str,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Option<ItemAssets> {
        if let Some(a) = self.items.get(id) {
            return Some(a.clone());
        }
        let item = catalog.get(id)?;
        let mut parts = Vec::new();
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        for part in item.parts() {
            if part.mesh.indices.is_empty() {
                continue;
            }
            for p in &part.mesh.positions {
                let b = Vec3::from_array(arr_to_bevy(*p));
                min = min.min(b);
                max = max.max(b);
            }
            let material = self.material(part.material, materials);
            parts.push(ItemPart {
                mesh: meshes.add(mesh_data_to_bevy(&part.mesh)),
                material,
            });
        }
        if min.x > max.x {
            min = Vec3::ZERO;
            max = Vec3::ZERO;
        }
        let assets = ItemAssets {
            parts,
            bounds: (min, max),
        };
        self.items.insert(id.to_owned(), assets.clone());
        Some(assets)
    }
}

/// Convert core mesh data (Z-up) into a Bevy mesh (Y-up).
pub fn mesh_data_to_bevy(data: &MeshData) -> Mesh {
    let positions: Vec<[f32; 3]> = data.positions.iter().map(|p| arr_to_bevy(*p)).collect();
    let normals: Vec<[f32; 3]> = if data.normals.len() == data.positions.len() {
        data.normals.iter().map(|n| arr_to_bevy(*n)).collect()
    } else {
        vec![[0.0, 1.0, 0.0]; positions.len()]
    };
    let uvs: Vec<[f32; 2]> = if data.uvs.len() == data.positions.len() {
        data.uvs.clone()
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
    .with_inserted_indices(Indices::U32(data.indices.clone()))
}

/// PBR material for a library material hint.
pub fn material_for_hint(hint: MaterialHint) -> StandardMaterial {
    let pbr = |r: f32, g: f32, b: f32, metallic: f32, roughness: f32| StandardMaterial {
        base_color: Color::srgb(r, g, b),
        metallic,
        perceptual_roughness: roughness,
        ..default()
    };
    match hint {
        MaterialHint::Aluminium => pbr(0.78, 0.79, 0.8, 0.9, 0.35),
        MaterialHint::BlackSteel => pbr(0.03, 0.03, 0.035, 0.6, 0.5),
        MaterialHint::Steel => pbr(0.7, 0.7, 0.72, 1.0, 0.25),
        MaterialHint::StageDeck => pbr(0.05, 0.05, 0.05, 0.0, 0.9),
        MaterialHint::Fabric => pbr(0.02, 0.02, 0.02, 0.0, 1.0),
        MaterialHint::LedPanel => StandardMaterial {
            base_color: Color::srgb(0.02, 0.02, 0.02),
            emissive: LinearRgba::rgb(0.3, 0.3, 0.35),
            perceptual_roughness: 0.4,
            ..default()
        },
        MaterialHint::ProjectionSurface => pbr(0.85, 0.85, 0.85, 0.0, 0.95),
        MaterialHint::Display => StandardMaterial {
            base_color: Color::srgb(0.02, 0.02, 0.03),
            emissive: LinearRgba::rgb(0.2, 0.3, 0.5),
            ..default()
        },
        MaterialHint::BlackPlastic => pbr(0.025, 0.025, 0.025, 0.0, 0.6),
        MaterialHint::Mannequin => pbr(0.6, 0.55, 0.5, 0.0, 0.7),
        MaterialHint::Generic => pbr(0.5, 0.5, 0.5, 0.0, 0.6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn mesh_conversion_rotates_to_y_up() {
        let d = MeshData {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 1.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            uvs: vec![[0.0, 0.0]; 3],
            indices: vec![0, 1, 2],
        };
        let m = mesh_data_to_bevy(&d);
        let Some(VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        assert_eq!(p[2], [0.0, 1.0, -1.0]);
        let Some(VertexAttributeValues::Float32x3(n)) = m.attribute(Mesh::ATTRIBUTE_NORMAL) else {
            panic!("normals");
        };
        assert_eq!(n[0], [0.0, 1.0, 0.0]);
    }
}
