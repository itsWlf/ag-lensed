// The packed scene: everything the engine uploads for one frame, in the layouts of the WGSL structs that read it.
// This module is the boundary between the CPU side (rig normalization, lens packing, grid placement, culling, source kernels, and the stage tables) and the GPU engine.
// crate::pack builds it from a scene.
// Binary tables are base64 of little endian bytes in the JSON; engine/lensed-gpu/README.md lists every field.
// to_bytes and from_bytes carry the same struct between two threads of one program with the tables as raw bytes after the JSON.
// to_delta and from_delta do the same for a stream of scenes from one sender to one receiver, leaving out every table the scene before carried.

use crate::Error;
use base64::Engine as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
#[cfg(feature = "files")]
use std::path::Path;
use std::sync::Arc;

pub use lensed_core::ghosts::is_wall_ghost_id;

pub const PACKED_FORMAT: &str = "lensed-packed-scene";
// Version 4: LensInfo is 80 bytes, with the active area (sensor.activeArea) and the iris front face.
pub const PACKED_VERSION: u32 = 5;

// The first bytes of PackedScene::to_bytes.
const BYTES_MAGIC: &[u8] = b"lensedpk";

// Raw bytes of a table, base64 in the JSON.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blob(pub Vec<u8>);

// The tables of a scene that to_bytes is writing or from_bytes is reading, on this thread.
// While to_bytes runs, a table serializes as its index in `Writing`; while from_bytes runs, a table given as an index is read from `Reading`, and while from_delta runs from `Held`.
enum Side {
    Writing(Vec<Table>),
    Reading { data: Vec<u8>, places: Vec<(usize, usize)> },
    Held(Vec<Arc<Vec<u8>>>),
}

enum Table {
    // The bytes of a Blob of the value being written: its pointer and length, read only while that value is borrowed by the function that writes it.
    Borrowed(*const u8, usize),
    Shared(Arc<Vec<u8>>),
}

impl Table {
    fn bytes(&self) -> &[u8] {
        match self {
            // SAFETY: a Borrowed table is made only by Blob::serialize while SIDE is Writing, which only write_tables sets.
            // write_tables takes a value of a type that implements Tables, a sealed trait whose types serialize only Blobs they hold, and reads the tables before it returns, while it still borrows that value.
            Table::Borrowed(at, len) => unsafe { std::slice::from_raw_parts(*at, *len) },
            Table::Shared(b) => b,
        }
    }
}

thread_local! {
    static SIDE: std::cell::RefCell<Option<Side>> = const { std::cell::RefCell::new(None) };
}

mod sealed {
    pub trait Sealed {}
}

/// A value that tables_to_bytes and tables_to_delta write with its tables by reference.
/// The trait is sealed: only types of this crate implement it, and each serializes only Blobs it holds, never one made during serialization, so every table pointer points into the borrowed value.
///
/// ```
/// let bytes = lensed_pack::scene::tables_to_bytes(&lensed_pack::scene::Stages::default()).unwrap();
/// let back: lensed_pack::scene::Stages = lensed_pack::scene::tables_from_bytes(bytes).unwrap();
/// assert!(back.starburst.is_none());
/// ```
///
/// A type of another crate does not implement it, so it cannot be written this way:
///
/// ```compile_fail,E0277
/// let tables = vec![lensed_pack::scene::Blob(vec![1, 2, 3])];
/// lensed_pack::scene::tables_to_bytes(&tables).unwrap();
/// ```
pub trait Tables: Serialize + sealed::Sealed {}

impl sealed::Sealed for PackedScene {}
impl Tables for PackedScene {}
impl sealed::Sealed for Stages {}
impl Tables for Stages {}
impl sealed::Sealed for (String, Option<LensBlur>) {}
impl Tables for (String, Option<LensBlur>) {}

// Sets SIDE to `side` for its life and clears it when dropped, also when serialization fails or panics.
struct SideGuard;

impl SideGuard {
    fn set(side: Side) -> SideGuard {
        SIDE.with(|s| *s.borrow_mut() = Some(side));
        SideGuard
    }
}

impl Drop for SideGuard {
    fn drop(&mut self) {
        SIDE.with(|s| *s.borrow_mut() = None);
    }
}

// The JSON of `value` with each table as its index, and the tables in index order.
// The tables borrow `value` and are read only while the caller still holds the borrow.
fn write_tables<T: Tables>(value: &T) -> Result<(Vec<u8>, Vec<Table>), Error> {
    let guard = SideGuard::set(Side::Writing(Vec::new()));
    let json = serde_json::to_vec(value);
    let tables = match SIDE.with(|s| s.borrow_mut().take()) {
        Some(Side::Writing(tables)) => tables,
        _ => Vec::new(),
    };
    drop(guard);
    Ok((json.map_err(|e| Error::new(format!("packed scene: {e}")))?, tables))
}

// Reads a value with SIDE set to `side`, and clears SIDE afterwards.
fn read_tables<T: serde::de::DeserializeOwned>(json: &[u8], side: Side) -> Result<T, Error> {
    let _guard = SideGuard::set(side);
    serde_json::from_slice(json).map_err(|e| Error::new(format!("packed scene: {e}")))
}

