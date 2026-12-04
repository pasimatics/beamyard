//! Rebuild the built-in generic GDTF files.
//!
//! ```text
//! cargo run -p by-gdtf --example pack_generic_fixtures
//! ```
//!
//! 1. Builds the procedural 3D models (see `models.rs`) into
//!    `src/<fixture>/models/gltf/<file>.glb` and sets the matching
//!    `<Model>`'s `File`, `Length`, `Width` and `Height` in its
//!    `description.xml` to the mesh's bounding box.
//! 2. Renders the procedural gobo images of the generic spot into
//!    `assets/library/fixtures/generic/src/generic-moving-spot/wheels/`.
//! 3. Packs every `assets/library/fixtures/generic/src/<name>/` directory
//!    (its `description.xml` plus all other files) into
//!    `assets/library/fixtures/generic/<name>.gdtf`.
//!
//! The output is byte-for-byte reproducible (fixed zip timestamps, sorted
//! entries, deterministic images).

mod models;

use std::f32::consts::{PI, TAU};
use std::fs;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/library/fixtures/generic");
    let src = root.join("src");

    for (dir, model, file, mesh) in models::all() {
        let (size, glb) = mesh.to_glb();
        let gltf_dir = src.join(dir).join("models/gltf");
        fs::create_dir_all(&gltf_dir)?;
        fs::write(gltf_dir.join(format!("{file}.glb")), &glb)?;
        let desc_path = src.join(dir).join("description.xml");
        let desc = fs::read_to_string(&desc_path)?;
        let patched = set_model(&desc, model, file, size)
            .ok_or_else(|| format!("{dir}: no <Model Name=\"{model}\">"))?;
        fs::write(&desc_path, patched)?;
    }

    let wheels = src.join("generic-moving-spot/wheels");
    fs::create_dir_all(&wheels)?;
    for (name, shape) in GOBOS {
        fs::write(wheels.join(format!("{name}.png")), render_gobo(*shape, 128))?;
    }

    let mut dirs: Vec<PathBuf> = fs::read_dir(&src)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("description.xml").is_file())
        .collect();
    dirs.sort();
    for dir in dirs {
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let desc = fs::read_to_string(dir.join("description.xml"))?;
        let mut extra: Vec<(String, Vec<u8>)> = Vec::new();
        collect_files(&dir, &dir, &mut extra)?;
        extra.retain(|(p, _)| p != "description.xml");
        extra.sort();
        let refs: Vec<(&str, &[u8])> = extra
            .iter()
            .map(|(p, d)| (p.as_str(), d.as_slice()))
            .collect();
        let bytes = by_gdtf::write_gdtf(&desc, &refs)?;
        // Sanity check: must parse cleanly.
        let ft = by_gdtf::FixtureType::from_gdtf_bytes(&bytes)?;
        if !ft.warnings.is_empty() {
            return Err(format!("{name}: {:?}", ft.warnings).into());
        }
        let out = root.join(format!("{name}.gdtf"));
        fs::write(&out, &bytes)?;
        println!(
            "wrote {} ({} bytes, {} extra files)",
            out.display(),
            bytes.len(),
            refs.len()
        );
    }
    Ok(())
}

/// Replace the `<Model Name="{name}" …/>` element's `File`, `Length`,
/// `Width` and `Height` attributes (millimeter precision, rounded up so
/// the box encloses the mesh).
fn set_model(desc: &str, name: &str, file: &str, size: glam::Vec3) -> Option<String> {
    let start = desc.find(&format!("<Model Name=\"{name}\""))?;
    let end = start + desc[start..].find("/>")? + 2;
    let el = &desc[start..end];
    let prim = el
        .split("PrimitiveType=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .unwrap_or("Undefined");
    let mm = |v: f32| format!("{:.3}", (v * 1000.0).ceil() / 1000.0);
    let new = format!(
        "<Model Name=\"{name}\" Length=\"{}\" Width=\"{}\" Height=\"{}\" PrimitiveType=\"{prim}\" File=\"{file}\"/>",
        mm(size.x),
        mm(size.y),
        mm(size.z)
    );
    Some(format!("{}{new}{}", &desc[..start], &desc[end..]))
}

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> std::io::Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            collect_files(base, &p, out)?;
        } else {
            let rel = p
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, fs::read(&p)?));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Shape {
    Dots,
    Star,
    Bars,
    Ring,
    Triangle,
    Breakup,
    Cross,
}

