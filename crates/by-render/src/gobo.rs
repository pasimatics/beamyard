//! Gobo images: GDTF wheel media → GPU textures with a mip chain.
//!
//! The mip chain is built on the CPU (Bevy does not generate mips for
//! runtime images) and is what focus/frost blur samples from
//! (`textureSampleLevel` with a fractional LOD in the beam shaders).

use crate::integration::FixtureProfile;
use bevy::asset::RenderAssetUsages;
use bevy::image::{CompressedImageFormats, ImageSampler, ImageSamplerDescriptor, ImageType};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// Largest gobo texture edge; bigger wheel images are downscaled.
pub const MAX_GOBO_SIZE: u32 = 256;

/// Cache of gobo textures per (fixture type, media file name).
#[derive(Resource, Default)]
pub struct GoboImages {
    map: HashMap<(String, String), Option<Handle<Image>>>,
}

impl GoboImages {
    /// Texture for `media_file` of the fixture type in `profile` (decoded on
    /// first use). `None` if the image is missing or cannot be decoded
    /// (e.g. SVG); the beam then renders as an open gobo.
    pub fn get(
        &mut self,
        profile: &FixtureProfile,
        media_file: &str,
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        let key = (profile.fixture_type.clone(), media_file.to_owned());
        if let Some(h) = self.map.get(&key) {
            return h.clone();
        }
        let handle = profile
            .gdtf
            .as_ref()
            .and_then(|ft| ft.wheel_image(media_file))
            .and_then(|(path, bytes)| {
                let image = gobo_image_from_bytes(path, bytes);
                if image.is_none() {
                    warn!("could not decode gobo image {path}");
                }
                image
            })
            .map(|img| images.add(img));
        self.map.insert(key, handle.clone());
        handle
    }
}

/// Decode a wheel image (PNG/JPEG) into a single-channel light mask
/// (luminance × alpha in all channels, white = light) with a full mip chain.
pub fn gobo_image_from_bytes(path: &str, bytes: &[u8]) -> Option<Image> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    let img = Image::from_buffer(
        bytes,
        ImageType::Extension(&ext),
        CompressedImageFormats::NONE,
        // Only used to get raw 8-bit data back (Rgba8Unorm has no
        // `DynamicImage` conversion); the mask is rebuilt below.
        true,
        ImageSampler::Default,
        RenderAssetUsages::RENDER_WORLD,
    )
    .ok()?;
    let rgba = img.clone().try_into_dynamic().ok()?.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mask: Vec<f32> = rgba
        .pixels()
        .map(|p| {
            let l = (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0;
            l * p[3] as f32 / 255.0
        })
        .collect();
    let (mut w, mut h, mut mask) = (w, h, mask);
    while w > MAX_GOBO_SIZE || h > MAX_GOBO_SIZE {
        (w, h, mask) = downsample(w, h, &mask);
    }
    Some(mask_image(w, h, &mask))
}

/// Build an `Rgba8Unorm` image with all mip levels from a `w × h` mask.
pub fn mask_image(w: u32, h: u32, mask: &[f32]) -> Image {
    let levels = mip_chain(w, h, mask);
    let mut data = Vec::new();
    for (_, _, m) in &levels {
        for &v in m {
            let b = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            data.extend_from_slice(&[b, b, b, 255]);
        }
    }
    let mut image = Image::new_uninit(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(data);
    image.texture_descriptor.mip_level_count = levels.len() as u32;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    image
}

/// All mip levels (level 0 first) of a mask, halving until 1 × 1.
pub fn mip_chain(w: u32, h: u32, mask: &[f32]) -> Vec<(u32, u32, Vec<f32>)> {
    let mut out = vec![(w, h, mask.to_vec())];
    while let Some((lw, lh, m)) = out.last()
        && (*lw > 1 || *lh > 1)
    {
        let next = downsample(*lw, *lh, m);
        out.push(next);
    }
    out
}

/// 2 × 2 box filter (odd edges are clamped).
fn downsample(w: u32, h: u32, m: &[f32]) -> (u32, u32, Vec<f32>) {
    let nw = (w / 2).max(1);
    let nh = (h / 2).max(1);
    let at = |x: u32, y: u32| m[(y.min(h - 1) * w + x.min(w - 1)) as usize];
    let mut out = Vec::with_capacity((nw * nh) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let (x2, y2) = (x * 2, y * 2);
            out.push((at(x2, y2) + at(x2 + 1, y2) + at(x2, y2 + 1) + at(x2 + 1, y2 + 1)) * 0.25);
        }
    }
    (nw, nh, out)
}

/// Mip level used to blur a gobo for a focus (0..1, 0.5 = sharp) and frost
/// (0..1) setting.
pub fn gobo_blur_lod(focus: f32, frost: f32) -> f32 {
    let defocus = ((focus - 0.5).abs() * 2.0).clamp(0.0, 1.0);
    defocus * 2.5 + frost.clamp(0.0, 1.0) * 4.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_chain_sizes() {
        let m = vec![1.0; 8 * 4];
        let c = mip_chain(8, 4, &m);
        let sizes: Vec<_> = c.iter().map(|(w, h, _)| (*w, *h)).collect();
        assert_eq!(sizes, vec![(8, 4), (4, 2), (2, 1), (1, 1)]);
        assert!(c.iter().all(|(w, h, d)| d.len() == (*w * *h) as usize));
        assert!((c.last().unwrap().2[0] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn mask_image_holds_all_levels() {
        let img = mask_image(4, 4, &[0.5; 16]);
        assert_eq!(img.texture_descriptor.mip_level_count, 3);
        assert_eq!(img.data.as_ref().unwrap().len(), (16 + 4 + 1) * 4);
    }

    #[test]
    fn decodes_bundled_gobo() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/library/fixtures/generic/generic-moving-spot.gdtf"
        );
        let bytes = std::fs::read(path).unwrap();
        let ft = by_gdtf::FixtureType::from_gdtf_bytes(&bytes).unwrap();
        let (p, png) = ft.wheel_image("gobo_star").unwrap();
        let img = gobo_image_from_bytes(p, png).expect("decodes");
        assert_eq!(img.texture_descriptor.size.width, 128);
        assert_eq!(img.texture_descriptor.mip_level_count, 8);
        let d = img.data.as_ref().unwrap();
        // Corner is opaque (black), center transmits.
        assert_eq!(d[0], 0);
        let c = ((64 * 128 + 64) * 4) as usize;
        assert_eq!(d[c], 255);
    }

    #[test]
    fn blur_grows_with_defocus_and_frost() {
        assert_eq!(gobo_blur_lod(0.5, 0.0), 0.0);
        assert!(gobo_blur_lod(0.0, 0.0) > 1.0);
        assert!(gobo_blur_lod(0.5, 1.0) > gobo_blur_lod(0.5, 0.2));
    }
}