// The index a table takes while to_bytes runs, or None outside it.
fn side_put(table: impl FnOnce() -> Table) -> Option<u64> {
    SIDE.with(|s| match s.borrow_mut().as_mut() {
        Some(Side::Writing(tables)) => {
            tables.push(table());
            Some(tables.len() as u64 - 1)
        }
        _ => None,
    })
}

// The bytes of table `index` while from_bytes runs.
fn side_get(index: u64) -> Result<Vec<u8>, String> {
    SIDE.with(|s| match s.borrow().as_ref() {
        Some(Side::Reading { data, places }) => {
            let &(offset, len) = places.get(index as usize).ok_or_else(|| format!("packed scene: no table {index}"))?;
            Ok(data[offset..offset + len].to_vec())
        }
        Some(Side::Held(tables)) => tables.get(index as usize).map(|t| t.as_ref().clone()).ok_or_else(|| format!("packed scene: no table {index}")),
        _ => Err("packed scene: a table index outside from_bytes".to_string()),
    })
}

// The bytes of table `index` as a shared table: while from_delta runs, the receiver's own copy, which a table carried by several scenes in a row keeps.
fn side_get_shared(index: u64) -> Result<Arc<Vec<u8>>, String> {
    let held = SIDE.with(|s| match s.borrow().as_ref() {
        Some(Side::Held(tables)) => Some(tables.get(index as usize).cloned().ok_or_else(|| format!("packed scene: no table {index}"))),
        _ => None,
    });
    match held {
        Some(table) => table,
        None => side_get(index).map(Arc::new),
    }
}

// Reads a shared table from base64 text, or from its index while from_bytes or from_delta runs.
struct SharedVisitor;

impl serde::de::Visitor<'_> for SharedVisitor {
    type Value = Arc<Vec<u8>>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("base64 text or a table index")
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Arc<Vec<u8>>, E> {
        base64::engine::general_purpose::STANDARD.decode(v.as_bytes()).map(Arc::new).map_err(E::custom)
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Arc<Vec<u8>>, E> {
        side_get_shared(v).map_err(E::custom)
    }
}

// Reads a table from base64 text, or from its index while from_bytes runs.
struct TableVisitor;

impl serde::de::Visitor<'_> for TableVisitor {
    type Value = Vec<u8>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("base64 text or a table index")
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Vec<u8>, E> {
        base64::engine::general_purpose::STANDARD.decode(v.as_bytes()).map_err(E::custom)
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Vec<u8>, E> {
        side_get(v).map_err(E::custom)
    }
}

impl<'de> Deserialize<'de> for Blob {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(TableVisitor).map(Blob)
    }
}

impl Serialize for Blob {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match side_put(|| Table::Borrowed(self.0.as_ptr(), self.0.len())) {
            Some(index) => s.serialize_u64(index),
            None => s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(&self.0)),
        }
    }
}

impl std::ops::Deref for Blob {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

// Raw bytes of a table that a packed scene shares with the pack cache and the scenes packed before it, base64 in the JSON as a Blob.
// Two shared tables with the same allocation compare equal without their bytes being read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SharedBlob(pub Arc<Vec<u8>>);

impl SharedBlob {
    pub fn new(bytes: Vec<u8>) -> SharedBlob {
        SharedBlob(Arc::new(bytes))
    }
}

impl<'de> Deserialize<'de> for SharedBlob {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(SharedVisitor).map(SharedBlob)
    }
}

impl Serialize for SharedBlob {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match side_put(|| Table::Shared(self.0.clone())) {
            Some(index) => s.serialize_u64(index),
            None => s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(self.0.as_slice())),
        }
    }
}

