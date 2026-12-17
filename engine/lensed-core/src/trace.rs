//! CPU reference ray tracer through a lens, for the direct path and ghost paths (core/trace.js).
//! kernels/trace.wgsl implements the same mechanism.

use crate::coatings::{equivalent_layer, resolve_coating_typed, table_reflectance, Coating, CoatingLayer};
use crate::glass::{index_at, GlassError};
use crate::lens::{Lens, SensorPlane, Surface, SurfaceType, Wall};
use crate::util::{hypot3, js_sign};

/// Tolerance in millimeters for accepting an intersection slightly behind the ray origin.
pub const T_EPS: f64 = 1e-9;

/// Newton iteration for asphere and biconic intersections stops when a step in the ray parameter is at most this many millimeters.
pub const ASPHERE_TOLERANCE_MM: f64 = 1e-12;

/// Newton iteration gives up, and the ray misses, after this many steps.
pub const ASPHERE_MAX_ITERATIONS: usize = 20;

/// Number of even asphere coefficients: coefficients[j] is A(2j + 4), so A4 through A22.
pub const ASPHERE_MAX_COEFFICIENTS: usize = 10;

/// Number of odd asphere coefficients: odd_coefficients[j] is A(2j + 3), so A3 through A21.
pub const ASPHERE_MAX_ODD_COEFFICIENTS: usize = 10;

/// A three vector in the lens frame.
pub type Vec3 = [f64; 3];

/// A ghost path: `reflect_at` lists [j, i] pairs (core/ghosts.js), or `wall_at` names the wall of a wall path ("w-n"), with `reflect_at` empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct GhostPath {
    #[serde(rename = "reflectAt", default)]
    pub reflect_at: Vec<usize>,
    #[serde(rename = "wallAt", default, skip_serializing_if = "Option::is_none")]
    pub wall_at: Option<usize>,
    /// The groove order m of a wall path of a grooved wall, None for order 0 (core/wallsurface.js grooveOrder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i32>,
}

impl GhostPath {
    /// A path of [j, i] reflection pairs.
    pub fn reflections(reflect_at: Vec<usize>) -> Self {
        GhostPath { reflect_at, wall_at: None, order: None }
    }

    /// The wall path of wall n.
    pub fn wall(n: usize) -> Self {
        GhostPath { reflect_at: vec![], wall_at: Some(n), order: None }
    }

    /// The wall path of wall n in groove order m; order 0 is the plain wall path.
    pub fn wall_order(n: usize, m: i32) -> Self {
        GhostPath { reflect_at: vec![], wall_at: Some(n), order: if m == 0 { None } else { Some(m) } }
    }
}

/// One encounter of a ray with a surface along a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encounter {
    /// Surface index, or the surface count for the sensor plane.
    pub surface: usize,
    /// True where the ray reflects.
    pub reflect: bool,
    /// True when the ray arrives traveling toward +z.
    pub forward: bool,
    /// The groove order of a wall encounter of a grooved wall (core/wallsurface.js grooveOrder), 0 elsewhere.
    pub order: i32,
}

/// Errors of the trace module, which the JavaScript throws.
#[derive(Debug, Clone, PartialEq)]
pub enum TraceError {
    /// A glass the catalog does not know.
    Glass(GlassError),
    /// An invalid path.
    Path(String),
}

