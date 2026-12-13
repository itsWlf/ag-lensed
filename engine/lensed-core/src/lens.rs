//! Lens surfaces and the lens of a rig (docs/schema/surfaces.md).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::coatings::Coating;
use crate::glass::Glass;

/// `surface.type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SurfaceType {
    Sphere,
    Flat,
    Stop,
    Asphere,
    Cylinder,
    Biconic,
}

impl SurfaceType {
    /// Kind index packed for kernels/trace.wgsl: 0 sphere, 1 flat, 2 stop, 3 asphere, 4 cylinder, 5 biconic.
    pub fn kernel_kind(self) -> u32 {
        match self {
            SurfaceType::Sphere => 0,
            SurfaceType::Flat => 1,
            SurfaceType::Stop => 2,
            SurfaceType::Asphere => 3,
            SurfaceType::Cylinder => 4,
            SurfaceType::Biconic => 5,
        }
    }
}

/// One surface of a lens, scene side first.
/// Fields that only some types carry are optional; trace code reads them as the JavaScript does (`value || 0`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Surface {
    #[serde(rename = "type")]
    pub kind: SurfaceType,
    /// Radius of curvature in millimeters, positive with the center toward the sensor, 0 for flat.
    pub radius: f64,
    /// Distance to the next surface's vertex in millimeters.
    pub thickness: f64,
    /// Medium after the surface.
    #[serde(default)]
    pub glass: Glass,
    /// Clear semi diameter in millimeters.
    #[serde(rename = "semiDiameter")]
    pub semi_diameter: f64,
    #[serde(default)]
    pub coating: Coating,
    /// Asphere conic constant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conic: Option<f64>,
    /// Asphere coefficients [A4, A6, ..., A22].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coefficients: Option<Vec<f64>>,
    /// Odd asphere coefficients [A3, A5, ..., A21].
    #[serde(rename = "oddCoefficients", default, skip_serializing_if = "Option::is_none")]
    pub odd_coefficients: Option<Vec<f64>>,
    /// Asphere coefficient A2 of r^2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a2: Option<f64>,
    /// Cylinder power direction or biconic frame angle from +x, in radians.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<f64>,
    /// Biconic radius in the x section of its frame.
    #[serde(rename = "radiusX", default, skip_serializing_if = "Option::is_none")]
    pub radius_x: Option<f64>,
    /// Biconic radius in the y section of its frame.
    #[serde(rename = "radiusY", default, skip_serializing_if = "Option::is_none")]
    pub radius_y: Option<f64>,
    /// Biconic conic in the x section.
    #[serde(rename = "conicX", default, skip_serializing_if = "Option::is_none")]
    pub conic_x: Option<f64>,
    /// Biconic conic in the y section.
    #[serde(rename = "conicY", default, skip_serializing_if = "Option::is_none")]
    pub conic_y: Option<f64>,
    /// Vertex z in the lens frame, filled by normalization.
    #[serde(rename = "vertexZ", default, skip_serializing_if = "Option::is_none")]
    pub vertex_z: Option<f64>,
    /// Figure error of the surface's height (`surface.figure`), None for a perfect surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figure: Option<Figure>,
    /// Fields the schema does not name, passed through.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A surface's figure error (`surface.figure`): a height h(x, y) added to its sag, concentric ripple plus random irregularity, which tilts its normal by the gradient of h (docs/schema/surfaces.md, figure).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Figure {
    /// Height amplitude of the concentric ripple in nanometers.
    #[serde(default)]
    pub rings_nm: f64,
    /// Radial period of the concentric ripple in millimeters.
    #[serde(default = "figure_rings_period_default")]
    pub rings_period_mm: f64,
    /// Rms height of the irregularity in nanometers.
    #[serde(default)]
    pub irregularity_nm: f64,
    /// Cell length of the irregularity in millimeters.
    #[serde(default = "figure_irregularity_mm_default")]
    pub irregularity_mm: f64,
    /// Seed of the irregularity.
    #[serde(default = "figure_seed_default")]
    pub seed: u32,
}

fn figure_rings_period_default() -> f64 {
    0.5
}

fn figure_irregularity_mm_default() -> f64 {
    2.0
}

fn figure_seed_default() -> u32 {
    1
}

