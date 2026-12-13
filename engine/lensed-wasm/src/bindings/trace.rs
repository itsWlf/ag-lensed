//! The calls of core/trace.js.
//! A call that returns several numbers writes them to the scratch block, which core/wasm.js reads through a view of the module's memory.
//! A surface and a coating are kept in the module as handles, which core/trace.js makes once per JavaScript object.

use std::cell::UnsafeCell;

use lensed_core::coatings::Coating;
use lensed_core::lens::{ActiveRect, IrCut, SensorPlane, Surface};
use lensed_core::trace;
use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::surface::{coating_from_value, surface_from_value, wall_of};

/// Numbers the scratch block holds.
const SCRATCH_LEN: usize = 32;

struct Scratch(UnsafeCell<[f64; SCRATCH_LEN]>);
// The module runs on one thread.
unsafe impl Sync for Scratch {}
static SCRATCH: Scratch = Scratch(UnsafeCell::new([0.0; SCRATCH_LEN]));

/// Writes numbers to the start of the scratch block.
pub(crate) fn put(values: &[f64]) {
    // One thread, and no reference to the block outlives this call.
    unsafe { (&mut *SCRATCH.0.get())[..values.len()].copy_from_slice(values) }
}

/// The address of the scratch block in the module's memory.
#[wasm_bindgen]
pub fn scratch_ptr() -> usize {
    SCRATCH.0.get() as usize
}

/// The count of numbers the scratch block holds.
#[wasm_bindgen]
pub fn scratch_len() -> usize {
    SCRATCH_LEN
}

/// The module's memory.
#[wasm_bindgen]
pub fn wasm_memory() -> JsValue {
    wasm_bindgen::memory()
}

/// The constants core/trace.js exports, as JSON text, for the test that compares the two.
#[wasm_bindgen]
pub fn trace_constants() -> String {
    json!({
        "ASPHERE_TOLERANCE_MM": trace::ASPHERE_TOLERANCE_MM,
        "ASPHERE_MAX_ITERATIONS": trace::ASPHERE_MAX_ITERATIONS,
        "ASPHERE_MAX_COEFFICIENTS": trace::ASPHERE_MAX_COEFFICIENTS,
        "ASPHERE_MAX_ODD_COEFFICIENTS": trace::ASPHERE_MAX_ODD_COEFFICIENTS,
    })
    .to_string()
}

fn plane(reflectance: f64, ir_enabled: bool, ir_reflectance: f64, edge_nm: f64, width_nm: f64) -> SensorPlane {
    SensorPlane {
        z: 0.0,
        reflectance,
        ir_cut: IrCut { enabled: ir_enabled, edge_nm, width_nm, reflectance: ir_reflectance, extra: Default::default() },
        active_area: None::<ActiveRect>,
    }
}

/// The reflectance of an enabled IR cut filter at a wavelength in nanometers.
#[wasm_bindgen]
pub fn trace_ir_cut_reflectance(ir_reflectance: f64, edge_nm: f64, width_nm: f64, lambda_nm: f64) -> f64 {
    trace::ir_cut_reflectance(&plane(0.0, true, ir_reflectance, edge_nm, width_nm), lambda_nm)
}

/// The reflectance of a sensor plane at a wavelength in nanometers, with its IR cut filter on or off.
#[wasm_bindgen]
pub fn trace_sensor_reflectance(reflectance: f64, ir_enabled: bool, ir_reflectance: f64, edge_nm: f64, width_nm: f64, lambda_nm: f64) -> f64 {
    trace::sensor_reflectance(&plane(reflectance, ir_enabled, ir_reflectance, edge_nm, width_nm), lambda_nm)
}

/// Writes Rs and Rp of a wall of a normal incidence reflectance and an rms roughness at an incidence cosine and a wavelength.
#[wasm_bindgen]
pub fn trace_wall_reflectance_sp(reflectance: f64, roughness_nm: f64, cos_i: f64, lambda_nm: f64) {
    let (rs, rp) = trace::wall_reflectance_sp(&wall_of(1.0, 0.0, 1.0, reflectance, roughness_nm), cos_i, lambda_nm);
    put(&[rs, rp]);
}

/// The ray parameter at which a ray from inside a coaxial cylinder of radius r leaves it, or -1.
#[wasm_bindgen]
pub fn trace_intersect_wall(r: f64, ox: f64, oy: f64, oz: f64, dx: f64, dy: f64, dz: f64) -> f64 {
    trace::intersect_wall(r, &[ox, oy, oz], &[dx, dy, dz])
}

/// The largest radius over the wall radius on the leg from a to b inside the wall's z range, or 0.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn trace_wall_leg_ratio(
    radius_mm: f64,
    z_start_mm: f64,
    z_end_mm: f64,
    ax: f64,
    ay: f64,
    az: f64,
    bx: f64,
    by: f64,
    bz: f64,
    skip_a: bool,
    skip_b: bool,
) -> f64 {
    trace::wall_leg_ratio(&wall_of(radius_mm, z_start_mm, z_end_mm, 0.0, 0.0), &[ax, ay, az], &[bx, by, bz], skip_a, skip_b)
}

/// Writes the refracted direction and returns true, or returns false on total internal reflection.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn trace_refract(dx: f64, dy: f64, dz: f64, nx: f64, ny: f64, nz: f64, n1: f64, n2: f64) -> bool {
    match trace::refract(&[dx, dy, dz], &[nx, ny, nz], n1, n2) {
        Some(v) => {
            put(&v);
            true
        }
        None => false,
    }
}

