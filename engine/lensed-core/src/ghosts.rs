//! Ghost path enumeration (core/ghosts.js).

use serde::{Deserialize, Serialize};

use crate::lens::{Lens, Surface, SurfaceType};
use crate::rig::ghost_id;
use crate::sensor::{curvature, Section};
use crate::trace::{encounter_sequence, medium_indices, GhostPath, TraceError};

/// Prefix of a sensor reflection ghost id: "s-i" reflects at the sensor plane and then at surface i.
pub const SENSOR_GHOST_PREFIX: &str = "s";

/// Prefix of an iris face ghost id: "f-i" reflects at the front face of the iris blades and then at surface i in front of the stop.
pub const FACE_GHOST_PREFIX: &str = "f";

/// The id "f-i" of the ghost that reflects at the iris front face and then at surface i.
pub fn face_ghost_id(i: usize) -> String {
    format!("{FACE_GHOST_PREFIX}-{i}")
}

/// Prefix of a wall path id: "w-n" is the direct path with one specular reflection off wall n.
pub const WALL_GHOST_PREFIX: &str = "w";

/// True for the id of a wall path, "w-n" or "w-n:+m" and "w-n:-m": the paths the barrel layer holds, isWallGhostId in core/ghosts.js.
pub fn is_wall_ghost_id(id: &str) -> bool {
    id.strip_prefix(WALL_GHOST_PREFIX).is_some_and(|rest| rest.starts_with('-'))
}

/// The id "w-n" of the path that reflects once off wall n.
pub fn wall_ghost_id(n: usize) -> String {
    format!("{WALL_GHOST_PREFIX}-{n}")
}

/// The id of wall n's path in groove order m, wallGhostId in core/ghosts.js: "w-n" for order 0, "w-n:+m" and "w-n:-m" otherwise.
pub fn wall_order_ghost_id(n: usize, m: i32) -> String {
    if m == 0 {
        wall_ghost_id(n)
    } else {
        format!("{WALL_GHOST_PREFIX}-{n}:{}{m}", if m > 0 { "+" } else { "" })
    }
}

/// Separator of a cavity ghost id: "i-jxn" bounces n times between surfaces i and j.
pub const CAVITY_MARK: &str = "x";

/// The id "s-i" of the ghost that reflects at the sensor plane and then at surface i.
pub fn sensor_ghost_id(i: usize) -> String {
    format!("{SENSOR_GHOST_PREFIX}-{i}")
}

/// True for a surface with power in one section only or different power in the two: a cylinder, or a biconic with different radii.
pub fn is_anamorphic_surface(s: &Surface) -> bool {
    match s.kind {
        SurfaceType::Cylinder => true,
        SurfaceType::Biconic => s.radius_x != s.radius_y,
        _ => false,
    }
}

/// One ghost: its id and path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ghost {
    pub id: String,
    #[serde(rename = "reflectAt", default)]
    pub reflect_at: Vec<usize>,
    /// The wall of a wall path "w-n", with reflect_at empty.
    #[serde(rename = "wallAt", default, skip_serializing_if = "Option::is_none")]
    pub wall_at: Option<usize>,
    /// The groove order of a wall path of a grooved wall, None for order 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i32>,
}

impl Ghost {
    /// The path of the ghost.
    pub fn path(&self) -> GhostPath {
        match self.wall_at {
            Some(n) => GhostPath::wall_order(n, self.order.unwrap_or(0)),
            None => GhostPath::reflections(self.reflect_at.clone()),
        }
    }
}