impl std::ops::Deref for SharedBlob {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackedScene {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub source: serde_json::Value,
    // Frame number of the sensor response noise and grain.
    pub frame: u32,
    // Layer format and ghost pre-scale the tables were packed for; the engine rescales for its own.
    pub layer_format: String,
    pub ghost_pre_scale: f32,
    pub sensor: Sensor,
    // Ghost layer resolution, render.ghostScale times the sensor resolution: the composite reads the ghost layer at it.
    pub ghost_layer: Size,
    // Pattern layer resolution, render.patternScale times the sensor resolution: the composite reads the starburst, glare, lens contamination, and edge scatter patterns at it.
    pub pattern_layer: Size,
    // The sizes the ghost and pattern layers are drawn at before they are upsampled to ghost_layer and pattern_layer (render.flareOutput); absent when they are drawn at those sizes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flare_drawn: Option<FlareDrawn>,
    // The size the plate effects (the relensed plate, the lens blur, the depth of field) are drawn at before they are upsampled to the sensor size (render.plateEffectsOutput); absent when they are drawn at the sensor size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plate_drawn: Option<Size>,
    pub render: Render,
    pub enabled: Enabled,
    pub sensor_dust_display: String,
    pub paraxial: Paraxial,
    pub iris: Iris,
    pub wavelengths: Vec<f64>,
    pub trace: Trace,
    pub paths: Paths,
    pub grid: Grid,
    pub emitters: Emitters,
    pub meshes: Meshes,
    pub uniforms: Uniforms,
    pub plate: Option<Plate>,
    // The layered plate of the depth of field stage, or None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_plate: Option<DepthPlate>,
    pub stages: Stages,
    // Other packed scenes by name, as paths relative to this file, that `lensed bench` also times.
    #[serde(default)]
    pub variants: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sensor {
    pub cols: u32,
    pub rows: u32,
    pub width_mm: f64,
    pub height_mm: f64,
    pub z: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub cols: u32,
    pub rows: u32,
}

// The sizes the flare layers are drawn at (render.flareOutput).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlareDrawn {
    pub ghost: Size,
    pub pattern: Size,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Render {
    pub primary: bool,
    pub ghosts: bool,
    pub primary_source: String,
    pub exposure: f64,
    pub ghost_scale: f64,
    pub wavelengths: u32,
    // The flare tint's multiplier of the ghost and pattern layers in the composite (render.flareTint), 1 on every channel while it is off; a scene packed before it has none.
    #[serde(default = "unit_tint")]
    pub flare_tint: [f64; 3],
    // render.flareOutput and render.plateEffectsOutput, written when below 1; a scene without them draws at the output sizes.
    #[serde(default = "unit_scale", skip_serializing_if = "is_unit_scale")]
    pub flare_output: f64,
    #[serde(default = "unit_scale", skip_serializing_if = "is_unit_scale")]
    pub plate_effects_output: f64,
    // render.outputFilter, the filter that upsamples a layer drawn at a reduced size (lensed_core::resample::OutputFilter), written when another than the default.
    #[serde(default = "default_filter", skip_serializing_if = "is_default_filter")]
    pub output_filter: String,
}

fn unit_tint() -> [f64; 3] {
    [1.0; 3]
}

fn unit_scale() -> f64 {
    1.0
}

fn is_unit_scale(v: &f64) -> bool {
    *v == 1.0
}

fn default_filter() -> String {
    lensed_core::resample::OutputFilter::default().name().into()
}

fn is_default_filter(v: &str) -> bool {
    v == lensed_core::resample::OutputFilter::default().name()
}

// Whether each artifact section of the rig is on (docs/ENGINE.md, Layers).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Enabled {
    pub starburst: bool,
    pub glare: bool,
    pub lens_blur: bool,
    pub contamination: bool,
    pub bloom: bool,
    pub halation: bool,
    pub sensor_dust: bool,
    pub response: bool,
    // A rim or wall of the lens has a finish (lens.edgeFinish); absent in dumps written before the edge scatter.
    #[serde(default)]
    pub edge_scatter: bool,
    // depthOfField.enabled with a layered plate in the scene.
    #[serde(default)]
    pub depth_of_field: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paraxial {
    pub efl: f64,
    pub entrance_pupil_z: f64,
    pub entrance_pupil_radius: f64,
    // Plane the grid rays start from, -2 times the first semi diameter.
    pub start_z: f64,
    // Iris radius in stop UV units (core/iris.js irisScale).
    pub iris_scale: f64,
    pub pupil_area: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Iris {
    pub blades: u32,
    pub rotation: f64,
    pub roundness: f64,
    pub f_number: f64,
}

// Lens tables of kernels/trace.wgsl: Surface array, media and coatings, encounter codes, wavelengths, and LensInfo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trace {
    pub surfaces: Blob,
    pub media: Blob,
    pub encounters: Blob,
    pub waves: Blob,
    pub lens_info: Blob,
    pub surface_count: u32,
}

// PathInfo table and the ghosts in rig order, path index 1 on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paths {
    pub table: Blob,
    pub ghosts: Vec<Ghost>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ghost {
    pub id: String,
    pub path: u32,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grid {
    pub grid_size: u32,
    // Grid size of the culled meshes drawn after the kept ones of each range, ghosts.culledGridSize capped at grid_size; 0 when they are dropped.
    pub culled_grid_size: u32,
}

// Emitter table (Emitter in ghost_grid.wgsl) and footprint kernels (SourceKernel in ghost_quads.wgsl).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Emitters {
    pub count: u32,
    pub table: Blob,
    pub kernels: Blob,
}

// Mesh table (Mesh in ghost_grid.wgsl): primary meshes first, then each drawn ghost's meshes as one range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meshes {
    pub count: u32,
    pub primary: u32,
    // The coarse range [start, end) at the end of the table: every path's culled meshes, drawn at grid.culled_grid_size and resolved once.
    pub coarse: [u32; 2],
    pub table: Blob,
    pub ranges: Vec<MeshRange>,
    // The number of meshes the scene may hold once every field probe it reads has arrived, when that is not known to be `count`: 0 for a settled scene.
    // The engine sizes its buffers for it, so a scene packed again as its probes land needs no larger ones.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub expected: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshRange {
    pub id: String,
    pub start: u32,
    pub end: u32,
    // The ghost's culled meshes inside the coarse range of the table, [coarse_start, coarse_end).
    pub coarse_start: u32,
    pub coarse_end: u32,
    // The kept meshes split into [start, end, grid_size] runs, finest grid first (ghosts.cellPixels); empty in a dump from before the spans, which means one run at grid.grid_size.
    #[serde(default)]
    pub spans: Vec<[u32; 3]>,
}

// Uniforms as the packer writes them, which the engine derives itself and checks against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Uniforms {
    pub grid_params: Blob,
    pub iris_params: Blob,
}

