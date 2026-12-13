//! USD lights as emitters: a port of `emitters_from_lights` in host/py/lensed_host/sources.py (docs/INPUTS.md, USD lights as emitters).
//! The input is the scene lights document that host/py/lensed_host/usd.py `lights_and_camera` returns: one camera, the visible lights, and the stage metadata at one time code.
//! tests/scene_lights.rs checks this module against the Python mapping through tests/fixtures/scene_lights.json.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::color::luminance;
use crate::rig::Rig;
use crate::sources::{invert_affine, to_column_vector_matrix, Emitter, SourceError};

/// Light types that point back along their direction of travel from `sources.assumedDistanceMm` (DISTANT_LIGHT_TYPES in sources.py).
pub const DISTANT_LIGHT_TYPES: &[&str] = &["DistantLight"];

/// Light types that never become emitters, except a `DomeLight` with includeDome on (SKIPPED_LIGHT_TYPES in sources.py).
pub const SKIPPED_LIGHT_TYPES: &[&str] = &["DomeLight", "DomeLight_1", "GeometryLight", "PortalLight", "PluginLight"];

/// The `type` of a mesh or xform that is not a light, placed and sized by the host that read the stage (GEOMETRY_SOURCE_TYPE in sources.py).
pub const GEOMETRY_SOURCE_TYPE: &str = "GeometrySource";

/// The camera of a scene lights document.
/// Matrices are 16 numbers, row major, column vector convention; a matrix in the row vector layout (translation in elements 12, 13, 14) is also read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneCamera {
    #[serde(default)]
    pub path: Option<String>,
    pub camera_to_world: [f64; 16],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_aperture_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_aperture_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f_number: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus_distance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipping_range: Option<[f64; 2]>,
}

fn white() -> [f64; 3] {
    [1.0, 1.0, 1.0]
}

fn one() -> f64 {
    1.0
}

/// One light of a scene lights document; positions and sizes are in scene units, sizes already scaled by the light's world scale.
/// A missing `color`, `intensity`, or `exposure` takes 1, 1, and 0, and a missing size input takes 0, as sources.py does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLight {
    #[serde(default)]
    pub path: Option<String>,
    /// The USD schema type name, for example `SphereLight`.
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub is_geometry_light: Option<bool>,
    /// World position, needed by every light but distant and dome lights.
    #[serde(default)]
    pub position: Option<[f64; 3]>,
    /// The light's -z axis in world space, the direction light travels; needed by distant lights.
    #[serde(default)]
    pub direction: Option<[f64; 3]>,
    #[serde(default = "white")]
    pub color: [f64; 3],
    #[serde(default = "one")]
    pub intensity: f64,
    #[serde(default)]
    pub exposure: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// Reported when enabled on the light, not applied to `color`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_temperature: Option<f64>,
    /// The share of the emitting area the camera sees, 0 to 1; absent means 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_fraction: Option<f64>,
    /// World position of the centroid of the visible part of the emitting area, in scene units; absent means `position`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_position: Option<[f64; 3]>,
    /// The raw targets of an authored lightLink collection, not used by the mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_link: Option<Value>,
    /// The prim type of a `GeometrySource`, for example `Mesh`; not used by the mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prim_type: Option<String>,
    /// The prim's transform origin, a placement candidate of a mesh light or `GeometrySource` (`_place_geometry` in usd.py).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<[f64; 3]>,
    /// The box of the whole mesh, or of an xform's children, as a placement candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    /// The box of each GeomSubset of a mesh, by name, as placement candidates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subset_bounds: Option<std::collections::BTreeMap<String, Bounds>>,
    /// Names of a mesh's GeomSubsets; not used by the mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subsets: Option<Vec<String>>,
}

/// A placement candidate: the center of a world box and the radius of a disk with the area of its two largest sides, in scene units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub center: [f64; 3],
    pub radius: f64,
}

/// A scene lights document: the dict of `lights_and_camera` in host/py/lensed_host/usd.py.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneLights {
    /// None when the stage has no camera.
    #[serde(default)]
    pub camera: Option<SceneCamera>,
    pub lights: Vec<SceneLight>,
    #[serde(default)]
    pub meters_per_unit: Option<f64>,
    #[serde(default)]
    pub meters_per_unit_authored: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up_axis: Option<String>,
    #[serde(default)]
    pub time_code: Option<f64>,
}

impl SceneLights {
    /// Parses a scene lights document from JSON text.
    pub fn from_json(text: &str) -> Result<SceneLights, SourceError> {
        serde_json::from_str(text).map_err(|e| SourceError(format!("scene lights: {e}")))
    }
}

/// Millimeters per stage unit: the stage's metersPerUnit times 1000 when the stage authors it, else the rig's camera.sceneUnitToMm (`_stage_unit_to_mm` in serve.py).
pub fn stage_unit_to_mm(scene: &SceneLights, rig: &Rig) -> f64 {
    match (scene.meters_per_unit_authored, scene.meters_per_unit) {
        (Some(true), Some(m)) if m > 0.0 => m * 1000.0,
        _ => rig.camera.scene_unit_to_mm,
    }
}