/// Every ghost of a lens (`enumerateGhosts`): first the lens ghosts "i-j" (i < j, by i then j), then the sensor ghosts "s-i" when the lens has a sensor plane,
/// then for max_reflections above 2 the cavity ghosts "i-jxn" between pairs of anamorphic surfaces, n from 2 to max_reflections / 2,
/// then the iris face ghosts "f-i" when the lens has an iris front face (iris.faceReflectance above 0).
/// The stop is excluded everywhere and keeps its place in the numbering.
pub fn enumerate_ghosts(lens: &Lens, max_reflections: u32) -> Vec<Ghost> {
    let refractive: Vec<usize> = lens.surfaces.iter().enumerate().filter(|(_, s)| s.kind != SurfaceType::Stop).map(|(k, _)| k).collect();
    let mut out = vec![];
    for a in 0..refractive.len() {
        for b in a + 1..refractive.len() {
            let (i, j) = (refractive[a], refractive[b]);
            out.push(Ghost { id: ghost_id(i, j), reflect_at: vec![j, i], wall_at: None, order: None });
        }
    }
    if lens.sensor_plane.is_some() {
        let sensor = lens.surfaces.len();
        for &i in &refractive {
            out.push(Ghost { id: sensor_ghost_id(i), reflect_at: vec![sensor, i], wall_at: None, order: None });
        }
    }
    let anamorphic: Vec<usize> = refractive.iter().copied().filter(|&k| is_anamorphic_surface(&lens.surfaces[k])).collect();
    let mut n = 2;
    while 2 * n <= max_reflections as usize {
        for a in 0..anamorphic.len() {
            for b in a + 1..anamorphic.len() {
                let (i, j) = (anamorphic[a], anamorphic[b]);
                let mut reflect_at = Vec::with_capacity(2 * n);
                for _ in 0..n {
                    reflect_at.push(j);
                    reflect_at.push(i);
                }
                out.push(Ghost { id: format!("{}{CAVITY_MARK}{n}", ghost_id(i, j)), reflect_at, wall_at: None, order: None });
            }
        }
        n += 1;
    }
    // Iris face ghosts come last, when the lens has an iris front face: "f-i" with reflect_at [stop, i] for every refractive surface i in front of the stop.
    if let (Some(_), Some(stop)) = (lens.iris_face.as_ref(), lens.stop_index()) {
        for &i in refractive.iter().filter(|&&i| i < stop) {
            out.push(Ghost { id: face_ghost_id(i), reflect_at: vec![stop, i], wall_at: None, order: None });
        }
    }
    // Wall paths come after them, one per wall, "w-n"; a grooved wall has one per groove order m from -grooveOrders to grooveOrders, "w-n:+m" and "w-n:-m", with order 0 keeping "w-n".
    for (n, w) in lens.wall_list().iter().enumerate() {
        if !crate::wallsurface::has_grooves(w) {
            out.push(Ghost { id: wall_ghost_id(n), reflect_at: vec![], wall_at: Some(n), order: None });
            continue;
        }
        let k = w.groove_orders as i32;
        for m in -k..=k {
            out.push(Ghost { id: wall_order_ghost_id(n, m), reflect_at: vec![], wall_at: Some(n), order: if m == 0 { None } else { Some(m) } });
        }
    }
    out
}

