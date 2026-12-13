//! Iris opening rule and iris geometry in stop UV units (core/iris.js).
//! The stop surface has a semi diameter of 1 in stop UV units; the iris opens a polygon or a circle of radius `scale` inside it.

use crate::lens::Lens;
use crate::rig::Iris;
use crate::sensor::Paraxial;

/// Polar samples of the iris area integral.
pub const IRIS_AREA_STEPS: usize = 4096;

/// Iris radius in stop UV units for an f-number: the wide open f-number |efl| / (2 entrance pupil radius) over fNumber, at most 1.
/// This is the single definition of the iris rule; the trace applies it where a ray first crosses the stop.
pub fn iris_scale(paraxial: &Paraxial, f_number: f64) -> f64 {
    scale_of(paraxial.efl, paraxial.entrance_pupil_radius, f_number)
}

/// The wide open f-number the iris rule takes for a lens: lens.focus.openFNumber, which normalization writes from the prescription without focus travel, so the stop keeps its opening while the lens focuses (docs/schema/motion.md); |efl| / (2 entrance pupil radius) of the paraxial trace given for a lens without it.
pub fn open_f_number(lens: &Lens, paraxial: &Paraxial) -> f64 {
    match lens.extra.get("focus").and_then(|f| f.get("openFNumber")).and_then(|v| v.as_f64()) {
        Some(open) if open > 0.0 => open,
        _ => paraxial.efl.abs() / (2.0 * paraxial.entrance_pupil_radius),
    }
}

/// Iris radius in stop UV units for a lens and its paraxial trace: open_f_number over fNumber, at most 1; a lens whose rig has an iris mechanism carries the mechanism's scale for the rig's f-number as lens.irisScale (mechanism_shape), which takes its place.
pub fn lens_iris_scale(lens: &Lens, paraxial: &Paraxial, f_number: f64) -> f64 {
    if let Some(s) = lens.extra.get("irisScale").and_then(|v| v.as_f64()).filter(|s| *s > 0.0) {
        return s.min(1.0);
    }
    (open_f_number(lens, paraxial) / f_number).min(1.0)
}

/// iris_scale from the focal length and the entrance pupil radius of a paraxial trace.
pub fn scale_of(efl: f64, entrance_pupil_radius: f64, f_number: f64) -> f64 {
    let open_f = efl.abs() / (2.0 * entrance_pupil_radius);
    (open_f / f_number).min(1.0)
}

/// Radius of the iris edge at polar angle phi in stop UV units; mirrors irisEdgeRadius in kernels/iris.wgsl.
pub fn iris_edge_radius(iris: &Iris, scale: f64, phi: f64) -> f64 {
    polygon_edge_radius(iris.blades, iris.rotation, iris.roundness, scale, phi)
}

/// iris_edge_radius from the blade count, rotation, and roundness of an iris.
pub fn polygon_edge_radius(blades: u32, rotation: f64, roundness: f64, scale: f64, phi: f64) -> f64 {
    if blades < 3 {
        return scale;
    }
    let n = blades as f64;
    let sector = (2.0 * std::f64::consts::PI) / n;
    let a = phi - rotation;
    let rel = a - sector * (a / sector).floor() - 0.5 * sector;
    let polygon = (scale * (std::f64::consts::PI / n).cos()) / rel.cos();
    let k = roundness.clamp(0.0, 1.0);
    polygon + (scale - polygon) * k
}

/// Bisections of the iris mechanism's edge distance and of its fitted roundness.
pub const MECHANISM_BISECTIONS: usize = 48;

/// The opening an iris mechanism gives for an f-number (mechanism_shape): the iris scale it sets, its corner radius in stop UV units, the rotation and roundness polygon_edge_radius draws it with, the distance from the axis to the centers of the blades' working edges in stop UV units, the arm angle in radians, and the largest gap between the polygon_edge_radius outline and the mechanism's own over the scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MechanismShape {
    pub scale: f64,
    pub rotation: f64,
    pub roundness: f64,
    pub edge_distance: f64,
    pub arm_angle: f64,
    pub fit_error: f64,
}

/// The radius of the opening of a blade mechanism at polar angle phi, in stop UV units: the nearest of the blades' working edges, circles of radius edge at distance d from the axis at the angles alpha + 2 pi k / blades, and the stop's own circle of radius 1.
pub fn mechanism_edge_radius(blades: u32, edge: f64, d: f64, alpha: f64, phi: f64) -> f64 {
    let mut r = 1.0f64;
    for k in 0..blades {
        let a = alpha + 2.0 * std::f64::consts::PI * k as f64 / blades as f64;
        // The ray from the axis along phi leaves the circle of center d (cos a, sin a) at t = q + sqrt(edge^2 - d^2 + q^2), q the center's projection on the ray.
        let q = d * (phi - a).cos();
        r = r.min(q + (edge * edge - d * d + q * q).max(0.0).sqrt());
    }
    r
}

// The area of a mechanism's opening in stop UV units, integrated over IRIS_AREA_STEPS angles.
fn mechanism_area(blades: u32, edge: f64, d: f64, alpha: f64) -> f64 {
    let step = 2.0 * std::f64::consts::PI / IRIS_AREA_STEPS as f64;
    (0..IRIS_AREA_STEPS)
        .map(|i| {
            let r = mechanism_edge_radius(blades, edge, d, alpha, (i as f64 + 0.5) * step);
            0.5 * r * r * step
        })
        .sum()
}