impl Surface {
    /// A surface of a type with the common fields and nothing else.
    pub fn new(kind: SurfaceType, radius: f64, thickness: f64, glass: Glass, semi_diameter: f64) -> Self {
        Surface {
            kind,
            radius,
            thickness,
            glass,
            semi_diameter,
            coating: Coating::None,
            conic: None,
            coefficients: None,
            odd_coefficients: None,
            a2: None,
            axis: None,
            radius_x: None,
            radius_y: None,
            conic_x: None,
            conic_y: None,
            vertex_z: None,
            figure: None,
            extra: Map::new(),
        }
    }

    /// Vertex z in millimeters, 0 before layout.
    pub fn vz(&self) -> f64 {
        self.vertex_z.unwrap_or(0.0)
    }
}

/// IR cut filter in front of the sensor (`sensor.irCut`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IrCut {
    pub enabled: bool,
    #[serde(rename = "edgeNm")]
    pub edge_nm: f64,
    #[serde(rename = "widthNm")]
    pub width_nm: f64,
    pub reflectance: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for IrCut {
    fn default() -> Self {
        IrCut { enabled: false, edge_nm: 650.0, width_nm: 10.0, reflectance: 0.9, extra: Map::new() }
    }
}

/// The rectangle of the sensor plane that reflects (`sensor.activeArea`), in millimeters: half sizes and center.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveRect {
    pub half_width: f64,
    pub half_height: f64,
    pub x: f64,
    pub y: f64,
}

/// The sensor plane ghost paths may reflect at: `lens.sensorPlane` of normalizeRig, never serialized.
/// active_area None is the plane without an edge.
#[derive(Debug, Clone, PartialEq)]
pub struct SensorPlane {
    pub z: f64,
    pub reflectance: f64,
    pub ir_cut: IrCut,
    pub active_area: Option<ActiveRect>,
}

/// The iris front face the iris face reflection paths reflect at: `lens.irisFace` of normalizeRig (irisFaceOf in core/rig.js), never serialized.
/// The front opening of a lens hood, hoodAperture in core/rig.js: its z and radius in millimeters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoodAperture {
    pub z: f64,
    pub radius: f64,
    /// The entrance pupil's z and its radius at the rig's f-number, for hood_pass_fraction.
    pub pupil_z: f64,
    pub pupil_radius: f64,
}

/// Samples per side of the grid over the entrance pupil that hood_pass_fraction counts on, HOOD_PASS_SAMPLES in core/rig.js.
pub const HOOD_PASS_SAMPLES: usize = 32;

impl Lens {
    /// The share of an emitter's light the hood lets through, hoodPassFraction in core/rig.js: among the rays of a square grid over the entrance pupil that cross the first surface's vertex plane inside its semi diameter, those that also cross the hood's opening inside its radius; the share of the whole beam when none crosses the rim, and 1 without a hood.
    pub fn hood_pass_fraction(&self, dir: &[f64; 3]) -> f64 {
        let Some(h) = self.hood_aperture else { return 1.0 };
        if !(dir[2] < 0.0) {
            return 1.0;
        }
        let first = &self.surfaces[0];
        let (sx, sy) = (dir[0] / dir[2], dir[1] / dir[2]);
        let n = HOOD_PASS_SAMPLES;
        let (mut rim, mut pass, mut beam, mut beam_pass) = (0usize, 0usize, 0usize, 0usize);
        for i in 0..n {
            for j in 0..n {
                let u = ((i as f64 + 0.5) / n as f64) * 2.0 - 1.0;
                let v = ((j as f64 + 0.5) / n as f64) * 2.0 - 1.0;
                if u * u + v * v > 1.0 {
                    continue;
                }
                let (px, py) = (u * h.pupil_radius, v * h.pupil_radius);
                let zh = h.z - h.pupil_z;
                // The distances are compared squared: hypot is slow in a WebAssembly build, and this loop runs 1024 times per emitter.
                let (hx, hy) = (px + sx * zh, py + sy * zh);
                let open = hx * hx + hy * hy <= h.radius * h.radius;
                beam += 1;
                if open {
                    beam_pass += 1;
                }
                let zf = first.vz() - h.pupil_z;
                let (fx, fy) = (px + sx * zf, py + sy * zf);
                if fx * fx + fy * fy > first.semi_diameter * first.semi_diameter {
                    continue;
                }
                rim += 1;
                if open {
                    pass += 1;
                }
            }
        }
        if rim > 0 {
            pass as f64 / rim as f64
        } else {
            beam_pass as f64 / beam as f64
        }
    }
}

