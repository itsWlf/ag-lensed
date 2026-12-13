// Texture images a rig names: sensor.dust.texture and the texture of each contamination component (docs/schema/contamination.md, docs/schema/sensor.md).
// A host decodes each image to gray values in [0, 1], the Rec. 709 luma of its stored 8 bit values over 255, and hands it to the packer by the path the rig names.
// A component whose image has not been handed over is left out of the frame, as it is while the image loads.

use std::collections::BTreeMap;
use std::sync::Arc;

use lensed_core::color::REC709_LUMA;
use lensed_core::Rig;

use crate::Error;

// A decoded gray image, row major, row 0 at the top.
#[derive(Clone, Debug, PartialEq)]
pub struct GrayImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
    // FNV-1a over the size and the values, which the cache keys of the packer carry.
    pub digest: u64,
}

impl GrayImage {
    // A gray image of width by height values, Err when the count differs or a size is 0.
    pub fn new(width: u32, height: u32, data: Vec<f32>) -> Result<GrayImage, Error> {
        if width == 0 || height == 0 || data.len() != width as usize * height as usize {
            return Err(Error::new(format!("texture: {} values for {width} by {height} pixels", data.len())));
        }
        let mut h: u64 = 0xcbf29ce484222325;
        let mut eat = |bytes: &[u8]| {
            for &b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        };
        eat(&width.to_le_bytes());
        eat(&height.to_le_bytes());
        for v in &data {
            eat(&v.to_le_bytes());
        }
        Ok(GrayImage { width, height, data, digest: h })
    }

    // The gray image of 8 bit RGBA pixels, row major: Rec. 709 luma of the stored values over 255.
    pub fn from_rgba8(width: u32, height: u32, rgba: &[u8]) -> Result<GrayImage, Error> {
        if rgba.len() != width as usize * height as usize * 4 {
            return Err(Error::new(format!("texture: {} bytes for {width} by {height} RGBA pixels", rgba.len())));
        }
        let data = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| ((REC709_LUMA[0] * p[0] as f64 + REC709_LUMA[1] * p[1] as f64 + REC709_LUMA[2] * p[2] as f64) / 255.0) as f32)
            .collect();
        GrayImage::new(width, height, data)
    }

    // Bilinear sample over stop UV [-1, 1] on both axes, column 0 at u = -1 and row 0 at v = 1, with texel centers at (i + 0.5) / size and clamp to edge.
    // The value is that of sampleImage in the contamination model and of the composed screen's texels.
    pub fn sample_uv(&self, u: f64, v: f64) -> f64 {
        let (w, h) = (self.width as i64, self.height as i64);
        let x = ((u + 1.0) / 2.0) * w as f64 - 0.5;
        let y = ((1.0 - v) / 2.0) * h as f64 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let at = |i: i64, j: i64| self.data[(j.clamp(0, h - 1) * w + i.clamp(0, w - 1)) as usize] as f64;
        let (i, j) = (x0 as i64, y0 as i64);
        let a = at(i, j) * (1.0 - fx) + at(i + 1, j) * fx;
        let b = at(i, j + 1) * (1.0 - fx) + at(i + 1, j + 1) * fx;
        a * (1.0 - fy) + b * fy
    }
}

// The decoded images by the path the rig names them with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextureImages(BTreeMap<String, Arc<GrayImage>>);

impl TextureImages {
    // Keeps `image` for `path`, replacing the one held.
    pub fn insert(&mut self, path: &str, image: GrayImage) {
        self.0.insert(path.to_string(), Arc::new(image));
    }

    // Forgets the image of `path`.
    pub fn remove(&mut self, path: &str) {
        self.0.remove(path);
    }

    // The image of `path`, None while it has not been handed over.
    pub fn get(&self, path: &str) -> Option<&Arc<GrayImage>> {
        if path.is_empty() {
            return None;
        }
        self.0.get(path)
    }

    // The image held with digest `digest`, None when no image held has it.
    pub fn by_digest(&self, digest: u64) -> Option<Arc<GrayImage>> {
        self.0.values().find(|img| img.digest == digest).cloned()
    }

    // The image of a texture field: None for an empty field and for an image not handed over.
    pub fn of(&self, texture: &str) -> Option<Arc<GrayImage>> {
        self.get(texture).cloned()
    }

    // The value a texture field takes in a cache key: the path and the digest of its image, or the path and "none" while there is no image.
    fn stamp(&self, texture: &mut String) {
        if texture.is_empty() {
            return;
        }
        let tag = match self.get(texture) {
            Some(img) => format!("{:016x}", img.digest),
            None => "none".to_string(),
        };
        texture.push('\u{0}');
        texture.push_str(&tag);
    }

    // `key`, a cache key made from a rig, with each contamination texture field stamped with the image it names, so a key changes when an image arrives or changes.
    pub fn stamp_contamination(&self, mut key: Rig) -> Rig {
        for el in [&mut key.contamination.front, &mut key.contamination.rear] {
            self.stamp(&mut el.dust.texture);
            self.stamp(&mut el.scratches.texture);
            self.stamp(&mut el.smudge.texture);
            self.stamp(&mut el.haze.texture);
        }
        key
    }
}

// The texture paths the enabled components of a rig name, without repeats, in the order the rig names them: the contamination components of the front and rear elements, then sensor.dust.
pub fn texture_paths(rig: &Rig) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let c = &rig.contamination;
    let mut add = |enabled: bool, texture: &str| {
        if enabled && !texture.is_empty() && !out.iter().any(|p| p == texture) {
            out.push(texture.to_string());
        }
    };
    for el in [&c.front, &c.rear] {
        add(el.dust.enabled, &el.dust.texture);
        add(el.scratches.enabled, &el.scratches.texture);
        add(el.smudge.enabled, &el.smudge.texture);
        add(el.haze.enabled, &el.haze.texture);
    }
    add(rig.sensor.dust.enabled, &rig.sensor.dust.texture);
    out
}

// Reads an image file (PNG or JPEG) as a gray image, as a host decodes it: 8 bit RGBA, Rec. 709 luma over 255.
#[cfg(feature = "files")]
pub fn read_gray(path: &std::path::Path) -> Result<GrayImage, Error> {
    let img = image::open(path).map_err(|e| Error::new(format!("texture {}: {e}", path.display())))?.to_rgba8();
    GrayImage::from_rgba8(img.width(), img.height(), img.as_raw())
}