impl std::fmt::Display for TraceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TraceError::Glass(e) => write!(f, "{e}"),
            TraceError::Path(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for TraceError {}

impl From<GlassError> for TraceError {
    fn from(e: GlassError) -> Self {
        TraceError::Glass(e)
    }
}

/// Index of each medium along the axis at a wavelength: entry k is the medium in front of surface k, entry 0 is object space air.
pub fn medium_indices(lens: &Lens, lambda_nm: f64) -> Result<Vec<f64>, GlassError> {
    let mut n = Vec::with_capacity(lens.surfaces.len() + 1);
    n.push(1.0);
    for s in &lens.surfaces {
        n.push(index_at(&s.glass, lambda_nm)?);
    }
    Ok(n)
}

/// Reflectance of the IR cut filter of a sensor plane at a wavelength, 0 when it is off.
/// The dichroic edge is the logistic step reflectance / (1 + exp(-(lambda - edgeNm) / widthNm)).
pub fn ir_cut_reflectance(plane: &SensorPlane, lambda_nm: f64) -> f64 {
    let ir = &plane.ir_cut;
    if !ir.enabled {
        return 0.0;
    }
    ir.reflectance / (1.0 + (-(lambda_nm - ir.edge_nm) / ir.width_nm).exp())
}

/// Reflectance of a sensor plane at a wavelength: Rir + (1 - Rir)^2 * reflectance, the same at every angle.
pub fn sensor_reflectance(plane: &SensorPlane, lambda_nm: f64) -> f64 {
    let rir = ir_cut_reflectance(plane, lambda_nm);
    rir + (1.0 - rir) * (1.0 - rir) * plane.reflectance
}

fn is_stop(i: usize, lens: &Lens) -> bool {
    lens.surfaces.get(i).is_some_and(|s| s.kind == SurfaceType::Stop)
}

/// The ordered encounters a ray visits along a path; `None` is the direct path.
/// A ghost path passes forward to surface j, reflects, travels back to surface i, reflects, and travels forward again, for each [j, i] pair.
/// j may be the surface count, the sensor plane, when the lens has a sensor plane and the path has a single pair.
pub fn encounter_sequence(lens: &Lens, path: Option<&GhostPath>) -> Result<Vec<Encounter>, TraceError> {
    let count = lens.surfaces.len();
    let mut seq = Vec::with_capacity(count + 8);
    let Some(path) = path else {
        for k in 0..count {
            seq.push(Encounter { surface: k, reflect: false, forward: true, order: 0 });
        }
        return Ok(seq);
    };
    if let Some(n) = path.wall_at {
        // A wall path: the direct path with one reflection off wall n, an encounter with index count + 1 + n after the surface that begins its gap.
        let walls = lens.wall_list();
        let Some(w) = walls.get(n) else { return Err(TraceError::Path(format!("encounterSequence: no wall {n}"))) };
        let vz: Vec<f64> = lens.surfaces.iter().map(|s| s.vz()).collect();
        let gap = crate::rig::wall_gap(&vz, w.z_start_mm);
        let after = gap.map_or(0, |g| g + 1);
        for k in 0..after {
            seq.push(Encounter { surface: k, reflect: false, forward: true, order: 0 });
        }
        seq.push(Encounter { surface: count + 1 + n, reflect: true, forward: true, order: path.order.unwrap_or(0) });
        for k in after..count {
            seq.push(Encounter { surface: k, reflect: false, forward: true, order: 0 });
        }
        return Ok(seq);
    }
    let at = &path.reflect_at;
    let last = if lens.sensor_plane.is_some() { count as i64 } else { count as i64 - 1 };
    if at.len() < 2 || at.len() % 2 != 0 {
        return Err(TraceError::Path("encounterSequence: reflectAt must list [j, i] pairs".into()));
    }
    let mut pos = 0usize;
    for p in (0..at.len()).step_by(2) {
        let j = at[p];
        let i = at[p + 1];
        let top = if at.len() == 2 { last } else { count as i64 - 1 };
        if j as i64 > top || i >= j || j < pos {
            return Err(TraceError::Path(format!("encounterSequence: reflectAt pairs must be [j, i] with {pos} <= j <= {top} and 0 <= i < j")));
        }
        // The stop reflects only as the iris front face, the j of a single pair [stop, i] when the lens has an iris face.
        let face_at_stop = is_stop(j, lens) && at.len() == 2 && lens.iris_face.is_some();
        if is_stop(i, lens) || (is_stop(j, lens) && !face_at_stop) {
            return Err(TraceError::Path(
                "encounterSequence: reflections occur at the stop only as the iris front face, the j of a single pair, when iris.faceReflectance is above 0"
                    .into(),
            ));
        }
        for k in pos..j {
            seq.push(Encounter { surface: k, reflect: false, forward: true, order: 0 });
        }
        seq.push(Encounter { surface: j, reflect: true, forward: true, order: 0 });
        let mut k = j - 1;
        while k > i {
            seq.push(Encounter { surface: k, reflect: false, forward: false, order: 0 });
            k -= 1;
        }
        seq.push(Encounter { surface: i, reflect: true, forward: false, order: 0 });
        pos = i + 1;
    }
    for k in pos..count {
        seq.push(Encounter { surface: k, reflect: false, forward: true, order: 0 });
    }
    Ok(seq)
}

fn axis_cos_sin(surface: &Surface) -> (f64, f64) {
    let a = surface.axis.unwrap_or(0.0);
    (a.cos(), a.sin())
}

/// Scale that maps rho = x^2 + y^2 to the normalized height t = rho / semiDiameter^2 of the asphere polynomial.
pub fn asphere_rho_scale(surface: &Surface) -> f64 {
    let sd = surface.semi_diameter;
    if sd > 0.0 {
        1.0 / (sd * sd)
    } else {
        1.0
    }
}

/// Normalized asphere terms B(2j + 4) = A(2j + 4) semiDiameter^(2j + 4), in millimeters.
pub fn asphere_terms(surface: &Surface) -> [f64; ASPHERE_MAX_COEFFICIENTS] {
    let co: &[f64] = surface.coefficients.as_deref().unwrap_or(&[]);
    let scale = asphere_rho_scale(surface);
    let mut b = [0.0; ASPHERE_MAX_COEFFICIENTS];
    for j in 0..co.len().min(ASPHERE_MAX_COEFFICIENTS) {
        b[j] = co[j] / scale.powi(j as i32 + 2);
    }
    b
}

/// Normalized odd asphere terms C(2j + 3) = A(2j + 3) semiDiameter^(2j + 3), in millimeters.
pub fn asphere_odd_terms(surface: &Surface) -> [f64; ASPHERE_MAX_ODD_COEFFICIENTS] {
    let co: &[f64] = surface.odd_coefficients.as_deref().unwrap_or(&[]);
    let scale = asphere_rho_scale(surface);
    let mut b = [0.0; ASPHERE_MAX_ODD_COEFFICIENTS];
    for j in 0..co.len().min(ASPHERE_MAX_ODD_COEFFICIENTS) {
        b[j] = co[j] / scale.powf(j as f64 + 1.5);
    }
    b
}

/// Normalized A2 term B2 = a2 semiDiameter^2, in millimeters.
pub fn asphere_a2_term(surface: &Surface) -> f64 {
    surface.a2.unwrap_or(0.0) / asphere_rho_scale(surface)
}

/// Sag and slope of an asphere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AsphereSag {
    /// Sag relative to the vertex.
    pub sag: f64,
    /// Derivative of the sag with respect to rho = x^2 + y^2.
    pub slope: f64,
}

/// Asphere sag relative to the vertex and its derivative with respect to rho = x^2 + y^2 (ISO 10110-12), with the A2 term and the odd terms A(2j + 3) h^(2j + 3), h = sqrt(rho), of the Zemax OpticStudio Odd Asphere.
/// The odd polynomial is sqrt(t) t times the sum over j of C(2j + 3) t^j in t = rho asphere_rho_scale, as asphereSag in core/trace.js.
/// Returns None where 1 - (1 + k) c^2 rho <= 0.
pub fn asphere_sag(surface: &Surface, rho: f64) -> Option<AsphereSag> {
    let c = if surface.radius == 0.0 { 0.0 } else { 1.0 / surface.radius };
    let k = surface.conic.unwrap_or(0.0);
    let co: &[f64] = surface.coefficients.as_deref().unwrap_or(&[]);
    let u = 1.0 - (1.0 + k) * c * c * rho;
    if u <= 0.0 {
        return None;
    }
    let root = u.sqrt();
    let scale = asphere_rho_scale(surface);
    let t = rho * scale;
    let mut p = 0.0;
    let mut dp = 0.0;
    for j in (0..co.len().min(ASPHERE_MAX_COEFFICIENTS)).rev() {
        let b = co[j] / scale.powi(j as i32 + 2);
        p = b + t * p;
        dp = (j as f64 + 2.0) * b + t * dp;
    }
    let mut sag = (c * rho) / (1.0 + root) + t * t * p;
    let mut slope = c / (2.0 * root) + scale * t * dp;
    if let Some(odd) = surface.odd_coefficients.as_deref() {
        let mut q = 0.0;
        let mut dq = 0.0;
        for j in (0..odd.len().min(ASPHERE_MAX_ODD_COEFFICIENTS)).rev() {
            let b = odd[j] / scale.powf(j as f64 + 1.5);
            q = b + t * q;
            dq = (j as f64 + 1.5) * b + t * dq;
        }
        let h = t.sqrt();
        sag += h * t * q;
        slope += scale * h * dq;
    }
    if let Some(a2) = surface.a2.filter(|&a| a != 0.0) {
        sag += (a2 / scale) * t;
        slope += a2;
    }
    Some(AsphereSag { sag, slope })
}

/// Section curvatures, conics, and frame rotation of a biconic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiconicParams {
    pub cx: f64,
    pub cy: f64,
    pub kx: f64,
    pub ky: f64,
    pub ca: f64,
    pub sa: f64,
}

/// Biconic parameters: cx = 1 / radiusX and cy = 1 / radiusY (0 for flat), conics, and cos and sin of the axis.
pub fn biconic_params(surface: &Surface) -> BiconicParams {
    let rx = surface.radius_x.unwrap_or(0.0);
    let ry = surface.radius_y.unwrap_or(0.0);
    let a = surface.axis.unwrap_or(0.0);
    BiconicParams {
        cx: if rx == 0.0 { 0.0 } else { 1.0 / rx },
        cy: if ry == 0.0 { 0.0 } else { 1.0 / ry },
        kx: surface.conic_x.unwrap_or(0.0),
        ky: surface.conic_y.unwrap_or(0.0),
        ca: a.cos(),
        sa: a.sin(),
    }
}

