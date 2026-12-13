//! A lens held in the module, so a caller that traces many rays through one lens sends the lens once.
//! core/handles.js makes one handle per lens object and keeps it for as long as the object lives.

use std::cell::RefCell;

use lensed_core::lens::{ActiveRect, HoodAperture, IrCut, IrisFace, Lens, SensorPlane};
use lensed_core::sensor::paraxial_trace;
use lensed_core::trace::{encounter_sequence, medium_indices, trace_sequence_with, Encounter, GhostPath};
use serde_json::Value;

/// Numbers per ray given to trace_rays: origin x, y, z, direction x, y, z, and the wavelength in nanometers.
pub const RAY_STRIDE: usize = 7;

/// Numbers per ray returned by trace_rays: alive (1 or 0), position x, y, z, direction x, y, z, throughput, stop u, stop v (NaN when the ray never crossed the stop), stop throughput, rim (-1 when the ray did not die at a rim), and rim throughput.
pub const RESULT_STRIDE: usize = 13;

/// trace_rays flag: skip the Fresnel factors (options.geometryOnly of traceRay in core/trace.js).
pub const FLAG_GEOMETRY_ONLY: u32 = 1;
/// trace_rays flag: tilt the normal of a wall by the slope pair given (options.wallTilt).
pub const FLAG_WALL_TILT: u32 = 2;
/// trace_rays flag: tilt the normal of a wall by its waviness field at each hit (options.wallFacets).
pub const FLAG_WALL_FACETS: u32 = 4;

/// Path code of a path of [j, i] reflection pairs: the code, then the pairs.
pub const PATH_REFLECTIONS: i32 = 0;
/// Path code of a wall path: the code, the wall's index, and its groove order.
pub const PATH_WALL: i32 = 1;

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn need(v: &Value, key: &str, of: &str) -> Result<f64, String> {
    num(v.get(key)).ok_or_else(|| format!("lens: {of}.{key} must be a number"))
}

/// The sensor plane of a JavaScript lens (`lens.sensorPlane` of normalizeRig in core/rig.js): {z, reflectance, irCut, activeArea}.
/// A plane without irCut has the filter off, as irCutReflectance in core/trace.js reads it.
fn sensor_plane(v: &Value) -> Result<SensorPlane, String> {
    let ir = v.get("irCut").filter(|x| x.is_object());
    let ir_cut = match ir {
        Some(ir) if ir.get("enabled").and_then(Value::as_bool).unwrap_or(false) => IrCut {
            enabled: true,
            edge_nm: need(ir, "edgeNm", "sensorPlane.irCut")?,
            width_nm: need(ir, "widthNm", "sensorPlane.irCut")?,
            reflectance: need(ir, "reflectance", "sensorPlane.irCut")?,
            extra: Default::default(),
        },
        _ => IrCut { enabled: false, ..IrCut::default() },
    };
    let active_area = match v.get("activeArea").filter(|x| x.is_object()) {
        Some(a) => Some(ActiveRect {
            half_width: need(a, "halfWidth", "sensorPlane.activeArea")?,
            half_height: need(a, "halfHeight", "sensorPlane.activeArea")?,
            x: need(a, "x", "sensorPlane.activeArea")?,
            y: need(a, "y", "sensorPlane.activeArea")?,
        }),
        None => None,
    };
    Ok(SensorPlane { z: need(v, "z", "sensorPlane")?, reflectance: need(v, "reflectance", "sensorPlane")?, ir_cut, active_area })
}