// The plate as uploaded: rgba32float rows top first, and in relensed mode the inputs of its distort maps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plate {
    pub width: u32,
    pub height: u32,
    pub rgba: SharedBlob,
    pub invalid_uv: f32,
    #[serde(default)]
    pub maps: Option<PlateMaps>,
}

// The distort maps of relensed mode, cols by rows: one run of kernels/stmap.wgsl per channel (red, green, blue), each with its lens tables for its one wavelength and its StmapParams.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlateMaps {
    pub cols: u32,
    pub rows: u32,
    pub runs: Vec<MapRun>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapRun {
    pub lambda_nm: f64,
    pub surfaces: Blob,
    pub media: Blob,
    pub encounters: Blob,
    pub waves: Blob,
    pub lens_info: Blob,
    pub params: Blob,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stages {
    pub starburst: Option<Starburst>,
    pub glare: Option<Glare>,
    pub dust: Option<Dust>,
    pub sensor_stage: Option<SensorStage>,
    pub sensor_dust: Option<SensorDust>,
    pub lens_blur: Option<LensBlur>,
    pub response: Option<Response>,
    #[serde(default)]
    pub edge_scatter: Option<EdgeScatter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wave: Option<Wave>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_of_field: Option<DepthOfField>,
}

// The layered plate of the depth of field stage: up to three layers nearest first, premultiplied RGBA (four float32 per pixel) and inverse depth (one float32 per pixel: 1 / m from the plate camera center, 0 at infinity, -1 where the pixel holds nothing), rows top first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepthPlate {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub rgba: SharedBlob,
    pub inv_z: SharedBlob,
}

// kernels/dof.wgsl: the depth of field stage of one frame (lensed_pack::stages::depth_of_field): its settings, the lens tables at every traced wavelength, and the frame's values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepthOfField {
    pub full: bool,
    pub node_px: u32,
    pub pupil_samples: u32,
    pub max_conv_radius_px: u32,
    pub exact_threshold: f64,
    // depthOfField.exactBlurPx: the kernel radius in output pixels where a bright pixel's light starts moving to the exact splat; 0 in a section packed without it, which sends every bright pixel.
    #[serde(default)]
    pub exact_blur_px: f64,
    // depthOfField.compensateVignetting: whether the frame is divided by the lens's relative illumination at the focus distance (DofFlatField).
    #[serde(default)]
    pub compensate_vignetting: bool,
    // The flat field's nodes across the output (dof_flat_nodes); 0 in a section packed without it, which takes DOF_FLAT_NODES_X.
    #[serde(default)]
    pub flat_nodes: u32,
    pub sensor_width_mm: f64,
    pub sensor_height_mm: f64,
    // The traced wavelengths with 550 nm appended at wave_center, and the channel weights of the traced ones.
    pub lambdas: Vec<f64>,
    pub weights: Vec<[f64; 3]>,
    pub wave_center: u32,
    pub surfaces: Blob,
    pub media: Blob,
    pub encounters: Blob,
    pub waves: Blob,
    pub lens_info: Blob,
    pub efl: f64,
    pub entrance_pupil_z: f64,
    // The 550 nm paraxial entrance pupil z of the x z section, which a chief ray crosses x = 0 at (entrance_pupil_z for a lens whose sections agree).
    pub entrance_pupil_z_x: f64,
    pub entrance_pupil_radius: f64,
    pub reach: f64,
    pub sensor_z: f64,
    // The frontmost z of the first surface out to DOF_FRONT_REACH times its semi diameter (dof_front_z); dumps that hold firstVertexZ give the first vertex z.
    #[serde(alias = "firstVertexZ")]
    pub front_z: f64,
    pub iris_scale: f64,
    pub iris_rotation: f64,
    pub iris_roundness: f64,
    pub iris_blades: u32,
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
    pub plate_per_out: f64,
    pub focus_q: f64,
    pub blur_slope: f64,
    pub band_dq: f64,
    pub anchor_dz: f64,
    pub luma: [f64; 3],
    // The rig's dust and scratches on the front and rear elements as intensity transmission screens, or None without them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dust: Option<DofDust>,
}

// The contamination screens of the depth of field stage: per element (front, then rear) a box filtered pyramid of `size` texels per side at level 0, the levels one after another, the front's pyramid then the rear's.
// A ray's hit on an element in mm over the element's pupil radius gives its screen coordinates, which span [-half, half] on each axis, row 0 at +half.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DofDust {
    pub size: u32,
    pub front_radius_mm: f64,
    pub front_half: f64,
    pub rear_radius_mm: f64,
    pub rear_half: f64,
    pub screens: SharedBlob,
}

// kernels/wave.wgsl: Params (sensor size), the Quad table (center x, y and half width in mm, the image's side in pixels, then the color scale r, g, b, 0), and the plan of each quad's image, which the engine renders on the GPU (kernels/wave_render.wgsl).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wave {
    pub params: Blob,
    pub quads: Blob,
    pub images: Vec<WavePlan>,
}

// The plan of one wave image (lensed_core::wave::WavePlan packed for kernels/wave_render.wgsl): `out` pixels a side, row 0 at +y and column 0 at -x of the sensor, on a `grid` by `grid` pupil grid; `method` is 0 for the transfer function method and 1 for the one transform method, and `spread` the radius in pixels of an extended source's disc, 0 for a point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WavePlan {
    pub out: u32,
    pub grid: u32,
    pub method: u32,
    pub spread: f32,
    pub passes: Vec<WavePlanPass>,
}