/// Sag and lens frame gradient of a biconic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiconicSag {
    pub sag: f64,
    pub gx: f64,
    pub gy: f64,
}

/// Biconic sag relative to the vertex and its gradient, at lens frame (x, y) relative to the vertex (Zemax OpticStudio Biconic surface).
/// Returns None where the square root argument is <= 0.
pub fn biconic_sag(surface: &Surface, x: f64, y: f64) -> Option<BiconicSag> {
    let BiconicParams { cx, cy, kx, ky, ca, sa } = biconic_params(surface);
    let u = x * ca + y * sa;
    let v = -x * sa + y * ca;
    let arg = 1.0 - (1.0 + kx) * cx * cx * u * u - (1.0 + ky) * cy * cy * v * v;
    if arg <= 0.0 {
        return None;
    }
    let root = arg.sqrt();
    let d = 1.0 + root;
    let a = cx * u * u + cy * v * v;
    let du = (2.0 * cx * u * d + (a * (1.0 + kx) * cx * cx * u) / root) / (d * d);
    let dv = (2.0 * cy * v * d + (a * (1.0 + ky) * cy * cy * v) / root) / (d * d);
    Some(BiconicSag { sag: a / d, gx: ca * du - sa * dv, gy: sa * du + ca * dv })
}

/// The z of a surface at lens frame (x, y), or NaN where the surface is not defined there; used for drawing.
pub fn surface_sag_z(surface: &Surface, x: f64, y: f64) -> f64 {
    let vz = surface.vz();
    let r = surface.radius;
    match surface.kind {
        SurfaceType::Asphere => return asphere_sag(surface, x * x + y * y).map_or(f64::NAN, |g| vz + g.sag),
        SurfaceType::Biconic => return biconic_sag(surface, x, y).map_or(f64::NAN, |g| vz + g.sag),
        _ => {}
    }
    if !matches!(surface.kind, SurfaceType::Sphere | SurfaceType::Cylinder) || r == 0.0 {
        return vz;
    }
    let mut h2 = x * x + y * y;
    if surface.kind == SurfaceType::Cylinder {
        let (ca, sa) = axis_cos_sin(surface);
        let u = x * ca + y * sa;
        h2 = u * u;
    }
    if h2 > r * r {
        return f64::NAN;
    }
    vz + r - js_sign(r) * (r * r - h2).sqrt()
}

// Root of a ray with a sphere or circle of radius r on the hemisphere that contains the vertex.
// (ox, oy, oz) is the origin moved by t0 to the vertex plane, relative to the center of curvature.
// Returns t >= 0 measured from the original origin, or -1.
#[allow(clippy::too_many_arguments)]
fn hemisphere_root(ox: f64, oy: f64, oz: f64, ex: f64, ey: f64, ez: f64, r: f64, t0: f64) -> f64 {
    let a = ex * ex + ey * ey + ez * ez;
    let b = ox * ex + oy * ey + oz * ez;
    let c = ox * ox + oy * oy + oz * oz - r * r;
    let disc = b * b - a * c;
    if disc < 0.0 || a == 0.0 {
        return -1.0;
    }
    let sq = disc.sqrt();
    let q = if b >= 0.0 { -(b + sq) } else { -(b - sq) };
    let mut s1 = q / a;
    let mut s2 = if q != 0.0 { c / q } else { s1 };
    if s1 > s2 {
        std::mem::swap(&mut s1, &mut s2);
    }
    for s in [s1, s2] {
        let t = t0 + s;
        if t < -T_EPS {
            continue;
        }
        let z_rel = oz + s * ez;
        if z_rel * r < 0.0 {
            return t.max(0.0);
        }
    }
    -1.0
}

fn newton_finish(converged: bool, t0: f64, s: f64) -> f64 {
    if !converged {
        return -1.0;
    }
    let t = t0 + s;
    if t >= -T_EPS {
        t.max(0.0)
    } else {
        -1.0
    }
}

fn intersect_asphere(surface: &Surface, origin: &Vec3, dir: &Vec3) -> f64 {
    let vz = surface.vz();
    let dz = dir[2];
    let r = surface.radius;
    let t0 = if dz != 0.0 { (vz - origin[2]) / dz } else { 0.0 };
    let qx = origin[0] + t0 * dir[0];
    let qy = origin[1] + t0 * dir[1];
    let qz = origin[2] + t0 * dz - vz;
    let mut s = 0.0;
    if r != 0.0 {
        let t = hemisphere_root(qx, qy, qz - r, dir[0], dir[1], dz, r, t0);
        if t >= 0.0 {
            s = t - t0;
        }
    }
    let mut converged = false;
    for _ in 0..ASPHERE_MAX_ITERATIONS {
        let x = qx + s * dir[0];
        let y = qy + s * dir[1];
        let Some(g) = asphere_sag(surface, x * x + y * y) else { return -1.0 };
        let f = g.sag - (qz + s * dz);
        let df = 2.0 * g.slope * (x * dir[0] + y * dir[1]) - dz;
        if df == 0.0 {
            return -1.0;
        }
        let delta = f / df;
        s -= delta;
        if delta.abs() <= ASPHERE_TOLERANCE_MM {
            converged = true;
            break;
        }
    }
    newton_finish(converged, t0, s)
}

fn intersect_biconic(surface: &Surface, origin: &Vec3, dir: &Vec3) -> f64 {
    let vz = surface.vz();
    let dz = dir[2];
    let t0 = if dz != 0.0 { (vz - origin[2]) / dz } else { 0.0 };
    let qx = origin[0] + t0 * dir[0];
    let qy = origin[1] + t0 * dir[1];
    let qz = origin[2] + t0 * dz - vz;
    let rx = surface.radius_x.unwrap_or(0.0);
    let ry = surface.radius_y.unwrap_or(0.0);
    let r_start = if rx == 0.0 {
        ry
    } else if ry == 0.0 || rx.abs() <= ry.abs() {
        rx
    } else {
        ry
    };
    let mut s = 0.0;
    if r_start != 0.0 {
        let t = hemisphere_root(qx, qy, qz - r_start, dir[0], dir[1], dz, r_start, t0);
        if t >= 0.0 && biconic_sag(surface, qx + (t - t0) * dir[0], qy + (t - t0) * dir[1]).is_some() {
            s = t - t0;
        }
    }
    let mut converged = false;
    for _ in 0..ASPHERE_MAX_ITERATIONS {
        let x = qx + s * dir[0];
        let y = qy + s * dir[1];
        let Some(g) = biconic_sag(surface, x, y) else { return -1.0 };
        let f = g.sag - (qz + s * dz);
        let df = g.gx * dir[0] + g.gy * dir[1] - dz;
        if df == 0.0 {
            return -1.0;
        }
        let delta = f / df;
        s -= delta;
        if delta.abs() <= ASPHERE_TOLERANCE_MM {
            converged = true;
            break;
        }
    }
    newton_finish(converged, t0, s)
}