/// Builds a lens from the JSON core/handles.js sends: {lens, sensorPlane, irisFace, hoodAperture}.
/// `lens` holds the enumerable fields of a JavaScript lens (surfaces with vertexZ, walls, and the rest), and the other three are the parts normalizeRig attaches to it, null when the lens has none.
pub fn lens_from_json(text: &str) -> Result<Lens, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("lens: invalid JSON: {e}"))?;
    let given = v.get("lens").cloned().unwrap_or(Value::Null);
    let mut lens: Lens = match serde_json::from_value(given.clone()) {
        Ok(lens) => lens,
        // A hand made lens may leave out fields the schema requires; its surfaces are then read one by one, a missing field as the JavaScript reads it.
        Err(strict) => {
            let surfaces = given.get("surfaces").and_then(Value::as_array).ok_or_else(|| format!("lens: {strict}"))?;
            let mut lens = Lens::new(surfaces.iter().map(crate::surface::surface_from_value).collect());
            if let Some(walls) = given.get("walls").filter(|w| w.is_array()) {
                lens.walls = Some(serde_json::from_value(walls.clone()).map_err(|e| format!("lens.walls: {e}"))?);
            }
            if let Some(Value::Object(map)) = given.get("barrel").map(|b| serde_json::json!({ "barrel": b })) {
                lens.extra = map;
            }
            lens
        }
    };
    if let Some(p) = v.get("sensorPlane").filter(|x| x.is_object()) {
        lens.sensor_plane = Some(sensor_plane(p)?);
    }
    if let Some(f) = v.get("irisFace").filter(|x| x.is_object()) {
        lens.iris_face = Some(IrisFace {
            reflectance: need(f, "reflectance", "irisFace")?,
            barrel_radius: need(f, "barrelRadius", "irisFace")?,
            blades: need(f, "blades", "irisFace")? as u32,
            rotation: need(f, "rotation", "irisFace")?,
            roundness: need(f, "roundness", "irisFace")?,
            scale: need(f, "scale", "irisFace")?,
        });
    }
    if let Some(h) = v.get("hoodAperture").filter(|x| x.is_object()) {
        lens.hood_aperture = Some(HoodAperture {
            z: need(h, "z", "hoodAperture")?,
            radius: need(h, "radius", "hoodAperture")?,
            pupil_z: need(h, "pupilZ", "hoodAperture")?,
            pupil_radius: need(h, "pupilRadius", "hoodAperture")?,
        });
    }
    Ok(lens)
}

/// A lens with the media of the wavelength it was last traced at.
pub struct LensCore {
    pub lens: Lens,
    media: RefCell<Option<(u64, Vec<f64>)>>,
    /// The sequence trace_one follows, set by set_path or set_sequence; the direct path at first.
    current_sequence: RefCell<Vec<Encounter>>,
    /// The media trace_one uses in place of those of each ray's wavelength, when set.
    current_media: RefCell<Option<Vec<f64>>>,
}

/// Reads a path as core/handles.js encodes it: empty for the direct path, [PATH_REFLECTIONS, j, i, ...], or [PATH_WALL, n, order].
/// A negative index becomes one no lens has, so encounter_sequence rejects it with its own message.
pub fn decode_path(code: &[i32]) -> Option<GhostPath> {
    let index = |v: i32| usize::try_from(v).unwrap_or(usize::MAX);
    match code.first() {
        None => None,
        Some(&PATH_WALL) => Some(GhostPath::wall_order(index(code.get(1).copied().unwrap_or(-1)), code.get(2).copied().unwrap_or(0))),
        Some(_) => Some(GhostPath::reflections(code[1..].iter().map(|&v| index(v)).collect())),
    }
}

/// Reads a sequence as core/handles.js encodes it: per encounter the surface index, 1 for a reflection plus 2 for an arrival toward +z, and the groove order.
pub fn decode_sequence(code: &[i32]) -> Vec<Encounter> {
    code.as_chunks::<3>()
        .0
        .iter()
        .map(|c| Encounter { surface: usize::try_from(c[0]).unwrap_or(usize::MAX), reflect: c[1] & 1 != 0, forward: c[1] & 2 != 0, order: c[2] })
        .collect()
}

impl LensCore {
    pub fn new(lens: Lens) -> Self {
        let direct = encounter_sequence(&lens, None).unwrap_or_default();
        LensCore { lens, media: RefCell::new(None), current_sequence: RefCell::new(direct), current_media: RefCell::new(None) }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        lens_from_json(text).map(LensCore::new)
    }

    /// The index of each medium at a wavelength (mediumIndices in core/trace.js), kept for the next call at the same wavelength.
    pub fn media(&self, lambda_nm: f64) -> Result<Vec<f64>, String> {
        let key = lambda_nm.to_bits();
        if let Some((k, m)) = self.media.borrow().as_ref() {
            if *k == key {
                return Ok(m.clone());
            }
        }
        let m = medium_indices(&self.lens, lambda_nm).map_err(|e| e.to_string())?;
        *self.media.borrow_mut() = Some((key, m.clone()));
        Ok(m)
    }

