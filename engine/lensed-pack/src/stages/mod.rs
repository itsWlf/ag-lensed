// The stage tables of one export frame: what each artifact stage of host/web/gpu/artifacts/ uploads, as engine/lensed-gpu/README.md lists under `stages`.
// Each module ports the JavaScript stage that uploads its tables and the core/ module behind it.

pub mod contamination;
pub mod depth_fill;
pub mod depth_of_field;
pub mod disks;
pub mod dof_reference;
pub mod edge_scatter;
pub mod glare;
pub mod lens_blur;
pub mod response;
pub mod sensor_dust;
pub mod sensor_stage;
pub mod starburst;
pub mod wave;

use lensed_core::{Emitter, Rig};

use crate::input::PlateImage;
use crate::textures::TextureImages;

// What a stage reads: the frame's normalized rig, emitters, wavelengths, layer sizes, frame number, plate, and texture images.
#[derive(Clone, Copy, Debug)]
pub struct StageContext<'a> {
    // The normalized rig of the frame.
    pub rig: &'a Rig,
    // The scene's emitters in scene order.
    pub emitters: &'a [Emitter],
    // wavelength_samples(render.wavelengths).
    pub lambdas: &'a [f64],
    // Sensor resolution, sensor.cols by sensor.rows.
    pub layer_size: [u32; 2],
    // Pattern layer resolution, render.patternScale times the sensor resolution; the starburst, glare, and lens contamination draw at it.
    pub pattern_size: [u32; 2],
    // Frame number of the sensor response noise and grain.
    pub frame: u32,
    // The plate, or None.
    pub plate: Option<&'a PlateImage>,
    // The decoded images of the rig's texture fields.
    pub images: &'a TextureImages,
    // Per emitter, in the order of emitters, what the starburst needs of its wave image (stages::wave::WaveFar) for an emitter the wave stage draws: the starburst draws only the far field the wave image leaves out.
    pub wave_fades: Option<&'a [Option<crate::stages::wave::WaveFar>]>,
}