/// Ray parameter t of the intersection with a surface, or -1 when there is none.
/// A sphere takes the root whose hit lies on the hemisphere containing the vertex, (zHit - centerZ) * radius < 0, never the nearest root on its own.
/// A cylinder uses the same rule in the plane of its power direction; an asphere and a biconic use Newton iteration.
pub fn intersect_surface(surface: &Surface, origin: &Vec3, dir: &Vec3) -> f64 {
    match surface.kind {
        SurfaceType::Asphere => return intersect_asphere(surface, origin, dir),
        SurfaceType::Biconic => return intersect_biconic(surface, origin, dir),
        _ => {}
    }
    intersect_plane_or_round(surface.kind, surface.vz(), surface.radius, surface.axis, origin, dir)
}

fn intersect_plane_or_round(kind: SurfaceType, vz: f64, r: f64, axis: Option<f64>, origin: &Vec3, dir: &Vec3) -> f64 {
    let dz = dir[2];
    if !matches!(kind, SurfaceType::Sphere | SurfaceType::Cylinder) || r == 0.0 {
        if dz == 0.0 {
            return -1.0;
        }
        let t = (vz - origin[2]) / dz;
        return if t >= -T_EPS { t.max(0.0) } else { -1.0 };
    }
    let cz = vz + r;
    let t0 = if dz != 0.0 { (vz - origin[2]) / dz } else { 0.0 };
    let ox = origin[0] + t0 * dir[0];
    let oy = origin[1] + t0 * dir[1];
    let oz = origin[2] + t0 * dz - cz;
    if kind == SurfaceType::Cylinder {
        let a = axis.unwrap_or(0.0);
        let (ca, sa) = (a.cos(), a.sin());
        return hemisphere_root(ox * ca + oy * sa, 0.0, oz, dir[0] * ca + dir[1] * sa, 0.0, dz, r, t0);
    }
    hemisphere_root(ox, oy, oz, dir[0], dir[1], dz, r, t0)
}

fn intersect_plane(vz: f64, origin: &Vec3, dir: &Vec3) -> f64 {
    intersect_plane_or_round(SurfaceType::Flat, vz, 0.0, None, origin, dir)
}

/// Unit surface normal at a point on the surface, pointing toward -z near the vertex.
pub fn surface_normal(surface: &Surface, point: &Vec3) -> Vec3 {
    let n = nominal_normal(surface, point);
    match &surface.figure {
        Some(f) if n[2] != 0.0 => {
            // The gradient of the figure height adds to the sag's gradient (dz/dx, dz/dy), the normal (dz/dx, dz/dy, -1) normalized.
            let g = figure_gradient(f, point[0], point[1]);
            let (gx, gy) = (n[0] / -n[2] + g[0], n[1] / -n[2] + g[1]);
            let l = hypot3(gx, gy, 1.0);
            [gx / l, gy / l, -1.0 / l]
        }
        _ => n,
    }
}

/// The rms height of the unit value noise of a figure's irregularity (crate::wallsurface::wall_noise): sqrt(1 / 12) times 26 / 35, the variance of a lattice value times the mean of (1 - s)^2 + s^2 of the smoothstep s along each axis.
pub const FIGURE_NOISE_RMS: f64 = 0.214_418_211_961_437_47;

/// Lattice cells of the irregularity's noise in v, large enough that the noise does not repeat over a lens.
pub const FIGURE_NOISE_CELLS: u32 = 1 << 30;

/// The gradient (dh/dx, dh/dy) of a figure's height at lens point (x, y): the ripple h = a sin(2 pi r / P), r = hypot(x, y), plus the irregularity h = A N(x / L, y / L), N the unit value noise and A the rms height over FIGURE_NOISE_RMS.
pub fn figure_gradient(f: &crate::lens::Figure, x: f64, y: f64) -> [f64; 2] {
    let mut g = [0.0; 2];
    if f.rings_nm != 0.0 && f.rings_period_mm > 0.0 {
        let r = x.hypot(y);
        if r > 0.0 {
            let k = 2.0 * std::f64::consts::PI / f.rings_period_mm;
            let dr = f.rings_nm * 1e-6 * k * (k * r).cos();
            g[0] += dr * x / r;
            g[1] += dr * y / r;
        }
    }
    if f.irregularity_nm != 0.0 && f.irregularity_mm > 0.0 {
        let l = f.irregularity_mm;
        let n = crate::wallsurface::wall_noise(x / l, y / l, FIGURE_NOISE_CELLS, f.seed);
        let a = f.irregularity_nm * 1e-6 / FIGURE_NOISE_RMS / l;
        g[0] += a * n[1];
        g[1] += a * n[2];
    }
    g
}

/// The unit normal of a surface without its figure error, pointing toward -z near the vertex.
fn nominal_normal(surface: &Surface, point: &Vec3) -> Vec3 {
    let r = surface.radius;
    match surface.kind {
        SurfaceType::Biconic => {
            let Some(g) = biconic_sag(surface, point[0], point[1]) else { return [0.0, 0.0, -1.0] };
            let l = (g.gx * g.gx + g.gy * g.gy + 1.0).sqrt();
            return [g.gx / l, g.gy / l, -1.0 / l];
        }
        SurfaceType::Asphere => {
            let Some(g) = asphere_sag(surface, point[0] * point[0] + point[1] * point[1]) else { return [0.0, 0.0, -1.0] };
            let nx = 2.0 * g.slope * point[0];
            let ny = 2.0 * g.slope * point[1];
            let l = (nx * nx + ny * ny + 1.0).sqrt();
            return [nx / l, ny / l, -1.0 / l];
        }
        _ => {}
    }
    if !matches!(surface.kind, SurfaceType::Sphere | SurfaceType::Cylinder) || r == 0.0 {
        return [0.0, 0.0, -1.0];
    }
    let cz = surface.vz() + r;
    if surface.kind == SurfaceType::Cylinder {
        let (ca, sa) = axis_cos_sin(surface);
        let u = (point[0] * ca + point[1] * sa) / r;
        return [u * ca, u * sa, (point[2] - cz) / r];
    }
    [point[0] / r, point[1] / r, (point[2] - cz) / r]
}

