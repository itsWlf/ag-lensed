//! Paraxial optics of a lens, focus, and the sensor to pixel mapping (core/sensor.js).

use serde::{Deserialize, Serialize};

use crate::glass::GlassError;
use crate::lens::{Lens, Surface, SurfaceType};
use crate::rig::Rig;
use crate::trace::medium_indices;

/// Object distances at or beyond this many millimeters are treated as infinity by focus_z.
pub const INFINITE_DISTANCE_MM: f64 = 1e15;

/// Wavelength of the d line, at which lens_squeeze measures the squeeze.
pub const SQUEEZE_LAMBDA_NM: f64 = 587.56;

/// Section of the paraxial recursion: the y z plane or the x z plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    X,
    Y,
}

/// Vertex curvature of a surface in one section (Euler's theorem for normal curvature for cylinders and biconics), curvature in core/sensor.js.
pub fn curvature(surface: &Surface, section: Section) -> f64 {
    if surface.kind == SurfaceType::Biconic {
        let cx = match surface.radius_x {
            Some(r) if r != 0.0 && !r.is_nan() => 1.0 / r,
            _ => 0.0,
        };
        let cy = match surface.radius_y {
            Some(r) if r != 0.0 && !r.is_nan() => 1.0 / r,
            _ => 0.0,
        };
        let a = surface.axis.unwrap_or(0.0);
        let c2 = a.cos() * a.cos();
        let s2 = a.sin() * a.sin();
        return if section == Section::X { cx * c2 + cy * s2 } else { cx * s2 + cy * c2 };
    }
    let r = surface.radius;
    // An asphere's A2 term adds 2 a2 to its vertex curvature, as curvature in core/sensor.js.
    if surface.kind == SurfaceType::Asphere {
        if let Some(a2) = surface.a2.filter(|&a| a != 0.0) {
            return (if r == 0.0 || r.is_nan() { 0.0 } else { 1.0 / r }) + 2.0 * a2;
        }
    }
    if r == 0.0 || r.is_nan() {
        return 0.0;
    }
    match surface.kind {
        SurfaceType::Sphere | SurfaceType::Asphere => 1.0 / r,
        SurfaceType::Cylinder => {
            let a = surface.axis.unwrap_or(0.0);
            let w = if section == Section::X { a.cos() } else { a.sin() };
            (w * w) / r
        }
        _ => 0.0,
    }
}

/// A paraxial ray: height y and reduced angle nu = n u.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParaxialRay {
    pub y: f64,
    pub nu: f64,
}

/// Paraxial y, nu recursion (Smith, Modern Optical Engineering, chapter 3) from the vertex of surface `from` through surfaces from..to-1.
/// Returns the ray at the vertex of surface to-1, after its refraction.
pub fn paraxial_segment(surfaces: &[Surface], n: &[f64], from: usize, to: usize, mut y: f64, mut nu: f64, section: Section) -> ParaxialRay {
    for k in from..to {
        nu -= y * (n[k + 1] - n[k]) * curvature(&surfaces[k], section);
        if k + 1 < to {
            y += (surfaces[k].thickness * nu) / n[k + 1];
        }
    }
    ParaxialRay { y, nu }
}

fn transfer(surfaces: &[Surface], n: &[f64], k: usize, ray: ParaxialRay) -> ParaxialRay {
    ParaxialRay { y: ray.y + (surfaces[k].thickness * ray.nu) / n[k + 1], nu: ray.nu }
}

/// Paraxial properties of a lens at one wavelength, z in the lens frame.
/// Everything is for the y z section except eflX and the fields ending in X, which are for the x z section.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paraxial {
    pub efl: f64,
    pub efl_x: f64,
    pub efl_y: f64,
    pub bfl: f64,
    pub entrance_pupil_z: f64,
    pub entrance_pupil_radius: f64,
    pub exit_pupil_z: f64,
    pub exit_pupil_radius: f64,
    pub back_focus_z: f64,
    pub stop_z: f64,
    pub bfl_x: f64,
    pub back_focus_z_x: f64,
    pub entrance_pupil_z_x: f64,
    pub entrance_pupil_radius_x: f64,
}

/// Errors of the paraxial trace.
#[derive(Debug, Clone, PartialEq)]
pub enum ParaxialError {
    Glass(GlassError),
    NoStop,
    NoSurfaces,
}