const GOBOS: &[(&str, Shape)] = &[
    ("gobo_dots", Shape::Dots),
    ("gobo_star", Shape::Star),
    ("gobo_bars", Shape::Bars),
    ("gobo_ring", Shape::Ring),
    ("gobo_triangle", Shape::Triangle),
    ("gobo_breakup", Shape::Breakup),
    ("gobo_cross", Shape::Cross),
];

/// `true` where light passes. `x`, `y` in -1..1.
fn inside(shape: Shape, x: f32, y: f32) -> bool {
    let r = (x * x + y * y).sqrt();
    if r > 0.95 {
        return false;
    }
    let a = y.atan2(x);
    match shape {
        Shape::Dots => {
            if r < 0.16 {
                return true;
            }
            (0..6).any(|k| {
                let t = k as f32 * TAU / 6.0;
                let (cx, cy) = (0.55 * t.cos(), 0.55 * t.sin());
                ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() < 0.17
            })
        }
        Shape::Star => {
            // 5-point star: radius modulated with angle.
            let k = (a * 5.0 / TAU).rem_euclid(1.0);
            let tri = 1.0 - (2.0 * k - 1.0).abs();
            r < 0.35 + 0.5 * tri
        }
        Shape::Bars => (x * 4.0).rem_euclid(2.0) < 1.0,
        Shape::Ring => (0.5..0.8).contains(&r),
        Shape::Triangle => {
            let inner = |ang: f32| {
                let (nx, ny) = (ang.cos(), ang.sin());
                x * nx + y * ny < 0.4
            };
            inner(PI / 2.0 + PI / 3.0) && inner(PI / 2.0 + PI) && inner(PI / 2.0 - PI / 3.0)
        }
        Shape::Breakup => {
            // Deterministic blob field from a few sines.
            let v = (x * 7.0).sin() * (y * 5.0 + 1.3).cos()
                + (x * 3.0 + y * 4.0).sin() * 0.7
                + (r * 9.0).cos() * 0.3;
            v > 0.1
        }
        Shape::Cross => x.abs() < 0.15 || y.abs() < 0.15,
    }
}

/// Render a gobo as an 8-bit grayscale PNG (white = light passes),
/// 4x4 supersampled.
fn render_gobo(shape: Shape, size: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size) as usize);
    for py in 0..size {
        for px in 0..size {
            let mut hits = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = ((px as f32 + (sx as f32 + 0.5) / 4.0) / size as f32) * 2.0 - 1.0;
                    let y = 1.0 - ((py as f32 + (sy as f32 + 0.5) / 4.0) / size as f32) * 2.0;
                    if inside(shape, x, y) {
                        hits += 1;
                    }
                }
            }
            pixels.push((hits * 255 / 16) as u8);
        }
    }
    encode_png_gray(size, size, &pixels)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &d in data {
        a = (a + d as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// Minimal PNG encoder (grayscale, 8 bit, zlib "stored" blocks — the zip
/// container compresses it anyway).
fn encode_png_gray(w: u32, h: u32, pixels: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(((w + 1) * h) as usize);
    for row in pixels.chunks(w as usize) {
        raw.push(0); // filter: none
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        let len = c.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(c);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |ty: &[u8; 4], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = ty.to_vec();
        c.extend_from_slice(data);
        png.extend_from_slice(&c);
        png.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]); // 8 bit, grayscale
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    png
}