fn dot(a: &Vec3, b: &Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Normalizes a vector with the length JavaScript `Math.hypot` gives.
pub fn normalize(v: &Vec3) -> Vec3 {
    let l = hypot3(v[0], v[1], v[2]);
    [v[0] / l, v[1] / l, v[2] / l]
}

/// Refracts a unit direction at a surface with a unit normal (either facing) from index n1 into n2; None past the critical angle.
pub fn refract(dir: &Vec3, normal: &Vec3, n1: f64, n2: f64) -> Option<Vec3> {
    let (mut nx, mut ny, mut nz) = (normal[0], normal[1], normal[2]);
    let mut cos_i = -(dir[0] * nx + dir[1] * ny + dir[2] * nz);
    if cos_i < 0.0 {
        nx = -nx;
        ny = -ny;
        nz = -nz;
        cos_i = -cos_i;
    }
    let eta = n1 / n2;
    let k = 1.0 - eta * eta * (1.0 - cos_i * cos_i);
    if k < 0.0 {
        return None;
    }
    let f = eta * cos_i - k.sqrt();
    Some([eta * dir[0] + f * nx, eta * dir[1] + f * ny, eta * dir[2] + f * nz])
}

/// Reflects a direction about a normal; the normal may face either way.
pub fn reflect(dir: &Vec3, normal: &Vec3) -> Vec3 {
    let d2 = 2.0 * dot(dir, normal);
    [dir[0] - d2 * normal[0], dir[1] - d2 * normal[1], dir[2] - d2 * normal[2]]
}

// Amplitude reflection coefficients for s and p polarization: rs = (na ca - nb cb) / (na ca + nb cb), rp = (nb ca - na cb) / (nb ca + na cb).
fn amplitudes(na: f64, ca: f64, nb: f64, cb: f64) -> (f64, f64) {
    let rs = (na * ca - nb * cb) / (na * ca + nb * cb);
    let rp = (nb * ca - na * cb) / (nb * ca + na * cb);
    (rs, rp)
}

/// Unpolarized reflectance of a stack coating between n1 and n2 by the characteristic matrix method (Macleod, Thin-Film Optical Filters, 4th ed., chapter 2).
#[allow(clippy::too_many_arguments)]
pub fn stack_reflectance(n1: f64, n2: f64, ci: f64, ct: f64, sin2_i: f64, layers: &[CoatingLayer], lambda_nm: f64, from_outer: bool) -> f64 {
    let (rs, rp) = stack_reflectance_sp(n1, n2, ci, ct, sin2_i, layers, lambda_nm, from_outer);
    (0.5 * (rs + rp)).clamp(0.0, 1.0)
}

/// (Rs, Rp), the s and p reflectances of a stack coating that stack_reflectance averages.
#[allow(clippy::too_many_arguments)]
pub fn stack_reflectance_sp(n1: f64, n2: f64, ci: f64, ct: f64, sin2_i: f64, layers: &[CoatingLayer], lambda_nm: f64, from_outer: bool) -> (f64, f64) {
    let count = layers.len();
    let s2 = n1 * n1 * sin2_i;
    let (mut sa, mut sb, mut sc, mut sd) = (1.0, 0.0, 0.0, 1.0);
    let (mut pa, mut pb, mut pc, mut pd) = (1.0, 0.0, 0.0, 1.0);
    for j in 0..count {
        let l = if from_outer { j } else { count - 1 - j };
        let layer = &layers[l];
        let n = layer.index_at(lambda_nm);
        let n2l = n * n;
        let q = 1.0 - s2 / n2l;
        let kd = (2.0 * std::f64::consts::PI * layer.thickness_nm) / lambda_nm;
        let (cd, g);
        if q >= 0.0 {
            let delta = kd * n * q.sqrt();
            cd = delta.cos();
            g = if delta == 0.0 { kd } else { (kd * delta.sin()) / delta };
        } else {
            let x = kd * n * (-q).sqrt();
            cd = x.cosh();
            g = if x == 0.0 { kd } else { (kd * x.sinh()) / x };
        }
        let sbl = g;
        let scl = n2l * q * g;
        let pbl = n2l * g;
        let pcl = q * g;
        let sa1 = sa * cd - sb * scl;
        let sb1 = sa * sbl + sb * cd;
        let sc1 = sc * cd + sd * scl;
        sd = sd * cd - sc * sbl;
        sa = sa1;
        sb = sb1;
        sc = sc1;
        let pa1 = pa * cd - pb * pcl;
        let pb1 = pa * pbl + pb * cd;
        let pc1 = pc * cd + pd * pcl;
        pd = pd * cd - pc * pbl;
        pa = pa1;
        pb = pb1;
        pc = pc1;
    }
    let r_of = |a: f64, b: f64, c: f64, d: f64, e_in: f64, e_out: f64| {
        let nr = e_in * a - d * e_out;
        let ni = e_in * b * e_out - c;
        let dr = e_in * a + d * e_out;
        let di = e_in * b * e_out + c;
        (nr * nr + ni * ni) / (dr * dr + di * di)
    };
    (r_of(sa, sb, sc, sd, n1 * ci, n2 * ct), r_of(pa, pb, pc, pd, ci / n1, ct / n2))
}

/// Reflectance and transmittance of an interface; R + T = 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fresnel {
    pub r: f64,
    pub t: f64,
}

/// (Rs, Rp), the s and p reflectances from index n1 into n2 at incidence cosine cos_i, with a coating, each in [0, 1]; fresnelSP in core/trace.js.
/// Uncoated: the exact Fresnel equations; past the critical angle both are 1.
/// Quarter wave: the two beam model of Hullin et al. 2011 section 4.2, falling back to uncoated when the angle in the layer is past its critical angle.
/// Stack: the characteristic matrix result, with `from_outer` false when the ray arrives from the substrate side.
/// Table: the stack result of the equivalent layer of the measured reflectance at lambda_nm, derived in air against the substrate (n2 from the outer side, else n1) and placed between n1 and n2.
pub fn fresnel_sp(n1: f64, n2: f64, cos_i: f64, coating: &Coating, lambda_nm: f64, from_outer: bool) -> (f64, f64) {
    if let Coating::Preset { .. } = coating {
        return fresnel_sp(n1, n2, cos_i, &resolve_coating_typed(coating), lambda_nm, from_outer);
    }
    let ci = cos_i.abs().min(1.0);
    let sin2_i = (1.0 - ci * ci).max(0.0);
    let sin2_t = (n1 / n2) * (n1 / n2) * sin2_i;
    if sin2_t >= 1.0 {
        return (1.0, 1.0);
    }
    let ct = (1.0 - sin2_t).sqrt();
    match coating {
        Coating::Stack { layers, .. } => {
            let (rs, rp) = stack_reflectance_sp(n1, n2, ci, ct, sin2_i, layers, lambda_nm, from_outer);
            return (rs.clamp(0.0, 1.0), rp.clamp(0.0, 1.0));
        }
        Coating::Table { wavelengths_nm, reflectance, .. } => {
            let ns = if from_outer { n2 } else { n1 };
            let layer = equivalent_layer(table_reflectance(wavelengths_nm, reflectance, lambda_nm), ns, lambda_nm);
            let (rs, rp) = stack_reflectance_sp(n1, n2, ci, ct, sin2_i, std::slice::from_ref(&layer), lambda_nm, from_outer);
            return (rs.clamp(0.0, 1.0), rp.clamp(0.0, 1.0));
        }
        Coating::Quarterwave { n: nc, lambda, .. } if n1 != n2 => {
            let nc = *nc;
            let sin2_c = (n1 / nc) * (n1 / nc) * sin2_i;
            if sin2_c < 1.0 {
                let cc = (1.0 - sin2_c).sqrt();
                let delta = std::f64::consts::PI * (lambda / lambda_nm) * cc;
                let cos_delta = delta.cos();
                let (rs01, rp01) = amplitudes(n1, ci, nc, cc);
                let (rs12, rp12) = amplitudes(nc, cc, n2, ct);
                let a_s = (1.0 - rs01 * rs01) * rs12;
                let a_p = (1.0 - rp01 * rp01) * rp12;
                let rs = rs01 * rs01 + a_s * a_s + 2.0 * rs01 * a_s * cos_delta;
                let rp = rp01 * rp01 + a_p * a_p + 2.0 * rp01 * a_p * cos_delta;
                return (rs.clamp(0.0, 1.0), rp.clamp(0.0, 1.0));
            }
        }
        _ => {}
    }
    let (rs, rp) = amplitudes(n1, ci, n2, ct);
    ((rs * rs).min(1.0), (rp * rp).min(1.0))
}

