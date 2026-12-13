//! Rig documents: typed schema, defaults, validation, and normalization (core/rig.js).
//! Validation and normalization run on the JSON value, as the JavaScript does, and the result is read into the typed `Rig`.
//! Every section keeps the fields it does not name in `extra`, so unknown fields such as `meta` pass through.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{json, Map, Value};

use crate::coatings::{coating_errors, resolve_coating};
use crate::color::WorkingSpace;
use crate::flicker::FLICKER_LINE_HZ;
use crate::glass::glass_errors;
use crate::lens::{ActiveRect, IrCut, IrisFace, Lens, SensorPlane};
use crate::migrate::migrate_rig;
use crate::sensor::{best_focus_z, focus_z};
use crate::trace::{surface_sag_z, ASPHERE_MAX_COEFFICIENTS, ASPHERE_MAX_ODD_COEFFICIENTS};
use crate::util::{as_str, get, int, is_bool, is_num, is_object, is_str, js_num, merge_defaults, num, truthy};

/// Schema version: every rig and scene document carries `lensed: 1`.
/// A field added with a default keeps the version; a change of what a stored value means raises it by one, with a step in migrate.rs (docs/ARCHITECTURE.md, Schema version).
pub const RIG_VERSION: i64 = 1;

/// The version of this build of Lensed, the one a document it writes records in meta.writtenBy (core/version.js LENSED_VERSION).
pub const LENSED_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Values of render.colorspace.
pub const COLORSPACES: &[&str] = &["rec709", "acescg"];

/// Values of `sensor.focusPlane`: the plane of least RMS spot of the axial point through the rig's iris, or its paraxial image (docs/schema/sensor.md).
pub const FOCUS_PLANES: [&str; 2] = ["best", "paraxial"];

/// Wavelength in nanometers at which `sensor.z: "auto"` is focused.
pub const AUTO_FOCUS_LAMBDA_NM: f64 = 550.0;

/// Surface types the tracer supports.
pub const SURFACE_TYPES: &[&str] = &["sphere", "flat", "stop", "asphere", "cylinder", "biconic"];

const CURVED_TYPES: &[&str] = &["sphere", "asphere", "cylinder"];

/// Normalization pads asphere coefficients to at least this many entries, A4 to A10.
pub const ASPHERE_COEFFICIENTS: usize = 4;

/// Values of sources.plateSqueeze.
pub const PLATE_SQUEEZES: &[&str] = &["desqueezed", "squeezed"];

/// Values of sources.mode: the plate's luminance, a position pass, a USD stage's lights, or the plate's luminance and the stage's lights together.
pub const SOURCE_MODES: &[&str] = &["luminance", "position", "usd", "luminance+usd"];
/// The camera.fit choices, CAMERA_FITS in core/rig.js.
pub const CAMERA_FITS: &[&str] = &["camera", "physical"];

/// Values of render.primarySource.
pub const PRIMARY_SOURCES: &[&str] = &["none", "emitters", "relensed"];

/// Values of render.flareOutput and render.plateEffectsOutput: the scale of the resolution the flare layers and the plate effects are drawn at.
pub const OUTPUT_SCALES: &[f64] = &[1.0, 0.5, 0.25, 0.125];

/// Values of render.outputFilter, the filter that upsamples them (crate::resample::OutputFilter).
pub const OUTPUT_FILTERS: &[&str] = &["hermite", "cubic"];

/// Smallest sensor.halation.radiusPx.
pub const HALATION_MIN_RADIUS_PX: f64 = 2.0;

/// Largest sensor.olpf.spacingPx.
pub const RESPONSE_MAX_OLPF_PX: f64 = 4.0;

/// Largest lensBlur.fieldSamples entry.
pub const LENS_BLUR_MAX_FIELD_SAMPLES: f64 = 33.0;

/// Smallest lensBlur.pupilSamples.
pub const LENS_BLUR_MIN_PUPIL_SAMPLES: f64 = 8.0;

/// Largest lensBlur.pupilSamples.
pub const LENS_BLUR_MAX_PUPIL_SAMPLES: f64 = 512.0;

/// Largest lensBlur.maxRadiusPx.
pub const LENS_BLUR_MAX_RADIUS_PX: f64 = 22.0;

/// Values of lensBlur.edge, LENS_BLUR_EDGES in core/rig.js.
pub const LENS_BLUR_EDGES: &[&str] = &["black", "repeat"];

/// Values of depthOfField.mode, DEPTH_OF_FIELD_MODES in core/rig.js.
pub const DEPTH_OF_FIELD_MODES: &[&str] = &["draft", "full"];

/// Values of depthOfField.quality, lowest first, DEPTH_OF_FIELD_QUALITIES in core/rig.js: the rungs of DEPTH_OF_FIELD_RUNGS, then "custom".
pub const DEPTH_OF_FIELD_QUALITIES: &[&str] = &["preview", "low", "medium", "high", "full", "custom"];

/// depthOfField.quality of a rig whose document has no depthOfField section.
pub const DEPTH_OF_FIELD_DEFAULT_QUALITY: &str = "medium";

/// depthOfField.quality of a depthOfField section that names none, whose fields keep their values (the rung "high" for the fields it leaves out).
pub const DEPTH_OF_FIELD_LEGACY_QUALITY: &str = "custom";

/// The rung the viewport draws depth of field at while a control is dragged (lensed_pack::draft::draft_rig).
pub const DEPTH_OF_FIELD_DRAFT_QUALITY: &str = "preview";

/// The fields one rung of depthOfField.quality sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthOfFieldRung {
    pub quality: &'static str,
    pub mode: &'static str,
    pub band_px: f64,
    pub node_px: u32,
    pub pupil_samples: u32,
    pub max_conv_radius_px: u32,
    pub exact_threshold: f64,
    pub exact_blur_px: f64,
}

/// depthOfField.exactBlurPx of every rung: full mode traces a pixel on its own as its kernel's radius grows from 1 to 2 output pixels.
pub const DEPTH_OF_FIELD_EXACT_BLUR_PX: f64 = 1.0;

/// The rungs of depthOfField.quality, lowest first (docs/schema/depthoffield.md, Quality).
/// "high" holds the values of a depthOfField section that names no quality, and "full" those values in full mode.
pub const DEPTH_OF_FIELD_RUNGS: &[DepthOfFieldRung] = &[
    DepthOfFieldRung { quality: "preview", mode: "draft", band_px: 4.0, node_px: 1024, pupil_samples: 48, max_conv_radius_px: 16, exact_threshold: 4.0, exact_blur_px: DEPTH_OF_FIELD_EXACT_BLUR_PX },
    DepthOfFieldRung { quality: "low", mode: "draft", band_px: 2.0, node_px: 384, pupil_samples: 48, max_conv_radius_px: 32, exact_threshold: 4.0, exact_blur_px: DEPTH_OF_FIELD_EXACT_BLUR_PX },
    DepthOfFieldRung { quality: "medium", mode: "draft", band_px: 1.0, node_px: 256, pupil_samples: 64, max_conv_radius_px: 64, exact_threshold: 4.0, exact_blur_px: DEPTH_OF_FIELD_EXACT_BLUR_PX },
    DepthOfFieldRung { quality: "high", mode: "draft", band_px: 1.0, node_px: 192, pupil_samples: 128, max_conv_radius_px: 64, exact_threshold: 4.0, exact_blur_px: DEPTH_OF_FIELD_EXACT_BLUR_PX },
    DepthOfFieldRung { quality: "full", mode: "full", band_px: 1.0, node_px: 192, pupil_samples: 128, max_conv_radius_px: 64, exact_threshold: 4.0, exact_blur_px: DEPTH_OF_FIELD_EXACT_BLUR_PX },
];

/// The rung of a depthOfField.quality value, None for "custom" or a value that is not a rung.
pub fn depth_of_field_rung(quality: &str) -> Option<&'static DepthOfFieldRung> {
    DEPTH_OF_FIELD_RUNGS.iter().find(|r| r.quality == quality)
}

impl DepthOfFieldRung {
    /// The rung's fields as they stand in a depthOfField section.
    pub fn fields(&self) -> Value {
        json!({
            "mode": self.mode,
            "bandPx": self.band_px,
            "nodePx": self.node_px,
            "pupilSamples": self.pupil_samples,
            "maxConvRadiusPx": self.max_conv_radius_px,
            "exactThreshold": self.exact_threshold,
            "exactBlurPx": self.exact_blur_px,
        })
    }
}

/// Smallest depthOfField.nodePx.
pub const DEPTH_OF_FIELD_MIN_NODE_PX: f64 = 16.0;

/// Largest depthOfField.nodePx.
pub const DEPTH_OF_FIELD_MAX_NODE_PX: f64 = 1024.0;

/// Smallest depthOfField.pupilSamples.
pub const DEPTH_OF_FIELD_MIN_PUPIL_SAMPLES: f64 = 16.0;

/// Largest depthOfField.pupilSamples.
pub const DEPTH_OF_FIELD_MAX_PUPIL_SAMPLES: f64 = 512.0;

/// Smallest depthOfField.maxConvRadiusPx.
pub const DEPTH_OF_FIELD_MIN_CONV_RADIUS_PX: f64 = 16.0;

/// Largest depthOfField.maxConvRadiusPx.
pub const DEPTH_OF_FIELD_MAX_CONV_RADIUS_PX: f64 = 1024.0;

/// Largest depthOfField.plateOverscan.
pub const DEPTH_OF_FIELD_MAX_OVERSCAN: f64 = 1.0;

/// Finishes of an element rim or a wall (lens.edgeFinish, surface.edgeFinish, lens.walls[n].finish), EDGE_FINISHES in core/rig.js.
pub const EDGE_FINISHES: &[&str] = &["none", "ground", "inked", "anodized"];

/// Smallest edgeScatter.pupilSamples.
pub const EDGE_SCATTER_MIN_PUPIL_SAMPLES: f64 = 8.0;

/// Largest edgeScatter.pupilSamples.
pub const EDGE_SCATTER_MAX_PUPIL_SAMPLES: f64 = 512.0;

/// Largest edgeScatter.maxSamples.
pub const EDGE_SCATTER_MAX_SAMPLES: f64 = 1000000.0;

/// Largest ghosts.gridSize and ghosts.culledGridSize, MAX_GRID_SIZE in core/rig.js: a wavy wall path takes twice the grid, and one mesh of a 1024 grid outgrows the largest GPU buffer.
pub const MAX_GRID_SIZE: f64 = 512.0;

/// Largest render.wavelengths, MAX_WAVELENGTHS in core/rig.js.
pub const MAX_WAVELENGTHS: f64 = 256.0;

/// Largest count of a contamination layer's scratches (count) or smudge ridges (ridgeCount), MAX_CONTAMINATION_COUNT in core/rig.js.
pub const MAX_CONTAMINATION_COUNT: f64 = 10000.0;

/// Largest contamination drops.coverage, the densest packing of equal circles in a plane, pi / (2 sqrt 3), rounded down.
pub const MAX_DROP_COVERAGE: f64 = 0.9;

/// Largest edgeScatter.neighbors, the k of the k nearest landed samples that set a sample's footprint.
pub const EDGE_SCATTER_MAX_NEIGHBORS: f64 = 64.0;

/// Values of sensor.dust.display.
pub const SENSOR_DUST_DISPLAYS: &[&str] = &["apply", "map"];

/// Values of sensor.mosaic.pattern (core/response.js).
pub const MOSAIC_PATTERNS: &[&str] = &["rggb", "bggr", "grbg", "gbrg"];

/// Values of sensor.mosaic.demosaic (core/response.js).
pub const DEMOSAIC_METHODS: &[&str] = &["bilinear", "malvar", "ahd"];

/// Returns "i-j" for a two reflection ghost, with the smaller index first.
pub fn ghost_id(i: usize, j: usize) -> String {
    if i < j {
        format!("{i}-{j}")
    } else {
        format!("{j}-{i}")
    }
}

/// Default contamination of one element, every component off; seeds start at `seed`.
pub fn element_contamination(seed: u32) -> Value {
    json!({
        "dust": { "enabled": false, "level": 2000, "minSizeUm": 50, "diffuse": 0, "seed": seed, "texture": "" },
        "scratches": { "enabled": false, "count": 60, "lengthMm": 15, "widthUm": 4, "widthVariation": 0.4, "angle": 30, "angleSpread": 8, "arcRadiusMm": 150, "strength": 0.8, "seed": seed + 1, "texture": "" },
        "smudge": { "enabled": false, "radiusMm": 12, "thicknessNm": 400, "rmsNm": 60, "streakWidthUm": 8, "streakLengthUm": 400, "wipeAngle": 0, "wipeRadiusMm": 15, "tailExponent": 2, "ridgeCount": 40, "ridgeThicknessNm": 300, "ridgeWidthUm": 30, "index": 1.48, "seed": seed + 2, "texture": "" },
        "haze": { "enabled": false, "rmsNm": 10, "correlationUm": 2, "index": 1.5, "texture": "" },
        "drops": { "enabled": false, "coverage": 0.05, "radiusMinMm": 0.2, "radiusMaxMm": 1.5, "contactAngle": 40, "seed": seed + 3 },
    })
}

/// Default contamination of a pane of glass in front of the lens (a filter, a window, or a matte box glass), every component off.
pub fn pane_contamination() -> Value {
    json!({
        "distanceMm": 100,
        "index": 1.52,
        "dust": { "enabled": false, "level": 2000, "minSizeUm": 50, "diffuse": 0, "seed": 21 },
        "drops": { "enabled": false, "coverage": 0.05, "radiusMinMm": 0.2, "radiusMaxMm": 1.5, "contactAngle": 40, "seed": 24 },
    })
}

/// Default dust on an inner surface of the lens ahead of the stop, off.
pub fn inner_contamination() -> Value {
    json!({ "surface": 1, "dust": { "enabled": false, "level": 2000, "minSizeUm": 50, "diffuse": 0, "seed": 31 } })
}

/// The default rig document (`defaultRig`): a front stop and an N-BK7 biconvex singlet of about 50 mm focal length.
pub fn default_rig_value() -> Value {
    let coating = json!({ "type": "quarterwave", "n": 1.38, "lambda": 550 });
    json!({
        "lensed": RIG_VERSION,
        "name": "Singlet 50mm",
        "lens": {
            "surfaces": [
                { "type": "stop", "radius": 0, "thickness": 2, "glass": "air", "semiDiameter": 9, "coating": { "type": "none" } },
                { "type": "sphere", "radius": 51.68, "thickness": 5, "glass": "N-BK7", "semiDiameter": 12, "coating": coating.clone() },
                { "type": "sphere", "radius": -51.68, "thickness": 0, "glass": "air", "semiDiameter": 12, "coating": coating },
            ],
        },
        "iris": { "blades": 8, "fNumber": 2.8, "rotation": 0, "roundness": 0.1, "faceReflectance": 0, "barrelRadius": "auto", "mechanism": { "enabled": false, "pivotRadius": 2.5, "armLength": 1.5, "edgeRadius": 2.0, "rotation": 0 } },
        "sensor": {
            "width": 36, "height": 24, "cols": 1920, "rows": 1280, "z": "auto", "focusDistanceMm": 1e9, "focusPlane": "best",
            "reflectance": 0.04,
            "irCut": { "enabled": false, "edgeNm": 650, "widthNm": 10, "reflectance": 0.9 },
            "stack": [],
            "activeArea": { "enabled": false, "widthMm": null, "heightMm": null, "offsetXMm": 0, "offsetYMm": 0 },
            "bloom": { "enabled": true, "gain": 0.02, "radiusPx": 3, "threshold": 1.0, "tailFraction": 0.3, "tailExponent": 3 },
            "halation": { "enabled": false, "gain": 0.01, "radiusPx": 12, "tint": [1, 0.25, 0.1] },
            "photosite": { "fullWellElectrons": 30000, "electronsPerUnit": 2000 },
            "olpf": { "enabled": false, "spacingPx": 1 },
            "mosaic": { "enabled": false, "pattern": "rggb", "demosaic": "malvar" },
            "noise": { "enabled": false, "gain": 1, "seed": 0, "shot": true, "readElectrons": 3, "rowElectrons": 0, "columnElectrons": 0, "prnu": 0 },
            "grain": { "enabled": false, "gain": 1, "seed": 0, "radiusUm": [0.12, 0.1, 0.16], "gamma": 0.6, "fogDensity": 0.1, "toe": 0.01 },
            "highlights": { "enabled": false, "clip": true, "desaturation": 1, "desaturationStart": 0.8, "shoulder": false, "shoulderStart": 4, "shoulderWhite": 16 },
            "dust": { "enabled": false, "gain": 1, "level": 600, "minSizeUm": 30, "distanceMm": 1, "seed": 1, "texture": "", "display": "apply" },
        },
        "camera": { "sceneUnitToMm": 10, "fit": "camera" },
        "sources": {
            "mode": "luminance", "threshold": 1.0, "gain": 1, "minPixels": 2, "maxEmitters": 512, "assumedDistanceMm": 1e9, "overscan": 0.5, "plateSqueeze": "desqueezed",
            "track": { "enabled": false, "matchRadiusDeg": 1.0, "maxCarryFrames": 240, "fadeStartFrames": 240, "damping": 0, "cameraMotion": true, "motionSearchDeg": 15, "backward": true },
            "usd": { "path": "", "camera": null, "lights": {}, "includeDome": false, "frame": null, "occlusion": true, "occlusionIgnore": "" },
        },
        "ghosts": { "maxReflections": 2, "minEnergy": 1e-5, "cullPeakFraction": 0.9, "gridSize": 128, "culledGridSize": 8, "cullFadeStops": 1, "cellPixels": 1, "edgeDiffraction": true, "overrides": {} },
        "starburst": { "enabled": true, "gain": 0.1, "size": 1, "falloff": 5.3, "fieldDependent": false },
        "glare": { "enabled": true, "gain": 1.0, "fraction": 0.002, "exponent": 2.5, "thetaZero": 0.05, "veil": 0.00025 },
        "lensBlur": { "enabled": false, "mix": 1, "fieldSamples": [9, 7], "pupilSamples": 64, "maxRadiusPx": 16, "diffraction": true, "edge": "repeat" },
        "depthOfField": { "enabled": false, "quality": "medium", "mode": "draft", "bandPx": 1, "nodePx": 256, "pupilSamples": 64, "maxConvRadiusPx": 64, "exactThreshold": 4, "exactBlurPx": 1, "plateOverscan": 0, "extendEdges": true, "plateFocalMm": 0, "fill": false, "compensateVignetting": false, "compensateDistortion": false, "useDepth": true, "flatDepthMm": 3000 },
        "edgeScatter": { "enabled": true, "gain": 1, "pupilSamples": 64, "maxSamples": 4096, "splatPixels": 2, "neighbors": 16 },
        "contamination": { "enabled": true, "minValue": 1e-5, "gain": 1, "front": element_contamination(1), "rear": element_contamination(11), "pane": pane_contamination(), "inner": inner_contamination() },
        "flicker": {
            "enabled": false, "fps": 24, "shutterAngle": 180, "seed": 0, "variation": 1,
            "mains": { "amount": 0, "lineHz": 60 }, "organic": { "amount": 0, "speedHz": 2 }, "twinkle": { "amount": 0, "speedHz": 10 },
        },
        "render": { "wavelengths": 9, "exposure": 0, "primary": true, "ghosts": true, "ghostScale": 0.25, "patternScale": 1, "primarySource": "none", "colorspace": "rec709", "flareTint": { "enabled": false, "color": [1, 1, 1] }, "waveImage": false, "flareOutput": 1, "plateEffectsOutput": 1, "outputFilter": "hermite" },
    })
}

// ---------------------------------------------------------------------------
// Typed schema.
// ---------------------------------------------------------------------------

/// `sensor.z`: "auto" before normalization, a number in millimeters after it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SensorZ {
    Auto,
    Mm(f64),
}

impl SensorZ {
    /// The z in millimeters, NaN while it is still "auto".
    pub fn mm(self) -> f64 {
        match self {
            SensorZ::Auto => f64::NAN,
            SensorZ::Mm(z) => z,
        }
    }
}

impl Serialize for SensorZ {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            SensorZ::Auto => s.serialize_str("auto"),
            SensorZ::Mm(z) => s.serialize_f64(*z),
        }
    }
}

impl<'de> Deserialize<'de> for SensorZ {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if s == "auto" => Ok(SensorZ::Auto),
            Value::Number(n) => Ok(SensorZ::Mm(n.as_f64().unwrap_or(f64::NAN))),
            other => Err(serde::de::Error::custom(format!("sensor.z: must be \"auto\" or a finite number, got {other}"))),
        }
    }
}