// One wavelength of a wave plan: the Pass struct of kernels/wave_render.wgsl, and seven float32 values per vertex, three vertices per triangle (grid x and y in samples from the center, phase, stop x and y in mm, the triangle's amplitude, and the distance in the pupil plane to the nearest aperture other than the iris in mm).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WavePlanPass {
    pub params: Blob,
    pub vertices: SharedBlob,
}

// kernels/edgescatter.wgsl: Params (sensor size, the mass of the cut Gaussian, and the cut) and the Splat table (center, footprint sigma, color), colors without the ghost pre-scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeScatter {
    pub params: Blob,
    pub splats: Blob,
    pub count: u32,
    // The energy accounting of the splats, which the engine does not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounting: Option<EdgeScatterAccounting>,
}

// The energy accounting of edgeScatterSplats in core/edgescatter.js, as the page's stats give it (stats.edgeScatter.accounting).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeScatterAccounting {
    pub ledger: [f64; 3],
    pub redistributed: [f64; 3],
    pub sampled: [f64; 3],
    pub landed: [f64; 3],
    pub in_frame: [f64; 3],
    pub points: u32,
    pub samples: u32,
}

// kernels/starburst.wgsl: Params, the Billboard table, and the rgba16float pattern with its mip levels.
// Every other texture drawn (the iris pattern of a lamp spectrum, the field patterns of starburst.fieldDependent) follows in `fields`, and `draws` lists one draw per texture: texture 0 is `texture`, texture i is fields[i - 1].
// Without draws every billboard draws with `texture`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Starburst {
    pub params: Blob,
    pub billboards: Blob,
    pub count: u32,
    pub texture: Option<StarburstTexture>,
    #[serde(default)]
    pub fields: Vec<StarburstTexture>,
    #[serde(default)]
    pub draws: Vec<StarburstDraw>,
    // The edges of the far fields of emitters drawn as wave images (stages::wave::far_edges), four float32 values per edge: the outward normal at its middle, its length in mm, and the angle its normal turns along it; a far field billboard reads its edges from its first edge and count.
    #[serde(default)]
    pub outlines: Blob,
}

// One starburst draw: the billboards [first, first + count) with texture `texture`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct StarburstDraw {
    pub texture: u32,
    pub first: u32,
    pub count: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StarburstTexture {
    pub size: u32,
    pub levels: Vec<SharedBlob>,
}

// kernels/glare.wgsl: Params (with the veil), the Halo table, and the r32float radial kernel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glare {
    pub params: Blob,
    pub halos: Blob,
    pub count: u32,
    pub kernel: Kernel1d,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kernel1d {
    pub count: u32,
    pub data: Blob,
}

// kernels/contamination.wgsl: the iris screen and the lens diffraction and scatter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Dust {
    pub screen: Option<DustScreen>,
    pub lens: Option<DustLens>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DustScreen {
    pub params: Blob,
    pub discs: Blob,
    pub segs: Blob,
    pub cells: Blob,
    pub composed: Option<Image1>,
    // The specular share of the screen (Shares::specular in stages/contamination.rs), by which the engine scales the radiance cap of every mesh.
    #[serde(default = "unit_scale", skip_serializing_if = "is_unit_scale")]
    pub specular: f64,
}

// A one channel r32float image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image1 {
    pub width: u32,
    pub height: u32,
    pub data: Blob,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DustLens {
    pub halo_params: Blob,
    pub halos: Blob,
    pub halo_count: u32,
    // rgba32float, count texels by one row per halo (at least one).
    pub kernel: Kernel1d,
    pub scatter_params: Blob,
    pub scatter: Blob,
    pub waves: Blob,
    pub fractions: Blob,
    // Scatter entries for the glare layer, which come first, and the scratch streaks after them.
    pub glare_scatter: u32,
    pub streaks: u32,
    // The defocused disks of the front element's drops and dust, or None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disks: Option<DustDisks>,
}

// kernels/contamination.wgsl disk passes: the parameters, the front element's particles, the sources whose cones light the drops, the drop cone, and the pass table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DustDisks {
    pub params: Blob,
    // (x mm, y mm, drop weight, dust weight) per particle, at least one.
    pub particles: Blob,
    pub particle_count: u32,
    // (x, y, edge, reach, r, g, b, 0) per source, at least one.
    pub sources: Blob,
    pub source_count: u32,
    // DROP_CONE_TEXELS float32 values.
    pub cone: Blob,
    // rgba16float, nodes by nodes texels per layer, one layer per field node.
    pub table_nodes: u32,
    pub table_layers: u32,
    pub table: Blob,
    // Per pass table (the front element's, then the inner surface's): a, b, sd, tau_max, first layer, and three zeros (disks::DISK_TABLE_FLOATS).
    pub tables: Blob,
}