/// Unpolarized {R, T} of one encounter, the mean of fresnel_sp, with R + T = 1; fresnel in core/trace.js.
/// A path's throughput is not the product of these: trace_ray carries the two polarizations separately.
pub fn fresnel(n1: f64, n2: f64, cos_i: f64, coating: &Coating, lambda_nm: f64, from_outer: bool) -> Fresnel {
    let (rs, rp) = fresnel_sp(n1, n2, cos_i, coating, lambda_nm, from_outer);
    let r = 0.5 * (rs + rp);
    Fresnel { r, t: 1.0 - r }
}

/// True when a ray arrives from the outer side of a surface's coating, the side its layer list starts from.
pub fn arrives_from_outer(surface: &Surface, forward: bool) -> bool {
    forward == !surface.glass.is_air()
}

/// (Rs, Rp) of a wall at incidence cosine cos_i and a wavelength, wallReflectanceSP in core/trace.js: the Fresnel reflectances of a dielectric whose normal incidence reflectance is the wall's, times exp(-(4 pi sigma cos_i / lambda)^2).
pub fn wall_reflectance_sp(wall: &Wall, cos_i: f64, lambda_nm: f64) -> (f64, f64) {
    let root = wall.reflectance.sqrt();
    let n = (1.0 + root) / (1.0 - root);
    let (rs, rp) = fresnel_sp(1.0, n, cos_i, &Coating::None, lambda_nm, true);
    let g = (4.0 * std::f64::consts::PI * wall.roughness_nm * cos_i.abs()) / lambda_nm;
    let att = (-g * g).exp();
    (rs * att, rp * att)
}

/// The ray parameter at which a ray from inside a coaxial cylinder of radius r leaves it, intersectWall in core/trace.js, or -1.
pub fn intersect_wall(r: f64, origin: &Vec3, dir: &Vec3) -> f64 {
    let a = dir[0] * dir[0] + dir[1] * dir[1];
    if a == 0.0 {
        return -1.0;
    }
    let b = origin[0] * dir[0] + origin[1] * dir[1];
    let c = origin[0] * origin[0] + origin[1] * origin[1] - r * r;
    let disc = b * b - a * c;
    if disc < 0.0 {
        return -1.0;
    }
    let t = (-b + disc.sqrt()) / a;
    if t >= -T_EPS {
        t.max(0.0)
    } else {
        -1.0
    }
}

/// The largest radius over the wall radius on the straight leg from a to b inside the wall's z range, wallLegRatio in core/trace.js; 0 when the leg misses the range.
pub fn wall_leg_ratio(wall: &Wall, a: &Vec3, b: &Vec3, skip_a: bool, skip_b: bool) -> f64 {
    let dz = b[2] - a[2];
    let lo = a[2].min(b[2]).max(wall.z_start_mm);
    let hi = a[2].max(b[2]).min(wall.z_end_mm);
    if lo > hi {
        return 0.0;
    }
    let radius_at = |z: f64| {
        let t = if dz == 0.0 { 0.0 } else { (z - a[2]) / dz };
        (a[0] + t * (b[0] - a[0])).hypot(a[1] + t * (b[1] - a[1]))
    };
    let (za, zb) = if dz >= 0.0 { (lo, hi) } else { (hi, lo) };
    let mut r: f64 = 0.0;
    if !skip_a {
        r = r.max(radius_at(za));
    }
    if !skip_b {
        r = r.max(radius_at(zb));
    }
    r / wall.radius_mm
}

/// Result of tracing one ray.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceResult {
    pub alive: bool,
    /// The ray at its last surface hit (or where it died).
    pub pos: Vec3,
    pub dir: Vec3,
    /// Mean over the s and p polarizations of the product of Fresnel factors along the path, 0 when the ray is vignetted, misses, or is totally internally reflected.
    pub throughput: f64,
    /// Hit on the stop plane over the stop semi diameter at the first stop crossing, None if the ray died before it.
    pub stop_uv: Option<[f64; 2]>,
    /// Throughput of the light arriving at the first stop crossing, 0 when the ray died before it.
    pub stop_throughput: f64,
    /// Encounter index at which the ray left a surface's semi diameter, -1 for any other death and for a live ray (the rim loss ledger, cutoff.rs).
    pub rim: i32,
    /// Throughput of the light arriving at that rim (1 without Fresnel factors), 0 when rim is -1.
    pub rim_throughput: f64,
}

/// Options of trace_ray: precomputed media and sequence, and geometry only tracing.
#[derive(Debug, Clone, Copy, Default)]
pub struct TraceOptions<'a> {
    pub media: Option<&'a [f64]>,
    pub sequence: Option<&'a [Encounter]>,
    pub geometry_only: bool,
    /// Tilt of the normal of a wall the path reflects at, a slope pair in radians along the axis and around the circumference; None is the smooth cylinder (options.wallTilt of traceRay in core/trace.js).
    pub wall_tilt: Option<[f64; 2]>,
    /// Tilts the wall's normal by the waviness field's slopes at each ray's own hit (wall_slopes), the surface ray by ray (options.wallFacets).
    pub wall_facets: bool,
}

/// Traces one ray through the lens along a path (None for the direct path).
/// `origin` is in the lens frame in front of the first surface and `dir` points toward +z; it is normalized here.
/// Every surface clips the ray at its semi diameter on every pass, the stop included; the sensor plane reflects with sensor_reflectance and never clips.
/// The stop does not refract when the media on both sides match.
/// With `geometry_only` the Fresnel factors are skipped and throughput is 1 for a ray that reaches its last surface.
pub fn trace_ray(lens: &Lens, origin: &Vec3, dir: &Vec3, lambda_nm: f64, path: Option<&GhostPath>, options: TraceOptions) -> Result<TraceResult, TraceError> {
    let media_owned;
    let n: &[f64] = match options.media {
        Some(m) => m,
        None => {
            media_owned = medium_indices(lens, lambda_nm)?;
            &media_owned
        }
    };
    let seq_owned;
    let seq: &[Encounter] = match options.sequence {
        Some(s) => s,
        None => {
            seq_owned = encounter_sequence(lens, path)?;
            &seq_owned
        }
    };
    Ok(trace_sequence_with(lens, origin, dir, lambda_nm, n, seq, !options.geometry_only, options.wall_tilt.unwrap_or([0.0, 0.0]), options.wall_facets))
}