macro_rules! section {
    ($(#[$m:meta])* $name:ident { $($(#[$fm:meta])* $field:ident : $ty:ty),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub struct $name {
            $($(#[$fm])* pub $field: $ty,)*
            /// Fields the schema does not name, passed through.
            #[serde(flatten)]
            pub extra: Map<String, Value>,
        }
    };
}

section!(
    /// `iris.mechanism`: the blades' pivots, arms, and working edges in stop semi diameters, and the rotation of the first pivot in radians (crate::iris::mechanism_shape).
    IrisMechanism { enabled: bool, pivot_radius: f64, arm_length: f64, edge_radius: f64, rotation: f64 }
);

impl Default for IrisMechanism {
    /// The mechanism of the rig defaults, switched off.
    fn default() -> IrisMechanism {
        IrisMechanism { enabled: false, pivot_radius: 2.5, arm_length: 1.5, edge_radius: 2.0, rotation: 0.0, extra: Map::new() }
    }
}

section!(
    /// `iris`; `barrel_radius` is "auto" (the stop's semi diameter) or a number in millimeters.
    Iris { blades: u32, f_number: f64, rotation: f64, roundness: f64, face_reflectance: f64, barrel_radius: Value, mechanism: IrisMechanism }
);

impl Iris {
    /// The barrel radius at the stop in millimeters: the stop's semi diameter for "auto".
    pub fn barrel_mm(&self, stop_semi_diameter: f64) -> f64 {
        self.barrel_radius.as_f64().unwrap_or(stop_semi_diameter)
    }
}

section!(
    /// `sensor.bloom`.
    Bloom { enabled: bool, gain: f64, radius_px: f64, threshold: f64, tail_fraction: f64, tail_exponent: f64 }
);

section!(
    /// `sensor.halation`.
    Halation { enabled: bool, gain: f64, radius_px: f64, tint: [f64; 3] }
);

section!(
    /// `sensor.photosite`.
    Photosite { full_well_electrons: f64, electrons_per_unit: f64 }
);

section!(
    /// `sensor.olpf`.
    Olpf { enabled: bool, spacing_px: f64 }
);

section!(
    /// `sensor.mosaic`.
    Mosaic { enabled: bool, pattern: String, demosaic: String }
);

section!(
    /// `sensor.noise`.
    Noise { enabled: bool, gain: f64, seed: u32, shot: bool, read_electrons: f64, row_electrons: f64, column_electrons: f64, prnu: f64 }
);

section!(
    /// `sensor.grain`.
    Grain { enabled: bool, gain: f64, seed: u32, radius_um: [f64; 3], gamma: f64, fog_density: f64, toe: f64 }
);

section!(
    /// `sensor.highlights`.
    Highlights { enabled: bool, clip: bool, desaturation: f64, desaturation_start: f64, shoulder: bool, shoulder_start: f64, shoulder_white: f64 }
);

section!(
    /// `sensor.dust`.
    SensorDust { enabled: bool, gain: f64, level: f64, min_size_um: f64, distance_mm: f64, seed: u32, texture: String, display: String }
);

section!(
    /// `sensor.activeArea`: the rectangle of the sensor plane that reflects; widthMm and heightMm None take the sensor's own.
    ActiveArea { enabled: bool, width_mm: Option<f64>, height_mm: Option<f64>, offset_x_mm: f64, offset_y_mm: f64 }
);

section!(
    /// `sensor`.
    Sensor {
        width: f64,
        height: f64,
        cols: u32,
        rows: u32,
        z: SensorZ,
        focus_distance_mm: f64,
        /// `sensor.focusPlane`: the plane sensor.z "auto" focuses on, "best" (least RMS spot through the iris) or "paraxial".
        focus_plane: String,
        reflectance: f64,
        ir_cut: IrCut,
        /// `sensor.stack`, the plates in front of the sensor as written; normalization lays them out as surfaces of the lens.
        stack: Vec<Value>,
        active_area: ActiveArea,
        bloom: Bloom,
        halation: Halation,
        photosite: Photosite,
        olpf: Olpf,
        mosaic: Mosaic,
        noise: Noise,
        grain: Grain,
        highlights: Highlights,
        dust: SensorDust,
    }
);

section!(
    /// `camera`.
    Camera { scene_unit_to_mm: f64, fit: String }
);

section!(
    /// `sources.track`.
    Track { enabled: bool, match_radius_deg: f64, max_carry_frames: u32, fade_start_frames: u32, damping: f64, camera_motion: bool, motion_search_deg: f64, backward: bool }
);

section!(
    /// `sources.usd`.
    Usd { path: String, camera: Option<String>, lights: Map<String, Value>, include_dome: bool, frame: Option<f64> }
);

section!(
    /// `sources`.
    Sources {
        mode: String,
        threshold: f64,
        gain: f64,
        min_pixels: u32,
        max_emitters: u32,
        assumed_distance_mm: f64,
        overscan: f64,
        plate_squeeze: String,
        track: Track,
        usd: Usd,
    }
);

section!(
    /// One entry of `ghosts.overrides`.
    GhostOverride {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gain: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tint: Option<[f64; 3]>,
    }
);

section!(
    /// `ghosts`.
    Ghosts { max_reflections: u32, min_energy: f64, cull_peak_fraction: f64, grid_size: u32, culled_grid_size: u32, cull_fade_stops: f64, cell_pixels: f64, edge_diffraction: bool, overrides: BTreeMap<String, GhostOverride> }
);

section!(
    /// `starburst`.
    Starburst { enabled: bool, gain: f64, size: f64, falloff: f64, field_dependent: bool }
);

section!(
    /// `glare`.
    Glare { enabled: bool, gain: f64, fraction: f64, exponent: f64, theta_zero: f64, veil: f64 }
);

section!(
    /// `lensBlur`.
    LensBlur { enabled: bool, mix: f64, field_samples: [u32; 2], pupil_samples: u32, max_radius_px: u32, diffraction: bool, edge: String }
);

section!(
    /// `depthOfField`.
    DepthOfField {
        enabled: bool,
        quality: String,
        mode: String,
        band_px: f64,
        node_px: u32,
        pupil_samples: u32,
        max_conv_radius_px: u32,
        exact_threshold: f64,
        exact_blur_px: f64,
        plate_overscan: f64,
        extend_edges: bool,
        plate_focal_mm: f64,
        compensate_vignetting: bool,
        compensate_distortion: bool,
        fill: bool,
        use_depth: bool,
        flat_depth_mm: f64,
    }
);

section!(
    /// Dust on one element.
    ContaminationDust {
        enabled: bool,
        level: f64,
        min_size_um: f64,
        // Share of the light a speck blocks that it sends on into the lens as diffuse light.
        diffuse: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
        texture: String,
    }
);

section!(
    /// Scratches on one element.
    Scratches {
        enabled: bool,
        count: u32,
        length_mm: f64,
        width_um: f64,
        // Standard deviation of the natural log of a scratch piece's width, and the spread of widths within a piece.
        width_variation: f64,
        angle: f64,
        angle_spread: f64,
        // Radius of curvature in mm, 0 for straight scratches.
        arc_radius_mm: f64,
        strength: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
        texture: String,
    }
);

section!(
    /// An oil film smudge on one element.
    Smudge {
        enabled: bool,
        radius_mm: f64,
        thickness_nm: f64,
        rms_nm: f64,
        streak_width_um: f64,
        streak_length_um: f64,
        wipe_angle: f64,
        // Radius of the circular wipe through the smudge center in mm, 0 for a straight wipe.
        wipe_radius_mm: f64,
        // Exponent C of the K-correlation spectrum of the streaks, 0 for a Gaussian correlation.
        tail_exponent: f64,
        // Dominant wipe ridges: their number, mean thickness in nm, and mean width in micrometers.
        ridge_count: u32,
        ridge_thickness_nm: f64,
        ridge_width_um: f64,
        index: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
        texture: String,
    }
);

section!(
    /// Haze over one element.
    Haze {
        enabled: bool,
        rms_nm: f64,
        correlation_um: f64,
        index: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
        texture: String,
    }
);

section!(
    /// Water drops on one element.
    Drops {
        enabled: bool,
        // Fraction of the element's clear aperture the drops cover.
        coverage: f64,
        radius_min_mm: f64,
        radius_max_mm: f64,
        // Contact angle of the drops on the glass in degrees.
        contact_angle: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
    }
);

section!(
    /// Contamination of one element.
    ElementContamination { dust: ContaminationDust, scratches: Scratches, smudge: Smudge, haze: Haze, drops: Drops }
);

section!(
    /// Dust on the pane in front of the lens.
    PaneDust {
        enabled: bool,
        level: f64,
        min_size_um: f64,
        // Share of the light a speck blocks that it sends on into the lens as diffuse light.
        diffuse: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seed: Option<u32>,
    }
);

section!(
    /// A pane of glass in front of the lens (a filter, a window, or a matte box glass) at distance_mm from the first surface's vertex, of refractive index `index`, with dust and drops on its front face.
    PaneContamination { distance_mm: f64, index: f64, dust: PaneDust, drops: Drops }
);

section!(
    /// Dust on lens surface `surface` (an index into lens.surfaces), on its air side; a surface at or after the stop, or with glass on both sides, carries none.
    InnerContamination { surface: u32, dust: PaneDust }
);

section!(
    /// `contamination`; min_value is the smallest value a scratch streak is drawn down to in the displayed layer, gain the gain of the contamination layer, and enabled the switch of every component at once.
    Contamination { enabled: bool, min_value: f64, gain: f64, front: ElementContamination, rear: ElementContamination, pane: PaneContamination, inner: InnerContamination }
);

section!(
    /// `flicker.mains`.
    FlickerMains { amount: f64, line_hz: f64 }
);

section!(
    /// `flicker.organic` and `flicker.twinkle`.
    FlickerNoise { amount: f64, speed_hz: f64 }
);

section!(
    /// `flicker`.
    Flicker { enabled: bool, fps: f64, shutter_angle: f64, seed: u32, variation: f64, mains: FlickerMains, organic: FlickerNoise, twinkle: FlickerNoise }
);

section!(
    /// `render.flareTint`: an RGB multiplier on the lens light other than the primary image, applied where the layers are composited.
    FlareTint { enabled: bool, color: [f64; 3] }
);

impl FlareTint {
    /// The multiplier per channel: the color while enabled, else 1.
    pub fn factor(&self) -> [f64; 3] {
        if self.enabled {
            self.color
        } else {
            [1.0; 3]
        }
    }
}

section!(
    /// `render`.
    Render { wavelengths: u32, exposure: f64, primary: bool, ghosts: bool, ghost_scale: f64, pattern_scale: f64, primary_source: String, colorspace: WorkingSpace, flare_tint: FlareTint, wave_image: bool, flare_output: f64, plate_effects_output: f64, output_filter: String }
);

/// A rig document (docs/ARCHITECTURE.md, Rig schema), normalized when built by `Rig::from_json` or `Rig::from_value`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rig {
    pub lensed: i64,
    pub name: String,
    pub lens: Lens,
    pub iris: Iris,
    pub sensor: Sensor,
    pub camera: Camera,
    pub sources: Sources,
    pub ghosts: Ghosts,
    pub starburst: Starburst,
    pub glare: Glare,
    pub lens_blur: LensBlur,
    pub depth_of_field: DepthOfField,
    pub contamination: Contamination,
    pub flicker: Flicker,
    pub render: Render,
    /// Top level fields the schema does not name, such as `meta`, passed through.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Errors of rig parsing and normalization; the message names the field, as the JavaScript does.
#[derive(Debug, Clone, PartialEq)]
pub struct RigError(pub String);

impl std::fmt::Display for RigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RigError {}

/// Result of validate_rig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validation {
    pub ok: bool,
    pub errors: Vec<String>,
    /// One line per field this build does not know, and the document's recorded writer when there is one.
    pub warnings: Vec<String>,
}

impl Rig {
    /// Parses a rig document and normalizes it (migration, defaults, validation, layout, auto focus, sensor plane).
    pub fn from_json(text: &str) -> Result<Rig, RigError> {
        let v: Value = serde_json::from_str(text).map_err(|e| RigError(format!("rig: invalid JSON: {e}")))?;
        Rig::from_value(&v)
    }

    /// Normalizes a rig JSON value into a typed rig.
    pub fn from_value(v: &Value) -> Result<Rig, RigError> {
        let normalized = normalize_rig_value(v)?;
        typed_from_normalized(&normalized)
    }

    /// A typed rig from a document normalize_rig_value returned, for a caller that also reads the normalized document (its warnings).
    pub fn from_normalized_value(normalized: &Value) -> Result<Rig, RigError> {
        typed_from_normalized(normalized)
    }

    /// The default rig, normalized.
    pub fn default_normalized() -> Rig {
        Rig::from_value(&default_rig_value()).expect("the default rig normalizes")
    }

    /// The rig as a JSON value; `lens.sensorPlane` is never written.
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("a rig serializes")
    }

    /// The rig as JSON text.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a rig serializes")
    }

    /// The rig as indented JSON text.
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("a rig serializes")
    }

    /// Validates the rig as it is now, for example after edits (`validateRig`).
    pub fn validate(&self) -> Validation {
        validate_rig(&self.to_value())
    }

    /// Normalizes the rig again, for example after edits: lays out vertexZ and rebuilds the sensor plane.
    pub fn normalize(&self) -> Result<Rig, RigError> {
        Rig::from_value(&self.to_value())
    }

    /// The working space of render.colorspace.
    pub fn working_space(&self) -> WorkingSpace {
        self.render.colorspace
    }
}

// Writes integral numbers as integers, so a value such as 8.0 reads into an integer field as JavaScript's Number.isInteger accepts it.
fn integral_numbers(v: &mut Value) {
    match v {
        Value::Number(n) => {
            if let Some(x) = n.as_f64().filter(|x| n.is_f64() && x.fract() == 0.0 && x.abs() < 9007199254740992.0) {
                *v = if x < 0.0 { Value::from(x as i64) } else { Value::from(x as u64) };
            }
        }
        Value::Array(a) => a.iter_mut().for_each(integral_numbers),
        Value::Object(m) => m.values_mut().for_each(integral_numbers),
        _ => {}
    }
}

/// The parts normalization attaches to the lens of a rig, which normalizeRig in core/rig.js attaches as lens.sensorPlane, lens.hoodAperture, and lens.irisFace.
#[derive(Debug, Clone, PartialEq)]
pub struct LensParts {
    /// The sensor plane ghost paths may reflect at, from sensor.z, sensor.reflectance, sensor.irCut, and sensor.activeArea.
    pub sensor_plane: SensorPlane,
    /// The hood's front opening, present only while lens.hood is enabled (hoodAperture in core/rig.js).
    pub hood_aperture: Option<crate::lens::HoodAperture>,
    /// The iris front face for the iris face reflection paths, present only when iris.faceReflectance is above 0 (irisFaceOf in core/rig.js).
    pub iris_face: Option<IrisFace>,
}

/// Reads the parts of the lens from a normalized rig value.
/// `lens` is the lens of that rig; when None, the lens is read from the value if the hood or the iris face needs it.
pub fn lens_parts(normalized: &Value, lens: Option<&Lens>) -> Result<LensParts, RigError> {
    let sensor = normalized.get("sensor");
    let n = |v: Option<&Value>, key: &str| num(get(v, key)).unwrap_or(0.0);
    let (width, height) = (n(sensor, "width"), n(sensor, "height"));
    let area = get(sensor, "activeArea");
    let active_area = truthy(get(area, "enabled")).then(|| ActiveRect {
        half_width: 0.5 * num(get(area, "widthMm")).unwrap_or(width),
        half_height: 0.5 * num(get(area, "heightMm")).unwrap_or(height),
        x: n(area, "offsetXMm"),
        y: n(area, "offsetYMm"),
    });
    let ir_cut: IrCut = match get(sensor, "irCut") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| RigError(format!("sensor.irCut: {e}")))?,
        None => IrCut::default(),
    };
    let sensor_plane = SensorPlane { z: n(sensor, "z"), reflectance: n(sensor, "reflectance"), ir_cut, active_area };
    let iris = normalized.get("iris");
    let f_number = n(iris, "fNumber");
    let hood = normalized.pointer("/lens/hood").filter(|h| truthy(get(Some(h), "enabled")));
    let face_reflectance = n(iris, "faceReflectance");
    let parsed;
    let lens = match lens {
        Some(l) => Some(l),
        None if hood.is_some() || face_reflectance > 0.0 => {
            parsed = serde_json::from_value::<Lens>(normalized.get("lens").cloned().unwrap_or(Value::Null)).map_err(|e| RigError(format!("lens: {e}")))?;
            Some(&parsed)
        }
        None => None,
    };
    let mut hood_opening = None;
    let mut iris_face = None;
    if let Some(lens) = lens {
        if let Some(h) = hood {
            hood_opening = Some(hood_aperture(lens, width, height, h, f_number)?);
        }
        if face_reflectance > 0.0 {
            if let Some(stop) = lens.stop_index() {
                let sd = lens.surfaces[stop].semi_diameter;
                let para = crate::sensor::paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(format!("iris: {e}")))?;
                iris_face = Some(IrisFace {
                    reflectance: face_reflectance,
                    barrel_radius: num(get(iris, "barrelRadius")).unwrap_or(sd),
                    blades: n(iris, "blades") as u32,
                    rotation: n(iris, "rotation"),
                    roundness: n(iris, "roundness"),
                    scale: crate::iris::lens_iris_scale(lens, &para, f_number),
                });
            }
        }
    }
    Ok(LensParts { sensor_plane, hood_aperture: hood_opening, iris_face })
}

fn typed_from_normalized(normalized: &Value) -> Result<Rig, RigError> {
    let mut value = normalized.clone();
    integral_numbers(&mut value);
    let mut rig: Rig = serde_json::from_value(value).map_err(|e| RigError(format!("rig: {e}")))?;
    let parts = lens_parts(normalized, Some(&rig.lens))?;
    rig.lens.sensor_plane = Some(parts.sensor_plane);
    rig.lens.hood_aperture = parts.hood_aperture;
    rig.lens.iris_face = parts.iris_face;
    Ok(rig)
}

// ---------------------------------------------------------------------------
// Defaults, validation, normalization on the JSON value.
// ---------------------------------------------------------------------------

fn with_surface_defaults(s: &Value) -> Value {
    let Value::Object(src) = s else { return s.clone() };
    let mut out = src.clone();
    if !out.contains_key("type") {
        let t = if truthy(out.get("radius")) { "sphere" } else { "flat" };
        out.insert("type".into(), json!(t));
    }
    let ty = as_str(out.get("type")).map(str::to_string);
    let ty = ty.as_deref();
    if !out.contains_key("radius") && !ty.is_some_and(|t| CURVED_TYPES.contains(&t)) {
        out.insert("radius".into(), json!(0));
    }
    if ty == Some("asphere") {
        if !out.contains_key("conic") {
            out.insert("conic".into(), json!(0));
        }
        if !out.contains_key("coefficients") {
            out.insert("coefficients".into(), json!([]));
        }
        if let Some(Value::Array(co)) = out.get_mut("coefficients") {
            while co.len() < ASPHERE_COEFFICIENTS {
                co.push(json!(0));
            }
        }
    }
    if ty == Some("cylinder") && !out.contains_key("axis") {
        out.insert("axis".into(), json!(0));
    }
    if ty == Some("biconic") {
        for k in ["conicX", "conicY", "axis"] {
            if !out.contains_key(k) {
                out.insert(k.into(), json!(0));
            }
        }
    }
    if !out.contains_key("glass") {
        out.insert("glass".into(), json!("air"));
    }
    match out.get_mut("coating") {
        None => {
            out.insert("coating".into(), json!({ "type": "none" }));
        }
        Some(Value::Object(c)) if as_str(c.get("type")) == Some("quarterwave") && !c.contains_key("lambda") => {
            c.insert("lambda".into(), json!(550));
        }
        _ => {}
    }
    let resolved = resolve_coating(&out["coating"]);
    out.insert("coating".into(), resolved);
    Value::Object(out)
}

// Fills every default except the lens, which must be given.
/// Defaults of the fields of one entry of lens.walls a document may leave out, WALL_DEFAULTS in core/rig.js: the normal incidence reflectance and the rms roughness in nanometers.
pub const WALL_DEFAULT_REFLECTANCE: f64 = 0.053;
pub const WALL_DEFAULT_ROUGHNESS_NM: f64 = 55.0;

/// Default clearance of lens.barrel in millimeters, BARREL_DEFAULTS in core/rig.js (the rig panel's wall button clearance, not a measurement).
pub const BARREL_DEFAULT_CLEARANCE_MM: f64 = 1.0;