// kernels/sensor.wgsl: bloom parameters of the core and tail parts, and the halation splats.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SensorStage {
    pub bloom: Option<Bloom>,
    pub halation: Option<Halation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bloom {
    pub core: Blob,
    pub tail: Blob,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Halation {
    pub params: Blob,
    pub splats: Blob,
    pub count: u32,
}

// kernels/sensordust.wgsl: Params, the particle table, and an optional r32float dust image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SensorDust {
    pub params: Blob,
    pub particles: Blob,
    pub count: u32,
    pub image: Option<Image1>,
}

// kernels/psf.wgsl: the rgba16float PSF atlas and its taps, built for a cols by rows layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LensBlur {
    pub cols: u32,
    pub rows: u32,
    pub mix: f32,
    // lensBlur.edge: 0 black, 1 repeat.
    #[serde(default)]
    pub edge: u32,
    pub taps: Blob,
    pub atlas: PsfAtlas,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PsfAtlas {
    pub field_cols: u32,
    pub field_rows: u32,
    pub tap_count: u32,
    pub data: Blob,
}

// kernels/response.wgsl: ResponseParams for the scene's frame and the grain table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub params: Blob,
    pub grain_table: Blob,
}

// The first bytes of tables_to_delta.
const DELTA_MAGIC: &[u8] = b"lenseddl";

// What names a table between a sender and its receiver: its length and two hashes of its bytes.
type TableKey = (u64, u64, u64);

fn table_key(bytes: &[u8]) -> TableKey {
    let (mut a, mut b) = (0x9E37_79B9_7F4A_7C15u64 ^ bytes.len() as u64, 0xC2B2_AE3D_27D4_EB4Fu64);
    let mut mix = |w: u64| {
        a = (a.rotate_left(5) ^ w).wrapping_mul(0x517C_C1B7_2722_0A95);
        b = (b ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(31);
    };
    let (chunks, rest) = bytes.as_chunks::<8>();
    for c in chunks {
        mix(u64::from_le_bytes(*c));
    }
    if !rest.is_empty() {
        let mut last = [0u8; 8];
        last[..rest.len()].copy_from_slice(rest);
        mix(u64::from_le_bytes(last));
    }
    (bytes.len() as u64, a, b)
}

// What the sender of a stream of scenes knows of its receiver: the tables of the last value written, which the receiver holds.
#[derive(Default)]
pub struct Sent {
    keys: std::collections::HashSet<TableKey>,
    // The shared tables of the last value written with their keys, so a table carried again is not hashed again.
    shared: Vec<(Arc<Vec<u8>>, TableKey)>,
}

// The tables of the last value a receiver read, which the next value may leave out.
#[derive(Default)]
pub struct Held(std::collections::HashMap<TableKey, Arc<Vec<u8>>>);

// A value as bytes for the one receiver that read every value this sender wrote before, in order: DELTA_MAGIC, the length of the JSON, the JSON with each table as its index, the number of tables, per table its length, its two hashes, and a byte that is 1 when its bytes follow, and then the bytes of those tables.
// A table the value before carried is left out; the receiver has it (tables_from_delta).
pub fn tables_to_delta<T: Tables>(value: &T, sent: &mut Sent) -> Result<Vec<u8>, Error> {
    let (json, tables) = write_tables(value)?;
    let keys: Vec<TableKey> = tables
        .iter()
        .map(|t| match t {
            Table::Shared(a) => sent.shared.iter().find(|(b, _)| Arc::ptr_eq(a, b)).map_or_else(|| table_key(a), |(_, key)| *key),
            Table::Borrowed(..) => table_key(t.bytes()),
        })
        .collect();
    let mut carried = std::collections::HashSet::new();
    let news: Vec<bool> = keys.iter().map(|key| !sent.keys.contains(key) && carried.insert(*key)).collect();
    let total: usize = tables.iter().zip(&news).filter(|(_, new)| **new).map(|(t, _)| t.bytes().len()).sum();
    let mut out = Vec::with_capacity(DELTA_MAGIC.len() + 8 + json.len() + tables.len() * 25 + total);
    out.extend_from_slice(DELTA_MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&(tables.len() as u32).to_le_bytes());
    for (key, new) in keys.iter().zip(&news) {
        out.extend_from_slice(&key.0.to_le_bytes());
        out.extend_from_slice(&key.1.to_le_bytes());
        out.extend_from_slice(&key.2.to_le_bytes());
        out.push(*new as u8);
    }
    for (t, _) in tables.iter().zip(&news).filter(|(_, new)| **new) {
        out.extend_from_slice(t.bytes());
    }
    sent.shared = tables.iter().zip(&keys).filter_map(|(t, key)| if let Table::Shared(a) = t { Some((a.clone(), *key)) } else { None }).collect();
    sent.keys = keys.into_iter().collect();
    Ok(out)
}

// The value tables_to_delta wrote, with the tables it left out taken from `held`, which then holds the tables of this value.
pub fn tables_from_delta<T: serde::de::DeserializeOwned>(data: &[u8], held: &mut Held) -> Result<T, Error> {
    let short = || Error::new("packed scene: the bytes end early");
    let word = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize).ok_or_else(short);
    let long = |at: usize| data.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().expect("8 bytes"))).ok_or_else(short);
    if data.get(..DELTA_MAGIC.len()) != Some(DELTA_MAGIC) {
        return Err(Error::new("packed scene: not the bytes of a scene of a stream"));
    }
    let json_at = DELTA_MAGIC.len() + 4;
    let json_len = word(DELTA_MAGIC.len())?;
    let count = word(json_at + json_len)?;
    let rows_at = json_at + json_len + 4;
    let mut offset = rows_at + count * 25;
    let mut tables = Vec::with_capacity(count);
    let mut next = std::collections::HashMap::with_capacity(count);
    for i in 0..count {
        let at = rows_at + i * 25;
        let key: TableKey = (long(at)?, long(at + 8)?, long(at + 16)?);
        let new = *data.get(at + 24).ok_or_else(short)? != 0;
        let table = if new {
            let len = key.0 as usize;
            let bytes = data.get(offset..offset.checked_add(len).ok_or_else(short)?).ok_or_else(short)?;
            offset += len;
            Arc::new(bytes.to_vec())
        } else {
            next.get(&key).or_else(|| held.0.get(&key)).cloned().ok_or_else(|| Error::new("packed scene: a table the sender left out is not held"))?
        };
        next.insert(key, table.clone());
        tables.push(table);
    }
    held.0 = next;
    read_tables(&data[json_at..json_at + json_len], Side::Held(tables))
}