/// trace_ray with media and sequence given, which cannot fail.
pub fn trace_sequence(lens: &Lens, origin: &Vec3, dir: &Vec3, lambda_nm: f64, n: &[f64], seq: &[Encounter], fresnel_on: bool) -> TraceResult {
    trace_sequence_with(lens, origin, dir, lambda_nm, n, seq, fresnel_on, [0.0, 0.0], false)
}

/// trace_sequence with the walls' normals tilted by the slope pair `wall_tilt` in radians, or with `wall_facets` by the waviness field at each hit (TraceOptions).
#[allow(clippy::too_many_arguments)]
pub fn trace_sequence_with(
    lens: &Lens,
    origin: &Vec3,
    dir: &Vec3,
    lambda_nm: f64,
    n: &[f64],
    seq: &[Encounter],
    fresnel_on: bool,
    wall_tilt: [f64; 2],
    wall_facets: bool,
) -> TraceResult {
    let mut p = *origin;
    let mut d = normalize(dir);
    // Throughput of the s and p polarizations, averaged at the end.
    let mut ts = 1.0;
    let mut tp = 1.0;
    let mut stop_uv: Option<[f64; 2]> = None;
    let mut stop_throughput = 0.0;
    let count = lens.surfaces.len();
    let dead = |p: Vec3, d: Vec3, stop_uv: Option<[f64; 2]>, stop_throughput: f64| TraceResult {
        alive: false,
        pos: p,
        dir: d,
        throughput: 0.0,
        stop_uv,
        stop_throughput,
        rim: -1,
        rim_throughput: 0.0,
    };
    // Walls block every leg that reaches past them within their z range; on_wall is the wall the ray last reflected at.
    // The lens hood (lens.hood_aperture, hoodAperture in core/rig.js): a ray outside its front opening never reaches the lens.
    if let Some(hood) = lens.hood_aperture {
        if d[2] > 0.0 {
            let t = (hood.z - p[2]) / d[2];
            if (p[0] + t * d[0]).hypot(p[1] + t * d[1]) > hood.radius {
                return dead(p, d, stop_uv, stop_throughput);
            }
        }
    }
    let walls = lens.wall_list();
    let mut on_wall: Option<usize> = None;
    let blocked = |a: &Vec3, b: &Vec3, from: Option<usize>, at: Option<usize>| {
        walls.iter().enumerate().any(|(w, wall)| wall_leg_ratio(wall, a, b, from == Some(w), at == Some(w)) > 1.0)
    };
    for (ei, e) in seq.iter().enumerate() {
        let k = e.surface;
        if k > count {
            // A coaxial wall met from inside: within its z range, reflected about the inward radial normal.
            let n = k - count - 1;
            let Some(w) = walls.get(n) else {
                return dead(p, d, stop_uv, stop_throughput);
            };
            let t = intersect_wall(w.radius_mm, &p, &d);
            if t < 0.0 {
                return dead(p, d, stop_uv, stop_throughput);
            }
            let hit = [p[0] + t * d[0], p[1] + t * d[1], p[2] + t * d[2]];
            let from = p;
            p = hit;
            if hit[2] < w.z_start_mm || hit[2] > w.z_end_mm || blocked(&from, &hit, on_wall, Some(n)) {
                return dead(p, d, stop_uv, stop_throughput);
            }
            on_wall = Some(n);
            // The wall's surface (core/wallsurface.js): the normal is the smooth cylinder's, tilted by wall_tilt, or with wall_facets by the field's slopes at this hit, and on a grooved wall the ray leaves in the path's groove order with that order's share of the light.
            let tilt = if wall_facets { crate::wallsurface::wall_slopes(w, &hit) } else { wall_tilt };
            let normal = crate::wallsurface::wall_tilted_normal(&hit, [-hit[0] / w.radius_mm, -hit[1] / w.radius_mm, 0.0], tilt[0], tilt[1]);
            let cos_i = dot(&d, &normal).abs();
            if fresnel_on {
                let (rs, rp) = wall_reflectance_sp(w, cos_i, lambda_nm);
                ts *= rs;
                tp *= rp;
            }
            let spec = normalize(&reflect(&d, &normal));
            if crate::wallsurface::has_grooves(w) {
                let m = e.order;
                let Some((dir, weight)) = crate::wallsurface::groove_order(w, &spec, cos_i, &hit, lambda_nm, m) else {
                    return dead(p, d, stop_uv, stop_throughput);
                };
                if fresnel_on {
                    ts *= weight;
                    tp *= weight;
                }
                d = dir;
            } else {
                d = spec;
            }
            continue;
        }
        if k == count {
            // The sensor plane: flat, no edge, reflects with the sensor reflectance.
            let Some(plane) = lens.sensor_plane.as_ref() else {
                return dead(p, d, stop_uv, stop_throughput);
            };
            let t = intersect_plane(plane.z, &p, &d);
            if t < 0.0 {
                return dead(p, d, stop_uv, stop_throughput);
            }
            let hit = [p[0] + t * d[0], p[1] + t * d[1], p[2] + t * d[2]];
            if !walls.is_empty() && blocked(&p, &hit, on_wall, None) {
                return dead(hit, d, stop_uv, stop_throughput);
            }
            on_wall = None;
            p = hit;
            // Outside the active area the light falls on the sensor package and is lost, as at a rim.
            if let Some(a) = plane.active_area {
                if (p[0] - a.x).abs() > a.half_width || (p[1] - a.y).abs() > a.half_height {
                    return TraceResult { rim: ei as i32, rim_throughput: 0.5 * (ts + tp), ..dead(p, d, stop_uv, stop_throughput) };
                }
            }
            if fresnel_on {
                let r_sensor = sensor_reflectance(plane, lambda_nm);
                ts *= r_sensor;
                tp *= r_sensor;
            }
            d = normalize(&reflect(&d, &[0.0, 0.0, -1.0]));
            continue;
        }
        let s = &lens.surfaces[k];
        let t = intersect_surface(s, &p, &d);
        if t < 0.0 {
            return dead(p, d, stop_uv, stop_throughput);
        }
        let hit = [p[0] + t * d[0], p[1] + t * d[1], p[2] + t * d[2]];
        if !walls.is_empty() && blocked(&p, &hit, on_wall, None) {
            return dead(hit, d, stop_uv, stop_throughput);
        }
        on_wall = None;
        p = hit;
        let sd = s.semi_diameter;
        if e.reflect && s.kind == SurfaceType::Stop {
            // The iris front face: a flat mirror at the stop plane over the closed blade area, between the iris edge and the barrel radius.
            let Some(face) = lens.iris_face.as_ref() else {
                return dead(p, d, stop_uv, stop_throughput);
            };
            let r = hit[0].hypot(hit[1]);
            let edge = crate::iris::polygon_edge_radius(face.blades, face.rotation, face.roundness, face.scale, hit[1].atan2(hit[0])) * sd;
            if r > face.barrel_radius || r <= edge {
                return dead(p, d, stop_uv, stop_throughput);
            }
            if fresnel_on {
                ts *= face.reflectance;
                tp *= face.reflectance;
            }
            d = normalize(&reflect(&d, &[0.0, 0.0, -1.0]));
            continue;
        }
        if hit[0] * hit[0] + hit[1] * hit[1] > sd * sd {
            return TraceResult { rim: ei as i32, rim_throughput: 0.5 * (ts + tp), ..dead(p, d, stop_uv, stop_throughput) };
        }
        let n_before = if e.forward { n[k] } else { n[k + 1] };
        let n_after = if e.forward { n[k + 1] } else { n[k] };
        if s.kind == SurfaceType::Stop {
            if stop_uv.is_none() {
                stop_uv = Some([hit[0] / sd, hit[1] / sd]);
                stop_throughput = 0.5 * (ts + tp);
            }
            if n_before == n_after {
                continue;
            }
        }
        let normal = surface_normal(s, &hit);
        let cos_i = dot(&d, &normal).abs();
        if e.reflect {
            if fresnel_on {
                let (rs, rp) = fresnel_sp(n_before, n_after, cos_i, &s.coating, lambda_nm, arrives_from_outer(s, e.forward));
                ts *= rs;
                tp *= rp;
            }
            d = normalize(&reflect(&d, &normal));
        } else {
            let Some(out) = refract(&d, &normal, n_before, n_after) else {
                return dead(p, d, stop_uv, stop_throughput);
            };
            if fresnel_on {
                let (rs, rp) = fresnel_sp(n_before, n_after, cos_i, &s.coating, lambda_nm, arrives_from_outer(s, e.forward));
                ts *= 1.0 - rs;
                tp *= 1.0 - rp;
            }
            d = normalize(&out);
        }
    }
    // The leg from the last hit to the sensor plane passes the walls behind the last surface.
    if !walls.is_empty() {
        if let Some(plane) = lens.sensor_plane.as_ref() {
            if let Some(end) = propagate_to_z(&p, &d, plane.z) {
                if blocked(&p, &end, on_wall, None) {
                    return dead(p, d, stop_uv, stop_throughput);
                }
            }
        }
    }
    TraceResult { alive: true, pos: p, dir: d, throughput: 0.5 * (ts + tp), stop_uv, stop_throughput, rim: -1, rim_throughput: 0.0 }
}