/// lens.barrel with its defaults filled, BARREL_DEFAULTS in core/rig.js: off, gain 1, clearance 1 mm, the wall reflectance and roughness defaults, finish none.
fn with_barrel_defaults(b: &Value) -> Value {
    let Value::Object(src) = b else { return b.clone() };
    let mut out = Map::new();
    out.insert("enabled".into(), json!(false));
    out.insert("gain".into(), json!(1.0));
    out.insert("clearanceMm".into(), json!(BARREL_DEFAULT_CLEARANCE_MM));
    out.insert("reflectance".into(), json!(WALL_DEFAULT_REFLECTANCE));
    out.insert("roughnessNm".into(), json!(WALL_DEFAULT_ROUGHNESS_NM));
    out.insert("finish".into(), json!("none"));
    insert_wall_surface_defaults(&mut out);
    for (k, v) in src {
        out.insert(k.clone(), v.clone());
    }
    // The throat's own fields, THROAT_DEFAULTS in core/rig.js: off, and otherwise the barrel's defaults; a throat that is not an object stays as it is, for validation to report.
    let throat = src.get("throat");
    if throat.is_none() || throat.is_some_and(|t| t.is_object()) {
        let mut t = Map::new();
        t.insert("enabled".into(), json!(false));
        t.insert("clearanceMm".into(), json!(BARREL_DEFAULT_CLEARANCE_MM));
        t.insert("reflectance".into(), json!(WALL_DEFAULT_REFLECTANCE));
        t.insert("roughnessNm".into(), json!(WALL_DEFAULT_ROUGHNESS_NM));
        t.insert("finish".into(), json!("none"));
        insert_wall_surface_defaults(&mut t);
        t.remove("seed");
        if let Some(Value::Object(given)) = throat {
            for (k, v) in given {
                t.insert(k.clone(), v.clone());
            }
        }
        out.insert("throat".into(), Value::Object(t));
    }
    Value::Object(out)
}

/// lens.barrel of a document that sets none of its fields: BARREL_DEFAULTS in core/rig.js, with the throat's defaults (THROAT_DEFAULTS) under throat.
pub fn barrel_defaults() -> Value {
    with_barrel_defaults(&json!({}))
}

/// lens.hood of a document that sets none of its fields, HOOD_DEFAULTS in core/rig.js.
pub fn hood_defaults() -> Value {
    with_hood_defaults(&json!({}))
}

/// The fields of lens.barrel.throat that the mount throat takes in place of the barrel's when throat.enabled is true, THROAT_FIELDS in core/rig.js.
pub const THROAT_FIELDS: [&str; 9] =
    ["clearanceMm", "reflectance", "roughnessNm", "finish", "wavinessRad", "wavinessMm", "grooveMm", "grooveDepthUm", "grooveOrders"];

/// Defaults of lens.hood, HOOD_DEFAULTS in core/rig.js: off, 50 mm long, the opening "auto", a margin of 2 degrees.
fn with_hood_defaults(h: &Value) -> Value {
    let Value::Object(src) = h else { return h.clone() };
    let mut out = Map::new();
    out.insert("enabled".into(), json!(false));
    out.insert("lengthMm".into(), json!(50.0));
    out.insert("openingRadiusMm".into(), json!("auto"));
    out.insert("marginDeg".into(), json!(2.0));
    for (k, v) in src {
        out.insert(k.clone(), v.clone());
    }
    Value::Object(out)
}

// Checks lens.hood, checkHood in core/rig.js.
fn check_hood(h: Option<&Value>, errors: &mut Vec<String>) {
    let Some(h) = h else { return };
    if !is_object(Some(h)) {
        errors.push("lens.hood: must be an object".into());
        return;
    }
    if !is_bool(get(Some(h), "enabled")) {
        errors.push("lens.hood.enabled: must be a boolean".into());
    }
    if !num(get(Some(h), "lengthMm")).is_some_and(|x| x > 0.0) {
        errors.push("lens.hood.lengthMm: must be a number > 0".into());
    }
    let opening = get(Some(h), "openingRadiusMm");
    if as_str(opening) != Some("auto") && !num(opening).is_some_and(|x| x > 0.0) {
        errors.push("lens.hood.openingRadiusMm: must be \"auto\" or a number > 0".into());
    }
    if !num(get(Some(h), "marginDeg")).is_some_and(|x| (0.0..45.0).contains(&x)) {
        errors.push("lens.hood.marginDeg: must be in [0, 45)".into());
    }
}

/// The aperture a hood stands for, hoodAperture in core/rig.js: its front opening lengthMm in front of the first surface's vertex, with "auto" the first surface's semi diameter plus lengthMm tan(theta + marginDeg) for the frame corner's field theta.
pub fn hood_aperture(lens: &Lens, sensor_width: f64, sensor_height: f64, hood: &Value, f_number: f64) -> Result<crate::lens::HoodAperture, RigError> {
    let first = &lens.surfaces[0];
    let length = num(get(Some(hood), "lengthMm")).unwrap_or(50.0);
    let para = crate::sensor::paraxial_trace(lens, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(format!("lens.hood: {e}")))?;
    let radius = match num(get(Some(hood), "openingRadiusMm")) {
        Some(r) => r,
        None => {
            let tan_field = (sensor_width / 2.0 / para.efl_x.abs()).hypot(sensor_height / 2.0 / para.efl.abs());
            let margin = num(get(Some(hood), "marginDeg")).unwrap_or(2.0).to_radians();
            first.semi_diameter + length * (tan_field.atan() + margin).tan()
        }
    };
    let pupil_radius = para.entrance_pupil_radius * crate::iris::lens_iris_scale(lens, &para, f_number);
    Ok(crate::lens::HoodAperture { z: first.vz() - length, radius, pupil_z: para.entrance_pupil_z, pupil_radius })
}

// Checks lens.barrel, checkBarrel in core/rig.js.
fn check_barrel(b: Option<&Value>, errors: &mut Vec<String>) {
    let Some(b) = b else { return };
    if !is_object(Some(b)) {
        errors.push("lens.barrel: must be an object".into());
        return;
    }
    if !is_bool(get(Some(b), "enabled")) {
        errors.push("lens.barrel.enabled: must be a boolean".into());
    }
    if !num(get(Some(b), "gain")).is_some_and(|x| x >= 0.0) {
        errors.push("lens.barrel.gain: must be a number >= 0".into());
    }
    if !num(get(Some(b), "clearanceMm")).is_some_and(|x| x > 0.0) {
        errors.push("lens.barrel.clearanceMm: must be a number > 0".into());
    }
    if !num(get(Some(b), "reflectance")).is_some_and(|x| (0.0..1.0).contains(&x)) {
        errors.push("lens.barrel.reflectance: must be in [0, 1)".into());
    }
    if !num(get(Some(b), "roughnessNm")).is_some_and(|x| x >= 0.0) {
        errors.push("lens.barrel.roughnessNm: must be a number >= 0".into());
    }
    if !as_str(get(Some(b), "finish")).is_some_and(|f| EDGE_FINISHES.contains(&f)) {
        errors.push(format!("lens.barrel.finish: must be one of {}", EDGE_FINISHES.join(", ")));
    }
    for f in wall_surface_errors(b) {
        errors.push(format!("lens.barrel.{f}"));
    }
    let Some(t) = get(Some(b), "throat") else { return };
    let Value::Object(tm) = t else {
        errors.push("lens.barrel.throat: must be an object".into());
        return;
    };
    if !is_bool(get(Some(t), "enabled")) {
        errors.push("lens.barrel.throat.enabled: must be a boolean".into());
    }
    if !num(get(Some(t), "clearanceMm")).is_some_and(|x| x > 0.0) {
        errors.push("lens.barrel.throat.clearanceMm: must be a number > 0".into());
    }
    if !num(get(Some(t), "reflectance")).is_some_and(|x| (0.0..1.0).contains(&x)) {
        errors.push("lens.barrel.throat.reflectance: must be in [0, 1)".into());
    }
    if !num(get(Some(t), "roughnessNm")).is_some_and(|x| x >= 0.0) {
        errors.push("lens.barrel.throat.roughnessNm: must be a number >= 0".into());
    }
    if !as_str(get(Some(t), "finish")).is_some_and(|f| EDGE_FINISHES.contains(&f)) {
        errors.push(format!("lens.barrel.throat.finish: must be one of {}", EDGE_FINISHES.join(", ")));
    }
    // The throat has no seed of its own, so its surface fields are checked with one.
    let mut with_seed = tm.clone();
    with_seed.insert("seed".into(), json!(0));
    for f in wall_surface_errors(&Value::Object(with_seed)) {
        errors.push(format!("lens.barrel.throat.{f}"));
    }
}

// The defaults of the surface fields of a wall or the barrel, WALL_SURFACE_DEFAULTS in core/wallsurface.js.
fn insert_wall_surface_defaults(out: &mut Map<String, Value>) {
    use crate::wallsurface::*;
    out.insert("wavinessRad".into(), json!(WAVINESS_RAD_DEFAULT));
    out.insert("wavinessMm".into(), json!(WAVINESS_MM_DEFAULT));
    out.insert("grooveMm".into(), json!(GROOVE_MM_DEFAULT));
    out.insert("grooveDepthUm".into(), json!(GROOVE_DEPTH_UM_DEFAULT));
    out.insert("grooveOrders".into(), json!(GROOVE_ORDERS_DEFAULT));
    out.insert("seed".into(), json!(SEED_DEFAULT));
}

// The surface fields of a wall or the barrel that fail their checks, each as "field: must ...", wallSurfaceErrors in core/rig.js.
fn wall_surface_errors(w: &Value) -> Vec<String> {
    let f = |k: &str| num(get(Some(w), k));
    let mut bad = vec![];
    if !f("wavinessRad").is_some_and(|x| (0.0..=0.5).contains(&x)) {
        bad.push("wavinessRad: must be in [0, 0.5]".to_string());
    }
    if !f("wavinessMm").is_some_and(|x| x > 0.0) {
        bad.push("wavinessMm: must be a number > 0".to_string());
    }
    if !f("grooveMm").is_some_and(|x| x > 0.0) {
        bad.push("grooveMm: must be a number > 0".to_string());
    }
    if !f("grooveDepthUm").is_some_and(|x| x >= 0.0) {
        bad.push("grooveDepthUm: must be a number >= 0".to_string());
    }
    let max = crate::wallsurface::MAX_GROOVE_ORDERS as f64;
    if !int(get(Some(w), "grooveOrders")).is_some_and(|x| (0.0..=max).contains(&x)) {
        bad.push(format!("grooveOrders: must be an integer in [0, {}]", crate::wallsurface::MAX_GROOVE_ORDERS));
    }
    if !int(get(Some(w), "seed")).is_some_and(|x| (0.0..=2147483647.0).contains(&x)) {
        bad.push("seed: must be an integer in [0, 2^31 - 1]".to_string());
    }
    bad
}

// Math.round of JavaScript: the nearest integer, halves toward +infinity.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

// Rounds up to 1e-4 mm, never below x, as roundUp in core/rig.js.
fn round_up(x: f64) -> f64 {
    let mut v = (x * 1e4).ceil() / 1e4;
    while v < x {
        v = (js_round(v * 1e4) + 1.0) / 1e4;
    }
    v
}

// Rounds down to 1e-4 mm, never above x, as roundDown in core/rig.js.
fn round_down(x: f64) -> f64 {
    let mut v = (x * 1e4).floor() / 1e4;
    while v > x {
        v = (js_round(v * 1e4) - 1.0) / 1e4;
    }
    v
}

// z of a surface at its rim in the y z plane, the vertex z where the sag is not defined there.
fn rim_z(s: &crate::lens::Surface) -> f64 {
    let z = surface_sag_z(s, 0.0, s.semi_diameter);
    if z.is_finite() {
        z
    } else {
        s.vz()
    }
}

/// The walls lens.barrel stands for, barrelWalls in core/rig.js: one per air gap between two surfaces, rim to rim at the larger semi diameter plus the clearance, and the mount throat from the last rim to the sensor at the larger of the last semi diameter and the frame's half diagonal plus the clearance.
/// `surfaces` are laid out (with the sensor stack plates), `sensor` is [width, height, z], and every wall takes the barrel's reflectance, roughness, and finish.
pub fn barrel_walls(surfaces: &[crate::lens::Surface], sensor: [f64; 3], barrel: &Value) -> Vec<Value> {
    let f = |k: &str| num(get(Some(barrel), k)).unwrap_or(0.0);
    let c = f("clearanceMm");
    // Every wall takes the barrel's surface fields; wall n's seed is the barrel's seed plus n, as barrelWalls in core/rig.js.
    let seed = int(get(Some(barrel), "seed")).unwrap_or(crate::wallsurface::SEED_DEFAULT as f64) as u64;
    // The mount throat takes the fields of lens.barrel.throat (THROAT_FIELDS) in place of the barrel's when throat.enabled is true.
    let mut throat = barrel.clone();
    if let (Value::Object(t), Some(Value::Object(own))) = (&mut throat, get(Some(barrel), "throat")) {
        if own.get("enabled").and_then(Value::as_bool) == Some(true) {
            for k in THROAT_FIELDS {
                if let Some(v) = own.get(k) {
                    t.insert(k.into(), v.clone());
                }
            }
        }
    }
    let wall = |radius: f64, z_start: f64, z_end: f64, n: usize, b: &Value| {
        let g = |k: &str| num(get(Some(b), k)).unwrap_or(0.0);
        let finish = as_str(get(Some(b), "finish")).unwrap_or("none").to_string();
        let orders = int(get(Some(b), "grooveOrders")).unwrap_or(crate::wallsurface::GROOVE_ORDERS_DEFAULT as f64) as u64;
        json!({ "reflectance": g("reflectance"), "roughnessNm": g("roughnessNm"), "radiusMm": radius, "zStartMm": z_start, "zEndMm": z_end, "finish": finish,
            "wavinessRad": g("wavinessRad"), "wavinessMm": g("wavinessMm"), "grooveMm": g("grooveMm"), "grooveDepthUm": g("grooveDepthUm"), "grooveOrders": orders, "seed": seed + n as u64 })
    };
    let round_wall = |x: f64| js_round(x * 1e4) / 1e4;
    let mut out = vec![];
    for k in 0..surfaces.len().saturating_sub(1) {
        let (a, b) = (&surfaces[k], &surfaces[k + 1]);
        if !a.glass.is_air() {
            continue;
        }
        let z_start = round_up(a.vz().max(rim_z(a)));
        let z_end = round_down(b.vz().min(rim_z(b)));
        if !(z_end > z_start) {
            continue;
        }
        let n = out.len();
        out.push(wall(round_wall(a.semi_diameter.max(b.semi_diameter) + c), z_start, z_end, n, barrel));
    }
    if let Some(last) = surfaces.last() {
        if last.glass.is_air() {
            let z_start = round_up(last.vz().max(rim_z(last)));
            let z_end = round_down(sensor[2]);
            let radius = last.semi_diameter.max(sensor[0].hypot(sensor[1]) / 2.0) + num(get(Some(&throat), "clearanceMm")).unwrap_or(c);
            if z_end > z_start {
                let n = out.len();
                out.push(wall(round_wall(radius), z_start, z_end, n, &throat));
            }
        }
    }
    out
}

fn with_wall_defaults(w: &Value) -> Value {
    let Value::Object(src) = w else { return w.clone() };
    let mut out = Map::new();
    out.insert("reflectance".into(), json!(WALL_DEFAULT_REFLECTANCE));
    out.insert("roughnessNm".into(), json!(WALL_DEFAULT_ROUGHNESS_NM));
    insert_wall_surface_defaults(&mut out);
    for (k, v) in src {
        out.insert(k.clone(), v.clone());
    }
    Value::Object(out)
}

// The depthOfField section of a document as fill_defaults merges it: a section that names no quality takes "custom" with the rung "high" for the fields it leaves out, so a document written before depthOfField.quality draws as it did.
// A document without the section takes the default rig's section, at DEPTH_OF_FIELD_DEFAULT_QUALITY.
fn depth_of_field_given(rig: &Value) -> Option<Value> {
    let Some(Value::Object(given)) = rig.get("depthOfField") else { return None };
    if given.contains_key("quality") {
        return None;
    }
    let mut out = Map::new();
    out.insert("quality".into(), json!(DEPTH_OF_FIELD_LEGACY_QUALITY));
    if let Some(Value::Object(legacy)) = depth_of_field_rung("high").map(|r| r.fields()) {
        out.extend(legacy);
    }
    for (k, v) in given {
        out.insert(k.clone(), v.clone());
    }
    Some(Value::Object(out))
}

// Writes the fields of the section's rung over its own when depthOfField.quality names a rung.
fn apply_depth_of_field_rung(out: &mut Value) {
    let Some(Value::Object(d)) = out.get_mut("depthOfField") else { return };
    let Some(rung) = d.get("quality").and_then(Value::as_str).and_then(depth_of_field_rung) else { return };
    if let Value::Object(fields) = rung.fields() {
        d.extend(fields);
    }
}

fn fill_defaults(rig: &Value) -> Value {
    let mut base = default_rig_value();
    if let Value::Object(m) = &mut base {
        m.remove("lens");
        m.insert("name".into(), json!(""));
    }
    let mut out = match depth_of_field_given(rig) {
        Some(section) => {
            let mut doc = rig.clone();
            doc["depthOfField"] = section;
            merge_defaults(&base, Some(&doc))
        }
        None => merge_defaults(&base, Some(rig)),
    };
    apply_depth_of_field_rung(&mut out);
    if let Some(Value::Object(lens)) = out.get_mut("lens") {
        if let Some(Value::Array(surfaces)) = lens.get("surfaces") {
            let filled: Vec<Value> = surfaces.iter().map(with_surface_defaults).collect();
            lens.insert("surfaces".into(), Value::Array(filled));
            if let Some(Value::Array(walls)) = lens.get("walls") {
                let filled: Vec<Value> = walls.iter().map(with_wall_defaults).collect();
                lens.insert("walls".into(), Value::Array(filled));
            }
            if let Some(b) = lens.get("barrel") {
                let filled = with_barrel_defaults(b);
                lens.insert("barrel".into(), filled);
            }
            if let Some(h) = lens.get("hood") {
                let filled = with_hood_defaults(h);
                lens.insert("hood".into(), filled);
            }
        }
    }
    out
}

/// The air gap a wall lies in, wallGap in core/rig.js: the largest surface index k with vertexZ <= zStartMm, or None before the first surface.
pub fn wall_gap(vertex_z: &[f64], z_start_mm: f64) -> Option<usize> {
    let mut k = None;
    for (i, &z) in vertex_z.iter().enumerate() {
        if z <= z_start_mm {
            k = Some(i);
        }
    }
    k
}

// Checks lens.walls, checkWalls in core/rig.js; `vertex_z` is the laid out surface list's vertex z, None when the surfaces are not valid, and sensor_z the sensor plane z, None while it is "auto".
fn check_walls(walls: Option<&Value>, surfaces: Option<&[Value]>, vertex_z: Option<&[f64]>, sensor_z: Option<f64>, errors: &mut Vec<String>) {
    let Some(walls) = walls else { return };
    let Value::Array(walls) = walls else {
        errors.push("lens.walls: must be an array".into());
        return;
    };
    for (n, w) in walls.iter().enumerate() {
        let at = format!("lens.walls[{n}]");
        if !is_object(Some(w)) {
            errors.push(format!("{at}: must be an object"));
            continue;
        }
        let f = |k: &str| num(get(Some(w), k));
        let finish_note = format!("finish (one of {})", EDGE_FINISHES.join(", "));
        let mut bad: Vec<&str> = vec![];
        if !f("radiusMm").is_some_and(|r| r > 0.0) {
            bad.push("radiusMm (> 0)");
        }
        if f("zStartMm").is_none() {
            bad.push("zStartMm (number)");
        }
        if !matches!((f("zEndMm"), f("zStartMm")), (Some(e), Some(s)) if e > s) {
            bad.push("zEndMm (above zStartMm)");
        }
        if !f("reflectance").is_some_and(|r| (0.0..1.0).contains(&r)) {
            bad.push("reflectance (in [0, 1))");
        }
        if !f("roughnessNm").is_some_and(|r| r >= 0.0) {
            bad.push("roughnessNm (>= 0)");
        }
        let finish = get(Some(w), "finish");
        let finish_bad = finish.is_some() && !as_str(finish).is_some_and(|f| EDGE_FINISHES.contains(&f));
        if finish_bad {
            bad.push(&finish_note);
        }
        // The surface fields' messages as core/rig.js writes them into the list: "field (must ...)" with "must be " dropped.
        let surface_notes: Vec<String> = wall_surface_errors(w).iter().map(|e| format!("{})", e.replacen(": must be ", " (", 1))).collect();
        for note in &surface_notes {
            bad.push(note);
        }
        if !bad.is_empty() {
            errors.push(format!("{at}: needs {}", bad.join(", ")));
            continue;
        }
        let (Some(surfaces), Some(vz)) = (surfaces, vertex_z) else { continue };
        let (radius, z_start, z_end) = (f("radiusMm").unwrap(), f("zStartMm").unwrap(), f("zEndMm").unwrap());
        let Some(k) = wall_gap(vz, z_start) else {
            errors.push(format!("{at}: zStartMm must lie at or behind the first surface vertex"));
            continue;
        };
        let last = k == surfaces.len() - 1;
        let glass = get(Some(&surfaces[k]), "glass");
        let air = matches!(glass, None | Some(Value::Null)) || as_str(glass) == Some("air");
        if !air {
            errors.push(format!("{at}: lies in the medium after surface {k}, which is not air; a wall must lie in an air gap"));
        }
        let end = if last { sensor_z } else { Some(vz[k + 1]) };
        if let Some(end) = end {
            if z_end > end {
                let what = if last { "the sensor".to_string() } else { format!("surface {}", k + 1) };
                errors.push(format!("{at}: zEndMm {} reaches past the end of its gap at {} ({what})", js_num(z_end), js_num(end)));
            }
        }
        let sd_of = |i: usize| num(get(Some(&surfaces[i]), "semiDiameter")).unwrap_or(0.0);
        let sd = sd_of(k).max(if last { 0.0 } else { sd_of(k + 1) });
        if radius <= sd {
            errors.push(format!("{at}: radiusMm must exceed the semi diameters of the surfaces around its gap ({})", js_num(sd)));
        }
    }
}