// A packed scene, or a part of one such as its Stages, as bytes for another thread of the same program: BYTES_MAGIC, the length of the JSON, the JSON with each table as its index, the number of tables, each table's length, and the tables.
// Lengths are little endian, the JSON length and the count u32 and each table length u64.
pub fn tables_to_bytes<T: Tables>(value: &T) -> Result<Vec<u8>, Error> {
    let (json, tables) = write_tables(value)?;
    let total: usize = tables.iter().map(|t| t.bytes().len()).sum();
    let mut out = Vec::with_capacity(BYTES_MAGIC.len() + 8 + json.len() + tables.len() * 8 + total);
    out.extend_from_slice(BYTES_MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&(tables.len() as u32).to_le_bytes());
    for t in &tables {
        out.extend_from_slice(&(t.bytes().len() as u64).to_le_bytes());
    }
    for t in &tables {
        out.extend_from_slice(t.bytes());
    }
    Ok(out)
}

// The value tables_to_bytes wrote.
pub fn tables_from_bytes<T: serde::de::DeserializeOwned>(data: Vec<u8>) -> Result<T, Error> {
    let short = || Error::new("packed scene: the bytes end early");
    let word = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize).ok_or_else(short);
    if data.get(..BYTES_MAGIC.len()) != Some(BYTES_MAGIC) {
        return Err(Error::new("packed scene: not the bytes of a packed scene"));
    }
    let json_at = BYTES_MAGIC.len() + 4;
    let json_len = word(BYTES_MAGIC.len())?;
    let count = word(json_at + json_len)?;
    let lengths_at = json_at + json_len + 4;
    let mut places = Vec::with_capacity(count);
    let mut offset = lengths_at + count * 8;
    for i in 0..count {
        let len =
            data.get(lengths_at + i * 8..lengths_at + i * 8 + 8).map(|b| u64::from_le_bytes(b.try_into().expect("8 bytes")) as usize).ok_or_else(short)?;
        places.push((offset, len));
        offset += len;
    }
    if offset > data.len() {
        return Err(short());
    }
    let json = data[json_at..json_at + json_len].to_vec();
    read_tables(&json, Side::Reading { data, places })
}

impl PackedScene {
    pub fn from_json(text: &str) -> Result<PackedScene, Error> {
        let scene: PackedScene = serde_json::from_str(text).map_err(|e| Error::new(format!("packed scene: {e}")))?;
        if scene.format != PACKED_FORMAT || scene.version != PACKED_VERSION {
            return Err(Error::new(format!(
                "packed scene: expected {PACKED_FORMAT} version {PACKED_VERSION}, found {} version {}",
                scene.format, scene.version
            )));
        }
        if scene.ghost_pre_scale != 1.0 || scene.layer_format != "rgba32float" {
            return Err(Error::new("packed scene: tables must be packed for rgba32float layers with ghost pre-scale 1"));
        }
        Ok(scene)
    }