    /// The paraxial values of the lens at a wavelength, in the order of the fields of `Paraxial` (paraxialTrace in core/sensor.js).
    pub fn paraxial(&self, lambda_nm: f64) -> Result<Vec<f64>, String> {
        let p = paraxial_trace(&self.lens, lambda_nm).map_err(|e| e.to_string())?;
        Ok(vec![
            p.efl,
            p.efl_x,
            p.efl_y,
            p.bfl,
            p.entrance_pupil_z,
            p.entrance_pupil_radius,
            p.exit_pupil_z,
            p.exit_pupil_radius,
            p.back_focus_z,
            p.stop_z,
            p.bfl_x,
            p.back_focus_z_x,
            p.entrance_pupil_z_x,
            p.entrance_pupil_radius_x,
        ])
    }

    /// The opening of a hood on this lens (hoodAperture in core/rig.js): z, radius, entrance pupil z, and entrance pupil radius at the f-number, for a sensor of a width and a height in millimeters and the hood section as JSON text.
    pub fn hood_aperture(&self, sensor_width: f64, sensor_height: f64, hood_json: &str, f_number: f64) -> Result<Vec<f64>, String> {
        let hood: Value = serde_json::from_str(hood_json).map_err(|e| format!("lens.hood: invalid JSON: {e}"))?;
        let h = lensed_core::rig::hood_aperture(&self.lens, sensor_width, sensor_height, &hood, f_number).map_err(|e| e.to_string())?;
        Ok(vec![h.z, h.radius, h.pupil_z, h.pupil_radius])
    }

    /// The share of an emitter's light the hood of this lens lets through, for the direction toward the source (hoodPassFraction in core/rig.js).
    pub fn hood_pass_fraction(&self, dir: [f64; 3]) -> f64 {
        self.lens.hood_pass_fraction(&dir)
    }

    /// The sensor z where the paraxial image of an axial object at `distance_mm` forms (focusZ in core/sensor.js); the distance must be above 0.
    pub fn focus_z(&self, distance_mm: f64, lambda_nm: f64) -> Result<f64, String> {
        // The negated comparison refuses NaN as well.
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(distance_mm > 0.0) {
            return Err("focusZ: distanceMm must be positive".into());
        }
        if self.lens.surfaces.is_empty() {
            return Err("focusZ: lens has no surfaces".into());
        }
        lensed_core::sensor::focus_z(&self.lens, distance_mm, lambda_nm).map_err(|e| e.to_string())
    }

    /// The sensor z of least RMS spot radius for an axial object at `distance_mm`, the stop wide open (bestFocusZ in core/sensor.js); the distance must be above 0.
    pub fn best_focus_z(&self, distance_mm: f64, lambda_nm: f64) -> Result<f64, String> {
        // The negated comparison refuses NaN as well.
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(distance_mm > 0.0) {
            return Err("bestFocusZ: distanceMm must be positive".into());
        }
        lensed_core::sensor::best_focus_z(&self.lens, distance_mm, lambda_nm, None)
    }