/// Emitters of one frame of a scene, as `POST /api/usd/emitters` makes them after reading the stage.
/// The selection is the rig's sources.usd.lights, dome lights follow sources.usd.includeDome, and scene units are scaled by `stage_unit_to_mm`.
/// A scene without a camera is an error.
pub fn emitters_from_scene_lights(scene: &SceneLights, rig: &Rig) -> Result<Vec<Emitter>, SourceError> {
    let camera = scene.camera.as_ref().ok_or_else(|| SourceError("scene lights: the stage has no camera".into()))?;
    let usd = &rig.sources.usd;
    emitters_from_lights(&scene.lights, &camera.camera_to_world, rig, stage_unit_to_mm(scene, rig), &usd.lights, usd.include_dome)
}

/// One light's choice in the selection: whether `enabled` is explicitly false, its gain (1 when missing), the `color`, `intensity`, and `exposure` that replace the light's own, and the `shape`, `subset`, and `radius` that place a mesh light or `GeometrySource`.
struct Choice {
    disabled: bool,
    gain: f64,
    color: Option<[f64; 3]>,
    intensity: Option<f64>,
    exposure: Option<f64>,
    point: bool,
    subset: Option<String>,
    radius: Option<f64>,
}

fn choice(selection: &Map<String, Value>, path: Option<&str>) -> Choice {
    let entry = path.and_then(|p| selection.get(p)).and_then(Value::as_object);
    let number = |name: &str| entry.and_then(|e| e.get(name)).and_then(Value::as_f64);
    let color = entry.and_then(|e| e.get("color")).and_then(Value::as_array).and_then(|a| {
        let v: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
        (a.len() == 3 && v.len() == 3).then(|| [v[0], v[1], v[2]])
    });
    Choice {
        disabled: entry.and_then(|e| e.get("enabled")).is_some_and(|v| *v == Value::Bool(false)),
        gain: number("gain").unwrap_or(1.0),
        color,
        intensity: number("intensity"),
        exposure: number("exposure"),
        point: entry.and_then(|e| e.get("shape")).and_then(Value::as_str) == Some("point"),
        subset: entry.and_then(|e| e.get("subset")).and_then(Value::as_str).map(str::to_string),
        radius: number("radius").filter(|r| *r >= 0.0),
    }
}

/// The world position and radius of a mesh light or `GeometrySource` for its choice (`_geometry_placement` in sources.py).
/// `shape` point takes `origin`; otherwise the bounds of the named subset, else the whole `bounds`, else `origin`; the choice's radius replaces the candidate's, and `origin` without one has radius 0.
/// A light with no `origin` keeps its `position` and `radius`.
fn geometry_placement(light: &SceneLight, chosen: &Choice) -> Result<([f64; 3], f64), SourceError> {
    let Some(origin) = light.origin else {
        let p = light.position.ok_or_else(|| missing(light, "position"))?;
        return Ok((p, chosen.radius.unwrap_or(light.radius.unwrap_or(0.0))));
    };
    if !chosen.point {
        let subset = chosen.subset.as_ref().and_then(|name| light.subset_bounds.as_ref()?.get(name));
        if let Some(b) = subset.or(light.bounds.as_ref()) {
            return Ok((b.center, chosen.radius.unwrap_or(b.radius)));
        }
    }
    Ok((origin, chosen.radius.unwrap_or(0.0)))
}

// `color * intensity * 2 ** exposure`, each replaced by the choice's own when it has one (`_radiance` in sources.py), times the gain.
fn radiance_of(light: &SceneLight, choice: &Choice) -> [f64; 3] {
    let k = 2f64.powf(choice.exposure.unwrap_or(light.exposure));
    let intensity = choice.intensity.unwrap_or(light.intensity);
    choice.color.unwrap_or(light.color).map(|c| c * intensity * k * choice.gain)
}

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn missing(light: &SceneLight, field: &str) -> SourceError {
    SourceError(format!("scene lights: light {} has no {field}", light.path.as_deref().unwrap_or("(no path)")))
}