    // The scene as bytes for another thread of the same program (tables_to_bytes).
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        tables_to_bytes(self)
    }

    // The scene as bytes for the receiver of a stream of scenes (tables_to_delta).
    pub fn to_delta(&self, sent: &mut Sent) -> Result<Vec<u8>, Error> {
        tables_to_delta(self, sent)
    }

    // The scene to_delta wrote.
    pub fn from_delta(data: &[u8], held: &mut Held) -> Result<PackedScene, Error> {
        let scene: PackedScene = tables_from_delta(data, held)?;
        if scene.format != PACKED_FORMAT || scene.version != PACKED_VERSION {
            return Err(Error::new(format!(
                "packed scene: expected {PACKED_FORMAT} version {PACKED_VERSION}, found {} version {}",
                scene.format, scene.version
            )));
        }
        Ok(scene)
    }

    // The scene to_bytes wrote.
    pub fn from_bytes(data: Vec<u8>) -> Result<PackedScene, Error> {
        let scene: PackedScene = tables_from_bytes(data)?;
        if scene.format != PACKED_FORMAT || scene.version != PACKED_VERSION {
            return Err(Error::new(format!(
                "packed scene: expected {PACKED_FORMAT} version {PACKED_VERSION}, found {} version {}",
                scene.format, scene.version
            )));
        }
        Ok(scene)
    }

    #[cfg(feature = "files")]
    pub fn load(path: &Path) -> Result<PackedScene, Error> {
        let text = std::fs::read_to_string(path).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
        PackedScene::from_json(&text)
    }

    // Sensor resolution, sensor.cols by sensor.rows.
    pub fn layer_size(&self) -> [u32; 2] {
        [self.sensor.cols, self.sensor.rows]
    }

    // Ghost layer resolution, render.ghostScale times the sensor resolution: the size the composite reads.
    pub fn ghost_layer_size(&self) -> [u32; 2] {
        [self.ghost_layer.cols, self.ghost_layer.rows]
    }

    // Pattern layer resolution, render.patternScale times the sensor resolution: the size the composite reads.
    pub fn pattern_layer_size(&self) -> [u32; 2] {
        [self.pattern_layer.cols, self.pattern_layer.rows]
    }

    // The size the ghosts are drawn at: ghost_layer_size, or smaller at render.flareOutput below 1.
    pub fn ghost_drawn_size(&self) -> [u32; 2] {
        self.flare_drawn.map_or(self.ghost_layer_size(), |f| [f.ghost.cols, f.ghost.rows])
    }

    // The size the starburst, glare, lens contamination, and edge scatter are drawn at: pattern_layer_size, or smaller at render.flareOutput below 1.
    pub fn pattern_drawn_size(&self) -> [u32; 2] {
        self.flare_drawn.map_or(self.pattern_layer_size(), |f| [f.pattern.cols, f.pattern.rows])
    }

    // The size the plate effects are drawn at: the sensor resolution, or smaller at render.plateEffectsOutput below 1 while a plate effect is on.
    pub fn plate_effects_size(&self) -> [u32; 2] {
        self.plate_drawn.map_or(self.layer_size(), |p| [p.cols, p.rows])
    }

    // The filter that upsamples a layer drawn at a reduced size to its output size (render.outputFilter).
    pub fn output_filter(&self) -> Result<lensed_core::resample::OutputFilter, Error> {
        lensed_core::resample::OutputFilter::from_name(&self.render.output_filter)
            .ok_or_else(|| Error::new(format!("packed scene: render.outputFilter {} is not a filter of this build", self.render.output_filter)))
    }

    // True in relensed mode with a plate.
    pub fn relensed(&self) -> bool {
        self.render.primary_source == "relensed" && self.plate.is_some()
    }

    // True when the primary layer is drawn: shown, or read by the bloom.
    pub fn draws_primary(&self) -> bool {
        self.render.primary || self.enabled.bloom
    }

    // True when the scene has a wall path, which the barrel layer holds.
    pub fn has_walls(&self) -> bool {
        self.paths.ghosts.iter().any(|g| is_wall_ghost_id(&g.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_blob_reads_and_writes_as_a_blob() {
        let bytes: Vec<u8> = (0..=255u8).cycle().take(1003).collect();
        let blob = serde_json::to_string(&Blob(bytes.clone())).unwrap();
        let shared = serde_json::to_string(&SharedBlob(Arc::new(bytes.clone()))).unwrap();
        assert_eq!(blob, shared);
        let back: SharedBlob = serde_json::from_str(&blob).unwrap();
        assert_eq!(back.0.as_slice(), bytes.as_slice());
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    #[test]
    fn a_table_reads_from_base64_text_and_writes_it() {
        let blob: Blob = serde_json::from_str("\"AQID\"").unwrap();
        assert_eq!(blob.0, [1, 2, 3]);
        assert_eq!(serde_json::to_string(&blob).unwrap(), "\"AQID\"");
        let shared: SharedBlob = serde_json::from_str("\"AQID\"").unwrap();
        assert_eq!(serde_json::to_string(&shared).unwrap(), "\"AQID\"");
    }

    #[test]
    fn a_table_index_outside_from_bytes_is_an_error() {
        assert!(serde_json::from_str::<Blob>("0").is_err());
    }

    // A value whose serialization writes one of its Blobs and then panics.
    struct Panics(Blob);

    impl Serialize for Panics {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            let _ = serde_json::to_vec(&self.0);
            let _ = s;
            panic!("a panic during serialization");
        }
    }

    impl sealed::Sealed for Panics {}
    impl Tables for Panics {}

    #[test]
    fn a_panic_while_writing_tables_leaves_no_table_side_behind() {
        let value = Panics(Blob(vec![9; 64]));
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tables_to_bytes(&value)));
        assert!(caught.is_err());
        assert!(SIDE.with(|s| s.borrow().is_none()));
        assert_eq!(serde_json::to_string(&Blob(vec![1, 2, 3])).unwrap(), "\"AQID\"");
        let stages = Stages::default();
        let bytes = tables_to_bytes(&stages).unwrap();
        assert!(tables_from_bytes::<Stages>(bytes).is_ok());
        assert!(SIDE.with(|s| s.borrow().is_none()));
    }

    #[test]
    fn from_bytes_rejects_other_bytes() {
        assert!(PackedScene::from_bytes(b"not a scene".to_vec()).is_err());
        assert!(PackedScene::from_bytes(b"lensedpk".to_vec()).is_err());
    }
}