/// A ray of the direct path traced through every surface without clipping, with its margin at each aperture: positive inside the opening, negative outside, in mm (trace_apertures).
#[derive(Debug, Clone, PartialEq)]
pub struct ApertureTrace {
    /// The ray after the last surface.
    pub pos: Vec3,
    pub dir: Vec3,
    /// The ray's point on the stop in mm, at the first stop crossing.
    pub stop: [f64; 2],
    /// The margin at each aperture, in the order of aperture_names: the hood's front opening (when the lens has a hood), each surface's semi diameter, then each wall (the smallest over the legs within its z range, the leg to the sensor plane included).
    pub margins: Vec<f64>,
}

/// The names of the apertures of trace_apertures, in the order of its margins: "hood", "surface k", "wall n".
pub fn aperture_names(lens: &Lens) -> Vec<String> {
    let mut names = vec![];
    if lens.hood_aperture.is_some() {
        names.push("hood".to_string());
    }
    names.extend((0..lens.surfaces.len()).map(|k| format!("surface {k}")));
    names.extend((0..lens.wall_list().len()).map(|n| format!("wall {n}")));
    names
}

/// Traces one ray of the direct path through every surface in order, the stop included, refracting with the media `n` (medium_indices), without clipping at any aperture; trace_sequence clips the same ray at each aperture whose margin is negative.
/// None where a surface's equation gives no hit or the refraction is total internal reflection, and for a lens without a stop.
/// The stop does not refract when the media on both sides match.
pub fn trace_apertures(lens: &Lens, origin: &Vec3, dir: &Vec3, n: &[f64]) -> Option<ApertureTrace> {
    let mut p = *origin;
    let mut d = normalize(dir);
    let walls = lens.wall_list();
    let mut margins = Vec::with_capacity(lens.surfaces.len() + walls.len() + 1);
    if let Some(hood) = lens.hood_aperture {
        if !(d[2] > 0.0) {
            return None;
        }
        let t = (hood.z - p[2]) / d[2];
        margins.push(hood.radius - (p[0] + t * d[0]).hypot(p[1] + t * d[1]));
    }
    let mut wall_margins: Vec<f64> = walls.iter().map(|w| w.radius_mm).collect();
    let leg = |a: &Vec3, b: &Vec3, wall_margins: &mut Vec<f64>| {
        for (m, w) in wall_margins.iter_mut().zip(walls) {
            let ratio = wall_leg_ratio(w, a, b, false, false);
            if ratio > 0.0 {
                *m = m.min(w.radius_mm * (1.0 - ratio));
            }
        }
    };
    let mut stop = None;
    for (k, s) in lens.surfaces.iter().enumerate() {
        let t = intersect_surface(s, &p, &d);
        if !(t >= 0.0) {
            return None;
        }
        let hit = [p[0] + t * d[0], p[1] + t * d[1], p[2] + t * d[2]];
        leg(&p, &hit, &mut wall_margins);
        p = hit;
        margins.push(s.semi_diameter - p[0].hypot(p[1]));
        if s.kind == SurfaceType::Stop {
            if stop.is_none() {
                stop = Some([p[0], p[1]]);
            }
            if n[k] == n[k + 1] {
                continue;
            }
        }
        d = normalize(&refract(&d, &surface_normal(s, &p), n[k], n[k + 1])?);
    }
    if !walls.is_empty() {
        if let Some(end) = lens.sensor_plane.as_ref().and_then(|plane| propagate_to_z(&p, &d, plane.z)) {
            leg(&p, &end, &mut wall_margins);
        }
    }
    margins.extend(wall_margins);
    Some(ApertureTrace { pos: p, dir: d, stop: stop?, margins })
}

/// The point where a ray from `pos` along `dir` crosses the plane z, or None if it never does.
pub fn propagate_to_z(pos: &Vec3, dir: &Vec3, z: f64) -> Option<Vec3> {
    if dir[2] == 0.0 {
        return None;
    }
    let t = (z - pos[2]) / dir[2];
    if t < 0.0 {
        return None;
    }
    Some([pos[0] + t * dir[0], pos[1] + t * dir[1], z])
}
