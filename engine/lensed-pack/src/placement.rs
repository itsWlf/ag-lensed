// Emitters that come from a picture position in the plate, moved so that their direct path image (chief_ray_image) lands on that position (docs/schema/sources.md, Placement on the plate).
// A USD light's picture position is where its camera, a pinhole at the lens's entrance pupil, puts it on the frame: its direction from the entrance pupil at the image scale for a source at sources.assumedDistanceMm (fieldPosition in core/sources.js).
// A plate source's is the image of its direction at that scale, the pixel it was extracted from, and so is that of a source the tracker carries.
// The lens images that direction elsewhere by its distortion, so the emitter is moved, at its own distance from the camera center, to the direction whose direct path image lands on the picture position.
// That direction is read from a map of the 550 nm chief rays that land on the frame and its overscan, traced back from the sensor through the stop center (crate::stmap::chief_ray_from_sensor): every point of such a ray images on its sensor point, at any distance.
// Where chief_ray_image does not follow that ray at a node of the map in or near the frame (the rims cut it and the image is the centroid of the rays that pass, or its solver misses it), the direction of an emitter whose interpolation weighs that node is taken on by Newton steps on chief_ray_image itself.

use std::borrow::Cow;
use std::sync::Arc;

use lensed_core::bands::for_rows;
use lensed_core::lens::Lens;
use lensed_core::rig::AUTO_FOCUS_LAMBDA_NM;
use lensed_core::sensor::image_scale;
use lensed_core::sources::entrance_pupil_offset;
use lensed_core::trace::medium_indices;
use lensed_core::{paraxial_trace, Emitter, Rig};

use crate::incremental::Recent;
use crate::input::SceneInput;
use crate::optics::{chief_ray_image, normalize3};
use crate::stages::depth_of_field::catmull_rom;
use crate::stmap::{chief_ray_from_sensor, stmap_setup, StmapSetup, STMAP_LAMBDA_NM};
use crate::Error;

// Chief ray map nodes across the frame and its overscan; the rows follow the aspect ratio of that rectangle, at least 2.
pub const PLACEMENT_NODES_X: u32 = 65;

// Distance in sensor pixels within which a node's ray, for a source at sources.assumedDistanceMm, must have its chief_ray_image for the node to be exact.
pub const PLACEMENT_EXACT_PX: f64 = 0.001;

// Newton steps on chief_ray_image after the map's direction, the distance in sensor pixels from the picture position that counts as landed, and the halvings of a step that loses the image or lands farther.
pub const PLACEMENT_STEPS: usize = 8;
pub const PLACEMENT_TOL_PX: f64 = 0.002;
pub const PLACEMENT_HALVINGS: usize = 6;

// The 550 nm chief rays that land on the frame and its overscan (sources.overscan on each side), traced back into the scene through the stop center without clipping.
// Node (i, j) lies at sensor point (-half[0] + 2 half[0] i / (nx - 1), -half[1] + 2 half[1] j / (ny - 1)).
// Each node holds its ray as four numbers, less the pinhole ray of its point: the ray's crossing of the plane z = pupil_z in x and y, and its slopes (dx / -dz, dy / -dz) less the pinhole slopes (-x / across, -y / down) of the image scale `scale`.
// The pinhole ray of a sensor point crosses that plane on the axis.
// `exact` is true at a node whose ray, for a source at sources.assumedDistanceMm, has its chief_ray_image within PLACEMENT_EXACT_PX of the node; it is checked at the nodes within two node spacings of the frame, whose half sizes are `frame`, and is false at the others.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementMap {
    pub nodes: [u32; 2],
    pub half: [f64; 2],
    pub frame: [f64; 2],
    pub scale: [f64; 2],
    pub pupil_z: f64,
    // Row major over the nodes.
    pub offset: Vec<[f64; 4]>,
    pub exact: Vec<bool>,
}

// The four weights and node indices of a cubic interpolation along one axis.
type Taps = ([f64; 4], [usize; 4]);

impl PlacementMap {
    // The pinhole slopes of sensor point (x, y): the slopes of the direction whose pinhole image at the image scale lies there.
    pub fn pinhole_slopes(&self, x: f64, y: f64) -> [f64; 2] {
        [-x / self.scale[0], -y / self.scale[1]]
    }