impl std::fmt::Display for ParaxialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParaxialError::Glass(e) => write!(f, "{e}"),
            ParaxialError::NoStop => f.write_str("paraxialTrace: lens has no stop"),
            ParaxialError::NoSurfaces => f.write_str("paraxialTrace: lens has no surfaces"),
        }
    }
}

impl std::error::Error for ParaxialError {}

impl From<GlassError> for ParaxialError {
    fn from(e: GlassError) -> Self {
        ParaxialError::Glass(e)
    }
}

/// Paraxial trace of a lens at a wavelength (`paraxialTrace`).
/// efl = -y1 / (n' u') for a ray entering parallel at height y1; bfl from the last vertex; the pupils are the paraxial images of the stop.
pub fn paraxial_trace(lens: &Lens, lambda_nm: f64) -> Result<Paraxial, ParaxialError> {
    let surfaces = &lens.surfaces;
    let count = surfaces.len();
    if count == 0 {
        return Err(ParaxialError::NoSurfaces);
    }
    let n = medium_indices(lens, lambda_nm)?;
    let n_image = n[count];
    let last = count - 1;
    let z_last = surfaces[last].vz();

    let marginal = paraxial_segment(surfaces, &n, 0, count, 1.0, 0.0, Section::Y);
    let efl = -1.0 / marginal.nu;
    let bfl = (-marginal.y * n_image) / marginal.nu;
    let marginal_x = paraxial_segment(surfaces, &n, 0, count, 1.0, 0.0, Section::X);
    let efl_x = -1.0 / marginal_x.nu;
    let bfl_x = (-marginal_x.y * n_image) / marginal_x.nu;

    let s = lens.stop_index().ok_or(ParaxialError::NoStop)?;
    let sd = surfaces[s].semi_diameter;
    let z_stop = surfaces[s].vz();

    let entrance = |section: Section| {
        let mut a = ParaxialRay { y: 1.0, nu: 0.0 };
        let mut b = ParaxialRay { y: 0.0, nu: n[0] };
        if s > 0 {
            a = transfer(surfaces, &n, s - 1, paraxial_segment(surfaces, &n, 0, s, a.y, a.nu, section));
            b = transfer(surfaces, &n, s - 1, paraxial_segment(surfaces, &n, 0, s, b.y, b.nu, section));
        }
        (b.y / a.y, sd / a.y.abs())
    };
    let (entrance_pupil_z, entrance_pupil_radius) = entrance(Section::Y);
    let (entrance_pupil_z_x, entrance_pupil_radius_x) = entrance(Section::X);

    let mut exit_pupil_z = z_stop;
    let mut exit_pupil_radius = sd;
    if s < last {
        let n_stop = n[s + 1];
        let c_in = transfer(surfaces, &n, s, ParaxialRay { y: 0.0, nu: n_stop });
        let c = paraxial_segment(surfaces, &n, s + 1, count, c_in.y, n_stop, Section::Y);
        let d_in = transfer(surfaces, &n, s, ParaxialRay { y: 1.0, nu: 0.0 });
        let d = paraxial_segment(surfaces, &n, s + 1, count, d_in.y, d_in.nu, Section::Y);
        let uc = c.nu / n_image;
        let ud = d.nu / n_image;
        exit_pupil_z = z_last - c.y / uc;
        exit_pupil_radius = sd * (d.y + ud * (exit_pupil_z - z_last)).abs();
    }

    Ok(Paraxial {
        efl,
        efl_x,
        efl_y: efl,
        bfl,
        entrance_pupil_z,
        entrance_pupil_radius,
        exit_pupil_z,
        exit_pupil_radius,
        back_focus_z: z_last + bfl,
        stop_z: z_stop,
        bfl_x,
        back_focus_z_x: z_last + bfl_x,
        entrance_pupil_z_x,
        entrance_pupil_radius_x,
    })
}

