//! Triangle meshes of GDTF models and MVR geometry files.
//!
//! - [`ModelMesh::from_glb`] reads a glTF 2.0 binary (`.glb`, GDTF 1.2 /
//!   MVR) with the pure-Rust `gltf` crate: all primitives of the default
//!   scene with node transforms applied, PBR factors and (embedded) base
//!   colour textures.
//! - [`ModelMesh::from_3ds`] reads the triangle meshes of an Autodesk 3DS
//!   file (GDTF 1.0/1.1, MVR): `MAIN3DS → EDIT3DS → EDIT_OBJECT →
//!   OBJ_TRIMESH → TRI_VERTEXL / TRI_FACEL1 (+ material groups)` and the
//!   diffuse colours of `MAT_ENTRY` materials.
//!
//! Output is in Beamyard core axes (Z-up, right-handed, counter-clockwise
//! front faces). glTF is Y-up by specification and is converted with
//! `(x, y, z) → (x, −z, y)`; 3DS is Z-up already and is kept as is.
//! Units are left as found in the file (glTF: meters; 3DS: whatever the
//! author used) — see [`ModelMesh::fit_to_dimensions`] for GDTF models,
//! whose meshes are scaled to the `Model` dimensions, and
//! [`ModelMesh::from_mvr_file`] for MVR files (3DS in millimeters).

use glam::{Affine3A, Vec3};

/// A model made of one or more triangle lists.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelMesh {
    pub parts: Vec<ModelPart>,
    /// Embedded images referenced by [`ModelMaterial::base_color_texture`].
    pub images: Vec<ModelImage>,
}

/// One triangle list with a single material.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelPart {
    /// Positions (core axes, file units until scaled).
    pub positions: Vec<[f32; 3]>,
    /// Unit normals, one per position.
    pub normals: Vec<[f32; 3]>,
    /// Texture coordinates, empty or one per position.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle list, counter-clockwise front faces.
    pub indices: Vec<u32>,
    /// `None` if the file assigns no material (renderer default).
    pub material: Option<ModelMaterial>,
}

/// Simple PBR material.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelMaterial {
    pub name: String,
    /// Linear RGBA.
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    /// Linear RGB.
    pub emissive: [f32; 3],
    /// Index into [`ModelMesh::images`].
    pub base_color_texture: Option<usize>,
    pub double_sided: bool,
    /// Alpha blending requested (`alphaMode: BLEND`).
    pub blend: bool,
}

impl Default for ModelMaterial {
    fn default() -> Self {
        Self {
            name: String::new(),
            base_color: [1.0; 4],
            metallic: 0.0,
            roughness: 0.6,
            emissive: [0.0; 3],
            base_color_texture: None,
            double_sided: false,
            blend: false,
        }
    }
}

/// An encoded image (PNG/JPEG) embedded in a model file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ModelImage {
    /// MIME type as declared (`image/png`, `image/jpeg`); may be empty.
    pub mime_type: String,
    /// Encoded bytes (empty for external images, which are unsupported).
    pub data: Vec<u8>,
}

/// Mesh file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshFormat {
    /// glTF 2.0 binary.
    Glb,
    /// Autodesk 3DS.
    ThreeDs,
}

impl MeshFormat {
    /// Format from a file name extension, else from the magic bytes.
    pub fn detect(file_name: &str, bytes: &[u8]) -> Option<Self> {
        let lower = file_name.to_ascii_lowercase();
        if lower.ends_with(".glb") {
            Some(Self::Glb)
        } else if lower.ends_with(".3ds") {
            Some(Self::ThreeDs)
        } else if bytes.starts_with(b"glTF") {
            Some(Self::Glb)
        } else if bytes.starts_with(&CHUNK_MAIN.to_le_bytes()) {
            Some(Self::ThreeDs)
        } else {
            None
        }
    }
}

/// Errors reading a model file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelMeshError {
    #[error("glTF: {0}")]
    Gltf(String),
    #[error("3DS: {0}")]
    ThreeDs(String),
    #[error("unsupported model file {0:?} (only .glb and .3ds are read)")]
    Unsupported(String),
    #[error("model file contains no triangles")]
    Empty,
}

/// How [`ModelMesh::fit_to_dimensions`] scaled a mesh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitReport {
    /// Scale applied per core axis.
    pub scale: Vec3,
    /// `true` if the mesh was scaled per axis to match all dimensions
    /// exactly, `false` if the dimensions disagreed too much with the mesh
    /// proportions and a uniform (median) scale was used.
    pub per_axis: bool,
}

/// glTF (Y-up) → core (Z-up): `(x, y, z) → (x, −z, y)`.
fn y_up_to_z_up() -> Affine3A {
    Affine3A::from_mat3(glam::Mat3::from_cols(Vec3::X, Vec3::Z, -Vec3::Y))
}