    // The nearest point of the frame and its overscan to sensor point (x, y).
    pub fn clamp(&self, x: f64, y: f64) -> [f64; 2] {
        [x.clamp(-self.half[0], self.half[0]), y.clamp(-self.half[1], self.half[1])]
    }

    // The nearest point of the frame to sensor point (x, y).
    pub fn clamp_frame(&self, x: f64, y: f64) -> [f64; 2] {
        [x.clamp(-self.frame[0], self.frame[0]), y.clamp(-self.frame[1], self.frame[1])]
    }

    fn stencil(&self, x: f64, y: f64) -> (Taps, Taps) {
        (catmull_rom((x + self.half[0]) / (2.0 * self.half[0]), self.nodes[0]), catmull_rom((y + self.half[1]) / (2.0 * self.half[1]), self.nodes[1]))
    }

    // The ray's offset from the pinhole ray at sensor point (x, y) of the frame and its overscan: Catmull-Rom across the nodes.
    pub fn offset_at(&self, x: f64, y: f64) -> [f64; 4] {
        let ((wx, ix), (wy, iy)) = self.stencil(x, y);
        let mut o = [0.0f64; 4];
        for (a, &j) in iy.iter().enumerate() {
            for (b, &i) in ix.iter().enumerate() {
                let n = self.offset[j * self.nodes[0] as usize + i];
                for c in 0..4 {
                    o[c] += wy[a] * wx[b] * n[c];
                }
            }
        }
        o
    }

    // True when every node the interpolation at (x, y) weighs is exact.
    pub fn exact_at(&self, x: f64, y: f64) -> bool {
        let ((wx, ix), (wy, iy)) = self.stencil(x, y);
        iy.iter().zip(wy).all(|(&j, a)| a == 0.0 || ix.iter().zip(wx).all(|(&i, b)| b == 0.0 || self.exact[j * self.nodes[0] as usize + i]))
    }

    // The chief ray whose image is sensor point (x, y): its crossing of the plane z = pupil_z and its direction toward the scene (sx, sy, -1), not normalized.
    pub fn ray_at(&self, x: f64, y: f64) -> ([f64; 3], [f64; 3]) {
        let o = self.offset_at(x, y);
        let s = self.pinhole_slopes(x, y);
        ([o[0], o[1], self.pupil_z], [s[0] + o[2], s[1] + o[3], -1.0])
    }

    // The derivatives of the ray's slopes by the sensor point at (x, y), [dsx/dx, dsx/dy, dsy/dx, dsy/dy], by central differences of a hundredth of the node spacing.
    pub fn slope_jacobian(&self, x: f64, y: f64) -> [f64; 4] {
        let hx = 0.01 * 2.0 * self.half[0] / (self.nodes[0] - 1) as f64;
        let hy = 0.01 * 2.0 * self.half[1] / (self.nodes[1] - 1) as f64;
        let slope = |x: f64, y: f64| self.ray_at(x, y).1;
        let (a, b) = (slope(x + hx, y), slope(x - hx, y));
        let (c, d) = (slope(x, y + hy), slope(x, y - hy));
        [(a[0] - b[0]) / (2.0 * hx), (c[0] - d[0]) / (2.0 * hy), (a[1] - b[1]) / (2.0 * hx), (c[1] - d[1]) / (2.0 * hy)]
    }
}

// The chief ray map nodes across and down a rectangle of `half` half sizes in mm.
pub fn placement_nodes(half: [f64; 2]) -> [u32; 2] {
    let ny = (PLACEMENT_NODES_X as f64 * half[1] / half[0].max(1e-12)).round().max(2.0) as u32;
    [PLACEMENT_NODES_X, ny]
}