/// The opening of an iris of blades swung by an actuator ring, for the iris scale `circle` the f-number asks for (lens_iris_scale without a mechanism).
/// Each blade turns on a pin at pivotRadius from the axis and carries a working edge, a circle of radius edgeRadius whose center sits armLength from the pin; the pins lie at mechanism.rotation + 2 pi k / blades, and all lengths are in stop semi diameters.
/// The opening is the intersection of the edge circles with the stop's circle.
/// The ring sets the edge centers' distance d so the opening has the area of the circle of radius `circle`, pi circle^2, as the f-number is the focal length over the diameter of the circle of the aperture's area.
/// The arm angle that gives d turns the edge centers by delta = atan2(L sin a, P - L cos a) about the axis, so the opening turns as it closes; wide open the edges clear the stop's circle and the opening is round.
/// The iris scale is the opening's corner radius, where neighboring edge circles meet at -d cos(pi / N) + sqrt(edge^2 - d^2 sin^2(pi / N)) from the axis, at most 1; the rotation is the corners' angle, and the roundness the one at which polygon_edge_radius has the opening's area.
/// An area the mechanism cannot reach takes its nearest end.
/// None for fewer than 3 blades, an iris that is round at every stop.
pub fn mechanism_shape(blades: u32, m: &crate::rig::IrisMechanism, circle: f64) -> Option<MechanismShape> {
    use std::f64::consts::PI;
    if blades < 3 {
        return None;
    }
    let n = blades as f64;
    let (pivot, arm, edge) = (m.pivot_radius, m.arm_length, m.edge_radius);
    let alpha_of = |d: f64| {
        let a = ((pivot * pivot + arm * arm - d * d) / (2.0 * pivot * arm)).clamp(-1.0, 1.0).acos();
        (a, m.rotation + (arm * a.sin()).atan2(pivot - arm * a.cos()))
    };
    let area_of = |d: f64| mechanism_area(blades, edge, d, alpha_of(d).1);
    let target = PI * circle * circle;
    // The edge distance runs over |pivot - arm| to pivot + arm as the arm turns, and the opening closes as it grows.
    let (d_open, d_closed) = ((pivot - arm).abs(), (pivot + arm).min(edge));
    let d = if area_of(d_open) <= target {
        d_open
    } else if area_of(d_closed) >= target {
        d_closed
    } else {
        let (mut lo, mut hi) = (d_open, d_closed);
        for _ in 0..MECHANISM_BISECTIONS {
            let mid = 0.5 * (lo + hi);
            if area_of(mid) > target { lo = mid } else { hi = mid }
        }
        0.5 * (lo + hi)
    };
    let (arm_angle, alpha) = alpha_of(d);
    let scale = (-d * (PI / n).cos() + (edge * edge - d * d * (PI / n).sin().powi(2)).max(0.0).sqrt()).clamp(0.0, 1.0);
    // The corners lie between the edges, opposite the edge centers: alpha + pi + pi / N.
    let sector = 2.0 * PI / n;
    let rotation = (alpha + PI + PI / n).rem_euclid(sector);
    let area = mechanism_area(blades, edge, d, alpha);
    let family = |t: f64| iris_area(&crate::rig::Iris { roundness: t, rotation, blades, ..placeholder_iris() }, scale);
    let roundness = if area >= family(1.0) {
        1.0
    } else if area <= family(0.0) {
        0.0
    } else {
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        for _ in 0..MECHANISM_BISECTIONS {
            let mid = 0.5 * (lo + hi);
            if family(mid) < area { lo = mid } else { hi = mid }
        }
        0.5 * (lo + hi)
    };
    let step = 2.0 * PI / IRIS_AREA_STEPS as f64;
    let mut fit_error = 0.0f64;
    for i in 0..IRIS_AREA_STEPS {
        let phi = (i as f64 + 0.5) * step;
        let gap = (polygon_edge_radius(blades, rotation, roundness, scale, phi) - mechanism_edge_radius(blades, edge, d, alpha, phi)).abs();
        fit_error = fit_error.max(gap / scale.max(1e-12));
    }
    Some(MechanismShape { scale, rotation, roundness, edge_distance: d, arm_angle, fit_error })
}

// An iris whose blade count, rotation, and roundness the caller sets, for iris_area.
fn placeholder_iris() -> crate::rig::Iris {
    crate::rig::Iris {
        blades: 0,
        f_number: 1.0,
        rotation: 0.0,
        roundness: 0.0,
        face_reflectance: 0.0,
        barrel_radius: serde_json::Value::String("auto".into()),
        mechanism: crate::rig::IrisMechanism::default(),
        extra: Default::default(),
    }
}

/// Area of the iris opening in stop UV units, integrated over polar angle.
pub fn iris_area(iris: &Iris, scale: f64) -> f64 {
    let mut sum = 0.0;
    for i in 0..IRIS_AREA_STEPS {
        let r = iris_edge_radius(iris, scale, ((i as f64 + 0.5) / IRIS_AREA_STEPS as f64) * 2.0 * std::f64::consts::PI);
        sum += r * r;
    }
    0.5 * sum * ((2.0 * std::f64::consts::PI) / IRIS_AREA_STEPS as f64)
}