fn check_biconic(s: &Map<String, Value>, at: &str, errors: &mut Vec<String>) {
    for (r, k) in [("radiusX", "conicX"), ("radiusY", "conicY")] {
        if !is_num(s.get(r)) {
            errors.push(format!("{at}.{r}: must be a finite number (0 for flat in that section)"));
        }
        if !is_num(s.get(k)) {
            errors.push(format!("{at}.{k}: must be a finite number"));
        }
    }
    if let (Some(rx), Some(ry)) = (num(s.get("radiusX")), num(s.get("radiusY"))) {
        if rx == 0.0 && ry == 0.0 {
            errors.push(format!("{at}: a biconic needs a nonzero radiusX or radiusY"));
        }
    }
    let Some(sd) = num(s.get("semiDiameter")) else { return };
    for (r, k) in [("radiusX", "conicX"), ("radiusY", "conicY")] {
        let (Some(rv), Some(kv)) = (num(s.get(r)), num(s.get(k))) else { continue };
        if rv == 0.0 {
            continue;
        }
        let c = 1.0 / rv;
        if 1.0 - (1.0 + kv) * c * c * sd * sd <= 0.0 {
            errors.push(format!("{at}.semiDiameter: beyond the edge of the biconic for {r} and {k}"));
        }
    }
}

fn check_surface(s: &Value, k: usize, errors: &mut Vec<String>) {
    let at = format!("lens.surfaces[{k}]");
    let Value::Object(s) = s else {
        errors.push(format!("{at}: must be an object"));
        return;
    };
    let ty = as_str(s.get("type"));
    if !ty.is_some_and(|t| SURFACE_TYPES.contains(&t)) {
        errors.push(format!("{at}.type: must be one of {}", SURFACE_TYPES.join(", ")));
    }
    let radius = num(s.get("radius"));
    match radius {
        None => errors.push(format!("{at}.radius: must be a finite number")),
        Some(r) => {
            if matches!(ty, Some("sphere") | Some("cylinder")) && r == 0.0 {
                errors.push(format!("{at}.radius: a {} needs a nonzero radius", ty.unwrap_or("")));
            } else if matches!(ty, Some("stop") | Some("flat") | Some("biconic")) && r != 0.0 {
                errors.push(format!("{at}.radius: must be 0 for type {}", ty.unwrap_or("")));
            }
        }
    }
    if !num(s.get("thickness")).is_some_and(|t| t >= 0.0) {
        errors.push(format!("{at}.thickness: must be a number >= 0"));
    }
    match num(s.get("semiDiameter")) {
        Some(sd) if sd > 0.0 => {
            if matches!(ty, Some("sphere") | Some("cylinder")) {
                if let Some(r) = radius {
                    if sd > r.abs() {
                        errors.push(format!("{at}.semiDiameter: exceeds |radius|"));
                    }
                }
            }
        }
        _ => errors.push(format!("{at}.semiDiameter: must be a number > 0")),
    }
    if ty == Some("asphere") {
        let ok = match s.get("coefficients") {
            Some(Value::Array(co)) => co.len() <= ASPHERE_MAX_COEFFICIENTS && co.iter().all(|x| is_num(Some(x))),
            _ => false,
        };
        if !is_num(s.get("conic")) {
            errors.push(format!("{at}.conic: must be a finite number"));
        }
        if !ok {
            errors.push(format!("{at}.coefficients: must be up to {ASPHERE_MAX_COEFFICIENTS} finite numbers [A4, A6, ..., A22] (even orders only)"));
        }
        let odd_ok = match s.get("oddCoefficients") {
            None => true,
            Some(Value::Array(odd)) => odd.len() <= ASPHERE_MAX_ODD_COEFFICIENTS && odd.iter().all(|x| is_num(Some(x))),
            _ => false,
        };
        if !odd_ok {
            errors.push(format!("{at}.oddCoefficients: must be up to {ASPHERE_MAX_ODD_COEFFICIENTS} finite numbers [A3, A5, ..., A21] (odd orders only)"));
        }
        if s.get("a2").is_some_and(|v| !is_num(Some(v))) {
            errors.push(format!("{at}.a2: must be a finite number"));
        }
        if let (Some(conic), Some(r), Some(sd)) = (num(s.get("conic")), radius, num(s.get("semiDiameter"))) {
            if r != 0.0 {
                let c = 1.0 / r;
                if 1.0 - (1.0 + conic) * c * c * sd * sd <= 0.0 {
                    errors.push(format!("{at}.semiDiameter: beyond the edge of the conic for this radius and conic"));
                }
            }
        }
    }
    if matches!(ty, Some("cylinder") | Some("biconic")) && !is_num(s.get("axis")) {
        errors.push(format!("{at}.axis: must be a finite number of radians"));
    }
    if ty == Some("biconic") {
        check_biconic(s, &at, errors);
    }
    for e in glass_errors(s.get("glass")) {
        errors.push(format!("{at}.glass: {e}"));
    }
    for e in coating_errors(s.get("coating")) {
        errors.push(format!("{at}.coating: {e}"));
    }
}

fn in_range(v: Option<f64>, lo: f64, hi: f64) -> bool {
    v.is_some_and(|x| x >= lo && x <= hi)
}

fn check_rig(r: &Value, errors: &mut Vec<String>) {
    let top = Some(r);
    match get(top, "lensed") {
        Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x.fract() == 0.0) => {
            let v = n.as_f64().unwrap_or(0.0);
            if v > RIG_VERSION as f64 {
                errors.push(format!("lensed: schema version {} is newer than this build supports (up to {RIG_VERSION})", js_num(v)));
            } else if v != RIG_VERSION as f64 {
                errors.push(format!("lensed: must be {RIG_VERSION}; migrate this document with core/migrate.js first"));
            }
        }
        _ => errors.push("lensed: must be an integer schema version".into()),
    }
    if !is_str(get(top, "name")) {
        errors.push("name: must be a string".into());
    }
    match get(get(top, "lens"), "surfaces") {
        Some(Value::Array(surfaces)) if is_object(get(top, "lens")) && !surfaces.is_empty() => {
            for (k, s) in surfaces.iter().enumerate() {
                check_surface(s, k, errors);
            }
            let stops = surfaces.iter().filter(|s| is_object(Some(s)) && as_str(get(Some(s), "type")) == Some("stop")).count();
            if stops != 1 {
                errors.push(format!("lens.surfaces: must contain exactly one stop, found {stops}"));
            }
            let finish_ok = |v: Option<&Value>| v.is_none() || as_str(v).is_some_and(|f| EDGE_FINISHES.contains(&f));
            if !finish_ok(get(get(top, "lens"), "edgeFinish")) {
                errors.push(format!("lens.edgeFinish: must be one of {}", EDGE_FINISHES.join(", ")));
            }
            if let Some(m) = get(get(top, "lens"), "squeeze") {
                if !num(Some(m)).is_some_and(|x| x.is_finite() && x > 0.0) {
                    errors.push("lens.squeeze: must be a number above 0".into());
                }
            }
            check_barrel(get(get(top, "lens"), "barrel"), errors);
            check_hood(get(get(top, "lens"), "hood"), errors);
            for (k, s) in surfaces.iter().enumerate() {
                if let Some(fig) = get(Some(s), "figure") {
                    let num_ok = |key: &str, lo: f64, open: bool| get(Some(fig), key).is_none() || num(get(Some(fig), key)).is_some_and(|x| if open { x > lo } else { x >= lo });
                    if !is_object(Some(fig))
                        || !num_ok("ringsNm", 0.0, false)
                        || !num_ok("ringsPeriodMm", 0.0, true)
                        || !num_ok("irregularityNm", 0.0, false)
                        || !num_ok("irregularityMm", 0.0, true)
                        || !(get(Some(fig), "seed").is_none() || seed_ok(get(Some(fig), "seed")))
                    {
                        errors.push(format!(
                            "lens.surfaces[{k}].figure: needs ringsNm (>= 0), ringsPeriodMm (> 0), irregularityNm (>= 0), irregularityMm (> 0), and seed (integer in [0, 2^32 - 1]), each optional"
                        ));
                    }
                }
                if is_object(Some(s)) && !finish_ok(get(Some(s), "edgeFinish")) {
                    errors.push(format!("lens.surfaces[{k}].edgeFinish: must be one of {}", EDGE_FINISHES.join(", ")));
                }
            }
            // Walls are checked against the laid out surfaces when those are valid; the gap behind the last surface against the sensor once sensor.z is known.
            let vz: Option<Vec<f64>> = errors.is_empty().then(|| {
                let mut z = 0.0;
                surfaces
                    .iter()
                    .map(|s| {
                        let here = z;
                        z += num(get(Some(s), "thickness")).unwrap_or(0.0);
                        here
                    })
                    .collect()
            });
            let sensor_z = num(get(get(top, "sensor"), "z"));
            check_walls(get(get(top, "lens"), "walls"), Some(surfaces), vz.as_deref(), sensor_z, errors);
        }
        _ => errors.push("lens.surfaces: must be a nonempty array".into()),
    }
    let iris = get(top, "iris");
    if !is_object(iris) {
        errors.push("iris: must be an object".into());
    } else {
        if !int(get(iris, "blades")).is_some_and(|b| b >= 0.0) {
            errors.push("iris.blades: must be an integer >= 0".into());
        }
        if !num(get(iris, "fNumber")).is_some_and(|f| f > 0.0) {
            errors.push("iris.fNumber: must be a number > 0".into());
        }
        if !is_num(get(iris, "rotation")) {
            errors.push("iris.rotation: must be a finite number".into());
        }
        if !in_range(num(get(iris, "roundness")), 0.0, 1.0) {
            errors.push("iris.roundness: must be in [0, 1]".into());
        }
        if !in_range(num(get(iris, "faceReflectance")), 0.0, 1.0) {
            errors.push("iris.faceReflectance: must be in [0, 1]".into());
        }
        let m = get(iris, "mechanism");
        if !is_object(m) {
            errors.push("iris.mechanism: must be an object".into());
        } else {
            if !is_bool(get(m, "enabled")) {
                errors.push("iris.mechanism.enabled: must be a boolean".into());
            }
            let (pivot, arm, edge) = (num(get(m, "pivotRadius")), num(get(m, "armLength")), num(get(m, "edgeRadius")));
            if !pivot.is_some_and(|p| p > 0.0 && p.is_finite()) {
                errors.push("iris.mechanism.pivotRadius: must be a number > 0".into());
            }
            if !arm.is_some_and(|a| a > 0.0 && a.is_finite()) {
                errors.push("iris.mechanism.armLength: must be a number > 0".into());
            }
            // The optical axis must lie inside every blade's working edge circle with the iris open, so the opening is not empty.
            if !edge.is_some_and(|e| e.is_finite() && e > (pivot.unwrap_or(0.0) - arm.unwrap_or(0.0)).abs()) {
                errors.push("iris.mechanism.edgeRadius: must be a number above |pivotRadius - armLength|".into());
            }
            if !is_num(get(m, "rotation")) {
                errors.push("iris.mechanism.rotation: must be a finite number".into());
            }
        }
        let barrel = get(iris, "barrelRadius");
        if as_str(barrel) != Some("auto") {
            match num(barrel) {
                Some(b) if b > 0.0 => {
                    let stop = match get(get(top, "lens"), "surfaces") {
                        Some(Value::Array(a)) => a.iter().find(|s| is_object(Some(s)) && as_str(get(Some(s), "type")) == Some("stop")),
                        _ => None,
                    };
                    if let Some(sd) = stop.and_then(|s| num(get(Some(s), "semiDiameter"))) {
                        if b < sd {
                            errors.push("iris.barrelRadius: must be at least the stop's semiDiameter".into());
                        }
                    }
                }
                _ => errors.push("iris.barrelRadius: must be \"auto\" or a number > 0".into()),
            }
        }
    }
    let sensor = get(top, "sensor");
    if !is_object(sensor) {
        errors.push("sensor: must be an object".into());
    } else {
        let f = |k: &str| num(get(sensor, k));
        if !f("width").is_some_and(|x| x > 0.0) {
            errors.push("sensor.width: must be a number > 0".into());
        }
        if !f("height").is_some_and(|x| x > 0.0) {
            errors.push("sensor.height: must be a number > 0".into());
        }
        if !int(get(sensor, "cols")).is_some_and(|x| x >= 1.0) {
            errors.push("sensor.cols: must be a positive integer".into());
        }
        if !int(get(sensor, "rows")).is_some_and(|x| x >= 1.0) {
            errors.push("sensor.rows: must be a positive integer".into());
        }
        if as_str(get(sensor, "z")) != Some("auto") && !is_num(get(sensor, "z")) {
            errors.push("sensor.z: must be \"auto\" or a finite number".into());
        }
        if !matches!(get(sensor, "focusDistanceMm"), Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x > 0.0)) {
            errors.push("sensor.focusDistanceMm: must be a number > 0".into());
        }
        if !FOCUS_PLANES.contains(&as_str(get(sensor, "focusPlane")).unwrap_or("")) {
            errors.push("sensor.focusPlane: must be \"best\" or \"paraxial\"".into());
        }
        if !in_range(f("reflectance"), 0.0, 1.0) {
            errors.push("sensor.reflectance: must be in [0, 1]".into());
        }
        let ir = get(sensor, "irCut");
        if !(is_object(ir)
            && is_bool(get(ir, "enabled"))
            && num(get(ir, "edgeNm")).is_some_and(|x| x > 0.0)
            && num(get(ir, "widthNm")).is_some_and(|x| x > 0.0)
            && in_range(num(get(ir, "reflectance")), 0.0, 1.0))
        {
            errors.push("sensor.irCut: needs enabled (boolean), edgeNm (number > 0), widthNm (number > 0), and reflectance (in [0, 1])".into());
        }
        check_sensor_stack(sensor, errors);
        let bl = get(sensor, "bloom");
        if !(is_object(bl)
            && is_bool(get(bl, "enabled"))
            && num(get(bl, "gain")).is_some_and(|x| x >= 0.0)
            && num(get(bl, "radiusPx")).is_some_and(|x| x > 0.0)
            && num(get(bl, "threshold")).is_some_and(|x| x >= 0.0)
            && in_range(num(get(bl, "tailFraction")), 0.0, 1.0)
            && num(get(bl, "tailExponent")).is_some_and(|x| x > 2.0))
        {
            errors.push("sensor.bloom: needs enabled (boolean), gain (number >= 0), radiusPx (number > 0), threshold (number >= 0), tailFraction (in [0, 1]), and tailExponent (number > 2)".into());
        }
        let ha = get(sensor, "halation");
        let tint_ok = matches!(get(ha, "tint"), Some(Value::Array(t)) if t.len() == 3 && t.iter().all(|x| num(Some(x)).is_some_and(|v| v >= 0.0)));
        if !(is_object(ha)
            && is_bool(get(ha, "enabled"))
            && num(get(ha, "gain")).is_some_and(|x| x >= 0.0)
            && num(get(ha, "radiusPx")).is_some_and(|x| x >= HALATION_MIN_RADIUS_PX)
            && tint_ok)
        {
            errors.push(format!(
                "sensor.halation: needs enabled (boolean), gain (number >= 0), radiusPx (number >= {}), and tint (three numbers >= 0)",
                js_num(HALATION_MIN_RADIUS_PX)
            ));
        }
        check_response(sensor, errors);
    }
    if !num(get(get(top, "camera"), "sceneUnitToMm")).is_some_and(|x| x > 0.0) {
        errors.push("camera.sceneUnitToMm: must be a number > 0".into());
    } else if !as_str(get(get(top, "camera"), "fit")).is_some_and(|s| CAMERA_FITS.contains(&s)) {
        errors.push(format!("camera.fit: must be one of {}", CAMERA_FITS.join(", ")));
    }
    check_sources(get(top, "sources"), errors);
    check_ghosts(get(top, "ghosts"), errors);
    let sb = get(top, "starburst");
    if !(is_object(sb)
        && is_bool(get(sb, "enabled"))
        && is_num(get(sb, "gain"))
        && num(get(sb, "size")).is_some_and(|x| x > 0.0)
        && num(get(sb, "falloff")).is_some_and(|x| x >= 0.0))
    {
        errors.push("starburst: needs enabled (boolean), gain (number), size (number > 0), and falloff (number >= 0)".into());
    } else if !is_bool(get(sb, "fieldDependent")) {
        errors.push("starburst.fieldDependent: must be a boolean".into());
    }
    let gl = get(top, "glare");
    if !(is_object(gl)
        && is_bool(get(gl, "enabled"))
        && is_num(get(gl, "gain"))
        && in_range(num(get(gl, "fraction")), 0.0, 1.0)
        && num(get(gl, "exponent")).is_some_and(|x| x > 0.0)
        && num(get(gl, "thetaZero")).is_some_and(|x| x > 0.0)
        && in_range(num(get(gl, "veil")), 0.0, 1.0))
    {
        errors.push(
            "glare: needs enabled (boolean), gain (number), fraction (in [0, 1]), exponent (number > 0), thetaZero (degrees > 0), and veil (in [0, 1])".into(),
        );
    }
    check_lens_blur(get(top, "lensBlur"), errors);
    check_edge_scatter(get(top, "edgeScatter"), errors);
    check_depth_of_field(get(top, "depthOfField"), errors);
    check_contamination(r, errors);
    check_flicker(get(top, "flicker"), errors);
    if let Err(fault) = crate::animation::channels(r) {
        errors.push(fault);
    }
    let rd = get(top, "render");
    if !is_object(rd) {
        errors.push("render: must be an object".into());
    } else {
        if !int(get(rd, "wavelengths")).is_some_and(|x| (1.0..=MAX_WAVELENGTHS).contains(&x)) {
            errors.push(format!("render.wavelengths: must be an integer in [1, {}]", js_num(MAX_WAVELENGTHS)));
        }
        if !is_num(get(rd, "exposure")) {
            errors.push("render.exposure: must be a finite number".into());
        }
        if !is_bool(get(rd, "primary")) {
            errors.push("render.primary: must be a boolean".into());
        }
        if !is_bool(get(rd, "ghosts")) {
            errors.push("render.ghosts: must be a boolean".into());
        }
        if !is_bool(get(rd, "waveImage")) {
            errors.push("render.waveImage: must be a boolean".into());
        }
        if !in_range(num(get(rd, "ghostScale")), 1.0 / 16.0, 1.0) {
            errors.push("render.ghostScale: must be a number in [1/16, 1]".into());
        }
        if !in_range(num(get(rd, "patternScale")), 1.0 / 16.0, 1.0) {
            errors.push("render.patternScale: must be a number in [1/16, 1]".into());
        }
        for key in ["flareOutput", "plateEffectsOutput"] {
            if !num(get(rd, key)).is_some_and(|x| OUTPUT_SCALES.contains(&x)) {
                errors.push(format!("render.{key}: must be one of 1, 1/2, 1/4, 1/8"));
            }
        }
        if !as_str(get(rd, "outputFilter")).is_some_and(|s| OUTPUT_FILTERS.contains(&s)) {
            errors.push(format!("render.outputFilter: must be one of {}", OUTPUT_FILTERS.join(", ")));
        }
        if !as_str(get(rd, "primarySource")).is_some_and(|s| PRIMARY_SOURCES.contains(&s)) {
            errors.push(format!("render.primarySource: must be one of {}", PRIMARY_SOURCES.join(", ")));
        }
        if !as_str(get(rd, "colorspace")).is_some_and(|s| COLORSPACES.contains(&s)) {
            errors.push(format!("render.colorspace: must be one of {}", COLORSPACES.join(", ")));
        }
        let ft = get(rd, "flareTint");
        if !is_object(ft) {
            errors.push("render.flareTint: must be an object".into());
        } else {
            if !is_bool(get(ft, "enabled")) {
                errors.push("render.flareTint.enabled: must be a boolean".into());
            }
            let color = get(ft, "color").and_then(Value::as_array);
            if !color.is_some_and(|c| c.len() == 3 && c.iter().all(|v| v.as_f64().is_some_and(|x| x.is_finite() && x >= 0.0))) {
                errors.push("render.flareTint.color: must be three numbers >= 0".into());
            }
        }
    }
}