impl ModelMesh {
    /// Read any supported file (by extension / magic bytes). Units are not
    /// changed.
    pub fn from_file(file_name: &str, bytes: &[u8]) -> Result<Self, ModelMeshError> {
        match MeshFormat::detect(file_name, bytes) {
            Some(MeshFormat::Glb) => Self::from_glb(bytes),
            Some(MeshFormat::ThreeDs) => Self::from_3ds(bytes),
            None => Err(ModelMeshError::Unsupported(file_name.into())),
        }
    }

    /// Read an MVR geometry file in meters: glTF is in meters by
    /// specification, MVR 3DS files are in millimeters.
    pub fn from_mvr_file(file_name: &str, bytes: &[u8]) -> Result<Self, ModelMeshError> {
        let mut m = Self::from_file(file_name, bytes)?;
        if MeshFormat::detect(file_name, bytes) == Some(MeshFormat::ThreeDs) {
            m.scale(Vec3::splat(0.001));
        }
        Ok(m)
    }

    /// Read a glTF binary. The default scene (else the first, else every
    /// mesh once) is flattened with node transforms applied and converted
    /// to Z-up.
    pub fn from_glb(bytes: &[u8]) -> Result<Self, ModelMeshError> {
        let mut m = read_glb(bytes)?;
        m.transform(y_up_to_z_up());
        Ok(m)
    }

    /// Read a 3DS file (Z-up, file units).
    pub fn from_3ds(bytes: &[u8]) -> Result<Self, ModelMeshError> {
        read_3ds(bytes)
    }

    /// Number of triangles over all parts.
    pub fn triangle_count(&self) -> usize {
        self.parts.iter().map(|p| p.indices.len() / 3).sum()
    }

    /// Axis-aligned bounds `(min, max)`, `None` without vertices.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut it = self
            .parts
            .iter()
            .flat_map(|p| p.positions.iter())
            .map(|p| Vec3::from_array(*p));
        let first = it.next()?;
        Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }

    /// Transform positions and normals (normals with the inverse
    /// transpose). Mirroring transforms flip the winding so front faces stay
    /// counter-clockwise.
    pub fn transform(&mut self, t: Affine3A) {
        let normal_matrix = t.matrix3.inverse().transpose();
        let flip = t.matrix3.determinant() < 0.0;
        for p in &mut self.parts {
            for v in &mut p.positions {
                *v = t.transform_point3(Vec3::from_array(*v)).to_array();
            }
            for n in &mut p.normals {
                *n = (normal_matrix * Vec3::from_array(*n))
                    .normalize_or(Vec3::Z)
                    .to_array();
            }
            if flip {
                for tri in p.indices.as_chunks_mut::<3>().0 {
                    tri.swap(1, 2);
                }
            }
        }
    }

    /// Scale about the origin.
    pub fn scale(&mut self, s: Vec3) {
        self.transform(Affine3A::from_scale(s));
    }

    /// Scale the mesh about its origin so its bounding box size matches
    /// `dims` (GDTF `Model` Length × Width × Height = core X × Y × Z, in
    /// meters). This also takes care of unit differences (millimeter or
    /// inch files): the scale is derived from the measured size.
    ///
    /// When every axis ratio `dims / size` lies within a factor of 2 of the
    /// median ratio, each axis is scaled to match exactly (the GDTF way of
    /// sizing a model); otherwise the dimensions are considered unreliable
    /// and the median ratio is applied uniformly. Axes with a zero
    /// dimension or a flat mesh use the median as well. Returns `None` (and
    /// leaves the mesh alone) when no axis can be compared.
    pub fn fit_to_dimensions(&mut self, dims: Vec3) -> Option<FitReport> {
        let (s, per_axis) = fit_scale(self.bounds()?, dims)?;
        self.scale(s);
        Some(FitReport { scale: s, per_axis })
    }

    /// Write the mesh as a `.glb` (Y-up as glTF requires). Materials are
    /// reduced to their base colour; textures are dropped.
    pub fn to_glb(&self, generator: &str) -> Result<Vec<u8>, crate::glb::GlbError> {
        let meshes: Vec<crate::glb::GlbMesh<'_>> = self
            .parts
            .iter()
            .map(|p| crate::glb::GlbMesh {
                positions: &p.positions,
                normals: &p.normals,
                indices: &p.indices,
                color: p.material.as_ref().map(|m| m.base_color),
                metallic_roughness: p.material.as_ref().map(|m| [m.metallic, m.roughness]),
            })
            .collect();
        crate::glb::write_glb(&meshes, generator)
    }

    /// Append another mesh transformed by `t` (images are re-indexed).
    pub fn merge(&mut self, other: &ModelMesh, t: Affine3A) {
        let mut o = other.clone();
        o.transform(t);
        let base = self.images.len();
        for p in &mut o.parts {
            if let Some(m) = &mut p.material
                && let Some(ix) = &mut m.base_color_texture
            {
                *ix += base;
            }
        }
        self.images.extend(o.images);
        self.parts.extend(o.parts);
    }
}

