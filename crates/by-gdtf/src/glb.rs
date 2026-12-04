//! Tiny glTF 2.0 binary (`.glb`) writer for triangle meshes, used to embed
//! library geometry in MVR exports without a heavy dependency.
//!
//! Input meshes use Beamyard's core convention (meters, **Z-up**,
//! right-handed, counter-clockwise front faces); glTF is Y-up, so positions
//! and normals are converted with `(x, y, z) → (x, z, -y)`. A glTF/MVR
//! reader applying the standard Y-up → Z-up conversion gets the original
//! coordinates back.

/// One triangle mesh (`MeshData`-like, borrowed).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlbMesh<'a> {
    /// Vertex positions (meters, Z-up).
    pub positions: &'a [[f32; 3]],
    /// Vertex normals (same length as `positions`, or empty).
    pub normals: &'a [[f32; 3]],
    /// Triangle list indices.
    pub indices: &'a [u32],
    /// Optional base colour (linear RGBA) → a PBR material.
    pub color: Option<[f32; 4]>,
    /// Optional `[metallic, roughness]` of that material (default
    /// `[0.0, 0.8]`). Ignored without `color`.
    pub metallic_roughness: Option<[f32; 2]>,
}

/// Errors of [`write_glb`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GlbError {
    #[error("mesh {0}: normals length differs from positions")]
    NormalCount(usize),
    #[error("mesh {0}: index out of range or count not a multiple of 3")]
    BadIndices(usize),
    #[error("mesh {0}: non-finite vertex data")]
    NonFinite(usize),
    #[error("no meshes")]
    Empty,
}

const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const FLOAT: u32 = 5126;
const UNSIGNED_INT: u32 = 5125;

fn to_y_up(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], -v[1]]
}