fn check_sources(src: Option<&Value>, errors: &mut Vec<String>) {
    if !is_object(src) {
        errors.push("sources: must be an object".into());
        return;
    }
    if !as_str(get(src, "mode")).is_some_and(|s| SOURCE_MODES.contains(&s)) {
        errors.push(format!("sources.mode: must be one of {}", SOURCE_MODES.join(", ")));
    }
    if !num(get(src, "threshold")).is_some_and(|x| x >= 0.0) {
        errors.push("sources.threshold: must be a number >= 0".into());
    }
    if !int(get(src, "minPixels")).is_some_and(|x| x >= 1.0) {
        errors.push("sources.minPixels: must be a positive integer".into());
    }
    if !int(get(src, "maxEmitters")).is_some_and(|x| x >= 1.0) {
        errors.push("sources.maxEmitters: must be a positive integer".into());
    }
    if !num(get(src, "gain")).is_some_and(|x| x >= 0.0) {
        errors.push("sources.gain: must be a number >= 0".into());
    }
    if !matches!(get(src, "assumedDistanceMm"), Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x > 0.0)) {
        errors.push("sources.assumedDistanceMm: must be a number > 0".into());
    }
    if !matches!(get(src, "overscan"), Some(Value::Number(n)) if n.as_f64().is_some_and(|x| x >= 0.0)) {
        errors.push("sources.overscan: must be a number >= 0".into());
    }
    if !as_str(get(src, "plateSqueeze")).is_some_and(|s| PLATE_SQUEEZES.contains(&s)) {
        errors.push(format!("sources.plateSqueeze: must be one of {}", PLATE_SQUEEZES.join(", ")));
    }
    let tr = get(src, "track");
    if !is_object(tr) {
        errors.push("sources.track: must be an object".into());
    } else {
        if !is_bool(get(tr, "enabled")) {
            errors.push("sources.track.enabled: must be a boolean".into());
        }
        if !num(get(tr, "matchRadiusDeg")).is_some_and(|x| x > 0.0) {
            errors.push("sources.track.matchRadiusDeg: must be a number > 0".into());
        }
        if !int(get(tr, "maxCarryFrames")).is_some_and(|x| x >= 0.0) {
            errors.push("sources.track.maxCarryFrames: must be an integer >= 0".into());
        }
        if !int(get(tr, "fadeStartFrames")).is_some_and(|x| x >= 0.0) {
            errors.push("sources.track.fadeStartFrames: must be an integer >= 0".into());
        }
        if !in_range(num(get(tr, "damping")), 0.0, 1.0) {
            errors.push("sources.track.damping: must be in [0, 1]".into());
        }
        if !is_bool(get(tr, "cameraMotion")) {
            errors.push("sources.track.cameraMotion: must be a boolean".into());
        }
        if !num(get(tr, "motionSearchDeg")).is_some_and(|x| x > 0.0 && x <= 90.0) {
            errors.push("sources.track.motionSearchDeg: must be a number in (0, 90]".into());
        }
        if !is_bool(get(tr, "backward")) {
            errors.push("sources.track.backward: must be a boolean".into());
        }
    }
    let usd = get(src, "usd");
    if !is_object(usd) {
        errors.push("sources.usd: must be an object".into());
    } else {
        if !is_str(get(usd, "path")) {
            errors.push("sources.usd.path: must be a string".into());
        }
        if !matches!(get(usd, "camera"), Some(Value::Null) | Some(Value::String(_))) {
            errors.push("sources.usd.camera: must be a string or null".into());
        }
        if !is_bool(get(usd, "includeDome")) {
            errors.push("sources.usd.includeDome: must be a boolean".into());
        }
        if !matches!(get(usd, "frame"), Some(Value::Null)) && !is_num(get(usd, "frame")) {
            errors.push("sources.usd.frame: must be a number or null".into());
        }
        if !is_bool(get(usd, "occlusion")) {
            errors.push("sources.usd.occlusion: must be a boolean".into());
        }
        if !is_str(get(usd, "occlusionIgnore")) {
            errors.push("sources.usd.occlusionIgnore: must be a string".into());
        }
        match get(usd, "lights") {
            Some(Value::Object(lights)) => {
                for (prim, choice) in lights {
                    if !is_object(Some(choice)) {
                        errors.push(format!("sources.usd.lights.{prim}: must be an object"));
                        continue;
                    }
                    if let Some(e) = get(Some(choice), "enabled") {
                        if !is_bool(Some(e)) {
                            errors.push(format!("sources.usd.lights.{prim}.enabled: must be a boolean"));
                        }
                    }
                    if let Some(g) = get(Some(choice), "gain") {
                        if !num(Some(g)).is_some_and(|x| x >= 0.0) {
                            errors.push(format!("sources.usd.lights.{prim}.gain: must be a number >= 0"));
                        }
                    }
                    if let Some(c) = get(Some(choice), "color") {
                        let ok = matches!(c, Value::Array(a) if a.len() == 3 && a.iter().all(|v| num(Some(v)).is_some_and(|x| x >= 0.0)));
                        if !ok {
                            errors.push(format!("sources.usd.lights.{prim}.color: must be three numbers >= 0"));
                        }
                    }
                    for key in ["intensity", "radius"] {
                        if let Some(v) = get(Some(choice), key) {
                            if !num(Some(v)).is_some_and(|x| x >= 0.0) {
                                errors.push(format!("sources.usd.lights.{prim}.{key}: must be a number >= 0"));
                            }
                        }
                    }
                    if let Some(v) = get(Some(choice), "exposure") {
                        if num(Some(v)).is_none() {
                            errors.push(format!("sources.usd.lights.{prim}.exposure: must be a number"));
                        }
                    }
                    if let Some(v) = get(Some(choice), "subset") {
                        if !matches!(v, Value::String(_)) {
                            errors.push(format!("sources.usd.lights.{prim}.subset: must be a string"));
                        }
                    }
                    if let Some(v) = get(Some(choice), "shape") {
                        if !matches!(v, Value::String(s) if ["auto", "bounds", "point"].contains(&s.as_str())) {
                            errors.push(format!("sources.usd.lights.{prim}.shape: must be auto, bounds, or point"));
                        }
                    }
                }
            }
            _ => errors.push("sources.usd.lights: must be an object".into()),
        }
    }
}

// Parses "i-j" or "i-jxn" (n from 2), returning (i, j) as numbers, or None.
fn parse_override_id(id: &str) -> Option<(f64, f64)> {
    let (head, n) = match id.split_once('x') {
        Some((h, n)) => (h, Some(n)),
        None => (id, None),
    };
    if let Some(n) = n {
        let b = n.as_bytes();
        if b.is_empty() || !b.iter().all(u8::is_ascii_digit) || !(b'2'..=b'9').contains(&b[0]) {
            return None;
        }
    }
    let (i, j) = head.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if !digits(i) || !digits(j) {
        return None;
    }
    Some((i.parse().ok()?, j.parse().ok()?))
}

fn is_sensor_ghost_id(id: &str) -> bool {
    id.strip_prefix("s-").is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))
}

// "w-n", or "w-n:+m" and "w-n:-m" for a groove order m other than 0 (core/ghosts.js wallGhostId).
fn is_wall_ghost_id(id: &str) -> bool {
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit());
    let Some(d) = id.strip_prefix("w-") else { return false };
    match d.split_once(':') {
        None => digits(d),
        Some((n, m)) => digits(n) && (m.starts_with('+') || m.starts_with('-')) && digits(&m[1..]) && !m[1..].starts_with('0'),
    }
}

fn is_face_ghost_id(id: &str) -> bool {
    id.strip_prefix("f-").is_some_and(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit()))
}

fn check_ghosts(g: Option<&Value>, errors: &mut Vec<String>) {
    if !is_object(g) {
        errors.push("ghosts: must be an object".into());
        return;
    }
    if !num(get(g, "maxReflections")).is_some_and(|x| [0.0, 2.0, 4.0, 6.0].contains(&x)) {
        errors.push("ghosts.maxReflections: must be 0, 2, 4, or 6".into());
    }
    if !num(get(g, "minEnergy")).is_some_and(|x| x >= 0.0) {
        errors.push("ghosts.minEnergy: must be a number >= 0".into());
    }
    if !num(get(g, "cullPeakFraction")).is_some_and(|x| x > 0.0 && x <= 1.0) {
        errors.push("ghosts.cullPeakFraction: must be in (0, 1]".into());
    }
    if !int(get(g, "gridSize")).is_some_and(|x| (2.0..=MAX_GRID_SIZE).contains(&x)) {
        errors.push(format!("ghosts.gridSize: must be an integer in [2, {}]", js_num(MAX_GRID_SIZE)));
    }
    if !int(get(g, "culledGridSize")).is_some_and(|x| x == 0.0 || (2.0..=MAX_GRID_SIZE).contains(&x)) {
        errors.push(format!("ghosts.culledGridSize: must be 0 or an integer in [2, {}]", js_num(MAX_GRID_SIZE)));
    }
    if !num(get(g, "cullFadeStops")).is_some_and(|x| x >= 0.0) {
        errors.push("ghosts.cullFadeStops: must be a number >= 0".into());
    }
    if !num(get(g, "cellPixels")).is_some_and(|x| x >= 0.0) {
        errors.push("ghosts.cellPixels: must be a number >= 0".into());
    }
    if !is_bool(get(g, "edgeDiffraction")) {
        errors.push("ghosts.edgeDiffraction: must be a boolean".into());
    }
    match get(g, "overrides") {
        Some(Value::Object(overrides)) => {
            for (id, o) in overrides {
                let at = format!("ghosts.overrides[\"{id}\"]");
                let pair_ok = parse_override_id(id).is_some_and(|(i, j)| i < j);
                if !is_sensor_ghost_id(id) && !is_face_ghost_id(id) && !is_wall_ghost_id(id) && !pair_ok {
                    errors.push(format!("{at}: id must be \"i-j\" or \"i-jxn\" with i < j, \"s-i\", \"f-i\", \"w-n\", or \"w-n:+m\""));
                }
                if !is_object(Some(o)) {
                    errors.push(format!("{at}: must be an object"));
                    continue;
                }
                if let Some(e) = get(Some(o), "enabled") {
                    if !is_bool(Some(e)) {
                        errors.push(format!("{at}.enabled: must be a boolean"));
                    }
                }
                if let Some(gain) = get(Some(o), "gain") {
                    if !is_num(Some(gain)) {
                        errors.push(format!("{at}.gain: must be a finite number"));
                    }
                }
                if let Some(t) = get(Some(o), "tint") {
                    if !matches!(t, Value::Array(a) if a.len() == 3 && a.iter().all(|x| is_num(Some(x)))) {
                        errors.push(format!("{at}.tint: must be three finite numbers"));
                    }
                }
            }
        }
        _ => errors.push("ghosts.overrides: must be an object".into()),
    }
}

// Checks the flicker section, checkFlicker in core/rig.js.
fn check_flicker(fl: Option<&Value>, errors: &mut Vec<String>) {
    if !is_object(fl) {
        errors.push("flicker: must be an object".into());
        return;
    }
    let unit = |v: Option<&Value>| in_range(num(v), 0.0, 1.0);
    if !(is_bool(get(fl, "enabled"))
        && num(get(fl, "fps")).is_some_and(|x| x > 0.0)
        && num(get(fl, "shutterAngle")).is_some_and(|x| x > 0.0 && x <= 360.0)
        && seed_ok(get(fl, "seed"))
        && unit(get(fl, "variation")))
    {
        errors.push("flicker: needs enabled (boolean), fps (number > 0), shutterAngle (degrees in (0, 360]), seed (integer in [0, 2^32 - 1]), and variation (in [0, 1])".into());
    }
    let mains = get(fl, "mains");
    if !(is_object(mains) && unit(get(mains, "amount")) && num(get(mains, "lineHz")).is_some_and(|x| FLICKER_LINE_HZ.contains(&x))) {
        let hz: Vec<String> = FLICKER_LINE_HZ.iter().map(|x| js_num(*x)).collect();
        errors.push(format!("flicker.mains: needs amount (in [0, 1]) and lineHz ({})", hz.join(" or ")));
    }
    for k in ["organic", "twinkle"] {
        let n = get(fl, k);
        if !(is_object(n) && unit(get(n, "amount")) && num(get(n, "speedHz")).is_some_and(|x| x > 0.0)) {
            errors.push(format!("flicker.{k}: needs amount (in [0, 1]) and speedHz (number > 0)"));
        }
    }
}

fn check_lens_blur(lb: Option<&Value>, errors: &mut Vec<String>) {
    if !is_object(lb) {
        errors.push("lensBlur: must be an object".into());
        return;
    }
    if !is_bool(get(lb, "enabled")) {
        errors.push("lensBlur.enabled: must be a boolean".into());
    }
    if !in_range(num(get(lb, "mix")), 0.0, 1.0) {
        errors.push("lensBlur.mix: must be a number in [0, 1]".into());
    }
    let fs_ok = matches!(get(lb, "fieldSamples"), Some(Value::Array(a)) if a.len() == 2 && a.iter().all(|v| int(Some(v)).is_some_and(|x| (2.0..=LENS_BLUR_MAX_FIELD_SAMPLES).contains(&x))));
    if !fs_ok {
        errors.push(format!("lensBlur.fieldSamples: must be two integers in [2, {}]", js_num(LENS_BLUR_MAX_FIELD_SAMPLES)));
    }
    if !int(get(lb, "pupilSamples")).is_some_and(|x| (LENS_BLUR_MIN_PUPIL_SAMPLES..=LENS_BLUR_MAX_PUPIL_SAMPLES).contains(&x)) {
        errors.push(format!("lensBlur.pupilSamples: must be an integer in [{}, {}]", js_num(LENS_BLUR_MIN_PUPIL_SAMPLES), js_num(LENS_BLUR_MAX_PUPIL_SAMPLES)));
    }
    if !int(get(lb, "maxRadiusPx")).is_some_and(|x| (0.0..=LENS_BLUR_MAX_RADIUS_PX).contains(&x)) {
        errors.push(format!("lensBlur.maxRadiusPx: must be an integer in [0, {}]", js_num(LENS_BLUR_MAX_RADIUS_PX)));
    }
    if !is_bool(get(lb, "diffraction")) {
        errors.push("lensBlur.diffraction: must be a boolean".into());
    }
    if !as_str(get(lb, "edge")).is_some_and(|s| LENS_BLUR_EDGES.contains(&s)) {
        errors.push(format!("lensBlur.edge: must be one of {}", LENS_BLUR_EDGES.join(", ")));
    }
}

// Checks the edgeScatter section, as checkRig in core/rig.js.
fn check_edge_scatter(es: Option<&Value>, errors: &mut Vec<String>) {
    if !is_object(es) {
        errors.push("edgeScatter: must be an object".into());
        return;
    }
    if !is_bool(get(es, "enabled")) {
        errors.push("edgeScatter.enabled: must be a boolean".into());
    }
    if !num(get(es, "gain")).is_some_and(|x| x >= 0.0) {
        errors.push("edgeScatter.gain: must be a number >= 0".into());
    }
    if !int(get(es, "pupilSamples")).is_some_and(|x| (EDGE_SCATTER_MIN_PUPIL_SAMPLES..=EDGE_SCATTER_MAX_PUPIL_SAMPLES).contains(&x)) {
        errors.push(format!(
            "edgeScatter.pupilSamples: must be an integer in [{}, {}]",
            js_num(EDGE_SCATTER_MIN_PUPIL_SAMPLES),
            js_num(EDGE_SCATTER_MAX_PUPIL_SAMPLES)
        ));
    }
    if !int(get(es, "maxSamples")).is_some_and(|x| (1.0..=EDGE_SCATTER_MAX_SAMPLES).contains(&x)) {
        errors.push(format!("edgeScatter.maxSamples: must be an integer in [1, {}]", js_num(EDGE_SCATTER_MAX_SAMPLES)));
    }
    if !num(get(es, "splatPixels")).is_some_and(|x| x > 0.0) {
        errors.push("edgeScatter.splatPixels: must be a number > 0".into());
    }
    if !int(get(es, "neighbors")).is_some_and(|x| (1.0..=EDGE_SCATTER_MAX_NEIGHBORS).contains(&x)) {
        errors.push(format!("edgeScatter.neighbors: must be an integer in [1, {}]", js_num(EDGE_SCATTER_MAX_NEIGHBORS)));
    }
}

// Checks the depthOfField section, as checkRig in core/rig.js.
fn check_depth_of_field(d: Option<&Value>, errors: &mut Vec<String>) {
    if !is_object(d) {
        errors.push("depthOfField: must be an object".into());
        return;
    }
    if !is_bool(get(d, "enabled")) {
        errors.push("depthOfField.enabled: must be a boolean".into());
    }
    if !as_str(get(d, "quality")).is_some_and(|s| DEPTH_OF_FIELD_QUALITIES.contains(&s)) {
        errors.push(format!("depthOfField.quality: must be one of {}", DEPTH_OF_FIELD_QUALITIES.join(", ")));
    }
    if !as_str(get(d, "mode")).is_some_and(|s| DEPTH_OF_FIELD_MODES.contains(&s)) {
        errors.push(format!("depthOfField.mode: must be one of {}", DEPTH_OF_FIELD_MODES.join(", ")));
    }
    for (key, lo, hi) in [
        ("nodePx", DEPTH_OF_FIELD_MIN_NODE_PX, DEPTH_OF_FIELD_MAX_NODE_PX),
        ("pupilSamples", DEPTH_OF_FIELD_MIN_PUPIL_SAMPLES, DEPTH_OF_FIELD_MAX_PUPIL_SAMPLES),
        ("maxConvRadiusPx", DEPTH_OF_FIELD_MIN_CONV_RADIUS_PX, DEPTH_OF_FIELD_MAX_CONV_RADIUS_PX),
    ] {
        if !int(get(d, key)).is_some_and(|x| (lo..=hi).contains(&x)) {
            errors.push(format!("depthOfField.{key}: must be an integer in [{}, {}]", js_num(lo), js_num(hi)));
        }
    }
    if !num(get(d, "bandPx")).is_some_and(|x| x > 0.0) {
        errors.push("depthOfField.bandPx: must be a number > 0".into());
    }
    if !num(get(d, "exactThreshold")).is_some_and(|x| x > 0.0) {
        errors.push("depthOfField.exactThreshold: must be a number > 0".into());
    }
    if !num(get(d, "exactBlurPx")).is_some_and(|x| x >= 0.0) {
        errors.push("depthOfField.exactBlurPx: must be a number >= 0".into());
    }
    if !in_range(num(get(d, "plateOverscan")), 0.0, DEPTH_OF_FIELD_MAX_OVERSCAN) {
        errors.push(format!("depthOfField.plateOverscan: must be a number in [0, {}]", js_num(DEPTH_OF_FIELD_MAX_OVERSCAN)));
    }
    if !is_bool(get(d, "extendEdges")) {
        errors.push("depthOfField.extendEdges: must be a boolean".into());
    }
    if !num(get(d, "plateFocalMm")).is_some_and(|x| x >= 0.0) {
        errors.push("depthOfField.plateFocalMm: must be a number >= 0".into());
    }
    if !is_bool(get(d, "compensateVignetting")) {
        errors.push("depthOfField.compensateVignetting: must be a boolean".into());
    }
    if !is_bool(get(d, "compensateDistortion")) {
        errors.push("depthOfField.compensateDistortion: must be a boolean".into());
    }
    if !is_bool(get(d, "fill")) {
        errors.push("depthOfField.fill: must be a boolean".into());
    }
    if !is_bool(get(d, "useDepth")) {
        errors.push("depthOfField.useDepth: must be a boolean".into());
    }
    if !num(get(d, "flatDepthMm")).is_some_and(|x| x > 0.0) {
        errors.push("depthOfField.flatDepthMm: must be a number > 0".into());
    }
}