// The chief ray map of a normalized rig: one chief_ray_from_sensor trace per node at STMAP_LAMBDA_NM (550 nm), the wavelength of chief_ray_image, and one chief_ray_image of its ray.
// A node whose ray cannot be traced takes the offset of the nearest node that has one and is not exact; with no ray at all the map is an error.
pub fn placement_map(rig: &Rig) -> Result<PlacementMap, Error> {
    let lens = &rig.lens;
    let setup = stmap_setup(rig)?;
    let media = medium_indices(lens, STMAP_LAMBDA_NM)?;
    let para = paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM)?;
    let [across, down] = image_scale(rig, Some(rig.sources.assumed_distance_mm))?;
    let scale = [across.abs(), down.abs()];
    let k = 0.5 + rig.sources.overscan.max(0.0);
    let half = [k * rig.sensor.width, k * rig.sensor.height];
    let nodes = placement_nodes(half);
    let (nx, ny) = (nodes[0] as usize, nodes[1] as usize);
    let pupil_z = para.entrance_pupil_z;
    let point = |i: usize, j: usize| [-half[0] + 2.0 * half[0] * i as f64 / (nx - 1) as f64, -half[1] + 2.0 * half[1] * j as f64 / (ny - 1) as f64];
    let frame = [0.5 * rig.sensor.width, 0.5 * rig.sensor.height];
    let reach = [frame[0] + 4.0 * half[0] / (nx - 1) as f64, frame[1] + 4.0 * half[1] / (ny - 1) as f64];
    let tol = PLACEMENT_EXACT_PX * rig.sensor.width / rig.sensor.cols as f64;
    let mut solved: Vec<Option<([f64; 4], bool)>> = vec![None; nx * ny];
    for_rows(&mut solved, nx, |j, row| {
        for (i, out) in row.iter_mut().enumerate() {
            let [x, y] = point(i, j);
            *out = trace_node(rig, &setup, &media, x, y, pupil_z, scale).map(|o| {
                if x.abs() > reach[0] || y.abs() > reach[1] {
                    return (o, false);
                }
                // The node's ray carries a source at the assumed distance from the lens origin.
                let ray = ([o[0], o[1], pupil_z], [o[2] - x / scale[0], o[3] - y / scale[1], -1.0]);
                let hit = on_ray(ray, [0.0; 3], Some(rig.sources.assumed_distance_mm)).and_then(|(dir, distance_mm)| {
                    chief_ray_image(rig, &Emitter { dir, distance_mm, ..Default::default() }, AUTO_FOCUS_LAMBDA_NM).ok().flatten()
                });
                (o, hit.is_some_and(|h| (h.x - x).hypot(h.y - y) <= tol))
            });
        }
    });
    let have: Vec<(usize, usize, [f64; 4])> = solved.iter().enumerate().filter_map(|(n, o)| o.map(|o| (n % nx, n / nx, o.0))).collect();
    if have.is_empty() {
        return Err(Error::new("placement: no chief ray of the frame can be traced"));
    }
    let (offset, exact) = solved
        .iter()
        .enumerate()
        .map(|(n, o)| {
            o.unwrap_or_else(|| {
                let (i, j) = (n % nx, n / nx);
                (have.iter().min_by_key(|&&(a, b, _)| a.abs_diff(i).pow(2) + b.abs_diff(j).pow(2)).unwrap().2, false)
            })
        })
        .unzip();
    Ok(PlacementMap { nodes, half, frame, scale, pupil_z, offset, exact })
}

// One node of placement_map: the chief ray landing on sensor point (x, y) as its offset from the pinhole ray, or None.
fn trace_node(rig: &Rig, setup: &StmapSetup, media: &[f64], x: f64, y: f64, pupil_z: f64, scale: [f64; 2]) -> Option<[f64; 4]> {
    let ray = chief_ray_from_sensor(&rig.lens, setup, x, y, media)?;
    let d = ray.d;
    if !(d[2] < 0.0) {
        return None;
    }
    let t = (pupil_z - ray.p[2]) / d[2];
    let (sx, sy) = (d[0] / -d[2], d[1] / -d[2]);
    let o = [ray.p[0] + t * d[0], ray.p[1] + t * d[1], sx + x / scale[0], sy + y / scale[1]];
    o.iter().all(|v| v.is_finite()).then_some(o)
}

// The point on ray (origin, w) at `distance` from `center` on the scene side, as a unit direction from the lens origin and its distance; the ray's direction for no distance.
// None when the ray passes farther from the center than the distance, or the point is not in front of the lens.
fn on_ray(ray: ([f64; 3], [f64; 3]), center: [f64; 3], distance: Option<f64>) -> Option<([f64; 3], Option<f64>)> {
    let (origin, w) = ray;
    let Some(d) = distance else { return Some((normalize3(w), None)) };
    let m = sub(origin, center);
    let (a, b, c) = (dot(w, w), 2.0 * dot(m, w), dot(m, m) - d * d);
    let disc = b * b - 4.0 * a * c;
    if !(disc >= 0.0) {
        return None;
    }
    let t = (-b + disc.sqrt()) / (2.0 * a);
    let p = [origin[0] + t * w[0], origin[1] + t * w[1], origin[2] + t * w[2]];
    let n = dot(p, p).sqrt();
    (n > 0.0 && p[2] < 0.0).then(|| ([p[0] / n, p[1] / n, p[2] / n], Some(n)))
}