/// Sensor z where the paraxial image of an axial object at `distance_mm` in front of the first vertex forms, in the y z section.
/// Distances of 1e15 mm or more, and infinity, are an object at infinity; returns infinity when the image is at infinity.
/// Panics on a distance that is not positive, as the JavaScript throws.
pub fn focus_z(lens: &Lens, distance_mm: f64, lambda_nm: f64) -> Result<f64, GlassError> {
    assert!(distance_mm > 0.0, "focusZ: distanceMm must be positive");
    let surfaces = &lens.surfaces;
    let count = surfaces.len();
    let n = medium_indices(lens, lambda_nm)?;
    let z_last = surfaces[count - 1].vz();
    let at_infinity = !distance_mm.is_finite() || distance_mm >= INFINITE_DISTANCE_MM;
    let nu0 = if at_infinity { 0.0 } else { n[0] / distance_mm };
    let r = paraxial_segment(surfaces, &n, 0, count, 1.0, nu0, Section::Y);
    if r.nu == 0.0 {
        return Ok(f64::INFINITY);
    }
    Ok(z_last - (r.y * n[count]) / r.nu)
}

/// Samples per axis of the square grid over the unit disc whose cell centers inside the disc aim the rays of best_focus_z.
pub const BEST_FOCUS_GRID: usize = 32;

/// Bisection steps that find the rim of the pupil along x and along y in best_focus_z.
pub const BEST_FOCUS_RIM_STEPS: usize = 60;

/// Doublings of the first aim in the search for an aim that the lens does not pass, in best_focus_z.
pub const BEST_FOCUS_RIM_DOUBLINGS: usize = 40;