/// `barrel_radius` is in millimeters and `scale` is the iris radius in stop UV units at the rig's f-number.
#[derive(Debug, Clone, PartialEq)]
pub struct IrisFace {
    pub reflectance: f64,
    pub barrel_radius: f64,
    pub blades: u32,
    pub rotation: f64,
    pub roundness: f64,
    pub scale: f64,
}

/// One coaxial wall of `lens.walls`: a cylinder of radius `radius_mm` from `z_start_mm` to `z_end_mm` in an air gap, with the normal incidence reflectance and rms roughness of its finish.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    #[serde(rename = "radiusMm")]
    pub radius_mm: f64,
    #[serde(rename = "zStartMm")]
    pub z_start_mm: f64,
    #[serde(rename = "zEndMm")]
    pub z_end_mm: f64,
    pub reflectance: f64,
    #[serde(rename = "roughnessNm")]
    pub roughness_nm: f64,
    /// The wall's surface (core/wallsurface.js): waviness rms slope and correlation length, groove pitch, amplitude, and orders, and the seed of the waviness.
    #[serde(rename = "wavinessRad", default = "crate::lens::waviness_rad_default")]
    pub waviness_rad: f64,
    #[serde(rename = "wavinessMm", default = "crate::lens::waviness_mm_default")]
    pub waviness_mm: f64,
    #[serde(rename = "grooveMm", default = "crate::lens::groove_mm_default")]
    pub groove_mm: f64,
    #[serde(rename = "grooveDepthUm", default = "crate::lens::groove_depth_um_default")]
    pub groove_depth_um: f64,
    #[serde(rename = "grooveOrders", default = "crate::lens::groove_orders_default")]
    pub groove_orders: u32,
    #[serde(default = "crate::lens::seed_default")]
    pub seed: u32,
    /// Fields the schema does not name, passed through.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

pub(crate) fn waviness_rad_default() -> f64 {
    crate::wallsurface::WAVINESS_RAD_DEFAULT
}
pub(crate) fn waviness_mm_default() -> f64 {
    crate::wallsurface::WAVINESS_MM_DEFAULT
}
pub(crate) fn groove_mm_default() -> f64 {
    crate::wallsurface::GROOVE_MM_DEFAULT
}
pub(crate) fn groove_depth_um_default() -> f64 {
    crate::wallsurface::GROOVE_DEPTH_UM_DEFAULT
}
pub(crate) fn groove_orders_default() -> u32 {
    crate::wallsurface::GROOVE_ORDERS_DEFAULT
}
pub(crate) fn seed_default() -> u32 {
    crate::wallsurface::SEED_DEFAULT
}

/// The lens of a rig.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lens {
    pub surfaces: Vec<Surface>,
    /// Attached by normalization from sensor.z, sensor.reflectance, and sensor.irCut.
    #[serde(skip)]
    pub sensor_plane: Option<SensorPlane>,
    /// Attached by normalization from the iris when iris.faceReflectance is above 0.
    #[serde(skip)]
    pub iris_face: Option<IrisFace>,
    /// Attached by normalization while lens.hood is enabled: the hood's front opening (hoodAperture in core/rig.js).
    #[serde(skip)]
    pub hood_aperture: Option<HoodAperture>,
    /// `lens.walls`, absent for a lens without walls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walls: Option<Vec<Wall>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Lens {
    /// A lens from surfaces with no sensor plane.
    pub fn new(surfaces: Vec<Surface>) -> Self {
        Lens { surfaces, sensor_plane: None, iris_face: None, hood_aperture: None, walls: None, extra: Map::new() }
    }

    /// The walls of the lens, empty when it has none.
    pub fn wall_list(&self) -> &[Wall] {
        self.walls.as_deref().unwrap_or(&[])
    }

    /// The gain of the barrel layer, which holds every wall path, barrelGain in core/rig.js: lens.barrel.gain of a normalized lens, or 1 for a wall list with no lens.barrel.
    pub fn barrel_gain(&self) -> f64 {
        match self.extra.get("barrel") {
            Some(Value::Object(b)) => b.get("gain").and_then(|v| v.as_f64()).unwrap_or(1.0),
            _ => 1.0,
        }
    }

    /// Index of the stop surface, if any.
    pub fn stop_index(&self) -> Option<usize> {
        self.surfaces.iter().position(|s| s.kind == SurfaceType::Stop)
    }
}