fn seed_ok(v: Option<&Value>) -> bool {
    int(v).is_some_and(|x| (0.0..=4294967295.0).contains(&x))
}

fn check_response(sensor: Option<&Value>, errors: &mut Vec<String>) {
    let ps = get(sensor, "photosite");
    if !(is_object(ps) && num(get(ps, "fullWellElectrons")).is_some_and(|x| x > 0.0) && num(get(ps, "electronsPerUnit")).is_some_and(|x| x > 0.0)) {
        errors.push("sensor.photosite: needs fullWellElectrons (number > 0) and electronsPerUnit (number > 0)".into());
    }
    let ol = get(sensor, "olpf");
    if !(is_object(ol) && is_bool(get(ol, "enabled")) && in_range(num(get(ol, "spacingPx")), 0.0, RESPONSE_MAX_OLPF_PX)) {
        errors.push(format!("sensor.olpf: needs enabled (boolean) and spacingPx (in [0, {}])", js_num(RESPONSE_MAX_OLPF_PX)));
    }
    let mo = get(sensor, "mosaic");
    if !(is_object(mo)
        && is_bool(get(mo, "enabled"))
        && as_str(get(mo, "pattern")).is_some_and(|s| MOSAIC_PATTERNS.contains(&s))
        && as_str(get(mo, "demosaic")).is_some_and(|s| DEMOSAIC_METHODS.contains(&s)))
    {
        errors.push(format!(
            "sensor.mosaic: needs enabled (boolean), pattern (one of {}), and demosaic (one of {})",
            MOSAIC_PATTERNS.join(", "),
            DEMOSAIC_METHODS.join(", ")
        ));
    }
    let no = get(sensor, "noise");
    let nonneg = |o: Option<&Value>, k: &str| num(get(o, k)).is_some_and(|x| x >= 0.0);
    if !(is_object(no)
        && is_bool(get(no, "enabled"))
        && nonneg(no, "gain")
        && seed_ok(get(no, "seed"))
        && is_bool(get(no, "shot"))
        && nonneg(no, "readElectrons")
        && nonneg(no, "rowElectrons")
        && nonneg(no, "columnElectrons")
        && num(get(no, "prnu")).is_some_and(|x| (0.0..1.0).contains(&x)))
    {
        errors.push("sensor.noise: needs enabled (boolean), gain (number >= 0), seed (integer in [0, 2^32 - 1]), shot (boolean), readElectrons, rowElectrons, and columnElectrons (numbers >= 0), and prnu (in [0, 1))".into());
    }
    let gr = get(sensor, "grain");
    let radius_ok = matches!(get(gr, "radiusUm"), Some(Value::Array(a)) if a.len() == 3 && a.iter().all(|x| num(Some(x)).is_some_and(|v| v > 0.0)));
    if !(is_object(gr)
        && is_bool(get(gr, "enabled"))
        && nonneg(gr, "gain")
        && seed_ok(get(gr, "seed"))
        && radius_ok
        && num(get(gr, "gamma")).is_some_and(|x| x > 0.0)
        && nonneg(gr, "fogDensity")
        && num(get(gr, "toe")).is_some_and(|x| x > 0.0))
    {
        errors.push("sensor.grain: needs enabled (boolean), gain (number >= 0), seed (integer in [0, 2^32 - 1]), radiusUm (three numbers > 0), gamma (number > 0), fogDensity (number >= 0), and toe (number > 0)".into());
    }
    let hl = get(sensor, "highlights");
    let white_ok = match (num(get(hl, "shoulderWhite")), num(get(hl, "shoulderStart"))) {
        (Some(w), Some(s)) => w > s,
        _ => false,
    };
    if !(is_object(hl)
        && is_bool(get(hl, "enabled"))
        && is_bool(get(hl, "clip"))
        && in_range(num(get(hl, "desaturation")), 0.0, 1.0)
        && num(get(hl, "desaturationStart")).is_some_and(|x| (0.0..1.0).contains(&x))
        && is_bool(get(hl, "shoulder"))
        && nonneg(hl, "shoulderStart")
        && white_ok)
    {
        errors.push("sensor.highlights: needs enabled (boolean), clip (boolean), desaturation (in [0, 1]), desaturationStart (in [0, 1)), shoulder (boolean), shoulderStart (number >= 0), and shoulderWhite (number > shoulderStart)".into());
    }
}