/// Sensor z of least RMS spot radius for an axial object at `distance_mm` in front of the first vertex, at a wavelength, through an iris of a scale in stop UV units (crate::iris::iris_edge_radius), or through the stop wide open without one.
/// Distances of 1e15 mm or more, and infinity, are an object at infinity.
/// The rays leave the object point (or, at infinity, a plane twice the first semi diameter in front of the first vertex, parallel to the axis) over the region the lens passes, a disc in aim space whose radius along x and along y is found by bisection on the rays along each axis.
/// Aims are the slopes of the rays (the heights at the start plane at infinity), set on the cell centers of a BEST_FOCUS_GRID square grid over the unit disc scaled to that region, so the samples move continuously with the lens and the distance.
/// Each ray carries the flux of its cell: the cell's aim area times (1 + s^2)^(-3/2) for slope s from a point (equal solid angle), equal for a parallel beam.
/// Every surface clips at its semi diameter (crate::trace::trace_ray, geometry only), the iris clips at the ray's first stop crossing, and a ray that dies is left out.
/// Behind the last surface each ray is a line, so the variance of the spot about its centroid is quadratic in z and its least is z* = -(Cov(a_x, b_x) + Cov(a_y, b_y)) / (Var(b_x) + Var(b_y)), with x = a + b z for each ray.
/// Returns an error when the axial ray does not pass, or no real image forms behind the last surface.
pub fn best_focus_z(lens: &Lens, distance_mm: f64, lambda_nm: f64, iris: Option<(&crate::rig::Iris, f64)>) -> Result<f64, String> {
    assert!(distance_mm > 0.0, "bestFocusZ: distanceMm must be positive");
    let surfaces = &lens.surfaces;
    let count = surfaces.len();
    if count == 0 {
        return Err("bestFocusZ: the lens has no surfaces".into());
    }
    let n = medium_indices(lens, lambda_nm).map_err(|e| e.to_string())?;
    let seq = crate::trace::encounter_sequence(lens, None).map_err(|e| e.to_string())?;
    let z0 = surfaces[0].vz();
    let at_infinity = !distance_mm.is_finite() || distance_mm >= INFINITE_DISTANCE_MM;
    let start_z = z0 - 2.0 * surfaces[0].semi_diameter.max(1.0);
    let object_z = z0 - distance_mm;
    // The ray of aim (ax, ay): a slope from the object point, or a height on the start plane at infinity.
    let ray = |ax: f64, ay: f64| -> Option<(crate::trace::Vec3, crate::trace::Vec3)> {
        let (origin, dir) = if at_infinity { ([ax, ay, start_z], [0.0, 0.0, 1.0]) } else { ([0.0, 0.0, object_z], [ax, ay, 1.0]) };
        let r = crate::trace::trace_sequence(lens, &origin, &dir, lambda_nm, &n, &seq, false);
        let inside = match (iris, r.stop_uv) {
            (None, _) => true,
            (Some((i, scale)), Some([u, v])) => (u * u + v * v).sqrt() <= crate::iris::iris_edge_radius(i, scale, v.atan2(u)),
            (Some(_), None) => false,
        };
        (r.alive && inside && r.dir[2] > 0.0).then_some((r.pos, r.dir))
    };
    if ray(0.0, 0.0).is_none() {
        return Err("bestFocusZ: the axial ray does not pass the lens".into());
    }
    // The first aim: the paraxial entrance pupil radius as a height, or over the distance to the pupil as a slope.
    let para = paraxial_trace(lens, lambda_nm).map_err(|e| e.to_string())?;
    let first = if at_infinity {
        para.entrance_pupil_radius.abs()
    } else {
        para.entrance_pupil_radius.abs() / (para.entrance_pupil_z - object_z).abs().max(surfaces[0].semi_diameter)
    };
    let first = if first > 0.0 && first.is_finite() { first } else { 1.0 };
    // The aim at which the rays along one axis stop passing: doubled from the first aim until a ray dies, then bisected.
    let rim = |along_x: bool| -> Result<f64, String> {
        let passes = |a: f64| if along_x { ray(a, 0.0).is_some() } else { ray(0.0, a).is_some() };
        let (mut lo, mut hi) = (0.0, first);
        let mut doublings = 0;
        while passes(hi) {
            lo = hi;
            hi *= 2.0;
            doublings += 1;
            if doublings > BEST_FOCUS_RIM_DOUBLINGS {
                return Err("bestFocusZ: no rim limits the rays of the axial point".into());
            }
        }
        for _ in 0..BEST_FOCUS_RIM_STEPS {
            let mid = 0.5 * (lo + hi);
            if passes(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Ok(lo)
    };
    let (rx, ry) = (rim(true)?, rim(false)?);
    let cell = 2.0 / BEST_FOCUS_GRID as f64;
    let (mut sw, mut sa, mut sb, mut sab, mut sbb) = (0.0, [0.0; 2], [0.0; 2], 0.0, 0.0);
    for i in 0..BEST_FOCUS_GRID {
        for j in 0..BEST_FOCUS_GRID {
            let u = -1.0 + (i as f64 + 0.5) * cell;
            let v = -1.0 + (j as f64 + 0.5) * cell;
            if u * u + v * v >= 1.0 {
                continue;
            }
            let (ax, ay) = (u * rx, v * ry);
            let Some((p, d)) = ray(ax, ay) else { continue };
            let w = if at_infinity { 1.0 } else { (1.0 + ax * ax + ay * ay).powf(-1.5) };
            let b = [d[0] / d[2], d[1] / d[2]];
            let a = [p[0] - p[2] * b[0], p[1] - p[2] * b[1]];
            sw += w;
            for k in 0..2 {
                sa[k] += w * a[k];
                sb[k] += w * b[k];
                sab += w * a[k] * b[k];
                sbb += w * b[k] * b[k];
            }
        }
    }
    if !(sw > 0.0) {
        return Err("bestFocusZ: no ray of the axial point passes the lens".into());
    }
    let cov_ab = sab / sw - (sa[0] * sb[0] + sa[1] * sb[1]) / (sw * sw);
    let var_b = sbb / sw - (sb[0] * sb[0] + sb[1] * sb[1]) / (sw * sw);
    let z = -cov_ab / var_b;
    if !z.is_finite() || !(var_b > 0.0) {
        return Err("bestFocusZ: the rays of the axial point form no image".into());
    }
    Ok(z)
}

/// Object and focus distances at or beyond this many millimeters are an object at infinity for image_scale.
pub const FAR_DISTANCE_MM: f64 = 1e8;

// The paraxial ray through the lens of a chief ray per unit field slope in one section, at the vertex of the last surface after its refraction.
// The ray leaves an object point at `distance` mm in front of the first vertex (None for infinity) at unit height per unit distance, toward the entrance pupil center `pupil_z`.
fn chief_ray(surfaces: &[Surface], n: &[f64], distance: Option<f64>, pupil_z: f64, section: Section) -> ParaxialRay {
    let (y, u) = match distance {
        None => (pupil_z, -1.0),
        Some(d) => ((d * pupil_z) / (d + pupil_z), -d / (d + pupil_z)),
    };
    paraxial_segment(surfaces, n, 0, surfaces.len(), y, n[0] * u, section)
}

// The z of the paraxial image of an object at infinity in one section, as focus_z computes it.
fn back_focus(surfaces: &[Surface], n: &[f64], section: Section) -> f64 {
    let count = surfaces.len();
    let r = paraxial_segment(surfaces, n, 0, count, 1.0, 0.0, section);
    surfaces[count - 1].vz() - (r.y * n[count]) / r.nu
}

/// The image scale [across, down] in mm of a normalized rig: the height on the sensor plane, per unit slope of the direction from the first vertex, of the paraxial chief ray (through the entrance pupil center of the section) from an object at `distance_mm` (None is infinity), at 550 nm.
/// A frame point (x, y) mm from the center sees the direction (-x / across, -y / down, -1), and the sensor point of a direction is (across dir[0] / dir[2], down dir[1] / dir[2]).
/// Each section's sensor plane lies the extension behind that section's back focal plane: sensor.z minus the y z section's back focal plane z, or minus focus_z of sensor.focusDistanceMm when that distance is FAR_DISTANCE_MM or more.
/// A distance of FAR_DISTANCE_MM or more is an object at infinity; with it and an extension of 0 the scale is the paraxial [eflX, efl].
pub fn image_scale(rig: &Rig, distance_mm: Option<f64>) -> Result<[f64; 2], ParaxialError> {
    let lens = &rig.lens;
    let surfaces = &lens.surfaces;
    let count = surfaces.len();
    if count == 0 {
        return Err(ParaxialError::NoSurfaces);
    }
    let lambda = crate::rig::AUTO_FOCUS_LAMBDA_NM;
    let para = paraxial_trace(lens, lambda)?;
    let n = medium_indices(lens, lambda)?;
    let far = |d: f64| !d.is_finite() || d >= FAR_DISTANCE_MM;
    let z_back = back_focus(surfaces, &n, Section::Y);
    let focus = rig.sensor.focus_distance_mm;
    // The extension: the sensor's distance behind the back focal plane, or behind the image of a far focus distance.
    let extension = if focus > 0.0 && far(focus) && focus.is_finite() {
        rig.sensor.z.mm() - focus_z(lens, focus, lambda)?
    } else {
        rig.sensor.z.mm() - z_back
    };
    let distance = distance_mm.filter(|&d| d > 0.0 && !far(d));
    let n_image = n[count];
    let z_last = surfaces[count - 1].vz();
    let scale = |efl: f64, pupil_z: f64, section: Section| {
        let ray = chief_ray(surfaces, &n, distance, pupil_z, section);
        let slope = ray.nu / n_image;
        match distance {
            // On the section's back focal plane the chief ray of an object at infinity is efl from the axis per unit slope.
            None => efl - extension * slope,
            Some(_) => -(ray.y + (back_focus(surfaces, &n, section) + extension - z_last) * slope),
        }
    };
    Ok([scale(para.efl_x, para.entrance_pupil_z_x, Section::X), scale(para.efl, para.entrance_pupil_z, Section::Y)])
}

/// Maps a sensor point (x, y) in millimeters to [col, row] in output pixels: col = (0.5 - x / width) * cols, row = (0.5 + y / height) * rows.
pub fn sensor_to_pixel(rig: &Rig, x: f64, y: f64) -> [f64; 2] {
    let s = &rig.sensor;
    [point_to_col(s.width, s.cols as f64, x), point_to_row(s.height, s.rows as f64, y)]
}

/// The column of a sensor x in millimeters, for a sensor `width` millimeters and `cols` pixels across: (0.5 - x / width) * cols.
pub fn point_to_col(width: f64, cols: f64, x: f64) -> f64 {
    (0.5 - x / width) * cols
}

/// The row of a sensor y in millimeters, for a sensor `height` millimeters and `rows` pixels down: (0.5 + y / height) * rows.
pub fn point_to_row(height: f64, rows: f64, y: f64) -> f64 {
    (0.5 + y / height) * rows
}

/// The sensor x in millimeters of a column, the inverse of point_to_col.
pub fn col_to_point(width: f64, cols: f64, col: f64) -> f64 {
    (0.5 - col / cols) * width
}

/// The sensor y in millimeters of a row, the inverse of point_to_row.
pub fn row_to_point(height: f64, rows: f64, row: f64) -> f64 {
    (row / rows - 0.5) * height
}

/// Inverse of sensor_to_pixel.
pub fn pixel_to_sensor(rig: &Rig, col: f64, row: f64) -> [f64; 2] {
    let s = &rig.sensor;
    [col_to_point(s.width, s.cols as f64, col), row_to_point(s.height, s.rows as f64, row)]
}

/// Sensor width in mm that sees what a spherical camera of horizontal aperture aperture_mm and focal length focal_mm sees through the lens, cameraSensorWidth in core/sensor.js: aperture_mm times the lens's x z section efl at AUTO_FOCUS_LAMBDA_NM over focal_mm.
/// Without a focal length (focal_mm not above 0), when the trace fails, or with fit "physical" (rig camera.fit), aperture_mm over nominal_squeeze.
pub fn camera_sensor_width(aperture_mm: f64, focal_mm: f64, lens: &Lens, fit: &str) -> f64 {
    if focal_mm > 0.0 && fit != "physical" {
        if let Ok(p) = paraxial_trace(lens, crate::rig::AUTO_FOCUS_LAMBDA_NM) {
            let efl_x = p.efl_x.abs();
            if efl_x.is_finite() && efl_x > 0.0 {
                return aperture_mm * efl_x / focal_mm;
            }
        }
    }
    aperture_mm / nominal_squeeze(lens)
}

/// camera_sensor_width for a normalized rig, with the across image scale for a source at sources.assumedDistanceMm (image_scale) in place of the x z section efl: the field the camera sees maps to the frame at the rig's focus as a plate's pixels do.
/// Without a focal length, when the trace fails, or with camera.fit "physical", aperture_mm over nominal_squeeze.
pub fn rig_camera_sensor_width(aperture_mm: f64, focal_mm: f64, rig: &Rig) -> f64 {
    if focal_mm > 0.0 && rig.camera.fit != "physical" {
        if let Ok([across, _]) = image_scale(rig, Some(rig.sources.assumed_distance_mm)) {
            let across = across.abs();
            if across.is_finite() && across > 0.0 {
                return aperture_mm * across / focal_mm;
            }
        }
    }
    aperture_mm / nominal_squeeze(&rig.lens)
}

/// Anamorphic squeeze of a normalized lens, |eflY / eflX| at the d line, or 1 when the sections agree within 1e-3 or the trace fails.
pub fn lens_squeeze(lens: &Lens) -> f64 {
    match paraxial_trace(lens, SQUEEZE_LAMBDA_NM) {
        Ok(p) => {
            let m = (p.efl_y / p.efl_x).abs();
            if m.is_finite() && m > 0.0 && (m - 1.0).abs() > 1e-3 {
                m
            } else {
                1.0
            }
        }
        Err(_) => 1.0,
    }
}

/// Sensor height in mm for a frame of cols by rows pixels over a sensor `width` mm wide, square pixels unless the plate is desqueezed.
pub fn plate_sensor_height(width: f64, cols: f64, rows: f64, squeeze: f64, desqueezed_plate: bool) -> f64 {
    (width * rows * if desqueezed_plate { squeeze } else { 1.0 }) / cols
}

/// Nominal anamorphic squeeze of a normalized lens: lens.squeeze, the squeeze the lens is sold and desqueezed at, when the rig states it.
/// Without it, traced_nominal_squeeze.
pub fn nominal_squeeze(lens: &Lens) -> f64 {
    match lens.extra.get("squeeze").and_then(|v| v.as_f64()) {
        Some(m) if m.is_finite() && m > 0.0 => m,
        _ => traced_nominal_squeeze(lens),
    }
}

/// Traced anamorphic squeeze of a normalized lens without focus travel: lens.focus.squeeze, the squeeze of the prescription at its zoom position without focus travel, which normalization writes; lens_squeeze for a lens without lens.focus, whose squeeze does not change with focus.
pub fn traced_nominal_squeeze(lens: &Lens) -> f64 {
    match lens.extra.get("focus").and_then(|f| f.get("squeeze")).and_then(|v| v.as_f64()) {
        Some(m) if m.is_finite() && m > 0.0 => m,
        _ => lens_squeeze(lens),
    }
}

/// Sensor height in mm a frame of cols by rows pixels sets on a normalized rig, as a loaded plate or a host's frame does: plate_sensor_height with nominal_squeeze, the plate desqueezed when `plate` is true and sources.plateSqueeze is "desqueezed".
pub fn frame_sensor_height(rig: &Rig, cols: f64, rows: f64, plate: bool) -> f64 {
    plate_sensor_height(rig.sensor.width, cols, rows, nominal_squeeze(&rig.lens), plate && rig.sources.plate_squeeze == "desqueezed")
}