/// Per-axis scale (and whether it is per axis) fitting `bounds` to `dims`.
fn fit_scale((min, max): (Vec3, Vec3), dims: Vec3) -> Option<(Vec3, bool)> {
    let size = max - min;
    let ratios: [Option<f32>; 3] = std::array::from_fn(|i| {
        (dims[i] > 1e-6 && size[i] > 1e-6 && dims[i].is_finite()).then(|| dims[i] / size[i])
    });
    let mut valid: Vec<f32> = ratios.iter().flatten().copied().collect();
    if valid.is_empty() {
        return None;
    }
    valid.sort_by(f32::total_cmp);
    let median = if valid.len() == 2 {
        (valid[0] * valid[1]).sqrt()
    } else {
        valid[valid.len() / 2]
    };
    let per_axis = valid
        .iter()
        .all(|r| *r >= median * 0.5 && *r <= median * 2.0);
    let s = if per_axis {
        Vec3::from_array(std::array::from_fn(|i| ratios[i].unwrap_or(median)))
    } else {
        Vec3::splat(median)
    };
    Some((s, per_axis))
}

/// Spread of the log axis ratios (0 = proportions match `dims` exactly).
fn anisotropy((min, max): (Vec3, Vec3), dims: Vec3) -> f32 {
    let size = max - min;
    let logs: Vec<f32> = (0..3)
        .filter(|&i| dims[i] > 1e-6 && size[i] > 1e-6)
        .map(|i| (dims[i] / size[i]).ln())
        .collect();
    if logs.len() < 2 {
        return 0.0;
    }
    let mean = logs.iter().sum::<f32>() / logs.len() as f32;
    logs.iter().map(|l| (l - mean).powi(2)).sum()
}

/// Load a GDTF model mesh and size it to the model's dimensions.
///
/// glTF files are expected Y-up (glTF specification) and converted to
/// Z-up; if the file's proportions match the model dimensions clearly
/// better without that conversion (a Z-up authored file), it is kept
/// unrotated. 3DS files are Z-up. Then [`ModelMesh::fit_to_dimensions`]
/// scales the mesh about the geometry origin (which handles meter /
/// millimeter files alike).
pub fn load_gdtf_model(
    file_name: &str,
    bytes: &[u8],
    dims: Vec3,
) -> Result<ModelMesh, ModelMeshError> {
    let mut mesh = ModelMesh::from_file(file_name, bytes)?;
    if mesh.triangle_count() == 0 {
        return Err(ModelMeshError::Empty);
    }
    if MeshFormat::detect(file_name, bytes) == Some(MeshFormat::Glb)
        && let Some(b) = mesh.bounds()
    {
        let mut raw = mesh.clone();
        raw.transform(y_up_to_z_up().inverse());
        if let Some(rb) = raw.bounds()
            && anisotropy(rb, dims) + 0.05 < anisotropy(b, dims) * 0.25
        {
            mesh = raw;
        }
    }
    mesh.fit_to_dimensions(dims);
    Ok(mesh)
}

// ---------------------------------------------------------------------------
// glTF

fn read_glb(bytes: &[u8]) -> Result<ModelMesh, ModelMeshError> {
    let g = gltf::Gltf::from_slice(bytes).map_err(|e| ModelMeshError::Gltf(e.to_string()))?;
    let blob = g.blob.as_deref();
    let get = |b: gltf::Buffer<'_>| match b.source() {
        gltf::buffer::Source::Bin => blob,
        gltf::buffer::Source::Uri(_) => None,
    };
    let mut out = ModelMesh::default();
    for img in g.document.images() {
        let image = match img.source() {
            gltf::image::Source::View { view, mime_type } => {
                let data = get(view.buffer())
                    .and_then(|b| b.get(view.offset()..view.offset() + view.length()))
                    .map(<[u8]>::to_vec)
                    .unwrap_or_default();
                ModelImage {
                    mime_type: mime_type.into(),
                    data,
                }
            }
            gltf::image::Source::Uri { mime_type, .. } => ModelImage {
                mime_type: mime_type.unwrap_or_default().into(),
                data: Vec::new(),
            },
        };
        out.images.push(image);
    }

    let scene = g
        .document
        .default_scene()
        .or_else(|| g.document.scenes().next());
    match scene {
        Some(scene) => {
            for node in scene.nodes() {
                glb_node(&node, Affine3A::IDENTITY, blob, &mut out, 0)?;
            }
        }
        None => {
            for mesh in g.document.meshes() {
                glb_mesh(&mesh, Affine3A::IDENTITY, blob, &mut out)?;
            }
        }
    }
    if out.triangle_count() == 0 {
        return Err(ModelMeshError::Empty);
    }
    Ok(out)
}

fn glb_node(
    node: &gltf::Node<'_>,
    parent: Affine3A,
    blob: Option<&[u8]>,
    out: &mut ModelMesh,
    depth: usize,
) -> Result<(), ModelMeshError> {
    if depth > 64 {
        return Err(ModelMeshError::Gltf("node hierarchy too deep".into()));
    }
    let local = glam::Mat4::from_cols_array_2d(&node.transform().matrix());
    let world = parent * Affine3A::from_mat4(local);
    if let Some(mesh) = node.mesh() {
        glb_mesh(&mesh, world, blob, out)?;
    }
    for child in node.children() {
        glb_node(&child, world, blob, out, depth + 1)?;
    }
    Ok(())
}