// Joins items as "a", "a and b", or "a, b, and c" (`listJoin`).
fn list_join(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [a] => a.to_string(),
        [a, b] => format!("{a} and {b}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

// Appends "<at>: needs ..." naming only the fields that fail, from checks of (ok, field and rule) (`needs`).
/// Largest number of plates in sensor.stack (`SENSOR_STACK_MAX_PLATES`).
pub const SENSOR_STACK_MAX_PLATES: usize = 8;

// Checks sensor.stack and sensor.activeArea (checkSensorStack in core/rig.js).
fn check_sensor_stack(sensor: Option<&Value>, errors: &mut Vec<String>) {
    match get(sensor, "stack") {
        Some(Value::Array(st)) if st.len() <= SENSOR_STACK_MAX_PLATES => {
            for (k, plate) in st.iter().enumerate() {
                let at = format!("sensor.stack[{k}]");
                if !is_object(Some(plate)) {
                    errors.push(format!("{at}: must be an object"));
                    continue;
                }
                let p = Some(plate);
                let sd = get(p, "semiDiameterMm");
                needs(
                    &at,
                    &[
                        (num(get(p, "thicknessMm")).is_some_and(|x| x > 0.0), "thicknessMm (> 0)"),
                        (num(get(p, "gapMm")).is_some_and(|x| x >= 0.0), "gapMm (>= 0)"),
                        (
                            matches!(sd, None | Some(Value::Null)) || num(sd).is_some_and(|x| x > 0.0),
                            "semiDiameterMm (> 0, or null for half the sensor diagonal)",
                        ),
                    ],
                    errors,
                );
                match get(p, "glass") {
                    None => errors.push(format!("{at}.glass: must be a glass, not air")),
                    Some(g) if as_str(Some(g)) == Some("air") => errors.push(format!("{at}.glass: must be a glass, not air")),
                    Some(g) => {
                        for e in glass_errors(Some(g)) {
                            errors.push(format!("{at}.glass: {e}"));
                        }
                    }
                }
                let none = json!({ "type": "none" });
                for e in coating_errors(get(p, "coating").or(Some(&none))) {
                    errors.push(format!("{at}.coating: {e}"));
                }
            }
        }
        _ => errors.push(format!("sensor.stack: must be a list of at most {SENSOR_STACK_MAX_PLATES} plates")),
    }
    let aa = get(sensor, "activeArea");
    if !is_object(aa) {
        errors.push("sensor.activeArea: must be an object".into());
        return;
    }
    let size = |key: &str| matches!(get(aa, key), Some(Value::Null)) || num(get(aa, key)).is_some_and(|x| x > 0.0);
    needs(
        "sensor.activeArea",
        &[
            (is_bool(get(aa, "enabled")), "enabled (boolean)"),
            (size("widthMm"), "widthMm (> 0, or null for sensor.width)"),
            (size("heightMm"), "heightMm (> 0, or null for sensor.height)"),
            (is_num(get(aa, "offsetXMm")), "offsetXMm (mm)"),
            (is_num(get(aa, "offsetYMm")), "offsetYMm (mm)"),
        ],
        errors,
    );
}

/// Surfaces of the plates of sensor.stack in front of a sensor at `sensor_z` (`stackSurfaces`): two flat surfaces per plate, front (the plate's glass after it) and back (air after it), laid out from the sensor toward the lens, each marked `plate` with the plate's index.
pub fn stack_surfaces(sensor: &Value, sensor_z: f64) -> Vec<Value> {
    let width = num(get(Some(sensor), "width")).unwrap_or(0.0);
    let height = num(get(Some(sensor), "height")).unwrap_or(0.0);
    let Some(Value::Array(stack)) = get(Some(sensor), "stack") else { return vec![] };
    let mut out: Vec<Value> = vec![];
    let mut z = sensor_z;
    for (k, p) in stack.iter().enumerate().rev() {
        let pv = Some(p);
        let t = num(get(pv, "thicknessMm")).unwrap_or(0.0);
        let gap = num(get(pv, "gapMm")).unwrap_or(0.0);
        let sd = num(get(pv, "semiDiameterMm")).unwrap_or(0.5 * width.hypot(height));
        let back = z - gap;
        let front = back - t;
        let coating = get(pv, "coating").cloned().unwrap_or(json!({ "type": "none" }));
        let glass = get(pv, "glass").cloned().unwrap_or(json!("air"));
        let f = with_surface_defaults(
            &json!({ "type": "flat", "radius": 0, "thickness": t, "glass": glass, "semiDiameter": sd, "coating": coating.clone(), "vertexZ": front, "plate": k }),
        );
        let b = with_surface_defaults(
            &json!({ "type": "flat", "radius": 0, "thickness": gap, "glass": "air", "semiDiameter": sd, "coating": coating, "vertexZ": back, "plate": k }),
        );
        out.splice(0..0, [f, b]);
        z = front;
    }
    out
}

// Appends the plates to the lens surfaces, with the last lens surface's thickness set to the distance to the first plate (withPlates in core/rig.js).
fn with_plates(surfaces: &mut Vec<Value>, plates: Vec<Value>) {
    let first = num(get(plates.first(), "vertexZ"));
    if let (Some(first), Some(Value::Object(last))) = (first, surfaces.last_mut()) {
        let z = num(last.get("vertexZ")).unwrap_or(0.0);
        last.insert("thickness".into(), json!(first - z));
    }
    surfaces.extend(plates);
}

fn needs(at: &str, checks: &[(bool, &str)], errors: &mut Vec<String>) {
    let failing: Vec<&str> = checks.iter().filter(|(ok, _)| !ok).map(|(_, what)| *what).collect();
    if !failing.is_empty() {
        errors.push(format!("{at}: needs {}", list_join(&failing)));
    }
}

// Checks contamination.inner: its surface index and its dust.
fn check_inner(p: Option<&Value>, errors: &mut Vec<String>) {
    if !is_object(p) {
        errors.push("contamination.inner: must be an object".into());
        return;
    }
    needs("contamination.inner", &[(int(get(p, "surface")).is_some_and(|x| x >= 1.0), "surface (integer >= 1)")], errors);
    let d = get(p, "dust");
    if !is_object(d) {
        errors.push("contamination.inner.dust: must be an object".into());
    } else {
        needs(
            "contamination.inner.dust",
            &[
                (is_bool(get(d, "enabled")), "enabled (boolean)"),
                (num(get(d, "level")).is_some_and(|x| x > 1.0), "level (> 1)"),
                (num(get(d, "minSizeUm")).is_some_and(|x| x >= 1.0), "minSizeUm (>= 1)"),
                (in_range(num(get(d, "diffuse")), 0.0, 1.0), "diffuse (in [0, 1])"),
                (get(d, "seed").is_none_or(|v| seed_ok(Some(v))), "seed (integer in [0, 2^32))"),
            ],
            errors,
        );
    }
}

// Checks contamination.pane: its distance and index, and its dust and drops as on an element.
fn check_pane(p: Option<&Value>, errors: &mut Vec<String>) {
    let pos = |v: Option<&Value>| num(v).is_some_and(|x| x > 0.0);
    if !is_object(p) {
        errors.push("contamination.pane: must be an object".into());
        return;
    }
    needs("contamination.pane", &[(pos(get(p, "distanceMm")), "distanceMm (> 0)"), (num(get(p, "index")).is_some_and(|x| x >= 1.0), "index (>= 1)")], errors);
    let d = get(p, "dust");
    if !is_object(d) {
        errors.push("contamination.pane.dust: must be an object".into());
    } else {
        needs(
            "contamination.pane.dust",
            &[
                (is_bool(get(d, "enabled")), "enabled (boolean)"),
                (num(get(d, "level")).is_some_and(|x| x > 1.0), "level (> 1)"),
                (num(get(d, "minSizeUm")).is_some_and(|x| x >= 1.0), "minSizeUm (>= 1)"),
                (in_range(num(get(d, "diffuse")), 0.0, 1.0), "diffuse (in [0, 1])"),
                (get(d, "seed").is_none_or(|v| seed_ok(Some(v))), "seed (integer in [0, 2^32))"),
            ],
            errors,
        );
    }
    let w = get(p, "drops");
    if !is_object(w) {
        errors.push("contamination.pane.drops: must be an object".into());
    } else {
        let lo = num(get(w, "radiusMinMm"));
        needs(
            "contamination.pane.drops",
            &[
                (is_bool(get(w, "enabled")), "enabled (boolean)"),
                (in_range(num(get(w, "coverage")), 0.0, MAX_DROP_COVERAGE), "coverage (in [0, 0.9])"),
                (pos(get(w, "radiusMinMm")), "radiusMinMm (> 0)"),
                (num(get(w, "radiusMaxMm")).is_some_and(|x| lo.is_some_and(|l| x >= l)), "radiusMaxMm (>= radiusMinMm)"),
                (num(get(w, "contactAngle")).is_some_and(|x| x > 0.0 && x <= 90.0), "contactAngle (degrees in (0, 90])"),
                (get(w, "seed").is_none_or(|v| seed_ok(Some(v))), "seed (integer in [0, 2^32))"),
            ],
            errors,
        );
    }
}

fn check_contamination(r: &Value, errors: &mut Vec<String>) {
    let pos = |v: Option<&Value>| num(v).is_some_and(|x| x > 0.0);
    let c = get(Some(r), "contamination");
    if !is_object(c) {
        errors.push("contamination: must be an object".into());
    } else {
        if !num(get(c, "minValue")).is_some_and(|x| x >= 0.0) {
            errors.push("contamination.minValue: must be a number >= 0".into());
        }
        if !num(get(c, "gain")).is_some_and(|x| x >= 0.0) {
            errors.push("contamination.gain: must be a number >= 0".into());
        }
        if !is_bool(get(c, "enabled")) {
            errors.push("contamination.enabled: must be a boolean".into());
        }
        for e in ["front", "rear"] {
            let el = get(c, e);
            let at = format!("contamination.{e}");
            if !is_object(el) {
                errors.push(format!("{at}: must be an object"));
                continue;
            }
            let common = |k: &str, x: Option<&Value>, errors: &mut Vec<String>| {
                if !is_object(x) {
                    errors.push(format!("{at}.{k}: must be an object"));
                    return false;
                }
                if !is_bool(get(x, "enabled")) {
                    errors.push(format!("{at}.{k}.enabled: must be a boolean"));
                }
                if !is_str(get(x, "texture")) {
                    errors.push(format!("{at}.{k}.texture: must be a string (empty for procedural)"));
                }
                if let Some(seed) = get(x, "seed") {
                    if !seed_ok(Some(seed)) {
                        errors.push(format!("{at}.{k}.seed: must be an integer in [0, 2^32)"));
                    }
                }
                true
            };
            let at_least = |x: Option<&Value>, lo: f64| num(x).is_some_and(|v| v >= lo);
            let d = get(el, "dust");
            if common("dust", d, errors) {
                needs(
                    &format!("{at}.dust"),
                    &[
                        (num(get(d, "level")).is_some_and(|x| x > 1.0), "level (cleanliness level > 1)"),
                        (at_least(get(d, "minSizeUm"), 1.0), "minSizeUm (micrometers >= 1)"),
                        (in_range(num(get(d, "diffuse")), 0.0, 1.0), "diffuse (in [0, 1])"),
                    ],
                    errors,
                );
            }
            let s = get(el, "scratches");
            if common("scratches", s, errors) {
                needs(
                    &format!("{at}.scratches"),
                    &[
                        (int(get(s, "count")).is_some_and(|x| (0.0..=MAX_CONTAMINATION_COUNT).contains(&x)), "count (integer in [0, 10000])"),
                        (pos(get(s, "lengthMm")), "lengthMm (> 0)"),
                        (pos(get(s, "widthUm")), "widthUm (> 0)"),
                        (at_least(get(s, "widthVariation"), 0.0), "widthVariation (>= 0)"),
                        (is_num(get(s, "angle")), "angle (degrees)"),
                        (is_num(get(s, "angleSpread")), "angleSpread (degrees)"),
                        (at_least(get(s, "arcRadiusMm"), 0.0), "arcRadiusMm (>= 0, 0 for straight)"),
                        (in_range(num(get(s, "strength")), 0.0, 1.0), "strength (in [0, 1])"),
                    ],
                    errors,
                );
            }
            let m = get(el, "smudge");
            if common("smudge", m, errors) {
                needs(
                    &format!("{at}.smudge"),
                    &[
                        (pos(get(m, "radiusMm")), "radiusMm (> 0)"),
                        (at_least(get(m, "thicknessNm"), 0.0), "thicknessNm (>= 0)"),
                        (at_least(get(m, "rmsNm"), 0.0), "rmsNm (>= 0)"),
                        (pos(get(m, "streakWidthUm")), "streakWidthUm (> 0)"),
                        (pos(get(m, "streakLengthUm")), "streakLengthUm (> 0)"),
                        (is_num(get(m, "wipeAngle")), "wipeAngle (degrees)"),
                        (at_least(get(m, "wipeRadiusMm"), 0.0), "wipeRadiusMm (>= 0, 0 for a straight wipe)"),
                        (num(get(m, "tailExponent")).is_some_and(|x| x == 0.0 || x > 1.0), "tailExponent (0 for a Gaussian correlation, or > 1)"),
                        (int(get(m, "ridgeCount")).is_some_and(|x| (0.0..=MAX_CONTAMINATION_COUNT).contains(&x)), "ridgeCount (integer in [0, 10000])"),
                        (at_least(get(m, "ridgeThicknessNm"), 0.0), "ridgeThicknessNm (>= 0)"),
                        (pos(get(m, "ridgeWidthUm")), "ridgeWidthUm (> 0)"),
                        (at_least(get(m, "index"), 1.0), "index (>= 1)"),
                    ],
                    errors,
                );
            }
            let z = get(el, "haze");
            if common("haze", z, errors) {
                needs(
                    &format!("{at}.haze"),
                    &[
                        (at_least(get(z, "rmsNm"), 0.0), "rmsNm (>= 0)"),
                        (pos(get(z, "correlationUm")), "correlationUm (> 0)"),
                        (at_least(get(z, "index"), 1.0), "index (>= 1)"),
                    ],
                    errors,
                );
            }
            let w = get(el, "drops");
            if !is_object(w) {
                errors.push(format!("{at}.drops: must be an object"));
            } else {
                let lo = num(get(w, "radiusMinMm"));
                needs(
                    &format!("{at}.drops"),
                    &[
                        (is_bool(get(w, "enabled")), "enabled (boolean)"),
                        (in_range(num(get(w, "coverage")), 0.0, MAX_DROP_COVERAGE), "coverage (in [0, 0.9])"),
                        (pos(get(w, "radiusMinMm")), "radiusMinMm (> 0)"),
                        (num(get(w, "radiusMaxMm")).is_some_and(|x| lo.is_some_and(|l| x >= l)), "radiusMaxMm (>= radiusMinMm)"),
                        (num(get(w, "contactAngle")).is_some_and(|x| x > 0.0 && x <= 90.0), "contactAngle (degrees in (0, 90])"),
                        (get(w, "seed").is_none_or(|v| seed_ok(Some(v))), "seed (integer in [0, 2^32))"),
                    ],
                    errors,
                );
            }
        }
        check_pane(get(c, "pane"), errors);
        check_inner(get(c, "inner"), errors);
    }
    let sensor = get(Some(r), "sensor");
    if is_object(sensor) {
        let sd = get(sensor, "dust").filter(|v| v.is_object());
        let display = format!("display ({})", SENSOR_DUST_DISPLAYS.join(" or "));
        needs(
            "sensor.dust",
            &[
                (is_bool(get(sd, "enabled")), "enabled (boolean)"),
                (num(get(sd, "gain")).is_some_and(|x| x >= 0.0), "gain (number >= 0)"),
                (num(get(sd, "level")).is_some_and(|x| x > 1.0), "level (> 1)"),
                (num(get(sd, "minSizeUm")).is_some_and(|x| x >= 1.0), "minSizeUm (>= 1)"),
                (pos(get(sd, "distanceMm")), "distanceMm (> 0)"),
                (seed_ok(get(sd, "seed")), "seed (integer in [0, 2^32))"),
                (is_str(get(sd, "texture")), "texture (string)"),
                (as_str(get(sd, "display")).is_some_and(|s| SENSOR_DUST_DISPLAYS.contains(&s)), display.as_str()),
            ],
            errors,
        );
    }
}

/// The shape of a value for the unknown field check, as in core/rig.js: a value that is not inspected, an object with named fields, an array, or an object keyed by ids.
pub enum Shape {
    Any,
    Fields(Vec<(String, Shape)>),
    Items(Box<Shape>),
    /// The entries' shape, and whether a path names an entry as ["id"] or as .id.
    Map(Box<Shape>, bool),
}

impl Shape {
    /// The shape of a default value: an object gives its keys as fields, every other value is not inspected (`shapeOf`).
    pub fn of(value: &Value) -> Shape {
        match value {
            Value::Object(m) => Shape::Fields(m.iter().map(|(k, v)| (k.clone(), Shape::of(v))).collect()),
            _ => Shape::Any,
        }
    }

    /// A shape of named fields whose values are not inspected (`named`).
    pub fn named(keys: &[&str]) -> Shape {
        Shape::Fields(keys.iter().map(|k| (k.to_string(), Shape::Any)).collect())
    }

    /// Sets the shape of field `key`, adding the field when the shape has none of that name.
    pub fn set(&mut self, key: &str, shape: Shape) {
        if let Shape::Fields(fields) = self {
            match fields.iter_mut().find(|(k, _)| k == key) {
                Some(entry) => entry.1 = shape,
                None => fields.push((key.to_string(), shape)),
            }
        }
    }

    /// The shape of field `key`.
    pub fn field_mut(&mut self, key: &str) -> Option<&mut Shape> {
        match self {
            Shape::Fields(fields) => fields.iter_mut().find(|(k, _)| k == key).map(|(_, s)| s),
            _ => None,
        }
    }
}

// Fields of one entry of lens.surfaces, SURFACE_FIELDS in core/rig.js; vertexZ and plate are the derived fields of a normalized rig.
const SURFACE_FIELDS: &[&str] = &[
    "type",
    "radius",
    "thickness",
    "glass",
    "semiDiameter",
    "coating",
    "conic",
    "coefficients",
    "oddCoefficients",
    "a2",
    "axis",
    "radiusX",
    "radiusY",
    "conicX",
    "conicY",
    "edgeFinish",
    "vertexZ",
    "plate",
    "figure",
];

// Fields of one entry of lens.walls, WALL_FIELDS in core/rig.js.
const WALL_FIELDS: &[&str] = &[
    "radiusMm", "zStartMm", "zEndMm", "reflectance", "roughnessNm", "finish", "wavinessRad", "wavinessMm", "grooveMm", "grooveDepthUm", "grooveOrders", "seed",
];

// Fields of one plate of sensor.stack, the keys of defaultPlate() in core/rig.js.
const PLATE_FIELDS: &[&str] = &["thicknessMm", "glass", "coating", "gapMm", "semiDiameterMm"];

// Fields of one entry of ghosts.overrides and of sources.usd.lights, OVERRIDE_FIELDS and USD_LIGHT_FIELDS in core/rig.js.
const OVERRIDE_FIELDS: &[&str] = &["enabled", "gain", "tint"];
const USD_LIGHT_FIELDS: &[&str] = &["enabled", "gain", "color", "intensity", "radius", "exposure", "subset", "shape"];

// The shape of a rig document: the fields of the default rig, the lens, and the optional fields the defaults do not carry (`rigShape`).
// meta, a glass, and a coating are not inspected.
fn rig_shape() -> Shape {
    let mut shape = Shape::of(&default_rig_value());
    shape.set("meta", Shape::Any);
    shape.set("animation", Shape::Any);
    let mut barrel = Shape::of(&barrel_defaults());
    let throat: Vec<&str> = std::iter::once("enabled").chain(THROAT_FIELDS).collect();
    barrel.set("throat", Shape::named(&throat));
    shape.set(
        "lens",
        Shape::Fields(vec![
            ("surfaces".into(), Shape::Items(Box::new(Shape::named(SURFACE_FIELDS)))),
            ("walls".into(), Shape::Items(Box::new(Shape::named(WALL_FIELDS)))),
            ("barrel".into(), barrel),
            ("hood".into(), Shape::of(&hood_defaults())),
            ("edgeFinish".into(), Shape::Any),
            ("squeeze".into(), Shape::Any),
            ("zoom".into(), Shape::Any),
            ("focus".into(), Shape::Any),
        ]),
    );
    if let Some(sensor) = shape.field_mut("sensor") {
        sensor.set("stack", Shape::Items(Box::new(Shape::named(PLATE_FIELDS))));
    }
    if let Some(ghosts) = shape.field_mut("ghosts") {
        ghosts.set("overrides", Shape::Map(Box::new(Shape::named(OVERRIDE_FIELDS)), true));
    }
    if let Some(usd) = shape.field_mut("sources").and_then(|s| s.field_mut("usd")) {
        usd.set("lights", Shape::Map(Box::new(Shape::named(USD_LIGHT_FIELDS)), false));
    }
    for e in ["front", "rear"] {
        if let Some(haze) = shape.field_mut("contamination").and_then(|c| c.field_mut(e)).and_then(|el| el.field_mut("haze")) {
            haze.set("seed", Shape::Any);
        }
    }
    shape
}

/// Appends "<path>: unknown field" for every field of `value` that `shape` does not name, in document order (`unknownFields`).
pub fn unknown_fields(value: &Value, shape: &Shape, at: &str, out: &mut Vec<String>) {
    match (shape, value) {
        (Shape::Items(items), Value::Array(a)) => {
            for (k, v) in a.iter().enumerate() {
                unknown_fields(v, items, &format!("{at}[{k}]"), out);
            }
        }
        (Shape::Map(entry, quoted), Value::Object(m)) => {
            for (k, v) in m {
                let path = if *quoted { format!("{at}[\"{k}\"]") } else { format!("{at}.{k}") };
                unknown_fields(v, entry, &path, out);
            }
        }
        (Shape::Fields(fields), Value::Object(m)) => {
            for (k, v) in m {
                let path = if at.is_empty() { k.clone() } else { format!("{at}.{k}") };
                match fields.iter().find(|(name, _)| name == k) {
                    Some((_, sub)) => unknown_fields(v, sub, &path, out),
                    None => out.push(format!("{path}: unknown field")),
                }
            }
        }
        _ => {}
    }
}

/// "meta.writtenBy: written by <writer>" for a document that records its writer (`rigWarnings`).
pub fn written_by_warning(doc: &Value) -> Option<String> {
    as_str(get(get(Some(doc), "meta"), "writtenBy")).map(|by| format!("meta.writtenBy: written by {by}"))
}

// The warnings of a rig document: one line per field this build does not know, then the document's recorded writer when there is such a field (`rigWarnings`).
fn rig_warnings(rig: &Value) -> Vec<String> {
    let mut warnings = vec![];
    unknown_fields(rig, &rig_shape(), "", &mut warnings);
    if !warnings.is_empty() {
        warnings.extend(written_by_warning(rig));
    }
    warnings.extend(focus_clamp_warning(rig));
    warnings
}

/// "sensor.focusDistanceMm: <asked> mm is closer than the closest focus; rendered at <closest> mm" for a normalized rig whose focus was clamped (lens.focus.clamp, docs/schema/motion.md).
pub fn focus_clamp_warning(rig: &Value) -> Option<String> {
    let clamp = rig.pointer("/lens/focus/clamp")?;
    let asked = num(clamp.get("requestedMm"))?;
    let closest = num(clamp.get("closestMm"))?;
    Some(format!("sensor.focusDistanceMm: {} mm is closer than the closest focus; rendered at {} mm", round_mm(asked), round_mm(closest)))
}

// A distance in mm as a warning shows it: one decimal place, without a trailing ".0".
fn round_mm(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}") }
}

/// Validates a rig document against the current schema; missing fields that have defaults are not errors (`validateRig`).
/// A field this build does not know is a warning, not an error, and is kept as it is.
/// A document at an older version is not migrated here, as in the JavaScript.
pub fn validate_rig(rig: &Value) -> Validation {
    if !is_object(Some(rig)) {
        return Validation { ok: false, errors: vec!["rig: must be an object".into()], warnings: vec![] };
    }
    let mut errors = vec![];
    check_rig(&fill_defaults(rig), &mut errors);
    Validation { ok: errors.is_empty(), errors, warnings: rig_warnings(rig) }
}

/// The document with meta.writtenBy set to "<host> <version>", the host and the version of the build that writes it (`withWrittenBy`).
/// A scene's inline rig takes it too.
pub fn with_written_by(doc: &Value, host: &str) -> Value {
    let mut out = doc.clone();
    let Value::Object(m) = &mut out else { return out };
    if !is_object(m.get("meta")) {
        m.insert("meta".into(), json!({}));
    }
    m["meta"]["writtenBy"] = json!(format!("{host} {LENSED_VERSION}"));
    let inline_rig = as_str(m.get("kind")) == Some("scene") && is_object(m.get("rig")) && !matches!(get(m.get("rig"), "path"), Some(Value::String(_)));
    if inline_rig {
        let rig = with_written_by(&m["rig"], host);
        m.insert("rig".into(), rig);
    }
    out
}

// The lens laid out from a surface list with the thicknesses given, for the paraxial focus of a state of the prescription.
fn lens_at(surfaces: &[Value], thickness: &[f64]) -> Result<Lens, RigError> {
    let mut list = surfaces.to_vec();
    let mut z = 0.0;
    for (s, &t) in list.iter_mut().zip(thickness) {
        if let Value::Object(m) = s {
            m.insert("thickness".into(), json!(t));
            m.insert("vertexZ".into(), json!(z));
        }
        z += t;
    }
    serde_json::from_value(json!({ "surfaces": list })).map_err(|e| RigError(format!("lens: {e}")))
}

// Distance from the last surface to the paraxial image of an axial object at `distance` mm, for the thicknesses given.
fn back_focus(surfaces: &[Value], thickness: &[f64], distance: f64) -> Result<f64, RigError> {
    let lens = lens_at(surfaces, thickness)?;
    let last = lens.surfaces.last().map(|s| s.vz()).unwrap_or(0.0);
    Ok(focus_z(&lens, distance, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(e.to_string()))? - last)
}

// Distance from the last surface to the plane of best focus (crate::sensor::best_focus_z) of an axial object at `distance` mm, for the thicknesses given.
fn best_back_focus(surfaces: &[Value], thickness: &[f64], distance: f64, iris: (&Iris, f64)) -> Result<f64, RigError> {
    let lens = lens_at(surfaces, thickness)?;
    let last = lens.surfaces.last().map(|s| s.vz()).unwrap_or(0.0);
    Ok(best_focus_z(&lens, distance, AUTO_FOCUS_LAMBDA_NM, Some(iris)).map_err(RigError)? - last)
}

// The iris the auto focus is found through: the rig's iris with the scale `open_f` over its f-number, at most 1, or with the scale, rotation, and roundness its mechanism gives that scale (crate::iris::mechanism_shape), as the trace applies it.
fn focus_iris(out: &Value, open_f: f64) -> Result<(Iris, f64), RigError> {
    let mut iris: Iris = serde_json::from_value(out["iris"].clone()).map_err(|e| RigError(format!("iris: {e}")))?;
    let circle = (open_f / iris.f_number).min(1.0);
    let mut scale = circle;
    if truthy(out.pointer("/iris/mechanism/enabled")) {
        if let Some(shape) = crate::iris::mechanism_shape(iris.blades, &iris.mechanism, circle) {
            iris.rotation = shape.rotation;
            iris.roundness = shape.roundness;
            scale = shape.scale.min(1.0);
        }
    }
    Ok((iris, scale))
}

// Steps of the search for the bracket of a motion's root over its range.
const MOTION_SEARCH_STEPS: usize = 400;

// Distance in mm of the image from its place within which a motion is taken as solved.
const MOTION_TOLERANCE_MM: f64 = 1e-9;

// The root of f nearest `start` in [lo, hi]: start itself when f is within MOTION_TOLERANCE_MM there, so a solved rig keeps its motion, else the first change of sign met going from start toward lo, then toward hi, in steps of the range over MOTION_SEARCH_STEPS with the last step ending on lo or hi, refined by bisection; None without one.
fn motion_root(f: &dyn Fn(f64) -> Result<f64, RigError>, lo: f64, hi: f64, start: f64) -> Result<Option<f64>, RigError> {
    let step = (hi - lo) / MOTION_SEARCH_STEPS as f64;
    if !(step > 0.0) {
        return Ok(None);
    }
    let start = start.clamp(lo, hi);
    for dir in [-1.0, 1.0] {
        let (mut a, mut fa) = (start, f(start)?);
        if fa.abs() <= MOTION_TOLERANCE_MM {
            return Ok(Some(a));
        }
        loop {
            // The last step ends on the end of the range, so a root between the last whole step and lo or hi is met.
            let b = (a + dir * step).clamp(lo, hi);
            if b == a {
                break;
            }
            let fb = f(b)?;
            if fa.is_finite() && fb.is_finite() && fa * fb <= 0.0 {
                let (mut x0, mut x1, mut f0) = (a, b, fa);
                for _ in 0..60 {
                    let c = 0.5 * (x0 + x1);
                    let fc = f(c)?;
                    if f0 * fc <= 0.0 {
                        x1 = c;
                    } else {
                        x0 = c;
                        f0 = fc;
                    }
                }
                return Ok(Some(0.5 * (x0 + x1)));
            }
            a = b;
            fa = fb;
        }
    }
    Ok(None)
}

// The closest focus of a lens at its full travel: the distance in mm, farther than `asked`, whose image `image` (at the full travel, against the sensor) brings to the sensor.
// The root is sought in the inverse distance between infinity and `asked` by the Illinois form of regula falsi (Dowell and Jarratt 1971); None when the image does not change sign there.
fn closest_focus(image: &dyn Fn(f64) -> Result<f64, RigError>, asked: f64) -> Result<Option<f64>, RigError> {
    if !(asked.is_finite() && asked > 0.0) {
        return Ok(None);
    }
    let g = |q: f64| image(if q > 0.0 { 1.0 / q } else { f64::INFINITY });
    let (mut x0, mut x1) = (0.0, 1.0 / asked);
    let (mut g0, mut g1) = (g(x0)?, g(x1)?);
    if !(g0.is_finite() && g1.is_finite()) || g0 * g1 > 0.0 {
        return Ok(None);
    }
    for _ in 0..60 {
        if g1.abs() <= MOTION_TOLERANCE_MM {
            break;
        }
        if g0.abs() <= MOTION_TOLERANCE_MM {
            x1 = x0;
            break;
        }
        let c = (x0 * g1 - x1 * g0) / (g1 - g0);
        let fc = g(c)?;
        if fc * g1 < 0.0 {
            x0 = x1;
            g0 = g1;
        } else {
            g0 *= 0.5;
        }
        x1 = c;
        g1 = fc;
    }
    Ok((x1 > 0.0).then(|| 1.0 / x1))
}

// The root of f nearest `start` in [lo, hi]: start itself when f is within MOTION_TOLERANCE_MM there, else the first change of sign met stepping outward from start to both sides at once, in steps of the range over MOTION_SEARCH_STEPS, refined by regula falsi; None without one.
fn nearest_root(f: &dyn Fn(f64) -> Result<f64, RigError>, lo: f64, hi: f64, start: f64) -> Result<Option<f64>, RigError> {
    let step = (hi - lo) / MOTION_SEARCH_STEPS as f64;
    if !(step > 0.0) {
        return Ok(None);
    }
    let start = start.clamp(lo, hi);
    let f0 = f(start)?;
    if f0.abs() <= MOTION_TOLERANCE_MM {
        return Ok(Some(start));
    }
    let mut side = [(start, f0), (start, f0)];
    loop {
        let mut moved = false;
        for (k, dir) in [-1.0, 1.0].into_iter().enumerate() {
            let (a, fa) = side[k];
            let b = (a + dir * step).clamp(lo, hi);
            if b == a {
                continue;
            }
            moved = true;
            let fb = f(b)?;
            if fa.is_finite() && fb.is_finite() && fa * fb <= 0.0 {
                // The Illinois form of regula falsi (Dowell and Jarratt 1971), to MOTION_TOLERANCE_MM or 60 steps.
                let (mut x0, mut g0, mut x1, mut g1) = (a, fa, b, fb);
                for _ in 0..60 {
                    if g1.abs() <= MOTION_TOLERANCE_MM {
                        return Ok(Some(x1));
                    }
                    if g0.abs() <= MOTION_TOLERANCE_MM {
                        return Ok(Some(x0));
                    }
                    let c = (x0 * g1 - x1 * g0) / (g1 - g0);
                    let fc = f(c)?;
                    if fc * g1 < 0.0 {
                        x0 = x1;
                        g0 = g1;
                    } else {
                        g0 *= 0.5;
                    }
                    x1 = c;
                    g1 = fc;
                }
                return Ok(Some(if g0.abs() < g1.abs() { x0 } else { x1 }));
            }
            side[k] = (b, fb);
        }
        if !moved {
            return Ok(None);
        }
    }
}

// Per gap of lens.focus, the distance between its two surfaces at the edge less their distance at the vertices: the sag of the surface behind the gap less the sag of the surface in front, at the smaller of their semi diameters, the least over the x and y directions.
// A gap whose thickness plus this offset falls below 0 has the edges of its surfaces pass through each other.
fn edge_offsets(surfaces: &[Value], thickness: &[f64], rates: &[(usize, f64)]) -> Result<Vec<f64>, RigError> {
    let lens = lens_at(surfaces, thickness)?;
    let sag = |s: &crate::lens::Surface, x: f64, y: f64| surface_sag_z(s, x, y) - s.vz();
    Ok(rates
        .iter()
        .map(|&(k, _)| {
            let (front, back) = (&lens.surfaces[k], &lens.surfaces[k + 1]);
            let h = front.semi_diameter.min(back.semi_diameter);
            [(h, 0.0), (0.0, h)].iter().map(|&(x, y)| sag(back, x, y) - sag(front, x, y)).filter(|d| d.is_finite()).fold(f64::INFINITY, f64::min)
        })
        .map(|d| if d.is_finite() { d } else { 0.0 })
        .collect())
}

// The index of an air gap a motion names: an integer surface index whose glass is air and that is not the last surface.
fn motion_gap(surfaces: &[Value], v: Option<&Value>, at: &str) -> Result<usize, RigError> {
    let k = int(v).filter(|&k| k >= 0.0 && (k as usize) + 1 < surfaces.len()).ok_or_else(|| RigError(format!("{at}: must be the index of a surface before the last")))? as usize;
    if as_str(get(Some(&surfaces[k]), "glass")) != Some("air") {
        return Err(RigError(format!("{at}: surface {k} is not followed by air")));
    }
    Ok(k)
}

// Moves the lens's groups: sets the thickness of every air gap that lens.zoom and lens.focus name, on the surface list of a rig whose plates are dropped (docs/schema/motion.md).
// lens.zoom: {position in [0, 1], gaps: [{surface, values}], compensator: {grow, shrink}}; a gap's thickness is its values, tabulated at equal steps of the position, read linearly at the position.
// With a compensator the thickness of surface `grow` takes a shift and that of `shrink` its opposite, solved so the paraxial image of an axial point at infinity lies as far behind the last surface as at position 0.
// lens.focus: {gaps: [{surface, rate}]}; each gap's thickness takes rate times a travel solved so the image of an axial point at sensor.focusDistanceMm on the plane of sensor.focusPlane lies on the sensor: as far behind the last surface as the image of infinity without travel for sensor.z "auto", and on the plane of a set sensor.z, measured from the first vertex of the prescription as moved, otherwise.
// A gap of lens.focus that lens.zoom does not set takes its thickness without travel from its own `rest`, which the first normalization fills from the surface.
// The travel is written to lens.focus.travel and the compensator's shift to lens.zoom.shift, and each is where its next solve starts; lens.focus.openFNumber takes the wide open f-number of the prescription without travel, and lens.focus.squeeze its anamorphic squeeze (lens_squeeze in sensor.rs).
fn move_groups(out: &mut Value) -> Result<(), RigError> {
    let zoom = out.pointer("/lens/zoom").cloned();
    let focus = out.pointer("/lens/focus").cloned();
    if zoom.is_none() && focus.is_none() {
        return Ok(());
    }
    let surfaces: Vec<Value> = out.pointer("/lens/surfaces").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut t: Vec<f64> = surfaces.iter().map(|s| num(get(Some(s), "thickness")).unwrap_or(0.0)).collect();
    let before: Vec<f64> = t.clone();
    let inf = f64::INFINITY;
    let mut shift = 0.0;
    let mut zoomed = vec![false; t.len()];
    if let Some(z) = zoom.as_ref() {
        if !is_object(Some(z)) {
            return Err(RigError("lens.zoom: must be an object".into()));
        }
        let position = match get(Some(z), "position") {
            None => 0.0,
            v => num(v).filter(|p| (0.0..=1.0).contains(p)).ok_or_else(|| RigError("lens.zoom.position: must be a number in [0, 1]".into()))?,
        };
        let gaps = get(Some(z), "gaps").and_then(|v| v.as_array()).filter(|a| !a.is_empty()).ok_or_else(|| RigError("lens.zoom.gaps: must be a list of at least one gap".into()))?;
        let mut first = t.clone();
        for (i, g) in gaps.iter().enumerate() {
            let k = motion_gap(&surfaces, get(Some(g), "surface"), &format!("lens.zoom.gaps[{i}].surface"))?;
            let listed = get(Some(g), "values").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
            let values: Vec<f64> = get(Some(g), "values").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| num(Some(v))).collect()).unwrap_or_default();
            if values.len() < 2 || values.len() != listed || values.iter().any(|&v| !(v >= 0.0)) {
                return Err(RigError(format!("lens.zoom.gaps[{i}].values: must list at least two thicknesses >= 0")));
            }
            let x = position * (values.len() - 1) as f64;
            let j = (x.floor() as usize).min(values.len() - 2);
            t[k] = values[j] + (values[j + 1] - values[j]) * (x - j as f64);
            first[k] = values[0];
            zoomed[k] = true;
        }
        if let Some(c) = get(Some(z), "compensator") {
            let grow = motion_gap(&surfaces, get(Some(c), "grow"), "lens.zoom.compensator.grow")?;
            let shrink = motion_gap(&surfaces, get(Some(c), "shrink"), "lens.zoom.compensator.shrink")?;
            if grow == shrink || !zoomed[grow] || !zoomed[shrink] {
                return Err(RigError("lens.zoom.compensator: grow and shrink must be two different gaps of lens.zoom.gaps".into()));
            }
            let paraxial_plane = as_str(out.pointer("/sensor/focusPlane")) == Some("paraxial");
            // The image of infinity behind the last surface on the plane of sensor.focusPlane, through the iris at the zoom state's own wide open f-number.
            let infinity_image = |s: &[f64], best: bool| -> Result<f64, RigError> {
                if !best {
                    return back_focus(&surfaces, s, inf);
                }
                let para = crate::sensor::paraxial_trace(&lens_at(&surfaces, s)?, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(format!("lens.zoom: {e}")))?;
                let (iris, scale) = focus_iris(out, para.efl.abs() / (2.0 * para.entrance_pupil_radius))?;
                best_back_focus(&surfaces, s, inf, (&iris, scale))
            };
            let base = t.clone();
            let shifted = |d: f64| -> Vec<f64> {
                let mut s = base.clone();
                s[grow] += d;
                s[shrink] -= d;
                s
            };
            let paraxial_target = back_focus(&surfaces, &first, inf)?;
            let paraxial = |d: f64| -> Result<f64, RigError> { Ok(back_focus(&surfaces, &shifted(d), inf)? - paraxial_target) };
            let target = infinity_image(&first, !paraxial_plane)?;
            let held = |d: f64| -> Result<f64, RigError> { Ok(infinity_image(&shifted(d), !paraxial_plane)? - target) };
            let start = num(get(Some(z), "shift")).unwrap_or(0.0);
            // The paraxial image finds a start near the root, then the plane of sensor.focusPlane is solved from there.
            let near =
                if held(start)?.abs() <= MOTION_TOLERANCE_MM { start } else { motion_root(&paraxial, -base[grow], base[shrink], start)?.unwrap_or(start) };
            shift = nearest_root(&held, -base[grow], base[shrink], near)?
                .ok_or_else(|| RigError("lens.zoom.compensator: no shift holds the image of infinity in place at this position".into()))?;
            t[grow] += shift;
            t[shrink] -= shift;
        }
    }
    let mut travel = 0.0;
    // The distance asked for and the closest focus, in mm, when the asked distance lies closer than the full travel reaches.
    let mut clamp: Option<(f64, f64)> = None;
    let mut open = 0.0;
    let mut squeeze = 1.0;
    let mut rests: Vec<(usize, f64)> = vec![];
    if let Some(fc) = focus.as_ref() {
        if !is_object(Some(fc)) {
            return Err(RigError("lens.focus: must be an object".into()));
        }
        let gaps = get(Some(fc), "gaps").and_then(|v| v.as_array()).filter(|a| !a.is_empty()).ok_or_else(|| RigError("lens.focus.gaps: must be a list of at least one gap".into()))?;
        let mut rates: Vec<(usize, f64)> = vec![];
        for (i, g) in gaps.iter().enumerate() {
            let k = motion_gap(&surfaces, get(Some(g), "surface"), &format!("lens.focus.gaps[{i}].surface"))?;
            let rate = num(get(Some(g), "rate")).filter(|r| r.is_finite() && *r != 0.0).ok_or_else(|| RigError(format!("lens.focus.gaps[{i}].rate: must be a number other than 0")))?;
            if !zoomed[k] {
                // The gap's thickness without travel: its `rest` when it has one, the surface's thickness when this is the first normalization.
                let rest = match get(Some(g), "rest") {
                    None => t[k],
                    v => num(v).filter(|r| *r >= 0.0).ok_or_else(|| RigError(format!("lens.focus.gaps[{i}].rest: must be a number >= 0")))?,
                };
                t[k] = rest;
                rests.push((i, rest));
            }
            rates.push((k, rate));
        }
        let auto = as_str(out.pointer("/sensor/z")) == Some("auto");
        // A document clamped before holds the closest focus in sensor.focusDistanceMm and the distance asked for in lens.focus.clamp, which is asked for again while focusDistanceMm still holds that closest focus.
        let held = get(Some(fc), "clamp");
        let asked = num(out.pointer("/sensor/focusDistanceMm")).unwrap_or(inf);
        let distance = match (num(get(held, "requestedMm")), num(get(held, "closestMm"))) {
            (Some(r), Some(c)) if (asked - c).abs() <= 1e-9 * c.abs().max(1.0) => r,
            _ => asked,
        };
        let set_z = num(out.pointer("/sensor/z")).unwrap_or(0.0);
        let base = t.clone();
        // The stop keeps its opening while the lens focuses: the iris rule takes the wide open f-number of the prescription without travel (iris::open_f_number).
        let rest = crate::sensor::paraxial_trace(&lens_at(&surfaces, &base)?, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(format!("lens.focus: {e}")))?;
        open = rest.efl.abs() / (2.0 * rest.entrance_pupil_radius);
        // A frame's sensor height takes the squeeze of the prescription without travel (nominal_squeeze in sensor.rs), so the sensor keeps its size while the lens focuses.
        squeeze = crate::sensor::lens_squeeze(&lens_at(&surfaces, &base)?);
        let (iris, scale) = focus_iris(out, open)?;
        let paraxial_plane = as_str(out.pointer("/sensor/focusPlane")) == Some("paraxial");
        let image_at = |s: &[f64], d: f64| if paraxial_plane { back_focus(&surfaces, s, d) } else { best_back_focus(&surfaces, s, d, (&iris, scale)) };
        let target = if auto { image_at(&t, inf)? } else { 0.0 };
        let moved = |x: f64| -> Vec<f64> {
            let mut s = base.clone();
            for &(k, r) in &rates {
                s[k] += r * x;
            }
            s
        };
        // The travel runs from 0 to where a closing gap shuts at its edge, or to the length of the lens when no gap closes.
        let total: f64 = base.iter().sum();
        let mut reach = total.max(1.0);
        let edge = edge_offsets(&surfaces, &base, &rates)?;
        for (&(k, r), &e) in rates.iter().zip(&edge) {
            if r < 0.0 {
                reach = reach.min(((base[k] + e) / -r).max(0.0));
            }
        }
        // For sensor.z "auto" the image keeps its distance behind the last surface; a set sensor.z is a plane of the prescription as moved, measured from the first vertex.
        // The paraxial image finds a start near the root, then the plane of sensor.focusPlane is solved from there.
        let image_with = |x: f64, d: f64, best: bool| -> Result<f64, RigError> {
            let s = moved(x);
            let image = if best { image_at(&s, d)? } else { back_focus(&surfaces, &s, d)? };
            Ok(if auto { image - target } else { s[..s.len() - 1].iter().sum::<f64>() + image - set_z })
        };
        let image_of = |x: f64, best: bool| image_with(x, distance, best);
        let start = num(get(Some(fc), "travel")).unwrap_or(0.0);
        let paraxial = |x: f64| image_of(x, false);
        let best = |x: f64| image_of(x, true);
        let near = if best(start)?.abs() <= MOTION_TOLERANCE_MM { start } else { motion_root(&paraxial, 0.0, reach, start)?.unwrap_or(start) };
        travel = match nearest_root(&best, 0.0, reach, near)? {
            Some(x) => x,
            None => {
                // A distance closer than the full travel reaches renders at the closest focus: the distance whose image the full travel brings to the sensor.
                let closest = closest_focus(&|d: f64| image_with(reach, d, true), distance)?
                    .ok_or_else(|| RigError("lens.focus: no travel of its gaps brings sensor.focusDistanceMm to the sensor".into()))?;
                // A closest focus held from before within the solve's precision is kept, so the rig normalizes to itself.
                let closest = match num(get(held, "closestMm")) {
                    Some(c) if (c - closest).abs() <= 1e-6 * closest => c,
                    _ => closest,
                };
                // A distance that is the closest focus itself, within the solve's precision, is no clamp.
                if (closest - distance).abs() > 1e-6 * distance {
                    clamp = Some((distance, closest));
                }
                reach
            }
        };
        t = moved(travel);
        if rates.iter().zip(&edge).any(|(&(k, _), &e)| t[k] + e < -MOTION_TOLERANCE_MM) {
            return Err(RigError("lens: a moving group runs into its neighbor".into()));
        }
    }
    if t.iter().any(|&v| !(v >= 0.0)) {
        return Err(RigError("lens: a moving group runs into its neighbor".into()));
    }
    if let Some(Value::Array(list)) = out.pointer_mut("/lens/surfaces") {
        for (s, (&now, &was)) in list.iter_mut().zip(t.iter().zip(&before)) {
            if now != was {
                if let Value::Object(m) = s {
                    m.insert("thickness".into(), json!(now));
                }
            }
        }
    }
    if zoom.as_ref().is_some_and(|z| get(Some(z), "compensator").is_some()) {
        out["lens"]["zoom"]["shift"] = json!(shift);
    }
    if focus.is_some() {
        out["lens"]["focus"]["travel"] = json!(travel);
        out["lens"]["focus"]["openFNumber"] = json!(open);
        out["lens"]["focus"]["squeeze"] = json!(squeeze);
        match clamp {
            Some((asked, closest)) => {
                out["lens"]["focus"]["clamp"] = json!({ "requestedMm": asked, "closestMm": closest });
                out["sensor"]["focusDistanceMm"] = json!(closest);
            }
            None => {
                if let Some(Value::Object(m)) = out.pointer_mut("/lens/focus") {
                    m.remove("clamp");
                }
            }
        }
        for (i, rest) in rests {
            out["lens"]["focus"]["gaps"][i]["rest"] = json!(rest);
        }
    }
    Ok(())
}