// True when the frame shows the plate with the frame's geometry: the depth of field images the plate with depthOfField.compensateDistortion on, or, without it, the plate is not relensed (render.primarySource other than "relensed").
// The depth of field images the plate when it is on and the scene has a plate for it (crate::pack::dof_source).
pub fn plate_keeps_geometry(rig: &Rig, input: &SceneInput) -> bool {
    if rig.depth_of_field.enabled && crate::pack::dof_source(rig, input).is_some() {
        return rig.depth_of_field.compensate_distortion;
    }
    rig.render.primary_source != "relensed"
}

// How an emitter's picture position is found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Picture {
    // A light measured from a 3D camera whose center lensed_core::sources::from_entrance_pupil put at the entrance pupil: a USD light (light_path).
    Camera,
    // A plate source measured from a 3D camera: a source of a position pass (sources.mode "position").
    PositionPass,
    // A plate source whose direction is the pinhole direction of its pixel from the lens origin (lensed_core::sources::emitters_from_luminance), or the tracker's carried form of one.
    Plate,
}

impl Picture {
    // True for a source whose angular radius was measured from its pixels through the pinhole (plate_solid_angle).
    pub fn from_pixels(self) -> bool {
        self != Picture::Camera
    }
}

// The picture of an emitter of a rig, or None for an emitter placed by its direction alone.
// A plate source has a pixel count or is carried by the tracker; with sources.mode "position" it was measured from the camera of a position pass.
// With camera.fit "physical" the sensor does not follow the camera's focal length, so a light measured from a camera keeps its direction.
pub fn picture_of(rig: &Rig, e: &Emitter) -> Option<Picture> {
    let physical = rig.camera.fit == "physical";
    if e.light_path.is_some() {
        return (!physical).then_some(Picture::Camera);
    }
    if !(e.pixel_count.is_some_and(|n| n > 0) || e.carried) {
        return None;
    }
    if rig.sources.mode == "position" {
        return (!physical).then_some(Picture::PositionPass);
    }
    Some(Picture::Plate)
}

// The emitter `e` of picture `picture` of a normalized rig placed through `map`, the camera center `pupil_offset` along the axis from the lens origin (lensed_core::sources::entrance_pupil_offset).
// Its slopes from the camera center are those of the point on the chief ray of its picture position at its distance from the camera center (on_ray).
// Past the frame's overscan they are those of the nearest point of its edge, plus the difference of the pinhole slopes of the two points.
// Where the map is not exact at the nearest point of the frame (PlacementMap::exact_at), they take the change Newton steps on chief_ray_image make at that point (refine), so a light in the frame lands where chief_ray_image draws it and one outside moves with the frame's edge.
// A source measured from its pixels (Picture::from_pixels) takes the angular radius of the solid angle its pixels see through the lens (plate_solid_angle); its radiance does not change.
// An emitter at or behind the camera plane, and one nearer the camera center than the chief ray passes, keeps its direction.
pub fn place(rig: &Rig, map: &PlacementMap, pupil_offset: f64, e: &Emitter, picture: Picture) -> Emitter {
    let center = match picture {
        Picture::Camera | Picture::PositionPass => [0.0, 0.0, pupil_offset],
        Picture::Plate => [0.0; 3],
    };
    // The emitter sits at its unit direction times its distance from the lens origin, as chief_ray_image places it; u is its direction from the camera center.
    let v = normalize3(e.dir);
    let (u, dist) = match e.distance_mm {
        Some(d) if d.is_finite() && d > 0.0 => {
            let p = sub([v[0] * d, v[1] * d, v[2] * d], center);
            let n = dot(p, p).sqrt();
            if !(n > 0.0) {
                return e.clone();
            }
            ([p[0] / n, p[1] / n, p[2] / n], Some(n))
        }
        _ => (v, None),
    };
    if !(u[2] < 0.0) {
        return e.clone();
    }
    // The picture position: the image of u through a pinhole of the image scale (fieldPosition in core/sources.js).
    let p = [map.scale[0] * u[0] / u[2], map.scale[1] * u[1] / u[2]];
    // The slopes of the chief ray's point at sensor point r of the map, continued past its edge.
    let on_chief = |r: [f64; 2]| -> Option<[f64; 2]> {
        let q = map.clamp(r[0], r[1]);
        let (dir, from_origin) = on_ray(map.ray_at(q[0], q[1]), center, dist)?;
        let t = slopes_from(dir, from_origin, center);
        let (sr, sq) = (map.pinhole_slopes(r[0], r[1]), map.pinhole_slopes(q[0], q[1]));
        Some([t[0] + sr[0] - sq[0], t[1] + sr[1] - sq[1]])
    };
    let Some(mut t) = on_chief(p) else { return e.clone() };
    let f = map.clamp_frame(p[0], p[1]);
    if !map.exact_at(f[0], f[1]) {
        if let Some(tf) = on_chief(f) {
            let tr = refine(rig, map, f, tf, center, dist);
            t = [t[0] + tr[0] - tf[0], t[1] + tr[1] - tf[1]];
        }
    }
    let (dir, distance_mm) = emitter_at(t, center, dist);
    let angular_radius = if picture.from_pixels() { e.angular_radius * plate_solid_angle(map, p).sqrt() } else { e.angular_radius };
    Emitter { dir, distance_mm: distance_mm.or(e.distance_mm), angular_radius, ..e.clone() }
}