/// Turns lights into emitters (`emitters_from_lights` in host/py/lensed_host/sources.py).
/// Radiance is `color * intensity * 2 ** exposure * gain` in the rig's working space.
/// Positional lights sit at their world position in camera space times `scene_unit_to_mm`; sphere lights have angular radius asin(radius / distance), and disk, rect, and cylinder lights atan(r / distance) with r the radius of a disk of equal area.
/// Distant lights point back along their direction of travel from `sources.assumedDistanceMm` with half their angle as angular radius.
/// `selection` is `{lightPath: {enabled, gain, color, intensity, exposure}}`: a light whose `enabled` is false is skipped, `gain` (1 when missing) scales its radiance, and a `color` (three numbers), `intensity`, or `exposure` replaces the light's own.
/// A mesh light and a `GeometrySource` sit where their choice's `shape`, `subset`, and `radius` say among the candidates the reader recorded (`geometry_placement`), with angular radius atan(radius / distance); a mesh light without candidates or a radius is skipped.
/// A dome light is skipped unless `include_dome`; included, it is one emitter down the camera's -z axis at `sources.assumedDistanceMm` with angular radius pi.
/// A light's `visible_fraction` (default 1) scales its angular radius by its square root and a fraction of 0 skips the light; a positional light is placed at `visible_position` when present.
/// Portal and plugin lights are skipped, and so is a light at or behind the camera plane.
/// Emitters are ranked by luminance times solid angle, then by luminance (a dome by luminance alone), and capped at `sources.maxEmitters`.
pub fn emitters_from_lights(
    lights: &[SceneLight],
    camera_to_world: &[f64; 16],
    rig: &Rig,
    scene_unit_to_mm: f64,
    selection: &Map<String, Value>,
    include_dome: bool,
) -> Result<Vec<Emitter>, SourceError> {
    let scale = scene_unit_to_mm;
    let assumed = rig.sources.assumed_distance_mm;
    let working = rig.working_space();
    let m = invert_affine(&to_column_vector_matrix(camera_to_world))?;
    let rotate = |v: [f64; 3]| [m[0] * v[0] + m[1] * v[1] + m[2] * v[2], m[4] * v[0] + m[5] * v[1] + m[6] * v[2], m[8] * v[0] + m[9] * v[1] + m[10] * v[2]];

    let mut ranked: Vec<((f64, f64), Emitter)> = vec![];
    for light in lights {
        let chosen = choice(selection, light.path.as_deref());
        if chosen.disabled {
            continue;
        }
        let kind = light.kind.as_str();
        let emitter = |dir: [f64; 3], distance: f64, radiance: [f64; 3], angular_radius: f64| Emitter {
            dir,
            distance_mm: Some(distance),
            radiance,
            angular_radius,
            pixel: None,
            pixel_count: None,
            bbox: None,
            in_frame: None,
            edge: None,
            hidden_fraction: None,
            light_path: light.path.clone(),
            ..Default::default()
        };
        if kind == "DomeLight" {
            if !include_dome {
                continue;
            }
            let radiance = radiance_of(light, &chosen);
            let lum = luminance(radiance, working);
            ranked.push(((lum, lum), emitter([0.0, 0.0, -1.0], assumed, radiance, std::f64::consts::PI)));
            continue;
        }
        let shaped = kind == GEOMETRY_SOURCE_TYPE || (light.is_geometry_light == Some(true) && (light.radius.is_some() || light.origin.is_some()));
        if SKIPPED_LIGHT_TYPES.contains(&kind) || (light.is_geometry_light == Some(true) && !shaped) {
            continue;
        }
        let fraction = light.visible_fraction.map_or(1.0, |f| f.clamp(0.0, 1.0));
        if fraction <= 0.0 {
            continue;
        }
        let radiance = radiance_of(light, &chosen);
        let (direction, distance, mut angular_radius);
        if DISTANT_LIGHT_TYPES.contains(&kind) {
            let d = light.direction.ok_or_else(|| missing(light, "direction"))?;
            let toward = rotate([-d[0], -d[1], -d[2]]);
            let n = norm(toward);
            if n == 0.0 || toward[2] >= 0.0 {
                continue;
            }
            direction = toward.map(|c| c / n);
            distance = assumed;
            angular_radius = light.angle_deg.unwrap_or(0.0).to_radians() / 2.0;
        } else {
            let (placed, shape_radius) =
                if shaped { geometry_placement(light, &chosen)? } else { (light.position.ok_or_else(|| missing(light, "position"))?, 0.0) };
            let p = light.visible_position.unwrap_or(placed);
            let center = [
                (m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3]) * scale,
                (m[4] * p[0] + m[5] * p[1] + m[6] * p[2] + m[7]) * scale,
                (m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11]) * scale,
            ];
            distance = norm(center);
            if distance == 0.0 || center[2] >= 0.0 {
                continue;
            }
            direction = center.map(|c| c / distance);
            let size = |v: Option<f64>| v.unwrap_or(0.0);
            angular_radius = match kind {
                _ if shaped => (shape_radius * scale / distance).atan(),
                "SphereLight" => ((size(light.radius) * scale) / distance).min(1.0).asin(),
                "DiskLight" | "RectLight" | "CylinderLight" => {
                    let r = match kind {
                        "DiskLight" => size(light.radius),
                        "RectLight" => (size(light.width) * size(light.height) / std::f64::consts::PI).sqrt(),
                        _ => (size(light.length) * 2.0 * size(light.radius) / std::f64::consts::PI).sqrt(),
                    };
                    (r * scale / distance).atan()
                }
                _ => 0.0,
            };
        }
        angular_radius *= fraction.sqrt();
        let lum = luminance(radiance, working);
        let solid_angle = std::f64::consts::PI * angular_radius * angular_radius;
        ranked.push(((lum * solid_angle, lum), emitter(direction, distance, radiance, angular_radius)));
    }
    // Stable sort, largest key first, as Python's sort with reverse=True.
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(rig.sources.max_emitters as usize);
    Ok(ranked.into_iter().map(|(_, e)| e).collect())
}