fn push_f32s(bin: &mut Vec<u8>, data: impl Iterator<Item = [f32; 3]>) {
    for v in data {
        for c in v {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
}

fn fmt_f32(v: f32) -> String {
    // Display never uses exponents; ensure a valid JSON number.
    let s = format!("{v}");
    if s == "-0" { "0".into() } else { s }
}

/// Write a `.glb` with one node and one mesh holding one primitive per
/// input mesh.
pub fn write_glb(meshes: &[GlbMesh<'_>], generator: &str) -> Result<Vec<u8>, GlbError> {
    if meshes.is_empty() {
        return Err(GlbError::Empty);
    }
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut primitives = Vec::new();
    let mut materials = Vec::new();

    for (i, m) in meshes.iter().enumerate() {
        let has_normals = !m.normals.is_empty();
        if has_normals && m.normals.len() != m.positions.len() {
            return Err(GlbError::NormalCount(i));
        }
        if !m.indices.len().is_multiple_of(3)
            || m.indices.iter().any(|&ix| ix as usize >= m.positions.len())
        {
            return Err(GlbError::BadIndices(i));
        }
        if m.positions
            .iter()
            .chain(m.normals)
            .flatten()
            .any(|c| !c.is_finite())
        {
            return Err(GlbError::NonFinite(i));
        }
        let mut attrs = Vec::new();

        // Positions (+ bounds, required by glTF).
        let pos: Vec<[f32; 3]> = m.positions.iter().copied().map(to_y_up).collect();
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &pos {
            for k in 0..3 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        if pos.is_empty() {
            (min, max) = ([0.0; 3], [0.0; 3]);
        }
        let offset = bin.len();
        push_f32s(&mut bin, pos.iter().copied());
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{},"target":{ARRAY_BUFFER}}}"#,
            bin.len() - offset
        ));
        accessors.push(format!(
            r#"{{"bufferView":{},"componentType":{FLOAT},"count":{},"type":"VEC3","min":[{}],"max":[{}]}}"#,
            views.len() - 1,
            pos.len(),
            min.map(fmt_f32).join(","),
            max.map(fmt_f32).join(","),
        ));
        attrs.push(format!(r#""POSITION":{}"#, accessors.len() - 1));

        if has_normals {
            let offset = bin.len();
            push_f32s(&mut bin, m.normals.iter().copied().map(to_y_up));
            views.push(format!(
                r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{},"target":{ARRAY_BUFFER}}}"#,
                bin.len() - offset
            ));
            accessors.push(format!(
                r#"{{"bufferView":{},"componentType":{FLOAT},"count":{},"type":"VEC3"}}"#,
                views.len() - 1,
                m.normals.len()
            ));
            attrs.push(format!(r#""NORMAL":{}"#, accessors.len() - 1));
        }

        let offset = bin.len();
        for ix in m.indices {
            bin.extend_from_slice(&ix.to_le_bytes());
        }
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{offset},"byteLength":{},"target":{ELEMENT_ARRAY_BUFFER}}}"#,
            bin.len() - offset
        ));
        accessors.push(format!(
            r#"{{"bufferView":{},"componentType":{UNSIGNED_INT},"count":{},"type":"SCALAR"}}"#,
            views.len() - 1,
            m.indices.len()
        ));
        let mut prim = format!(
            r#"{{"attributes":{{{}}},"indices":{},"mode":4"#,
            attrs.join(","),
            accessors.len() - 1
        );
        if let Some(c) = m.color {
            let unit = |v: f32| {
                fmt_f32(if v.is_finite() {
                    v.clamp(0.0, 1.0)
                } else {
                    1.0
                })
            };
            let [metallic, roughness] = m.metallic_roughness.unwrap_or([0.0, 0.8]);
            materials.push(format!(
                r#"{{"pbrMetallicRoughness":{{"baseColorFactor":[{}],"metallicFactor":{},"roughnessFactor":{}}},"doubleSided":false}}"#,
                c.map(unit).join(","),
                unit(metallic),
                unit(roughness),
            ));
            prim.push_str(&format!(r#","material":{}"#, materials.len() - 1));
        }
        prim.push('}');
        primitives.push(prim);
    }

    let generator = generator
        .replace(['"', '\\'], "")
        .replace(char::is_control, "");
    let mut json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"{generator}"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{}]}}],"accessors":[{}],"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]"#,
        primitives.join(","),
        accessors.join(","),
        views.join(","),
        bin.len()
    );
    if !materials.is_empty() {
        json.push_str(&format!(r#","materials":[{}]"#, materials.join(",")));
    }
    json.push('}');

    let mut json = json.into_bytes();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
    out.extend_from_slice(&bin);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], i: usize) -> u32 {
        u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
    }

    #[test]
    fn writes_valid_container() {
        let positions = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 2.0]];
        let normals = [[0.0, 0.0, 1.0]; 3];
        let glb = write_glb(
            &[GlbMesh {
                positions: &positions,
                normals: &normals,
                indices: &[0, 1, 2],
                color: Some([1.0, 0.5, 0.0, 1.0]),
                metallic_roughness: None,
            }],
            "test",
        )
        .unwrap();
        assert_eq!(&glb[..4], b"glTF");
        assert_eq!(u32_at(&glb, 4), 2);
        assert_eq!(u32_at(&glb, 8) as usize, glb.len());
        let json_len = u32_at(&glb, 12) as usize;
        assert_eq!(json_len % 4, 0);
        assert_eq!(u32_at(&glb, 16), CHUNK_JSON);
        let json = std::str::from_utf8(&glb[20..20 + json_len]).unwrap();
        // Z-up (0,1,2) -> Y-up (0,2,-1): max y = 2, min z = -1.
        assert!(json.contains(r#""min":[0,0,-1],"max":[1,2,0]"#), "{json}");
        assert!(json.contains(r#""NORMAL":1"#));
        assert!(json.contains(r#""material":0"#));
        let bin_start = 20 + json_len;
        let bin_len = u32_at(&glb, bin_start) as usize;
        assert_eq!(u32_at(&glb, bin_start + 4), CHUNK_BIN);
        // 3 positions + 3 normals (36 bytes each) + 3 indices (12 bytes).
        assert_eq!(bin_len, 36 + 36 + 12);
        let bin = &glb[bin_start + 8..];
        // Third vertex y (Y-up) = 2.0.
        let y = f32::from_le_bytes(bin[28..32].try_into().unwrap());
        assert_eq!(y, 2.0);
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(write_glb(&[], "x"), Err(GlbError::Empty));
        let p = [[0.0; 3]; 2];
        let m = GlbMesh {
            positions: &p,
            normals: &[],
            indices: &[0, 1, 2],
            color: None,
            metallic_roughness: None,
        };
        assert_eq!(write_glb(&[m], "x"), Err(GlbError::BadIndices(0)));
        let n = [[0.0; 3]];
        let m = GlbMesh {
            normals: &n,
            indices: &[],
            ..m
        };
        assert_eq!(write_glb(&[m], "x"), Err(GlbError::NormalCount(0)));
        let bad = [[f32::NAN, 0.0, 0.0]];
        let m = GlbMesh {
            positions: &bad,
            normals: &[],
            indices: &[],
            color: None,
            metallic_roughness: None,
        };
        assert_eq!(write_glb(&[m], "x"), Err(GlbError::NonFinite(0)));
    }
}