// The solid angle the pixels around picture position p see through the lens over the one they see through the pinhole of the image scale, at the nearest point q of the frame and its overscan.
// Through the pinhole a sensor area dA sees dA cos^3(theta) / (across down); through the lens it sees dA cos^3(theta') |det(d slopes / d sensor point)| of the chief ray map, theta' the angle of the chief ray's direction (PlacementMap::slope_jacobian).
pub fn plate_solid_angle(map: &PlacementMap, p: [f64; 2]) -> f64 {
    let q = map.clamp(p[0], p[1]);
    let (_, w) = map.ray_at(q[0], q[1]);
    let j = map.slope_jacobian(q[0], q[1]);
    let s = map.pinhole_slopes(q[0], q[1]);
    let lens = (j[0] * j[3] - j[1] * j[2]).abs() * (1.0 + w[0] * w[0] + w[1] * w[1]).powf(-1.5);
    let pinhole = (1.0 + s[0] * s[0] + s[1] * s[1]).powf(-1.5) / (map.scale[0] * map.scale[1]);
    lens / pinhole
}

// The slopes, from the camera center, of the emitter at unit direction `dir` and distance `dist` from the lens origin.
fn slopes_from(dir: [f64; 3], dist: Option<f64>, center: [f64; 3]) -> [f64; 2] {
    let p = match dist {
        Some(d) => sub([dir[0] * d, dir[1] * d, dir[2] * d], center),
        None => dir,
    };
    [p[0] / -p[2], p[1] / -p[2]]
}

// The unit direction from the lens origin and distance of the emitter at slopes t from the camera center, `dist` from it.
fn emitter_at(t: [f64; 2], center: [f64; 3], dist: Option<f64>) -> ([f64; 3], Option<f64>) {
    let u = normalize3([t[0], t[1], -1.0]);
    match dist {
        None => (u, None),
        Some(d) => {
            let p = [center[0] + d * u[0], center[1] + d * u[1], center[2] + d * u[2]];
            let n = dot(p, p).sqrt();
            ([p[0] / n, p[1] / n, p[2] / n], Some(n))
        }
    }
}