/// The first steps of normalize_rig_value: the document migrated, filled with defaults, checked, and without the sensor stack plates of an earlier normalization.
/// A caller that moves the groups of one document many times (zoom_for_focal_length in animation.rs) takes this once and calls moved_lens per move.
pub fn motion_base(rig: &Value) -> Result<Value, RigError> {
    if !is_object(Some(rig)) {
        return Err(RigError("rig: must be an object".into()));
    }
    let migrated = migrate_rig(rig).map_err(RigError)?;
    let mut out = fill_defaults(&migrated);
    let mut errors = vec![];
    check_rig(&out, &mut errors);
    if !errors.is_empty() {
        return Err(RigError(errors.join("; ")));
    }
    // A normalized rig carries its sensor stack plates as surfaces marked `plate`; they are dropped here and laid out again from sensor.stack.
    if let Some(Value::Array(surfaces)) = out.pointer_mut("/lens/surfaces") {
        surfaces.retain(|s| get(Some(s), "plate").is_none());
    }
    Ok(out)
}

// Sets the air gaps of the moving groups of lens.zoom and lens.focus, then lays out vertexZ: surface k at the sum of the thicknesses before it.
fn move_and_lay_out(out: &mut Value) -> Result<(), RigError> {
    move_groups(out)?;
    if let Some(Value::Array(surfaces)) = out.pointer_mut("/lens/surfaces") {
        let mut z = 0.0;
        for s in surfaces.iter_mut() {
            let t = num(get(Some(s), "thickness")).unwrap_or(0.0);
            if let Value::Object(m) = s {
                m.insert("vertexZ".into(), json!(z));
            }
            z += t;
        }
    }
    Ok(())
}

/// The lens of a document from motion_base with its groups moved and laid out, as normalize_rig_value has it before the sensor stack plates are added, and the document's lens section with the solved lens.zoom.shift and lens.focus.travel.
pub fn moved_lens(base: &Value) -> Result<(Lens, Value), RigError> {
    let mut out = base.clone();
    move_and_lay_out(&mut out)?;
    let lens = serde_json::from_value(out["lens"].clone()).map_err(|e| RigError(format!("lens: {e}")))?;
    Ok((lens, out["lens"].take()))
}

/// Normalizes a rig document on the JSON value (`normalizeRig`): migrates it, fills defaults, validates, lays out vertexZ, and resolves `sensor.z: "auto"`.
/// The sensor plane is not part of the value; `Rig::from_value` attaches it.
pub fn normalize_rig_value(rig: &Value) -> Result<Value, RigError> {
    let mut out = motion_base(rig)?;
    move_and_lay_out(&mut out)?;
    let lens_only: Lens = serde_json::from_value(out["lens"].clone()).map_err(|e| RigError(format!("lens: {e}")))?;
    let last_z = lens_only.surfaces.last().map(|s| s.vz()).unwrap_or(0.0);
    let has_stack = matches!(out.pointer("/sensor/stack"), Some(Value::Array(a)) if !a.is_empty());
    // An iris mechanism sets the opening's scale, rotation, and roundness at the rig's f-number from the blades' geometry (crate::iris::mechanism_shape); the scale goes to lens.irisScale, which the iris rule reads.
    if let Some(Value::Object(lens)) = out.get_mut("lens") {
        lens.remove("irisScale");
    }
    if truthy(out.pointer("/iris/mechanism/enabled")) {
        let iris: Iris = serde_json::from_value(out["iris"].clone()).map_err(|e| RigError(format!("iris: {e}")))?;
        let para = crate::sensor::paraxial_trace(&lens_only, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(e.to_string()))?;
        let mut plain = lens_only.clone();
        plain.extra.remove("irisScale");
        let circle = crate::iris::lens_iris_scale(&plain, &para, iris.f_number);
        if let Some(shape) = crate::iris::mechanism_shape(iris.blades, &iris.mechanism, circle) {
            out["iris"]["rotation"] = json!(shape.rotation);
            out["iris"]["roundness"] = json!(shape.roundness);
            out["lens"]["irisScale"] = json!(shape.scale);
        }
    }
    if as_str(out.pointer("/sensor/z")) == Some("auto") {
        let distance = num(out.pointer("/sensor/focusDistanceMm")).unwrap_or(f64::INFINITY);
        // The sensor lies on the plane of sensor.focusPlane: best focus through the rig's iris, or the paraxial image (docs/schema/sensor.md).
        let para = crate::sensor::paraxial_trace(&lens_only, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(e.to_string()))?;
        let mut plain = lens_only.clone();
        plain.extra.remove("irisScale");
        let (iris, scale) = focus_iris(&out, crate::iris::open_f_number(&plain, &para))?;
        let paraxial_plane = as_str(out.pointer("/sensor/focusPlane")) == Some("paraxial");
        let image_of = |lens: &Lens| -> Result<f64, RigError> {
            if paraxial_plane {
                focus_z(lens, distance, AUTO_FOCUS_LAMBDA_NM).map_err(|e| RigError(e.to_string()))
            } else {
                best_focus_z(lens, distance, AUTO_FOCUS_LAMBDA_NM, Some((&iris, scale))).map_err(RigError)
            }
        };
        let mut z = image_of(&lens_only)?;
        // The plates move the focus by about the sum of t (1 - 1 / n) whatever their place: focus with the plates in front of the lens alone's focus, then lay them out in front of that.
        let mut pass = 0;
        while pass < 2 && has_stack && z.is_finite() {
            let plates = stack_surfaces(&out["sensor"], z);
            // A stack that does not fit in front of this focus is left to the stack check below, which names it.
            if !(num(get(plates.first(), "vertexZ")).unwrap_or(f64::NEG_INFINITY) > last_z) {
                break;
            }
            let mut with = out["lens"].clone();
            if let Some(Value::Array(a)) = with.get_mut("surfaces") {
                with_plates(a, plates);
            }
            let lens: Lens = serde_json::from_value(with).map_err(|e| RigError(format!("lens: {e}")))?;
            z = image_of(&lens)?;
            pass += 1;
        }
        if !z.is_finite() || z <= last_z {
            return Err(RigError("sensor.z: auto focus found no real image behind the last surface".into()));
        }
        out["sensor"]["z"] = json!(z);
        // A wall behind the last surface is checked against the sensor now that sensor.z is known.
        let vz: Vec<f64> = lens_only.surfaces.iter().map(|s| s.vz()).collect();
        let surfaces = out.pointer("/lens/surfaces").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let mut wall_errors = vec![];
        check_walls(out.pointer("/lens/walls"), Some(&surfaces), Some(&vz), Some(z), &mut wall_errors);
        if !wall_errors.is_empty() {
            return Err(RigError(wall_errors.join("; ")));
        }
    }
    if has_stack {
        let z = num(out.pointer("/sensor/z")).unwrap_or(0.0);
        let plates = stack_surfaces(&out["sensor"], z);
        let front = num(get(plates.first(), "vertexZ")).unwrap_or(f64::NEG_INFINITY);
        if !(front > last_z) {
            return Err(RigError(format!(
                "sensor.stack: the plates and gaps ({:.3} mm) do not fit between the last surface and the sensor ({:.3} mm)",
                z - front,
                z - last_z
            )));
        }
        if let Some(Value::Array(a)) = out.pointer_mut("/lens/surfaces") {
            with_plates(a, plates);
        }
        // With plates the gap behind the last surface is the gap behind the last plate, so the walls are checked again against the surfaces with the plates.
        let surfaces = out.pointer("/lens/surfaces").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let vz: Vec<f64> = surfaces.iter().map(|s| num(get(Some(s), "vertexZ")).unwrap_or(0.0)).collect();
        let mut wall_errors = vec![];
        check_walls(out.pointer("/lens/walls"), Some(&surfaces), Some(&vz), Some(z), &mut wall_errors);
        if !wall_errors.is_empty() {
            return Err(RigError(wall_errors.join("; ")));
        }
    }
    // A barrel switched off switches every wall off, the barrel's and a list of the rig's own, as normalizeRig in core/rig.js; a wall list with no barrel section is drawn as it is.
    if out.pointer("/lens/barrel/enabled") == Some(&Value::Bool(false)) {
        if let Some(lens) = out.get_mut("lens").and_then(|l| l.as_object_mut()) {
            lens.remove("walls");
        }
    }
    // An enabled barrel stands for the walls when the rig has no lens.walls list; an explicit list, even an empty one, overrides it.
    let barrel_on = truthy(out.pointer("/lens/barrel/enabled"));
    if barrel_on && !matches!(out.pointer("/lens/walls"), Some(Value::Array(_))) {
        let lens: Lens = serde_json::from_value(out["lens"].clone()).map_err(|e| RigError(format!("lens: {e}")))?;
        let sensor =
            [num(out.pointer("/sensor/width")).unwrap_or(0.0), num(out.pointer("/sensor/height")).unwrap_or(0.0), num(out.pointer("/sensor/z")).unwrap_or(0.0)];
        let walls = barrel_walls(&lens.surfaces, sensor, &out["lens"]["barrel"]);
        out["lens"]["walls"] = Value::Array(walls);
        let surfaces = out.pointer("/lens/surfaces").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let vz: Vec<f64> = lens.surfaces.iter().map(|s| s.vz()).collect();
        let mut wall_errors = vec![];
        check_walls(out.pointer("/lens/walls"), Some(&surfaces), Some(&vz), Some(sensor[2]), &mut wall_errors);
        if !wall_errors.is_empty() {
            return Err(RigError(format!("lens.barrel: the derived walls fail: {}", wall_errors.join("; "))));
        }
    }
    Ok(out)
}