/// Writes the reflected direction.
#[wasm_bindgen]
pub fn trace_reflect(dx: f64, dy: f64, dz: f64, nx: f64, ny: f64, nz: f64) {
    put(&trace::reflect(&[dx, dy, dz], &[nx, ny, nz]));
}

/// Writes the point where a ray crosses the plane z and returns true, or returns false when it never does.
#[wasm_bindgen]
pub fn trace_propagate_to_z(px: f64, py: f64, pz: f64, dx: f64, dy: f64, dz: f64, z: f64) -> bool {
    match trace::propagate_to_z(&[px, py, pz], &[dx, dy, dz], z) {
        Some(v) => {
            put(&v);
            true
        }
        None => false,
    }
}

/// Writes Rs and Rp of an uncoated interface.
#[wasm_bindgen]
pub fn trace_fresnel_sp_bare(n1: f64, n2: f64, cos_i: f64, lambda_nm: f64, from_outer: bool) {
    let (rs, rp) = trace::fresnel_sp(n1, n2, cos_i, &Coating::None, lambda_nm, from_outer);
    put(&[rs, rp]);
}

/// A surface kept in the module (core/trace.js makes one per surface object).
#[wasm_bindgen]
pub struct SurfaceHandle {
    surface: Surface,
}

#[wasm_bindgen]
impl SurfaceHandle {
    /// Builds the surface from a JavaScript surface as JSON text.
    #[wasm_bindgen(constructor)]
    pub fn new(json: &str) -> SurfaceHandle {
        SurfaceHandle { surface: surface_from_value(&serde_json::from_str(json).unwrap_or(serde_json::Value::Null)) }
    }

    /// The scale of the squared height the asphere polynomial is evaluated in.
    pub fn rho_scale(&self) -> f64 {
        trace::asphere_rho_scale(&self.surface)
    }

    /// The even asphere coefficients in the scaled height.
    pub fn terms(&self) -> Vec<f64> {
        trace::asphere_terms(&self.surface).to_vec()
    }

    /// The odd asphere coefficients in the scaled height.
    pub fn odd_terms(&self) -> Vec<f64> {
        trace::asphere_odd_terms(&self.surface).to_vec()
    }

    /// The A2 coefficient in the scaled height.
    pub fn a2_term(&self) -> f64 {
        trace::asphere_a2_term(&self.surface)
    }

    /// Writes the sag and its slope in the squared height rho and returns true, or returns false outside the conic.
    pub fn asphere_sag(&self, rho: f64) -> bool {
        match trace::asphere_sag(&self.surface, rho) {
            Some(s) => {
                put(&[s.sag, s.slope]);
                true
            }
            None => false,
        }
    }

    /// Writes cx, cy, kx, ky, cos(axis), sin(axis) of a biconic.
    pub fn biconic_params(&self) {
        let p = trace::biconic_params(&self.surface);
        put(&[p.cx, p.cy, p.kx, p.ky, p.ca, p.sa]);
    }

    /// Writes the sag of a biconic and its gradient at x, y and returns true, or returns false outside the surface.
    pub fn biconic_sag(&self, x: f64, y: f64) -> bool {
        match trace::biconic_sag(&self.surface, x, y) {
            Some(s) => {
                put(&[s.sag, s.gx, s.gy]);
                true
            }
            None => false,
        }
    }

    /// The z of the surface at x, y.
    pub fn sag_z(&self, x: f64, y: f64) -> f64 {
        trace::surface_sag_z(&self.surface, x, y)
    }

    /// The ray parameter at which a ray meets the surface, or -1.
    pub fn intersect(&self, ox: f64, oy: f64, oz: f64, dx: f64, dy: f64, dz: f64) -> f64 {
        trace::intersect_surface(&self.surface, &[ox, oy, oz], &[dx, dy, dz])
    }

    /// Writes the unit normal of the surface at a point on it.
    pub fn normal(&self, x: f64, y: f64, z: f64) {
        put(&trace::surface_normal(&self.surface, &[x, y, z]));
    }

    /// Whether a ray traveling toward +z (forward) or -z arrives at the surface from its outer side.
    pub fn arrives_from_outer(&self, forward: bool) -> bool {
        trace::arrives_from_outer(&self.surface, forward)
    }
}

/// A coating kept in the module (core/trace.js makes one per coating object).
#[wasm_bindgen]
pub struct CoatingHandle {
    coating: Coating,
}

#[wasm_bindgen]
impl CoatingHandle {
    /// Builds the coating from a `surface.coating` value as JSON text.
    #[wasm_bindgen(constructor)]
    pub fn new(json: &str) -> CoatingHandle {
        CoatingHandle { coating: coating_from_value(serde_json::from_str::<serde_json::Value>(json).ok().as_ref()) }
    }

    /// Writes Rs and Rp of the coated interface.
    pub fn fresnel_sp(&self, n1: f64, n2: f64, cos_i: f64, lambda_nm: f64, from_outer: bool) {
        let (rs, rp) = trace::fresnel_sp(n1, n2, cos_i, &self.coating, lambda_nm, from_outer);
        put(&[rs, rp]);
    }

    /// Writes Rs and Rp of the stack's characteristic matrix; a coating that is not a stack has no layers.
    #[allow(clippy::too_many_arguments)]
    pub fn stack_sp(&self, n1: f64, n2: f64, ci: f64, ct: f64, sin2_i: f64, lambda_nm: f64, from_outer: bool) {
        let layers = match &self.coating {
            Coating::Stack { layers, .. } => layers.as_slice(),
            _ => &[],
        };
        let (rs, rp) = trace::stack_reflectance_sp(n1, n2, ci, ct, sin2_i, layers, lambda_nm, from_outer);
        put(&[rs, rp]);
    }
}
