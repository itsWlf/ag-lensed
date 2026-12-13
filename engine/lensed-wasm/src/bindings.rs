//! The wasm-bindgen exports: one per call of `api`, with an error thrown as a JavaScript Error.

use wasm_bindgen::prelude::*;

mod animation;
mod barrels;
mod coatings;
mod color;
mod contaminationpresets;
mod cutoff;
mod edgescatter;
mod energy;
mod ghosts;
mod glass;
mod iris;
mod migrate;
mod prescription;
mod rig;
mod scene;
mod sensor;
mod sources;
mod spectra;
mod trace;
mod track;
mod usdcamera;
mod wallsurface;

use crate::api;
use crate::handle::LensCore;

fn thrown(message: String) -> JsError {
    JsError::new(&message)
}

/// Runs when the module is instantiated: installs the panic hook.
#[wasm_bindgen(start)]
pub fn start() {
    api::install_panic_hook();
}

/// Returns the text of the last panic and forgets it, or undefined when there was none.
#[wasm_bindgen]
pub fn take_panic() -> Option<String> {
    api::take_panic()
}

/// Panics with the message, for the test of the panic hook.
#[wasm_bindgen]
pub fn raise_panic(message: &str) {
    panic!("{message}");
}

/// The module's name and version.
#[wasm_bindgen]
pub fn lensed_version() -> String {
    api::version()
}

/// Normalizes a rig document given as JSON text and returns the normalized document as JSON text.
#[wasm_bindgen]
pub fn normalize_rig(rig_json: &str) -> Result<String, JsError> {
    api::normalize_rig(rig_json).map_err(thrown)
}

/// Traces the paraxial rays of a rig's lens at a wavelength in nanometers and returns the result as JSON text.
#[wasm_bindgen]
pub fn paraxial(rig_json: &str, lambda_nm: f64) -> Result<String, JsError> {
    api::paraxial(rig_json, lambda_nm).map_err(thrown)
}

/// The effective focal length of a rig's lens at a wavelength in nanometers, in millimeters.
#[wasm_bindgen]
pub fn focal_length(rig_json: &str, lambda_nm: f64) -> Result<f64, JsError> {
    api::focal_length(rig_json, lambda_nm).map_err(thrown)
}

/// A lens kept in the module (core/handles.js makes one per lens object).
#[wasm_bindgen]
pub struct LensHandle {
    pub(crate) core: LensCore,
}

#[wasm_bindgen]
impl LensHandle {
    /// Builds the lens from JSON text: {lens, sensorPlane, irisFace, hoodAperture}.
    #[wasm_bindgen(constructor)]
    pub fn new(json: &str) -> Result<LensHandle, JsError> {
        LensCore::from_json(json).map(|core| LensHandle { core }).map_err(thrown)
    }

    /// The paraxial values of the lens at a wavelength in nanometers, 14 numbers in the order of the keys of paraxialTrace in core/sensor.js.
    pub fn paraxial(&self, lambda_nm: f64) -> Result<Vec<f64>, JsError> {
        self.core.paraxial(lambda_nm).map_err(thrown)
    }

    /// The opening of a hood on this lens: z, radius, entrance pupil z, and entrance pupil radius at the f-number.
    pub fn hood_aperture(&self, sensor_width: f64, sensor_height: f64, hood_json: &str, f_number: f64) -> Result<Vec<f64>, JsError> {
        self.core.hood_aperture(sensor_width, sensor_height, hood_json, f_number).map_err(thrown)
    }

    /// The share of an emitter's light the hood of this lens lets through, for the direction toward the source.
    pub fn hood_pass_fraction(&self, dx: f64, dy: f64, dz: f64) -> f64 {
        self.core.hood_pass_fraction([dx, dy, dz])
    }

    /// The sensor z where the paraxial image of an axial object at a distance in millimeters forms, at a wavelength in nanometers; the distance is above 0.
    pub fn focus_z(&self, distance_mm: f64, lambda_nm: f64) -> Result<f64, JsError> {
        self.core.focus_z(distance_mm, lambda_nm).map_err(thrown)
    }

    /// The sensor z of least RMS spot radius for an axial object at a distance in millimeters, the stop wide open, at a wavelength in nanometers; the distance is above 0.
    pub fn best_focus_z(&self, distance_mm: f64, lambda_nm: f64) -> Result<f64, JsError> {
        self.core.best_focus_z(distance_mm, lambda_nm).map_err(thrown)
    }

    /// The anamorphic squeeze of the lens, 1 for a lens whose two sections agree.
    pub fn squeeze(&self) -> f64 {
        lensed_core::sensor::lens_squeeze(&self.core.lens)
    }

    /// The nominal anamorphic squeeze of the lens: lens.squeeze when the rig states it, else the squeeze of its prescription without focus travel (lens.focus.squeeze), 1 for a lens whose two sections agree.
    pub fn nominal_squeeze(&self) -> f64 {
        lensed_core::sensor::nominal_squeeze(&self.core.lens)
    }