/// Parses a ghost id into a path (`ghostPath`); "s-i" needs the lens for the sensor plane index.
pub fn ghost_path(id: &str, lens: Option<&Lens>) -> Result<GhostPath, String> {
    if let Some(d) = id.strip_prefix("w-") {
        let (wall, order) = match d.split_once(':') {
            Some((w, o)) => (w, Some(o)),
            None => (d, None),
        };
        let signed = |o: &str| o.len() > 1 && (o.starts_with('+') || o.starts_with('-')) && o[1..].bytes().all(|c| c.is_ascii_digit());
        if !wall.is_empty() && wall.bytes().all(|c| c.is_ascii_digit()) && order.is_none_or(signed) {
            let n: usize = wall.parse().map_err(|_| format!("ghost id \"{id}\" is out of range"))?;
            let m: i32 = match order {
                Some(o) => o.trim_start_matches('+').parse().map_err(|_| format!("ghost id \"{id}\" is out of range"))?,
                None => 0,
            };
            return Ok(GhostPath::wall_order(n, m));
        }
    }
    if let Some(d) = id.strip_prefix("f-") {
        if !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()) {
            let stop = lens.and_then(|l| l.stop_index()).ok_or_else(|| format!("ghost id \"{id}\" needs the lens for the stop index"))?;
            let i: usize = d.parse().map_err(|_| format!("ghost id \"{id}\" is out of range"))?;
            return Ok(GhostPath::reflections(vec![stop, i]));
        }
    }
    if let Some(d) = id.strip_prefix("s-") {
        if !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()) {
            let lens = lens.ok_or_else(|| format!("ghost id \"{id}\" needs the lens for the sensor plane index"))?;
            let i: usize = d.parse().map_err(|_| format!("ghost id \"{id}\" is out of range"))?;
            return Ok(GhostPath::reflections(vec![lens.surfaces.len(), i]));
        }
    }
    let bad = || format!("ghost id \"{id}\" must be \"i-j\", \"i-jxn\", \"s-i\", \"f-i\", \"w-n\", or \"w-n:+m\"");
    let (head, n) = match id.split_once('x') {
        Some((h, n)) => (h, Some(n)),
        None => (id, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let (i, j) = head.split_once('-').ok_or_else(bad)?;
    if !digits(i) || !digits(j) || n.is_some_and(|n| !digits(n)) {
        return Err(bad());
    }
    let i: usize = i.parse().map_err(|_| bad())?;
    let j: usize = j.parse().map_err(|_| bad())?;
    let n: usize = match n {
        Some(n) => n.parse().map_err(|_| bad())?,
        None => 1,
    };
    if i >= j {
        return Err(format!("ghost id \"{id}\" needs i < j"));
    }
    if n < 1 {
        return Err(format!("ghost id \"{id}\" needs n >= 1"));
    }
    let mut reflect_at = Vec::with_capacity(2 * n);
    for _ in 0..n {
        reflect_at.push(j);
        reflect_at.push(i);
    }
    Ok(GhostPath::reflections(reflect_at))
}

/// The edge blur of a ghost's iris image in stop UV units, ghostIrisBlur in core/ghosts.js: the Fresnel scale sqrt(lambda L) of the stop's image edge on the sensor over that image's radius there.
/// The stop is imaged through every encounter after the path's first stop crossing by a paraxial trace of two rays from the stop plane, with a reflection as a refraction into the negated index and the sensor plane as a flat mirror.
/// 0 for the direct path and for a lens without a sensor plane; capped at 1 where the stop's image is near the sensor.
pub fn ghost_iris_blur(lens: &Lens, path: Option<&GhostPath>, lambda_nm: f64) -> Result<f64, TraceError> {
    let (Some(path), Some(plane)) = (path, lens.sensor_plane.as_ref()) else { return Ok(0.0) };
    // A wall path is drawn sharp as the direct path is.
    if path.wall_at.is_some() {
        return Ok(0.0);
    }
    let surfaces = &lens.surfaces;
    let seq = encounter_sequence(lens, Some(path))?;
    let n = medium_indices(lens, lambda_nm)?;
    // The first crossing that passes through the stop; a reflection at the iris front face does not pass it.
    let Some(first) = seq.iter().position(|e| e.surface < surfaces.len() && surfaces[e.surface].kind == SurfaceType::Stop && !e.reflect) else {
        return Ok(0.0);
    };
    let stop = seq[first].surface;
    let z_of = |k: usize| if k < surfaces.len() { surfaces[k].vertex_z.unwrap_or(0.0) } else { plane.z };
    // The index is negated while the ray travels toward -z.
    let mut n_cur = if seq[first].forward { n[stop + 1] } else { -n[stop] };
    let mut z_cur = z_of(stop);
    let mut rays = [(0.0f64, 1.0f64), (1.0f64, 0.0f64)];
    for e in &seq[first + 1..] {
        let k = e.surface;
        let dz = z_of(k) - z_cur;
        for r in rays.iter_mut() {
            r.0 += r.1 * dz;
        }
        z_cur = z_of(k);
        let c = if k < surfaces.len() { curvature(&surfaces[k], Section::Y) } else { 0.0 };
        let n_in = n_cur;
        let n_out = if e.reflect || k >= surfaces.len() {
            -n_in
        } else if e.forward {
            n[k + 1]
        } else {
            -n[k]
        };
        for r in rays.iter_mut() {
            r.1 = (n_in * r.1 - r.0 * (n_out - n_in) * c) / n_out;
        }
        n_cur = n_out;
    }
    let (a, b) = (rays[0], rays[1]);
    let zs = plane.z;
    let radius = (b.0 + b.1 * (zs - z_cur)).abs() * surfaces[stop].semi_diameter;
    if !(radius > 0.0) {
        return Ok(1.0);
    }
    let length = if a.1 == 0.0 { f64::INFINITY } else { (z_cur - a.0 / a.1 - zs).abs() };
    let blur = (lambda_nm * 1e-6 * length).sqrt() / radius;
    Ok(if blur.is_finite() { blur.min(1.0) } else { 1.0 })
}

#[cfg(test)]
mod iris_blur_tests {
    use super::*;
    use crate::rig::Rig;

    #[test]
    fn plate_ghost_images_the_stop_at_the_stop() {
        // A plane parallel plate in front of the stop: the ghost between its faces crosses the stop once, after both reflections, and nothing images the stop after that, so L is the stop to sensor distance and the radius the stop's own.
        let rig: serde_json::Value = serde_json::from_str(
            r#"{"lensed": 1, "name": "plate", "lens": {"surfaces": [
            {"type": "flat", "radius": 0, "thickness": 5, "glass": "N-BK7", "semiDiameter": 60, "coating": {"type": "none"}},
            {"type": "flat", "radius": 0, "thickness": 10, "glass": "air", "semiDiameter": 60, "coating": {"type": "none"}},
            {"type": "stop", "radius": 0, "thickness": 20, "glass": "air", "semiDiameter": 10}]},
            "sensor": {"z": 50}}"#,
        )
        .unwrap();
        let rig = Rig::from_value(&rig).unwrap();
        let blur = ghost_iris_blur(&rig.lens, Some(&GhostPath::reflections(vec![1, 0])), 550.0).unwrap();
        let want = (550e-6f64 * 35.0).sqrt() / 10.0;
        assert!((blur - want).abs() < 1e-12, "{blur} vs {want}");
        assert_eq!(ghost_iris_blur(&rig.lens, None, 550.0).unwrap(), 0.0);
    }
}