// The slopes from the camera center whose direct path image (chief_ray_image) lands on sensor point q: Newton steps from t with the slope derivatives of the map (PlacementMap::slope_jacobian), at most PLACEMENT_STEPS, until within PLACEMENT_TOL_PX; a step that loses the image or lands farther is halved up to PLACEMENT_HALVINGS times.
// Returns the slopes that landed nearest.
fn refine(rig: &Rig, map: &PlacementMap, q: [f64; 2], t: [f64; 2], center: [f64; 3], dist: Option<f64>) -> [f64; 2] {
    let image = |t: [f64; 2]| {
        let (dir, distance_mm) = emitter_at(t, center, dist);
        chief_ray_image(rig, &Emitter { dir, distance_mm, ..Default::default() }, AUTO_FOCUS_LAMBDA_NM).ok().flatten().map(|h| [h.x - q[0], h.y - q[1]])
    };
    let tol = PLACEMENT_TOL_PX * rig.sensor.width / rig.sensor.cols as f64;
    let Some(mut r) = image(t) else { return t };
    let mut t = t;
    for _ in 0..PLACEMENT_STEPS {
        let miss = r[0].hypot(r[1]);
        if miss < tol {
            break;
        }
        // The image moves by the inverse of the slope derivatives at its own point.
        let j = map.slope_jacobian(q[0] + r[0], q[1] + r[1]);
        let mut step = [j[0] * r[0] + j[1] * r[1], j[2] * r[0] + j[3] * r[1]];
        let mut next = None;
        for _ in 0..=PLACEMENT_HALVINGS {
            let tn = [t[0] - step[0], t[1] - step[1]];
            if let Some(rn) = image(tn).filter(|rn| rn[0].hypot(rn[1]) < miss) {
                next = Some((tn, rn));
                break;
            }
            step = [step[0] / 2.0, step[1] / 2.0];
        }
        let Some((tn, rn)) = next else { break };
        t = tn;
        r = rn;
    }
    t
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

// The rig values a chief ray map and a placement depend on: the lens, and the bits of sensor.width, sensor.height, sensor.cols, sensor.z, sensor.focusDistanceMm, sources.assumedDistanceMm, and sources.overscan.
pub type PlacementKey = (Lens, [u64; 7]);

// Most placements kept per map; the kept ones are dropped together when there are more.
pub const PLACEMENT_KEPT: usize = 8192;

// The key of a kept placement: the bits of the emitter's direction, distance, and angular radius, and its picture.
type PlacedKey = ([u64; 5], Picture);

// A kept placement: the placed emitter's direction, distance in mm, and angular radius.
type Placed = ([f64; 3], Option<f64>, f64);

// A chief ray map and the placements made with it, by the bits of the emitter's direction, distance, and angular radius and its picture.
pub struct Kept {
    pub map: Arc<PlacementMap>,
    placed: std::collections::HashMap<PlacedKey, Placed>,
}

// The chief ray maps of the last rigs placed, with their placements.
pub type PlacementCache = Recent<PlacementKey, Kept>;

fn placement_key(rig: &Rig) -> PlacementKey {
    let s = &rig.sensor;
    (
        rig.lens.clone(),
        [s.width, s.height, s.cols as f64, s.z.mm(), s.focus_distance_mm, rig.sources.assumed_distance_mm, rig.sources.overscan].map(f64::to_bits),
    )
}

// The emitters of a scene as the stages draw them: while the plate keeps the frame's geometry (plate_keeps_geometry), each emitter with a picture (picture_of) placed on it (place), the others as they are.
// The chief ray map is kept in `cache` per rig values it depends on (PlacementKey), and so are the placements made with it.
pub fn placed_emitters<'a>(cache: &mut PlacementCache, rig: &Rig, input: &SceneInput, emitters: &'a [Emitter]) -> Result<Cow<'a, [Emitter]>, Error> {
    if !plate_keeps_geometry(rig, input) || !emitters.iter().any(|e| picture_of(rig, e).is_some()) {
        return Ok(Cow::Borrowed(emitters));
    }
    let kept = cache.entry(placement_key(rig), || Ok(Kept { map: Arc::new(placement_map(rig)?), placed: Default::default() }))?;
    let pupil_offset = entrance_pupil_offset(rig)?;
    if kept.placed.len() > PLACEMENT_KEPT {
        kept.placed.clear();
    }
    let map = kept.map.clone();
    Ok(Cow::Owned(
        emitters
            .iter()
            .map(|e| match picture_of(rig, e) {
                Some(p) => {
                    let bits = [e.dir[0], e.dir[1], e.dir[2], e.distance_mm.unwrap_or(f64::NAN), e.angular_radius].map(f64::to_bits);
                    let (dir, distance_mm, angular_radius) = *kept.placed.entry((bits, p)).or_insert_with(|| {
                        let placed = place(rig, &map, pupil_offset, e, p);
                        (placed.dir, placed.distance_mm, placed.angular_radius)
                    });
                    Emitter { dir, distance_mm, angular_radius, ..e.clone() }
                }
                None => e.clone(),
            })
            .collect(),
    ))
}
