// The render stages in their declared order and the layers each produces, as host/web/gpu/artifacts/registry.js.
// docs/ENGINE.md gives the contract.

use crate::scene::PackedScene;

// The stages, in the order the engine encodes them.
pub const STAGE_ORDER: [Stage; 12] = [
    Stage::Plate,
    Stage::DepthOfField,
    Stage::LensBlur,
    Stage::Primary,
    Stage::Ghosts,
    Stage::Starburst,
    Stage::Glare,
    Stage::Dust,
    Stage::EdgeScatter,
    // Dust on the filter stack shadows the light before it scatters in the stack and diffuses in the silicon, so the sensor dust precedes the bloom and the halation.
    Stage::SensorDust,
    Stage::SensorStage,
    Stage::Response,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Plate,
    DepthOfField,
    LensBlur,
    Primary,
    Ghosts,
    Starburst,
    Glare,
    Dust,
    EdgeScatter,
    SensorStage,
    SensorDust,
    Response,
}

impl Stage {
    pub fn id(self) -> &'static str {
        match self {
            Stage::Plate => "plate",
            Stage::DepthOfField => "depthOfField",
            Stage::LensBlur => "lensBlur",
            Stage::Primary => "primary",
            Stage::Ghosts => "ghosts",
            Stage::Starburst => "starburst",
            Stage::Glare => "glare",
            Stage::Dust => "dust",
            Stage::EdgeScatter => "edgeScatter",
            Stage::SensorStage => "sensorStage",
            Stage::SensorDust => "sensorDust",
            Stage::Response => "response",
        }
    }

    // Whether the scene's rig turns the stage on.
    pub fn enabled(self, s: &PackedScene) -> bool {
        let e = &s.enabled;
        match self {
            Stage::Plate => true,
            Stage::DepthOfField => e.depth_of_field,
            Stage::LensBlur => e.lens_blur,
            Stage::Primary => s.draws_primary(),
            // The reflection ghosts follow render.ghosts; the wall paths of the barrel layer are drawn whenever the lens has walls.
            Stage::Ghosts => s.render.ghosts || s.has_walls(),
            Stage::Starburst => e.starburst,
            Stage::Glare => e.glare,
            Stage::Dust => e.contamination,
            Stage::EdgeScatter => e.edge_scatter,
            Stage::SensorStage => e.bloom || e.halation,
            Stage::SensorDust => e.sensor_dust,
            Stage::Response => e.response,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Sensor,
    Ghost,
    // render.patternScale times the sensor resolution, the pattern layer.
    Pattern,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Sum,
    Gain,
    Reference,
    Difference,
    Ghost,
}

// Order of the layer roles in a layered EXR, after the beauty frame.
pub const ROLE_ORDER: [Role; 5] = [Role::Sum, Role::Gain, Role::Reference, Role::Difference, Role::Ghost];

// Key of the beauty frame in read_layers.
pub const BEAUTY: &str = "beauty";

// One layer: its name, resolution, role, request flag, the stage that produces it, whether the engine snapshots it into an export texture, and whether an export drops it when it is black.
// pre_scaled is true when the layer's values carry the ghost pre-scale (Gpu::ghost_pre_scale), which an export divides out (preScale "ghost" in registry.js).
#[derive(Clone, Copy, Debug)]
pub struct Layer {
    pub name: &'static str,
    pub resolution: Resolution,
    pub pre_scaled: bool,
    pub role: Role,
    pub request: &'static str,
    pub stage: Stage,
    pub snapshot: bool,
    pub drop_when_black: bool,
}

const fn layer(name: &'static str, resolution: Resolution, role: Role, request: &'static str, stage: Stage, snapshot: bool, drop_when_black: bool) -> Layer {
    Layer { name, resolution, pre_scaled: false, role, request, stage, snapshot, drop_when_black }
}

// A layer whose values carry the ghost pre-scale.
const fn pre_scaled(l: Layer) -> Layer {
    Layer { pre_scaled: true, ..l }
}

// Every layer in stage order.
pub const LAYERS: [Layer; 15] = [
    layer("plate", Resolution::Sensor, Role::Reference, "plate", Stage::Plate, true, false),
    layer("primary", Resolution::Sensor, Role::Sum, "primary", Stage::Primary, true, false),
    pre_scaled(layer("ghosts", Resolution::Ghost, Role::Sum, "ghosts", Stage::Ghosts, true, false)),
    // The wall paths (direct wall reflections and their groove orders), at lens.barrel.gain, whatever render.ghosts does.
    pre_scaled(layer("barrel", Resolution::Ghost, Role::Sum, "barrel", Stage::Ghosts, true, true)),
    pre_scaled(layer("ghost", Resolution::Ghost, Role::Ghost, "perGhost", Stage::Ghosts, true, true)),
    pre_scaled(layer("starburst", Resolution::Pattern, Role::Sum, "starburst", Stage::Starburst, true, true)),
    pre_scaled(layer("glare", Resolution::Pattern, Role::Sum, "glare", Stage::Glare, true, true)),
    // The lens contamination scatter (dust halos, scratch streaks, smudge and haze), at contamination.gain, whatever the starburst and the glare do.
    pre_scaled(layer("contamination", Resolution::Pattern, Role::Sum, "contamination", Stage::Dust, true, true)),
    // The diffuse scatter of the rims and walls (lens.edgeFinish), at edgeScatter.gain.
    pre_scaled(layer("edgeScatter", Resolution::Pattern, Role::Sum, "edgeScatter", Stage::EdgeScatter, true, true)),
    layer("bloom", Resolution::Sensor, Role::Sum, "bloom", Stage::SensorStage, false, true),
    layer("halation", Resolution::Sensor, Role::Sum, "halation", Stage::SensorStage, false, true),
    layer("dust", Resolution::Sensor, Role::Gain, "dust", Stage::SensorDust, false, false),
    layer("response", Resolution::Sensor, Role::Difference, "response", Stage::Response, false, true),
    layer("noise", Resolution::Sensor, Role::Difference, "response", Stage::Response, false, true),
    layer("grain", Resolution::Sensor, Role::Difference, "response", Stage::Response, false, true),
];

// The layers in layered EXR order: by ROLE_ORDER, then by stage order.
pub fn exr_layers() -> Vec<Layer> {
    ROLE_ORDER.iter().flat_map(|r| LAYERS.iter().copied().filter(move |l| l.role == *r)).collect()
}

// Whether an export of the scene can carry the layer.
pub fn available(l: &Layer, s: &PackedScene, plate_loaded: bool) -> bool {
    match l.name {
        "plate" => plate_loaded || crate::stages::depth_of_field::active(s),
        "starburst" => s.enabled.starburst,
        "glare" => s.enabled.glare,
        "barrel" => s.has_walls(),
        "contamination" => s.enabled.contamination,
        "edgeScatter" => s.enabled.edge_scatter,
        "bloom" => s.enabled.bloom,
        "halation" => s.enabled.halation,
        "dust" => s.enabled.sensor_dust,
        _ => true,
    }
}