/// The weight of a ghost pair's meshes on its own grid at `rendered` peak energy, cullFade in core/ghosts.js: 0 below ghosts.minEnergy, 1 at ghosts.cullFadeStops above it or more, and linear in stops between; 1 at or above the threshold when fade_stops is 0.
/// The pair's meshes on the coarse grid of ghosts.culledGridSize take the rest, so a ghost crossing the threshold between frames fades between the two grids instead of switching.
pub fn cull_fade(rendered: f64, min_energy: f64, fade_stops: f64) -> f64 {
    if !(rendered >= min_energy) {
        return 0.0;
    }
    if !(fade_stops > 0.0) {
        return 1.0;
    }
    ((rendered / min_energy).log2() / fade_stops).clamp(0.0, 1.0)
}

/// The grid size a drawn (emitter, ghost) pair is traced at, lodGridSize in core/ghosts.js: the smallest of grid_size, and its cells per side halved (rounded up) again and again, whose cells still span no more than cell_pixels across the pair's extent on the sensor in ghost layer pixels; grid_size when cell_pixels is 0.
pub fn lod_grid_size(grid_size: u32, extent_pixels: f64, cell_pixels: f64) -> u32 {
    if !(cell_pixels > 0.0) || !(extent_pixels >= 0.0) {
        return grid_size;
    }
    // Cells across the extent the allowance asks for, at least one.
    let needed = (extent_pixels / cell_pixels).ceil().max(1.0) as u32;
    let mut cells = grid_size.saturating_sub(1);
    while cells > 1 && cells.div_ceil(2) >= needed {
        cells = cells.div_ceil(2);
    }
    cells + 1
}

#[cfg(test)]
mod lod_tests {
    use super::{cull_fade, lod_grid_size};

    #[test]
    fn cull_fade_is_linear_in_stops_above_the_threshold() {
        // The same cases as tests/edge.test.js.
        assert_eq!(cull_fade(0.5e-5, 1e-5, 1.0), 0.0);
        assert_eq!(cull_fade(f64::NAN, 1e-5, 1.0), 0.0);
        assert_eq!(cull_fade(1e-5, 1e-5, 1.0), 0.0);
        assert!((cull_fade(std::f64::consts::SQRT_2 * 1e-5, 1e-5, 1.0) - 0.5).abs() < 1e-12);
        assert!((cull_fade(2e-5, 1e-5, 2.0) - 0.5).abs() < 1e-12);
        assert_eq!(cull_fade(4e-5, 1e-5, 1.0), 1.0);
        assert_eq!(cull_fade(f64::INFINITY, 1e-5, 1.0), 1.0);
        assert_eq!(cull_fade(1e-5, 1e-5, 0.0), 1.0);
    }

    #[test]
    fn lod_grid_size_halves_down_to_the_extent() {
        // The same cases as tests/ghosts.test.js.
        assert_eq!(lod_grid_size(128, 1000.0, 4.0), 128);
        assert_eq!(lod_grid_size(128, 100.0, 4.0), 33);
        assert_eq!(lod_grid_size(128, 3.0, 4.0), 2);
        assert_eq!(lod_grid_size(128, 100.0, 0.0), 128);
        assert_eq!(lod_grid_size(32, 60.0, 4.0), 17);
    }
}
