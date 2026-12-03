//! GPU materials for beams (M4 "look").
//!
//! - [`BeamMaterial`]: the volumetric beam cone (`shaders/beam.wesl`),
//!   additive, ray-marched in-scattering with soft edges, gobo mask, prism
//!   facets, color split, distance falloff and animated haze noise.
//! - [`BeamSpotMaterial`]: the gobo/prism/color-split projection on the
//!   surface a beam lands on (`shaders/beam_spot.wesl`), multiplicative.
//!
//! Both share one uniform block ([`BeamUniform`]) and the gobo texture.
//! The shaders are embedded into the binary (no asset loading over HTTP on
//! the web) and use only uniforms and explicit-LOD texture sampling, so
//! they run on WebGL2 as well as on WebGPU/native.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Face, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use std::f32::consts::TAU;

const BEAM_SHADER: &str = "embedded://by_render/shaders/beam.wesl";
const BEAM_SPOT_SHADER: &str = "embedded://by_render/shaders/beam_spot.wesl";

/// Registers the beam materials and embeds their shaders.
pub struct BeamMaterialPlugin;

impl Plugin for BeamMaterialPlugin {
    fn build(&self, app: &mut App) {
        bevy::shader::load_shader_library!(app, "shaders/beam_common.wesl");
        bevy::asset::embedded_asset!(app, "shaders/beam.wesl");
        bevy::asset::embedded_asset!(app, "shaders/beam_spot.wesl");
        app.add_plugins((
            MaterialPlugin::<BeamMaterial>::default(),
            MaterialPlugin::<BeamSpotMaterial>::default(),
        ));
    }
}

/// Uniform block shared by [`BeamMaterial`] and [`BeamSpotMaterial`]. See
/// `shaders/beam_common.wesl` for the meaning of every component.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct BeamUniform {
    /// rgb: beam color (or "from" side of a split), w: overall gain.
    pub color_a: Vec4,
    /// rgb: "to" color of a split, w: split position 0..1 (< 0 = none).
    pub color_b: Vec4,
    /// rgb: blended color (= spot light color), w: haze density.
    pub color_mix: Vec4,
    /// xyz: lens center (world), w: lens radius.
    pub origin: Vec4,
    /// xyz: beam direction, w: drawn length.
    pub axis: Vec4,
    /// xyz: lateral axis 1, w: tan(half angle) of one facet.
    pub right: Vec4,
    /// xyz: lateral axis 2, w: tan(half angle) of the bounding cone.
    pub up: Vec4,
    /// x: edge softness, y: hotspot, z: prism facets, w: tan(facet deviation).
    pub shape: Vec4,
    /// x: gobo rotation (rad), y: gobo in (0/1), z: gobo blur (mip), w: prism rotation (rad).
    pub gobo: Vec4,
    /// Receiving plane: xyz normal, w offset (`n·p + w >= 0` is lit).
    pub plane: Vec4,
    /// x: ray-march steps (0 = analytic), y: time, z: noise, w: anisotropy g.
    pub misc: Vec4,
    /// x: cos(outer), y: cos(inner) of the spot light, z: projection gain.
    pub spot: Vec4,
}

/// Volumetric beam cone material (additive).
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct BeamMaterial {
    #[uniform(0)]
    pub params: BeamUniform,
    /// Gobo mask (R channel; white = light). `None` binds a white fallback.
    #[texture(1)]
    #[sampler(2)]
    pub gobo: Option<Handle<Image>>,
}

impl Material for BeamMaterial {
    fn vertex_shader() -> ShaderRef {
        BEAM_SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        BEAM_SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Draw only the far side of the (convex) cone: one fragment per
        // covered pixel, also when the camera is inside the beam.
        descriptor.primitive.cull_mode = Some(Face::Front);
        Ok(())
    }
}

/// Projected gobo on the receiving surface (multiplicative).
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct BeamSpotMaterial {
    #[uniform(0)]
    pub params: BeamUniform,
    #[texture(1)]
    #[sampler(2)]
    pub gobo: Option<Handle<Image>>,
}

impl Material for BeamSpotMaterial {
    fn fragment_shader() -> ShaderRef {
        BEAM_SPOT_SHADER.into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Multiply
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Proxy mesh for [`BeamMaterial`]: a closed unit cylinder (x/z on the unit
/// circle, y from 0 to −1) with outward-facing (CCW from outside)
/// triangles. The vertex shader turns it into the beam's bounding cone; the
/// entity transform should scale it to (end radius, length, end radius) so
/// that frustum culling sees the right bounds.
pub fn beam_volume_mesh(segments: u32) -> Mesh {
    let segments = segments.max(3);
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for s in 0..=segments {
        let (sin, cos) = (s as f32 / segments as f32 * TAU).sin_cos();
        positions.push([cos, 0.0, sin]);
        positions.push([cos, -1.0, sin]);
    }
    for s in 0..segments {
        let a = 2 * s; // top
        let b = a + 1; // bottom
        let c = a + 2; // next top
        let d = a + 3; // next bottom
        indices.extend_from_slice(&[a, c, b, c, d, b]);
    }
    let top = positions.len() as u32;
    positions.push([0.0, 0.0, 0.0]);
    let bottom = top + 1;
    positions.push([0.0, -1.0, 0.0]);
    for s in 0..segments {
        let a = 2 * s;
        let c = a + 2;
        indices.extend_from_slice(&[top, c, a]);
        indices.extend_from_slice(&[bottom, a + 1, c + 1]);
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_mesh_faces_outwards() {
        let m = beam_volume_mesh(16);
        let pos: Vec<Vec3> = m
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()
            .iter()
            .map(|p| Vec3::from_array(*p))
            .collect();
        let Some(Indices::U32(idx)) = m.indices() else {
            panic!("u32 indices")
        };
        assert_eq!(idx.len(), 16 * 6 + 16 * 6);
        let center = Vec3::new(0.0, -0.5, 0.0);
        for tri in idx.chunks(3) {
            let (a, b, c) = (
                pos[tri[0] as usize],
                pos[tri[1] as usize],
                pos[tri[2] as usize],
            );
            let n = (b - a).cross(c - a);
            let mid = (a + b + c) / 3.0;
            assert!(n.dot(mid - center) > 0.0, "inward triangle {tri:?}");
        }
    }

    #[test]
    fn uniform_is_vec4_aligned() {
        assert_eq!(BeamUniform::min_size().get(), 12 * 16);
    }
}