    /// Sets the path trace_one follows (decode_path).
    pub fn set_path(&self, path: &[i32]) -> Result<(), String> {
        *self.current_sequence.borrow_mut() = encounter_sequence(&self.lens, decode_path(path).as_ref()).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Sets the sequence trace_one follows (decode_sequence).
    pub fn set_sequence(&self, sequence: &[i32]) {
        *self.current_sequence.borrow_mut() = decode_sequence(sequence);
    }

    /// Sets the media trace_one uses in place of those of each ray's wavelength; an empty list goes back to the ray's own.
    pub fn set_media(&self, media: &[f64]) {
        *self.current_media.borrow_mut() = if media.is_empty() { None } else { Some(media.to_vec()) };
    }

    /// Traces one ray along the current sequence and returns the RESULT_STRIDE numbers of trace_rays (traceRay in core/trace.js).
    #[allow(clippy::too_many_arguments)]
    pub fn trace_one(
        &self,
        origin: [f64; 3],
        dir: [f64; 3],
        lambda_nm: f64,
        flags: u32,
        tilt_axial: f64,
        tilt_around: f64,
    ) -> Result<[f64; RESULT_STRIDE], String> {
        let seq = self.current_sequence.borrow();
        let given = self.current_media.borrow();
        let own;
        let n: &[f64] = match given.as_ref() {
            Some(m) => m,
            None => {
                own = self.media(lambda_nm)?;
                &own
            }
        };
        // A sequence that names a surface the media do not reach cannot be traced.
        if seq.iter().any(|e| e.surface < self.lens.surfaces.len() && e.surface + 1 >= n.len()) {
            return Err("traceRay: media must hold one index per surface and one more".into());
        }
        let tilt = if flags & FLAG_WALL_TILT != 0 { [tilt_axial, tilt_around] } else { [0.0, 0.0] };
        let r = trace_sequence_with(&self.lens, &origin, &dir, lambda_nm, n, &seq, flags & FLAG_GEOMETRY_ONLY == 0, tilt, flags & FLAG_WALL_FACETS != 0);
        let uv = r.stop_uv.unwrap_or([f64::NAN, f64::NAN]);
        Ok([
            if r.alive { 1.0 } else { 0.0 },
            r.pos[0],
            r.pos[1],
            r.pos[2],
            r.dir[0],
            r.dir[1],
            r.dir[2],
            r.throughput,
            uv[0],
            uv[1],
            r.stop_throughput,
            f64::from(r.rim),
            r.rim_throughput,
        ])
    }

    /// Traces a ray through surfaces from..to-1 with no clipping at the semi diameters (traceForward in core/stmap.js), with the media set by set_media, and returns its point and direction, or None when it misses a surface or is totally internally reflected.
    pub fn trace_forward(&self, p: [f64; 3], d: [f64; 3], from: usize, to: usize) -> Result<Option<[f64; 6]>, String> {
        let media = self.current_media.borrow();
        let n = media.as_ref().ok_or("traceForward: no media set")?;
        if to > self.lens.surfaces.len() || (to > from && n.len() < to + 1) {
            return Err("traceForward: the surfaces and the media do not reach surface to - 1".into());
        }
        Ok(lensed_pack::stmap::trace_forward(&self.lens, n, p, d, from, to).map(|r| [r.p[0], r.p[1], r.p[2], r.d[0], r.d[1], r.d[2]]))
    }

    /// Traces a ray backward through surfaces hi down to lo with no clipping (traceBackward in core/stmap.js), with the media set by set_media; a range with hi below lo returns the ray as given.
    pub fn trace_backward(&self, p: [f64; 3], d: [f64; 3], hi: i32, lo: i32) -> Result<Option<[f64; 6]>, String> {
        if hi < lo {
            return Ok(Some([p[0], p[1], p[2], d[0], d[1], d[2]]));
        }
        let media = self.current_media.borrow();
        let n = media.as_ref().ok_or("traceBackward: no media set")?;
        if lo < 0 || hi as usize >= self.lens.surfaces.len() || n.len() < hi as usize + 2 {
            return Err("traceBackward: the surfaces and the media do not reach surface hi".into());
        }
        Ok(lensed_pack::stmap::trace_backward(&self.lens, n, p, d, hi as usize, lo as usize).map(|r| [r.p[0], r.p[1], r.p[2], r.d[0], r.d[1], r.d[2]]))
    }

    /// The encounters of a path as decode_sequence reads them (encounterSequence in core/trace.js).
    pub fn sequence(&self, path: &[i32]) -> Result<Vec<i32>, String> {
        let seq = encounter_sequence(&self.lens, decode_path(path).as_ref()).map_err(|e| e.to_string())?;
        Ok(seq.iter().flat_map(|e| [e.surface as i32, i32::from(e.reflect) | (i32::from(e.forward) << 1), e.order]).collect())
    }

    /// Traces rays through the lens along one path (traceRay in core/trace.js, once per ray).
    /// `rays` holds RAY_STRIDE numbers per ray and the result RESULT_STRIDE numbers per ray.
    /// `path` is as decode_path reads it; a non empty `sequence` (decode_sequence) is used in its place, and a non empty `media` in place of the media of each ray's wavelength.
    // Each argument is an input of the trace.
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
    ) -> Result<Vec<f64>, String> {
        if !rays.len().is_multiple_of(RAY_STRIDE) {
            return Err(format!("trace_rays: rays must hold {RAY_STRIDE} numbers per ray"));
        }
        let seq = if sequence.is_empty() {
            encounter_sequence(&self.lens, decode_path(path).as_ref()).map_err(|e| e.to_string())?
        } else {
            decode_sequence(sequence)
        };
        let fresnel_on = flags & FLAG_GEOMETRY_ONLY == 0;
        let tilt = if flags & FLAG_WALL_TILT != 0 { [tilt_axial, tilt_around] } else { [0.0, 0.0] };
        let facets = flags & FLAG_WALL_FACETS != 0;
        let mut out = Vec::with_capacity(rays.len() / RAY_STRIDE * RESULT_STRIDE);
        let mut own: Vec<f64> = vec![];
        let mut own_lambda = f64::NAN;
        for ray in rays.as_chunks::<RAY_STRIDE>().0.iter() {
            let lambda = ray[6];
            let n: &[f64] = if media.is_empty() {
                if lambda.to_bits() != own_lambda.to_bits() {
                    own = self.media(lambda)?;
                    own_lambda = lambda;
                }
                &own
            } else {
                media
            };
            let r = trace_sequence_with(&self.lens, &[ray[0], ray[1], ray[2]], &[ray[3], ray[4], ray[5]], lambda, n, &seq, fresnel_on, tilt, facets);
            let uv = r.stop_uv.unwrap_or([f64::NAN, f64::NAN]);
            out.extend_from_slice(&[
                if r.alive { 1.0 } else { 0.0 },
                r.pos[0],
                r.pos[1],
                r.pos[2],
                r.dir[0],
                r.dir[1],
                r.dir[2],
                r.throughput,
                uv[0],
                uv[1],
                r.stop_throughput,
                f64::from(r.rim),
                r.rim_throughput,
            ]);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lensed_core::rig::Rig;
    use lensed_core::trace::{trace_ray, TraceOptions};

    const DGAUSS: &str = include_str!("../../../lenses/dgauss.50mm.json");

    // The JSON core/handles.js would send for a normalized rig's lens.
    fn handle_json(rig: &Rig) -> String {
        let plane = rig.lens.sensor_plane.as_ref().unwrap();
        serde_json::json!({
            "lens": serde_json::to_value(&rig.lens).unwrap(),
            "sensorPlane": { "z": plane.z, "reflectance": plane.reflectance, "irCut": { "enabled": plane.ir_cut.enabled, "edgeNm": plane.ir_cut.edge_nm, "widthNm": plane.ir_cut.width_nm, "reflectance": plane.ir_cut.reflectance }, "activeArea": null },
            "irisFace": null,
            "hoodAperture": null,
        })
        .to_string()
    }

    #[test]
    fn a_lens_from_json_is_the_lens_of_the_rig() {
        let rig = Rig::from_json(DGAUSS).unwrap();
        let core = LensCore::from_json(&handle_json(&rig)).unwrap();
        assert_eq!(core.lens, rig.lens);
    }

    #[test]
    fn trace_rays_gives_trace_ray_per_ray() {
        let rig = Rig::from_json(DGAUSS).unwrap();
        let core = LensCore::new(rig.lens.clone());
        let rays = [0.0, 3.0, -50.0, 0.0, 0.05, 1.0, 550.0, 1.0, -2.0, -50.0, 0.02, 0.0, 1.0, 450.0, 0.0, 400.0, -50.0, 0.0, 0.0, 1.0, 550.0];
        for (code, path) in [(vec![], None), (vec![PATH_REFLECTIONS, 4, 1], Some(GhostPath::reflections(vec![4, 1])))] {
            let out = core.trace_rays(&rays, &code, &[], &[], 0, 0.0, 0.0).unwrap();
            assert_eq!(out.len(), 3 * RESULT_STRIDE);
            for (i, ray) in rays.as_chunks::<RAY_STRIDE>().0.iter().enumerate() {
                let r = trace_ray(&rig.lens, &[ray[0], ray[1], ray[2]], &[ray[3], ray[4], ray[5]], ray[6], path.as_ref(), TraceOptions::default()).unwrap();
                let got = &out[i * RESULT_STRIDE..(i + 1) * RESULT_STRIDE];
                assert_eq!(got[0] != 0.0, r.alive);
                assert_eq!([got[1], got[2], got[3]], r.pos);
                assert_eq!(got[7], r.throughput);
                assert_eq!(got[8].is_nan(), r.stop_uv.is_none());
                assert_eq!(got[11], f64::from(r.rim));
            }
            // The sequence given in place of the path gives the same rays.
            let seq = core.sequence(&code).unwrap();
            let again = core.trace_rays(&rays, &[], &seq, &[], 0, 0.0, 0.0).unwrap();
            assert_eq!(out.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), again.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
        }
    }

    #[test]
    fn an_invalid_path_gives_the_message_of_the_core() {
        let rig = Rig::from_json(DGAUSS).unwrap();
        let core = LensCore::new(rig.lens);
        let err = core.trace_rays(&[0.0; 7], &[PATH_REFLECTIONS, 1, 4], &[], &[], 0, 0.0, 0.0).unwrap_err();
        assert!(err.starts_with("encounterSequence: reflectAt pairs must be [j, i]"), "{err}");
    }
}