    /// The sensor width in millimeters that sees what a spherical camera of a horizontal aperture and a focal length sees through the lens; `physical` is the fit "physical".
    pub fn camera_sensor_width(&self, aperture_mm: f64, focal_mm: f64, physical: bool) -> f64 {
        lensed_core::sensor::camera_sensor_width(aperture_mm, focal_mm, &self.core.lens, if physical { "physical" } else { "camera" })
    }

    /// The index of each medium at a wavelength in nanometers.
    pub fn media(&self, lambda_nm: f64) -> Result<Vec<f64>, JsError> {
        self.core.media(lambda_nm).map_err(thrown)
    }

    /// Sets the path trace_one follows.
    pub fn set_path(&self, path: &[i32]) -> Result<(), JsError> {
        self.core.set_path(path).map_err(thrown)
    }

    /// Sets the sequence trace_one follows, three numbers per encounter.
    pub fn set_sequence(&self, sequence: &[i32]) {
        self.core.set_sequence(sequence);
    }

    /// Sets the media trace_one uses in place of those of each ray's wavelength; an empty list goes back to the ray's own.
    pub fn set_media(&self, media: &[f64]) {
        self.core.set_media(media);
    }

    /// Traces one ray along the current sequence and writes its 13 numbers to the scratch block.
    #[allow(clippy::too_many_arguments)]
    pub fn trace_one(
        &self,
        ox: f64,
        oy: f64,
        oz: f64,
        dx: f64,
        dy: f64,
        dz: f64,
        lambda_nm: f64,
        flags: u32,
        tilt_axial: f64,
        tilt_around: f64,
    ) -> Result<(), JsError> {
        trace::put(&self.core.trace_one([ox, oy, oz], [dx, dy, dz], lambda_nm, flags, tilt_axial, tilt_around).map_err(thrown)?);
        Ok(())
    }

    /// Traces a ray through surfaces from..to-1 with no clipping, with the media set by set_media; writes its point and direction and returns true, or returns false when it misses.
    #[allow(clippy::too_many_arguments)]
    pub fn trace_forward(&self, px: f64, py: f64, pz: f64, dx: f64, dy: f64, dz: f64, from: u32, to: u32) -> Result<bool, JsError> {
        match self.core.trace_forward([px, py, pz], [dx, dy, dz], from as usize, to as usize).map_err(thrown)? {
            Some(v) => {
                trace::put(&v);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Traces a ray backward through surfaces hi down to lo with no clipping, with the media set by set_media; writes its point and direction and returns true, or returns false when it misses.
    #[allow(clippy::too_many_arguments)]
    pub fn trace_backward(&self, px: f64, py: f64, pz: f64, dx: f64, dy: f64, dz: f64, hi: i32, lo: i32) -> Result<bool, JsError> {
        match self.core.trace_backward([px, py, pz], [dx, dy, dz], hi, lo).map_err(thrown)? {
            Some(v) => {
                trace::put(&v);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Every ghost of the lens as a JSON array of {id, reflectAt}, {id, wallAt}, or {id, wallAt, order} (enumerateGhosts in core/ghosts.js).
    pub fn enumerate_ghosts(&self, max_reflections: u32) -> String {
        let list: Vec<serde_json::Value> = lensed_core::ghosts::enumerate_ghosts(&self.core.lens, max_reflections)
            .iter()
            .map(|g| {
                let mut v = ghosts::path_value(&g.path());
                v["id"] = serde_json::Value::String(g.id.clone());
                v
            })
            .collect();
        serde_json::Value::Array(list).to_string()
    }

    /// The path of a ghost id, as JSON text (ghostPath in core/ghosts.js).
    pub fn ghost_path(&self, id: &str) -> Result<String, JsError> {
        lensed_core::ghosts::ghost_path(id, Some(&self.core.lens)).map(|p| ghosts::path_value(&p).to_string()).map_err(|e| JsError::new(&e))
    }

    /// The edge blur of a ghost's iris image in stop UV units (ghostIrisBlur in core/ghosts.js).
    pub fn ghost_iris_blur(&self, path: &[i32], lambda_nm: f64) -> Result<f64, JsError> {
        lensed_core::ghosts::ghost_iris_blur(&self.core.lens, crate::handle::decode_path(path).as_ref(), lambda_nm).map_err(|e| thrown(e.to_string()))
    }

    /// The encounters of a path, three numbers each: the surface index, 1 for a reflection plus 2 for an arrival toward +z, and the groove order.
    pub fn sequence(&self, path: &[i32]) -> Result<Vec<i32>, JsError> {
        self.core.sequence(path).map_err(thrown)
    }

    /// Traces rays along one path: 7 numbers per ray in, 13 numbers per ray out.
    #[allow(clippy::too_many_arguments)]
    pub fn trace_rays(
        &self,
        rays: &[f64],
        path: &[i32],
        sequence: &[i32],
        media: &[f64],
        flags: u32,
        tilt_axial: f64,
        tilt_around: f64,
    ) -> Result<Vec<f64>, JsError> {
        self.core.trace_rays(rays, path, sequence, media, flags, tilt_axial, tilt_around).map_err(thrown)
    }
}
