// What a frame is packed from: the scene of docs/ENGINE.md as plain data, the input of `pack_scene`.

use lensed_core::{Emitter, Rig};

use crate::textures::TextureImages;

// A linear plate in the working space: RGB float32, rows top first.
#[derive(Clone, Debug, PartialEq)]
pub struct PlateImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<f32>,
}

impl PlateImage {
    // An image view for lensed-core source extraction.
    pub fn view(&self) -> lensed_core::ImageView<'_> {
        lensed_core::ImageView { width: self.width as usize, height: self.height as usize, data: &self.data }
    }
}

// The layered plate of the depth of field stage (rig.depthOfField): up to three layers nearest first, each premultiplied linear RGBA in the working space (four float32 per pixel) and the depth along the optical axis from the plate camera center in mm (one float32 per pixel), rows top first.
// A depth that is not finite or not positive is infinity; every pixel with light or coverage needs its depth.
#[derive(Clone, Debug, PartialEq)]
pub struct DepthPlateImage {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub rgba: Vec<f32>,
    pub depth_mm: Vec<f32>,
}

// View settings of a pack that are not in the rig; the default changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PackOptions {
    // Stops added to render.exposure for ghosts.minEnergy culling only (setCullHeadroom of docs/ENGINE.md); 0 outside playback.
    pub cull_headroom: f64,
    // render.wavelengths of the starburst when it differs from the rig's: the full rig's count while the rig is a draft (crate::draft::drafted).
    pub starburst_wavelengths: Option<u32>,
    // Draws each emitter's direct image as its wave image (crate::stages::wave) in place of the direct path's meshes, as render.waveImage does; either one turns it on.
    pub wave: bool,
}

// The scene of one frame: a normalized rig, its emitters, the plate or none, the frame number of the sensor noise and grain, and the texture images the rig names.
#[derive(Clone, Debug)]
pub struct SceneInput {
    pub rig: Rig,
    pub emitters: Vec<Emitter>,
    pub plate: Option<PlateImage>,
    // The layered plate of the depth of field stage, or None; shared, so a pack cache keeps its packed form while the same plate is given.
    pub depth_plate: Option<std::sync::Arc<DepthPlateImage>>,
    pub frame: u32,
    // Recorded in the packed scene's `source` field.
    pub source: serde_json::Value,
    pub options: PackOptions,
    // The decoded images of the rig's texture fields (crate::textures); a field whose image is missing leaves its component out.
    pub images: TextureImages,
}