fn glb_mesh(
    mesh: &gltf::Mesh<'_>,
    world: Affine3A,
    blob: Option<&[u8]>,
    out: &mut ModelMesh,
) -> Result<(), ModelMeshError> {
    use gltf::mesh::Mode;
    for prim in mesh.primitives() {
        let mode = prim.mode();
        if !matches!(
            mode,
            Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan
        ) {
            continue;
        }
        let reader = prim.reader(|b| match b.source() {
            gltf::buffer::Source::Bin => blob,
            gltf::buffer::Source::Uri(_) => None,
        });
        let Some(positions) = reader.read_positions() else {
            continue;
        };
        let positions: Vec<[f32; 3]> = positions.collect();
        let n = positions.len() as u32;
        let raw_indices: Vec<u32> = match reader.read_indices() {
            Some(ix) => ix.into_u32().collect(),
            None => (0..n).collect(),
        };
        let mut indices = match mode {
            Mode::TriangleStrip => strip_to_list(&raw_indices),
            Mode::TriangleFan => fan_to_list(&raw_indices),
            _ => raw_indices,
        };
        indices.truncate(indices.len() / 3 * 3);
        if indices.iter().any(|&i| i >= n) {
            return Err(ModelMeshError::Gltf("index out of range".into()));
        }
        let normals: Vec<[f32; 3]> = reader
            .read_normals()
            .map(|it| it.collect())
            .filter(|v: &Vec<[f32; 3]>| v.len() == positions.len())
            .unwrap_or_default();
        let uvs: Vec<[f32; 2]> = reader
            .read_tex_coords(0)
            .map(|t| t.into_f32().collect())
            .filter(|v: &Vec<[f32; 2]>| v.len() == positions.len())
            .unwrap_or_default();
        let mat = prim.material();
        let material = mat.index().map(|_| {
            let pbr = mat.pbr_metallic_roughness();
            ModelMaterial {
                name: mat.name().unwrap_or_default().into(),
                base_color: pbr.base_color_factor(),
                metallic: pbr.metallic_factor(),
                roughness: pbr.roughness_factor(),
                emissive: mat.emissive_factor(),
                base_color_texture: pbr
                    .base_color_texture()
                    .map(|t| t.texture().source().index()),
                double_sided: mat.double_sided(),
                blend: mat.alpha_mode() == gltf::material::AlphaMode::Blend,
            }
        });
        let mut part = ModelPart {
            positions,
            normals,
            uvs,
            indices,
            material,
        };
        if part.normals.is_empty() {
            flat_shade(&mut part);
        }
        let mut m = ModelMesh {
            parts: vec![part],
            images: Vec::new(),
        };
        m.transform(world);
        out.parts.append(&mut m.parts);
    }
    Ok(())
}

fn strip_to_list(ix: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for i in 2..ix.len() {
        let (a, b, c) = (ix[i - 2], ix[i - 1], ix[i]);
        if i % 2 == 0 {
            out.extend([a, b, c]);
        } else {
            out.extend([b, a, c]);
        }
    }
    out
}

fn fan_to_list(ix: &[u32]) -> Vec<u32> {
    let mut out = Vec::new();
    for i in 2..ix.len() {
        out.extend([ix[0], ix[i - 1], ix[i]]);
    }
    out
}

/// Unweld the triangles and give every vertex its face normal.
fn flat_shade(p: &mut ModelPart) {
    let has_uv = p.uvs.len() == p.positions.len();
    let mut positions = Vec::with_capacity(p.indices.len());
    let mut normals = Vec::with_capacity(p.indices.len());
    let mut uvs = Vec::new();
    for tri in p.indices.as_chunks::<3>().0 {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from_array(p.positions[tri[k] as usize]));
        let n = (b - a).cross(c - a).normalize_or(Vec3::Z).to_array();
        for &i in tri {
            positions.push(p.positions[i as usize]);
            normals.push(n);
            if has_uv {
                uvs.push(p.uvs[i as usize]);
            }
        }
    }
    p.indices = (0..positions.len() as u32).collect();
    p.positions = positions;
    p.normals = normals;
    p.uvs = uvs;
}

// ---------------------------------------------------------------------------
// 3DS

const CHUNK_MAIN: u16 = 0x4D4D;
const CHUNK_EDIT: u16 = 0x3D3D;
const CHUNK_OBJECT: u16 = 0x4000;
const CHUNK_TRIMESH: u16 = 0x4100;
const CHUNK_VERTICES: u16 = 0x4110;
const CHUNK_FACES: u16 = 0x4120;
const CHUNK_FACE_MATERIAL: u16 = 0x4130;
const CHUNK_LOCAL: u16 = 0x4160;
const CHUNK_MATERIAL: u16 = 0xAFFF;
const CHUNK_MAT_NAME: u16 = 0xA000;
const CHUNK_MAT_DIFFUSE: u16 = 0xA020;
const CHUNK_COLOR_F: u16 = 0x0010;
const CHUNK_COLOR_24: u16 = 0x0011;
const CHUNK_LIN_COLOR_24: u16 = 0x0012;
const CHUNK_LIN_COLOR_F: u16 = 0x0013;

/// Iterate the sub-chunks `(id, body)` of a chunk body.
fn chunks(mut data: &[u8]) -> impl Iterator<Item = Result<(u16, &[u8]), ModelMeshError>> {
    std::iter::from_fn(move || {
        if data.len() < 6 {
            return None;
        }
        let id = u16::from_le_bytes([data[0], data[1]]);
        let len = u32::from_le_bytes([data[2], data[3], data[4], data[5]]) as usize;
        if len < 6 || len > data.len() {
            data = &[];
            return Some(Err(ModelMeshError::ThreeDs(format!(
                "chunk {id:#06x} has invalid length {len}"
            ))));
        }
        let body = &data[6..len];
        data = &data[len..];
        Some(Ok((id, body)))
    })
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?))
}

fn f32_at(d: &[u8], i: usize) -> Option<f32> {
    Some(f32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
}

/// Zero-terminated string at the start of `d` and the rest.
fn cstr(d: &[u8]) -> (String, &[u8]) {
    match d.iter().position(|&b| b == 0) {
        Some(i) => (String::from_utf8_lossy(&d[..i]).into_owned(), &d[i + 1..]),
        None => (String::from_utf8_lossy(d).into_owned(), &[]),
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Colour sub-chunk → linear RGB.
fn read_color(data: &[u8]) -> Option<[f32; 3]> {
    let mut gamma = None;
    let mut linear = None;
    for c in chunks(data) {
        let (id, b) = c.ok()?;
        match id {
            CHUNK_COLOR_F => {
                gamma = Some([f32_at(b, 0)?, f32_at(b, 4)?, f32_at(b, 8)?]);
            }
            CHUNK_COLOR_24 if b.len() >= 3 => {
                gamma = Some([b[0], b[1], b[2]].map(|v| v as f32 / 255.0));
            }
            CHUNK_LIN_COLOR_F => {
                linear = Some([f32_at(b, 0)?, f32_at(b, 4)?, f32_at(b, 8)?]);
            }
            CHUNK_LIN_COLOR_24 if b.len() >= 3 => {
                linear = Some([b[0], b[1], b[2]].map(|v| v as f32 / 255.0));
            }
            _ => {}
        }
    }
    linear.or(gamma.map(|c| c.map(|v| srgb_to_linear(v.clamp(0.0, 1.0)))))
}

struct TriObject {
    vertices: Vec<[f32; 3]>,
    faces: Vec<[u16; 3]>,
    /// Material name → face indices.
    groups: Vec<(String, Vec<u16>)>,
    /// `TRI_LOCAL` frame (informational: 3DS vertices are already stored
    /// in world space, the frame is only used by the keyframer).
    #[allow(dead_code)]
    local: Option<Affine3A>,
}

fn read_trimesh(data: &[u8]) -> Result<TriObject, ModelMeshError> {
    let bad = |what: &str| ModelMeshError::ThreeDs(format!("truncated {what}"));
    let mut obj = TriObject {
        vertices: Vec::new(),
        faces: Vec::new(),
        groups: Vec::new(),
        local: None,
    };
    for c in chunks(data) {
        let (id, b) = c?;
        match id {
            CHUNK_VERTICES => {
                let n = u16_at(b, 0).ok_or_else(|| bad("vertex list"))? as usize;
                obj.vertices = (0..n)
                    .map(|i| {
                        let o = 2 + i * 12;
                        Some([f32_at(b, o)?, f32_at(b, o + 4)?, f32_at(b, o + 8)?])
                    })
                    .collect::<Option<_>>()
                    .ok_or_else(|| bad("vertex list"))?;
            }
            CHUNK_FACES => {
                let n = u16_at(b, 0).ok_or_else(|| bad("face list"))? as usize;
                obj.faces = (0..n)
                    .map(|i| {
                        let o = 2 + i * 8;
                        Some([u16_at(b, o)?, u16_at(b, o + 2)?, u16_at(b, o + 4)?])
                    })
                    .collect::<Option<_>>()
                    .ok_or_else(|| bad("face list"))?;
                let rest = b.get(2 + n * 8..).unwrap_or(&[]);
                for sc in chunks(rest) {
                    let (sid, sb) = sc?;
                    if sid == CHUNK_FACE_MATERIAL {
                        let (name, r) = cstr(sb);
                        let k = u16_at(r, 0).unwrap_or(0) as usize;
                        let faces = (0..k).filter_map(|i| u16_at(r, 2 + i * 2)).collect();
                        obj.groups.push((name, faces));
                    }
                }
            }
            CHUNK_LOCAL => {
                let f: Option<Vec<f32>> = (0..12).map(|i| f32_at(b, i * 4)).collect();
                if let Some(f) = f {
                    obj.local = Some(Affine3A::from_cols(
                        Vec3::new(f[0], f[1], f[2]).into(),
                        Vec3::new(f[3], f[4], f[5]).into(),
                        Vec3::new(f[6], f[7], f[8]).into(),
                        Vec3::new(f[9], f[10], f[11]).into(),
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(obj)
}

fn read_3ds(bytes: &[u8]) -> Result<ModelMesh, ModelMeshError> {
    let mut top = chunks(bytes);
    let (id, main) = top
        .next()
        .ok_or_else(|| ModelMeshError::ThreeDs("file too short".into()))??;
    if id != CHUNK_MAIN {
        return Err(ModelMeshError::ThreeDs(format!(
            "not a 3DS file (first chunk {id:#06x})"
        )));
    }
    let mut materials: Vec<(String, [f32; 3])> = Vec::new();
    let mut objects: Vec<TriObject> = Vec::new();
    for c in chunks(main) {
        let (id, edit) = c?;
        if id != CHUNK_EDIT {
            continue;
        }
        for c in chunks(edit) {
            let (id, b) = c?;
            match id {
                CHUNK_OBJECT => {
                    let (_name, rest) = cstr(b);
                    for c in chunks(rest) {
                        let (id, tb) = c?;
                        if id == CHUNK_TRIMESH {
                            objects.push(read_trimesh(tb)?);
                        }
                    }
                }
                CHUNK_MATERIAL => {
                    let mut name = String::new();
                    let mut color = None;
                    for c in chunks(b) {
                        let (id, mb) = c?;
                        match id {
                            CHUNK_MAT_NAME => name = cstr(mb).0,
                            CHUNK_MAT_DIFFUSE => color = read_color(mb),
                            _ => {}
                        }
                    }
                    if let Some(c) = color {
                        materials.push((name, c));
                    }
                }
                _ => {}
            }
        }
    }

    let mut out = ModelMesh::default();
    for obj in &objects {
        let nv = obj.vertices.len();
        if obj.faces.iter().flatten().any(|&i| i as usize >= nv) {
            return Err(ModelMeshError::ThreeDs("face index out of range".into()));
        }
        // Faces per material group; ungrouped faces get no material.
        let mut used = vec![false; obj.faces.len()];
        let mut groups: Vec<(Option<ModelMaterial>, Vec<usize>)> = Vec::new();
        for (name, faces) in &obj.groups {
            let list: Vec<usize> = faces
                .iter()
                .map(|&f| f as usize)
                .filter(|&f| f < used.len() && !std::mem::replace(&mut used[f], true))
                .collect();
            let material = materials
                .iter()
                .find(|(n, _)| n == name)
                .map(|(n, c)| ModelMaterial {
                    name: n.clone(),
                    base_color: [c[0], c[1], c[2], 1.0],
                    ..ModelMaterial::default()
                });
            groups.push((material, list));
        }
        let rest: Vec<usize> = (0..used.len()).filter(|&f| !used[f]).collect();
        groups.push((None, rest));
        for (material, faces) in groups {
            if faces.is_empty() {
                continue;
            }
            let mut part = ModelPart {
                positions: obj.vertices.clone(),
                indices: faces
                    .iter()
                    .flat_map(|&f| obj.faces[f].map(u32::from))
                    .collect(),
                material,
                ..ModelPart::default()
            };
            flat_shade(&mut part);
            out.parts.push(part);
        }
    }
    if out.triangle_count() == 0 {
        return Err(ModelMeshError::Empty);
    }
    Ok(out)
}

/// Write a minimal 3DS file (one object per part, no materials). Used by
/// tests and tools.
pub fn write_3ds(mesh: &ModelMesh) -> Vec<u8> {
    fn chunk(id: u16, body: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend_from_slice(&((body.len() + 6) as u32).to_le_bytes());
        out.extend_from_slice(body);
        out
    }
    let mut edit = Vec::new();
    for (i, p) in mesh.parts.iter().enumerate() {
        let mut verts = (p.positions.len() as u16).to_le_bytes().to_vec();
        for v in &p.positions {
            for c in v {
                verts.extend_from_slice(&c.to_le_bytes());
            }
        }
        let mut faces = ((p.indices.len() / 3) as u16).to_le_bytes().to_vec();
        for t in p.indices.as_chunks::<3>().0 {
            for &ix in t {
                faces.extend_from_slice(&(ix as u16).to_le_bytes());
            }
            faces.extend_from_slice(&0u16.to_le_bytes());
        }
        let mut tri = chunk(CHUNK_VERTICES, &verts);
        tri.extend(chunk(CHUNK_FACES, &faces));
        let mut obj = format!("Object{i}\0").into_bytes();
        obj.extend(chunk(CHUNK_TRIMESH, &tri));
        edit.extend(chunk(CHUNK_OBJECT, &obj));
    }
    chunk(CHUNK_MAIN, &chunk(CHUNK_EDIT, &edit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glb::{GlbMesh, write_glb};

    fn unit_box() -> (Vec<[f32; 3]>, Vec<u32>) {
        let p = vec![
            [-0.5, -0.5, -0.5],
            [0.5, -0.5, -0.5],
            [0.5, 0.5, -0.5],
            [-0.5, 0.5, -0.5],
            [-0.5, -0.5, 0.5],
            [0.5, -0.5, 0.5],
            [0.5, 0.5, 0.5],
            [-0.5, 0.5, 0.5],
        ];
        let i = vec![
            0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7,
            6, 3, 0, 4, 3, 4, 7,
        ];
        (p, i)
    }

    /// A tiny hand-built 3DS buffer: one triangle, one material.
    fn tiny_3ds() -> Vec<u8> {
        fn chunk(id: u16, body: &[u8]) -> Vec<u8> {
            let mut out = id.to_le_bytes().to_vec();
            out.extend_from_slice(&((body.len() + 6) as u32).to_le_bytes());
            out.extend_from_slice(body);
            out
        }
        let mut verts = 3u16.to_le_bytes().to_vec();
        for v in [[0.0f32, 0.0, 0.0], [1000.0, 0.0, 0.0], [0.0, 500.0, 250.0]] {
            for c in v {
                verts.extend_from_slice(&c.to_le_bytes());
            }
        }
        let mut faces = 1u16.to_le_bytes().to_vec();
        for ix in [0u16, 1, 2, 0] {
            faces.extend_from_slice(&ix.to_le_bytes());
        }
        let mut group = b"Red\0".to_vec();
        group.extend_from_slice(&1u16.to_le_bytes());
        group.extend_from_slice(&0u16.to_le_bytes());
        faces.extend(chunk(CHUNK_FACE_MATERIAL, &group));
        let mut local = Vec::new();
        for f in [
            1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 6.0, 7.0,
        ] {
            local.extend_from_slice(&f.to_le_bytes());
        }
        let mut tri = chunk(CHUNK_VERTICES, &verts);
        tri.extend(chunk(CHUNK_FACES, &faces));
        tri.extend(chunk(CHUNK_LOCAL, &local));
        let mut obj = b"Tri\0".to_vec();
        obj.extend(chunk(CHUNK_TRIMESH, &tri));
        let mut mat = chunk(CHUNK_MAT_NAME, b"Red\0");
        mat.extend(chunk(
            CHUNK_MAT_DIFFUSE,
            &chunk(CHUNK_COLOR_24, &[255, 0, 0]),
        ));
        let mut edit = chunk(CHUNK_MATERIAL, &mat);
        edit.extend(chunk(0x3D3E, &3u32.to_le_bytes())); // mesh version, ignored
        edit.extend(chunk(CHUNK_OBJECT, &obj));
        let mut main = chunk(0x0002, &3u32.to_le_bytes()); // version, ignored
        main.extend(chunk(CHUNK_EDIT, &edit));
        chunk(CHUNK_MAIN, &main)
    }

    #[test]
    fn reads_tiny_3ds() {
        let bytes = tiny_3ds();
        assert_eq!(MeshFormat::detect("x", &bytes), Some(MeshFormat::ThreeDs));
        let m = ModelMesh::from_3ds(&bytes).unwrap();
        assert_eq!(m.parts.len(), 1);
        assert_eq!(m.triangle_count(), 1);
        let p = &m.parts[0];
        assert_eq!(p.positions[1], [1000.0, 0.0, 0.0]);
        // Face normal of (0,0,0),(1000,0,0),(0,500,250): (0,-250,500)/|..|
        let n = Vec3::from_array(p.normals[0]);
        assert!((n - Vec3::new(0.0, -250.0, 500.0).normalize()).length() < 1e-5);
        let mat = p.material.as_ref().unwrap();
        assert_eq!(mat.name, "Red");
        assert_eq!(mat.base_color, [1.0, 0.0, 0.0, 1.0]);
        let (lo, hi) = m.bounds().unwrap();
        assert_eq!(lo, Vec3::ZERO);
        assert_eq!(hi, Vec3::new(1000.0, 500.0, 250.0));

        // MVR convention: millimeters.
        let mvr = ModelMesh::from_mvr_file("tri.3ds", &bytes).unwrap();
        assert!((mvr.bounds().unwrap().1 - Vec3::new(1.0, 0.5, 0.25)).length() < 1e-6);
    }

    #[test]
    fn rejects_bad_3ds() {
        assert!(ModelMesh::from_3ds(b"").is_err());
        assert!(ModelMesh::from_3ds(&[0x4D, 0x4D, 0xFF, 0, 0, 0]).is_err());
        let mut b = tiny_3ds();
        b.truncate(b.len() - 10);
        assert!(ModelMesh::from_3ds(&b).is_err());
        // Out-of-range face index.
        let mut m = ModelMesh::from_3ds(&tiny_3ds()).unwrap();
        m.parts[0].indices[0] = 9;
        m.parts[0].positions.truncate(3);
        assert!(ModelMesh::from_3ds(&write_3ds(&m)).is_err());
    }

    #[test]
    fn write_3ds_roundtrip() {
        let (p, i) = unit_box();
        let m = ModelMesh {
            parts: vec![ModelPart {
                positions: p,
                indices: i,
                ..Default::default()
            }],
            images: vec![],
        };
        let back = ModelMesh::from_3ds(&write_3ds(&m)).unwrap();
        assert_eq!(back.triangle_count(), 12);
        assert_eq!(back.bounds(), m.bounds());
    }

    #[test]
    fn glb_roundtrip_converts_axes() {
        // Z-up box 1 x 2 x 3 m, offset +1 in core Z.
        let (p, i) = unit_box();
        let p: Vec<[f32; 3]> = p
            .iter()
            .map(|v| [v[0], v[1] * 2.0, v[2] * 3.0 + 1.0])
            .collect();
        let glb = write_glb(
            &[GlbMesh {
                positions: &p,
                normals: &[],
                indices: &i,
                color: Some([0.2, 0.3, 0.4, 1.0]),
                metallic_roughness: None,
            }],
            "test",
        )
        .unwrap();
        let m = ModelMesh::from_glb(&glb).unwrap();
        let (lo, hi) = m.bounds().unwrap();
        assert!((lo - Vec3::new(-0.5, -1.0, -0.5)).length() < 1e-5, "{lo}");
        assert!((hi - Vec3::new(0.5, 1.0, 2.5)).length() < 1e-5, "{hi}");
        assert_eq!(m.triangle_count(), 12);
        let mat = m.parts[0].material.as_ref().unwrap();
        assert_eq!(mat.base_color, [0.2, 0.3, 0.4, 1.0]);
        // Normals were missing → flat normals pointing outwards.
        let p0 = &m.parts[0];
        for (k, tri) in p0.indices.as_chunks::<3>().0.iter().enumerate() {
            let c = tri
                .iter()
                .map(|&ix| Vec3::from_array(p0.positions[ix as usize]))
                .sum::<Vec3>()
                / 3.0;
            let n = Vec3::from_array(p0.normals[tri[0] as usize]);
            assert!(n.dot(c - Vec3::new(0.0, 0.0, 1.0)) > 0.0, "tri {k}");
        }
        // to_glb → from_glb is lossless for geometry.
        let again = ModelMesh::from_glb(&m.to_glb("t").unwrap()).unwrap();
        assert_eq!(again.bounds(), m.bounds());
    }

    #[test]
    fn fit_scales_millimeter_models() {
        let (p, i) = unit_box();
        let p: Vec<[f32; 3]> = p
            .iter()
            .map(|v| [v[0] * 400.0, v[1] * 140.0, v[2] * 420.0])
            .collect();
        let mut m = ModelMesh {
            parts: vec![ModelPart {
                positions: p,
                indices: i,
                ..Default::default()
            }],
            images: vec![],
        };
        let r = m.fit_to_dimensions(Vec3::new(0.4, 0.14, 0.42)).unwrap();
        assert!(r.per_axis);
        let (lo, hi) = m.bounds().unwrap();
        assert!((hi - lo - Vec3::new(0.4, 0.14, 0.42)).length() < 1e-5);
        // Wildly inconsistent dims → uniform median scale.
        let r = m.fit_to_dimensions(Vec3::new(4.0, 0.14, 0.42)).unwrap();
        assert!(!r.per_axis);
        assert!((r.scale - Vec3::ONE).length() < 1e-5);
        // Nothing comparable.
        assert!(m.fit_to_dimensions(Vec3::ZERO).is_none());
    }

    #[test]
    fn gdtf_model_load_detects_z_up_glb() {
        // A glb whose author forgot the Y-up conversion: its raw axes already
        // match L x W x H = 0.2 x 0.4 x 0.8.
        let (p, i) = unit_box();
        let raw: Vec<[f32; 3]> = p
            .iter()
            .map(|v| [v[0] * 0.2, v[1] * 0.4, v[2] * 0.8])
            .collect();
        // write_glb converts Z-up → Y-up; pre-apply the inverse so the file
        // stores `raw` verbatim.
        let stored: Vec<[f32; 3]> = raw.iter().map(|v| [v[0], -v[2], v[1]]).collect();
        let glb = write_glb(
            &[GlbMesh {
                positions: &stored,
                normals: &[],
                indices: &i,
                color: None,
                metallic_roughness: None,
            }],
            "t",
        )
        .unwrap();
        let dims = Vec3::new(0.2, 0.4, 0.8);
        let m = load_gdtf_model("x.glb", &glb, dims).unwrap();
        let (lo, hi) = m.bounds().unwrap();
        assert!((hi - lo - dims).length() < 1e-5);
        assert!((hi - Vec3::new(0.1, 0.2, 0.4)).length() < 1e-5);
    }

    #[test]
    fn rejects_garbage_glb() {
        assert!(matches!(
            ModelMesh::from_glb(b"glTF\x02\0\0\0garbage"),
            Err(ModelMeshError::Gltf(_))
        ));
        assert!(matches!(
            ModelMesh::from_file("x.obj", b"o x"),
            Err(ModelMeshError::Unsupported(_))
        ));
    }
}
