//! The calls of core/cutoff.js: field probes, fits, the rim loss ledger, and the field table as a handle (FieldTableHandle).
//! A lens crosses as the LensHandle core/handles.js keeps for it, a path as JSON text (null for the direct path), a probe context as an object, and a probe as the object of typed arrays core/cutoff.js describes.

use std::rc::Rc;

use js_sys::{Array, Float64Array, Int16Array, Int32Array, Object, Reflect, Uint8Array};
use lensed_core::cutoff::{self, FieldContext, FieldFit, FieldProbe, FieldTable, Ledger, Missing, ProbeBlock, ReachOptions};
use lensed_core::rig::Rig;
use lensed_core::trace::{Encounter, GhostPath};
use wasm_bindgen::prelude::*;

use super::LensHandle;

fn thrown(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn get(v: &JsValue, key: &str) -> JsValue {
    Reflect::get(v, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

fn num(v: &JsValue, key: &str) -> f64 {
    get(v, key).as_f64().unwrap_or(f64::NAN)
}

fn set(o: &Object, key: &str, value: impl Into<JsValue>) {
    let _ = Reflect::set(o, &JsValue::from_str(key), &value.into());
}

fn f64s(v: &[f64]) -> JsValue {
    Float64Array::from(v).into()
}

fn present(v: &JsValue) -> bool {
    !v.is_undefined() && !v.is_null()
}

fn rig_of(rig_json: &str) -> Result<Rig, JsError> {
    Rig::from_json(rig_json).map_err(thrown)
}

/// The path of JSON text: null for the direct path, else {reflectAt} or {wallAt, order}.
fn path_of(path_json: Option<String>) -> Result<Option<GhostPath>, JsError> {
    match path_json.as_deref() {
        None | Some("null") => Ok(None),
        Some(text) => serde_json::from_str(text).map_err(thrown),
    }
}

/// The probe context of an object {entranceZ, startZ, sensorZ, lambdaNm, irisRadius, sensor: {width, height}}; a missing iris radius is 1 and a missing sensor unbounded.
fn ctx_of(v: &JsValue) -> FieldContext {
    let iris = get(v, "irisRadius").as_f64().unwrap_or(1.0);
    let sensor = get(v, "sensor");
    let size = if present(&sensor) { [num(&sensor, "width"), num(&sensor, "height")] } else { [f64::INFINITY, f64::INFINITY] };
    FieldContext {
        entrance_z: num(v, "entranceZ"),
        start_z: num(v, "startZ"),
        sensor_z: num(v, "sensorZ"),
        lambda_nm: num(v, "lambdaNm"),
        iris_radius: iris,
        sensor: size,
    }
}

pub(crate) fn ctx_object(c: &FieldContext) -> Object {
    let o = Object::new();
    set(&o, "entranceZ", c.entrance_z);
    set(&o, "startZ", c.start_z);
    set(&o, "sensorZ", c.sensor_z);
    set(&o, "lambdaNm", c.lambda_nm);
    set(&o, "irisRadius", c.iris_radius);
    let s = Object::new();
    set(&s, "width", c.sensor[0]);
    set(&s, "height", c.sensor[1]);
    set(&o, "sensor", s);
    o
}

fn block_object(b: &ProbeBlock) -> Object {
    let o = Object::new();
    for (key, value) in [("nr", b.nr as f64), ("nt", b.nt as f64), ("r0", b.r0), ("r1", b.r1), ("t0", b.t0), ("t1", b.t1), ("dr", b.dr), ("dt", b.dt)] {
        set(&o, key, value);
    }
    set(&o, "r", f64s(&b.r));
    set(&o, "t", f64s(&b.t));
    let alive: Vec<u8> = b.alive.iter().map(|&a| a as u8).collect();
    set(&o, "alive", Uint8Array::from(alive.as_slice()));
    set(&o, "stopRadius", f64s(&b.stop_radius));
    set(&o, "sx", f64s(&b.sx));
    set(&o, "sy", f64s(&b.sy));
    let rim: Vec<i16> = b.rim.iter().map(|&r| r as i16).collect();
    set(&o, "rim", Int16Array::from(rim.as_slice()));
    set(&o, "cross", f64s(&b.cross));
    if !b.land_lo.is_empty() {
        set(&o, "landLo", f64s(&b.land_lo));
        set(&o, "landHi", f64s(&b.land_hi));
    }
    o
}

fn block_of(v: &JsValue) -> ProbeBlock {
    let floats = |key: &str| {
        let a = get(v, key);
        if present(&a) {
            Float64Array::new(&a).to_vec()
        } else {
            Vec::new()
        }
    };
    let alive = get(v, "alive");
    let rim = get(v, "rim");
    ProbeBlock {
        nr: num(v, "nr") as usize,
        nt: num(v, "nt") as usize,
        r0: num(v, "r0"),
        r1: num(v, "r1"),
        t0: num(v, "t0"),
        t1: num(v, "t1"),
        dr: num(v, "dr"),
        dt: num(v, "dt"),
        r: floats("r"),
        t: floats("t"),
        alive: if present(&alive) { Uint8Array::new(&alive).to_vec().into_iter().map(|a| a != 0).collect() } else { Vec::new() },
        stop_radius: floats("stopRadius"),
        sx: floats("sx"),
        sy: floats("sy"),
        rim: if present(&rim) { Int16Array::new(&rim).to_vec().into_iter().map(i32::from).collect() } else { Vec::new() },
        cross: floats("cross"),
        land_lo: floats("landLo"),
        land_hi: floats("landHi"),
    }
}

fn ledger_object(l: &Ledger) -> Object {
    let o = Object::new();
    set(&o, "start", l.start);
    set(&o, "stop", l.stop);
    set(&o, "dense", l.dense);
    o
}

/// A probe as core/cutoff.js describes it: {tan, empty, fine (when traced), coarse, ledger}.
pub(crate) fn probe_object(p: &FieldProbe) -> Object {
    let o = Object::new();
    set(&o, "tan", p.tan);
    set(&o, "empty", p.empty);
    if let Some(f) = &p.fine {
        set(&o, "fine", block_object(f));
    }
    if let Some(c) = &p.coarse {
        set(&o, "coarse", block_object(c));
    }
    let l = &p.ledger;
    set(&o, "ledger", ledger_object(l));
    o
}

fn probe_of(v: &JsValue) -> FieldProbe {
    let fine = get(v, "fine");
    let coarse = get(v, "coarse");
    let l = get(v, "ledger");
    FieldProbe {
        tan: num(v, "tan"),
        empty: get(v, "empty").as_bool().unwrap_or(false),
        fine: present(&fine).then(|| block_of(&fine)),
        coarse: present(&coarse).then(|| block_of(&coarse)),
        ledger: Ledger { start: num(&l, "start") as i32, stop: num(&l, "stop") as i32, dense: get(&l, "dense").as_bool().unwrap_or(false) },
    }
}

fn floats_of(v: &JsValue) -> Option<Vec<f64>> {
    present(v).then(|| Float64Array::new(v).to_vec())
}

/// A fit without its probe and throughput, which the caller attaches: {rLo, rHi, tHi, area, flux, live, landMin, landMax}.
fn fit_object(f: &FieldFit) -> Object {
    let o = Object::new();
    for (key, value) in [("rLo", f.r_lo), ("rHi", f.r_hi), ("tHi", f.t_hi), ("area", f.area), ("flux", f.flux)] {
        set(&o, key, value);
    }
    let live: Vec<i32> = f.live.iter().map(|&k| k as i32).collect();
    set(&o, "live", Int32Array::from(live.as_slice()));
    set(&o, "landMin", f.land_min);
    set(&o, "landMax", f.land_max);
    o
}

/// The constants of core/cutoff.js as JSON text.
#[wasm_bindgen]
pub fn cutoff_constants() -> String {
    serde_json::json!({
        "FIELD_STEP_DEG": cutoff::FIELD_STEP_DEG,
        "COARSE_LINE": cutoff::COARSE_LINE,
        "COARSE_RADIAL": cutoff::COARSE_RADIAL,
        "COARSE_TANGENTIAL": cutoff::COARSE_TANGENTIAL,
        "FINE_RADIAL": cutoff::FINE_RADIAL,
        "FINE_TANGENTIAL": cutoff::FINE_TANGENTIAL,
        "LEDGER_RADIAL": cutoff::LEDGER_RADIAL,
        "LEDGER_TANGENTIAL": cutoff::LEDGER_TANGENTIAL,
        "THROUGHPUT_STATES": cutoff::THROUGHPUT_STATES,
    })
    .to_string()
}

/// The probe context and iris opening of a rig (`fieldContext`).
#[wasm_bindgen]
pub fn cutoff_field_context(rig_json: &str) -> Result<JsValue, JsError> {
    let rig = rig_of(rig_json)?;
    Ok(ctx_object(&cutoff::field_context(&rig).map_err(thrown)?).into())
}

/// The paths a rig renders and their ghost ids (`rigPaths`), as JSON text {paths, ids}; a wall path is {wallAt, order} without reflectAt, as ghostPathOf in core/ghosts.js writes it.
#[wasm_bindgen]
pub fn cutoff_rig_paths(rig_json: &str) -> Result<String, JsError> {
    let rig = rig_of(rig_json)?;
    let (paths, ids) = cutoff::rig_paths(&rig);
    let paths: Vec<serde_json::Value> = paths
        .iter()
        .map(|p| {
            let mut v = serde_json::to_value(p).unwrap_or(serde_json::Value::Null);
            if let (Some(p), Some(o)) = (p, v.as_object_mut()) {
                if p.wall_at.is_some() && p.reflect_at.is_empty() {
                    o.remove("reflectAt");
                }
            }
            v
        })
        .collect();
    Ok(serde_json::json!({ "paths": paths, "ids": ids }).to_string())
}

/// The cone of a wavy wall path as ten numbers, or undefined for any other path (`coneTilts`).
#[wasm_bindgen]
pub fn cutoff_cone_tilts(lens: &LensHandle, path_json: Option<String>) -> Result<Option<Vec<f64>>, JsError> {
    let path = path_of(path_json)?;
    Ok(cutoff::cone_tilts(&lens.core.lens, path.as_ref()).map(|t| t.iter().flatten().copied().collect()))
}

/// The field angle of a unit direction as [theta, tan, axis x, axis y, slope x, slope y, k, w], or undefined (`fieldOfDirection`).
#[wasm_bindgen]
pub fn cutoff_field_of_direction(x: f64, y: f64, z: f64) -> Option<Vec<f64>> {
    cutoff::field_of_direction(&[x, y, z]).map(|f| vec![f.theta, f.tan, f.axis[0], f.axis[1], f.slope[0], f.slope[1], f.k as f64, f.w])
}

/// The encounter indices the rim loss ledger counts from, for a sequence of encounters given as surface, flags (1 reflect, 2 forward), and order per encounter (`ledgerEncounters`).
#[wasm_bindgen]
pub fn cutoff_ledger_encounters(lens: &LensHandle, sequence: &[i32]) -> JsValue {
    let seq: Vec<Encounter> = sequence
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| Encounter { surface: usize::try_from(c[0]).unwrap_or(usize::MAX), reflect: c[1] & 1 != 0, forward: c[1] & 2 != 0, order: c[2] })
        .collect();
    ledger_object(&cutoff::ledger_encounters(&seq, &lens.core.lens)).into()
}

/// The geometry probe of a path at a field slope (`probeFieldGeometry`).
#[wasm_bindgen]
pub fn cutoff_probe_geometry(lens: &LensHandle, path_json: Option<String>, ctx: JsValue, tan: f64) -> Result<JsValue, JsError> {
    let path = path_of(path_json)?;
    let probe = cutoff::probe_field_geometry(&lens.core.lens, path.as_ref(), &ctx_of(&ctx), tan).map_err(thrown)?;
    Ok(probe_object(&probe).into())
}

/// The throughput of a probe's fine samples (`probeThroughput`).
#[wasm_bindgen]
pub fn cutoff_probe_throughput(lens: &LensHandle, path_json: Option<String>, ctx: JsValue, probe: JsValue) -> Result<Vec<f64>, JsError> {
    let path = path_of(path_json)?;
    cutoff::probe_throughput(&lens.core.lens, path.as_ref(), &ctx_of(&ctx), &probe_of(&probe)).map_err(thrown)
}

/// The direct path's ledger block at a field slope (`ledgerBlock`).
#[wasm_bindgen]
pub fn cutoff_ledger_block(lens: &LensHandle, ctx: JsValue, tan: f64) -> Result<JsValue, JsError> {
    Ok(block_object(&cutoff::ledger_block(&lens.core.lens, &ctx_of(&ctx), tan).map_err(thrown)?).into())
}

/// The throughputs the rim loss ledger weights its samples by (`ledgerThroughput`).
#[wasm_bindgen]
pub fn cutoff_ledger_throughput(lens: &LensHandle, path_json: Option<String>, ctx: JsValue, probe: JsValue, block: JsValue) -> Result<Vec<f64>, JsError> {
    let path = path_of(path_json)?;
    let block = present(&block).then(|| block_of(&block));
    cutoff::ledger_throughput(&lens.core.lens, path.as_ref(), &ctx_of(&ctx), &probe_of(&probe), block.as_ref()).map_err(thrown)
}

/// The fit of a probe at an iris radius, without its probe and throughput, or null (`fitField`); `throughput` null or undefined fits the geometry alone.
#[wasm_bindgen]
pub fn cutoff_fit_field(probe: JsValue, iris_radius: f64, throughput: JsValue) -> JsValue {
    let p = Rc::new(probe_of(&probe));
    let tp = floats_of(&throughput).map(Rc::new);
    match cutoff::fit_field(&p, iris_radius, tp.as_ref()) {
        Some(f) => fit_object(&f).into(),
        None => JsValue::NULL,
    }
}

/// The rim loss ledger of a probe, {encounters, iris}, or null (`rimLoss`).
#[wasm_bindgen]
pub fn cutoff_rim_loss(probe: JsValue, iris_radius: f64, throughput: JsValue, block: JsValue) -> JsValue {
    let p = probe_of(&probe);
    let tp = floats_of(&throughput);
    let block = present(&block).then(|| block_of(&block));
    match cutoff::rim_loss(&p, iris_radius, tp.as_deref(), block.as_ref()) {
        Some((encounters, iris)) => {
            let o = Object::new();
            set(&o, "encounters", f64s(&encounters));
            set(&o, "iris", iris);
            o.into()
        }
        None => JsValue::NULL,
    }
}

fn rim_object(surfaces: &[f64], iris: f64) -> Object {
    let o = Object::new();
    set(&o, "surfaces", f64s(surfaces));
    set(&o, "iris", iris);
    o
}

/// A field table of a lens and its paths (`createFieldTable`), held in the module.
#[wasm_bindgen]
pub struct FieldTableHandle {
    pub(crate) table: FieldTable,
}

#[wasm_bindgen]
impl FieldTableHandle {
    /// Creates the table: `paths_json` the paths as JSON text, `ctx` the probe context, `sync` one byte per path (1 for a path traced on first use) or undefined for every path, `keep` the throughput states kept, and `key` the name of the first throughput state.
    #[wasm_bindgen(constructor)]
    pub fn new(lens: &LensHandle, paths_json: &str, ctx: JsValue, sync: Option<Vec<u8>>, keep: usize, key: &str) -> Result<FieldTableHandle, JsError> {
        let paths: Vec<Option<GhostPath>> = serde_json::from_str(paths_json).map_err(thrown)?;
        let mut table = FieldTable::new(lens.core.lens.clone(), paths, ctx_of(&ctx));
        table.sync_mask = sync.map(|s| s.into_iter().map(|b| b != 0).collect());
        table.keep_states = keep.max(1);
        table.name_state(key);
        Ok(FieldTableHandle { table })
    }

    /// The table of a rig with every path it renders (`createFieldTable(rig.lens, rigPaths(rig).paths, fieldContext(rig))`).
    #[wasm_bindgen(js_name = forRig)]
    pub fn for_rig(rig_json: &str) -> Result<FieldTableHandle, JsError> {
        let rig = rig_of(rig_json)?;
        let mut table = FieldTable::for_rig(&rig).map_err(thrown)?;
        table.name_state("");
        Ok(FieldTableHandle { table })
    }

    #[wasm_bindgen(getter, js_name = lastBucket)]
    pub fn last_bucket(&self) -> f64 {
        self.table.last_bucket as f64
    }

    /// The index of the direct path, -1 without one.
    #[wasm_bindgen(getter, js_name = directIndex)]
    pub fn direct_index(&self) -> i32 {
        self.table.direct_index.map_or(-1, |i| i as i32)
    }

    #[wasm_bindgen(getter, js_name = provisionalCount)]
    pub fn provisional_count(&self) -> f64 {
        self.table.provisional_count as f64
    }

    #[wasm_bindgen(setter, js_name = provisionalCount)]
    pub fn set_provisional_count(&mut self, n: f64) {
        self.table.provisional_count = if n > 0.0 { n as u64 } else { 0 };
    }

    /// The name of the current throughput state.
    #[wasm_bindgen(js_name = throughputKey)]
    pub fn throughput_key(&self) -> String {
        self.table.state_name().unwrap_or("").to_string()
    }

    /// The probe context of the table.
    pub fn ctx(&self) -> JsValue {
        ctx_object(&self.table.ctx).into()
    }

    /// Switches to the throughput state named `key`, traced with `lens` (`setThroughput`).
    #[wasm_bindgen(js_name = setThroughput)]
    pub fn set_throughput(&mut self, key: &str, lens: &LensHandle) {
        self.table.set_throughput_named(key, &lens.core.lens);
    }

    /// "geometry", "throughput", or undefined (`missing`).
    pub fn missing(&self, k: f64, path_index: usize) -> Option<String> {
        if path_index >= self.table.paths.len() {
            return Some("geometry".to_string());
        }
        match self.table.missing(k as i64, path_index) {
            Some(Missing::Geometry) => Some("geometry".to_string()),
            Some(Missing::Throughput) => Some("throughput".to_string()),
            None if k < 0.0 || k as i64 > self.table.last_bucket => Some("geometry".to_string()),
            None => None,
        }
    }

    /// The geometry probe of a path at bucket k, or null (`geometryProbe`).
    #[wasm_bindgen(js_name = geometryProbe)]
    pub fn geometry_probe(&self, k: f64, path_index: usize) -> JsValue {
        match self.table.geometry_probe(k as i64, path_index) {
            Some(p) => probe_object(&p).into(),
            None => JsValue::NULL,
        }
    }

    /// Adds a probe traced elsewhere, or null, with its throughput, or null, for the throughput state named `key` (`insert`).
    pub fn insert(&mut self, k: f64, path_index: usize, probe: JsValue, throughput: JsValue, key: &str) {
        let probe = present(&probe).then(|| probe_of(&probe));
        let tp = floats_of(&throughput);
        let state = self.table.state_named(key).unwrap_or(u64::MAX);
        self.table.insert(k as i64, path_index, probe, tp, state);
    }

    /// The fit of a path at bucket k and an iris radius, or null (`fit`): {rLo, rHi, tHi, area, flux, live, landMin, landMax, source, throughput}, with `source` the bucket whose probe it was fitted from and `throughput` the fine sample throughput it was fitted with, or null.
    /// A path that is not traced on first use and has no probe in any bucket gives null and counts no provisional fit.
    pub fn fit(&mut self, k: f64, path_index: usize, iris_radius: f64) -> Result<JsValue, JsError> {
        let k = k as i64;
        if k < 0 || k > self.table.last_bucket || path_index >= self.table.paths.len() {
            return Ok(JsValue::NULL);
        }
        if !self.table.sync(path_index) && !self.table.has_geometry_anywhere(path_index) {
            return Ok(JsValue::NULL);
        }
        let Some(f) = self.table.fit(k, path_index, iris_radius).map_err(thrown)? else { return Ok(JsValue::NULL) };
        let o = fit_object(&f);
        let step = cutoff::FIELD_STEP_DEG.to_radians();
        set(&o, "source", (f.probe.tan.atan() / step).round());
        set(&o, "throughput", f.throughput.as_ref().map_or(JsValue::NULL, |t| f64s(t)));
        Ok(o.into())
    }

    /// The rim loss ledger of a path at bucket k, {surfaces, iris}, or null (`rimLoss`).
    #[wasm_bindgen(js_name = rimLoss)]
    pub fn rim_loss(&mut self, k: f64, path_index: usize, iris_radius: f64) -> Result<JsValue, JsError> {
        if path_index >= self.table.paths.len() {
            return Ok(JsValue::NULL);
        }
        Ok(match self.table.rim_loss(k as i64, path_index, iris_radius).map_err(thrown)? {
            Some(r) => rim_object(&r.surfaces, r.iris).into(),
            None => JsValue::NULL,
        })
    }

    /// The rim loss ledger of an emitter direction (`rimLossAt`): {fieldDeg, direct, ghosts, iris, complete, paths}, or null; `path_indices` undefined takes every path.
    #[wasm_bindgen(js_name = rimLossAt)]
    pub fn rim_loss_at(&mut self, x: f64, y: f64, z: f64, iris_radius: f64, path_indices: Option<Vec<u32>>) -> Result<JsValue, JsError> {
        let indices: Option<Vec<usize>> = path_indices.map(|p| p.into_iter().map(|i| i as usize).collect());
        let Some(r) = cutoff::rim_loss_at(&mut self.table, &[x, y, z], iris_radius, indices.as_deref()).map_err(thrown)? else { return Ok(JsValue::NULL) };
        let o = Object::new();
        set(&o, "fieldDeg", r.field_deg);
        set(&o, "direct", f64s(&r.direct));
        set(&o, "ghosts", f64s(&r.ghosts));
        set(&o, "iris", r.iris);
        set(&o, "complete", r.complete);
        let paths = Array::new();
        for (index, loss) in &r.paths {
            let p = rim_object(&loss.surfaces, loss.iris);
            set(&p, "index", *index as f64);
            paths.push(&p);
        }
        set(&o, "paths", paths);
        Ok(o.into())
    }

    /// The fits of a path at the buckets k - 1 to k + 2 around field bucket `k` (`fieldWindow`), each as `fit` returns it or null.
    #[wasm_bindgen(js_name = fieldWindow)]
    pub fn field_window(&mut self, k: f64, index: usize, iris_radius: f64) -> Result<Array, JsError> {
        let out = Array::new();
        let k = k as i64;
        let below = if k > 0 { self.fit((k - 1) as f64, index, iris_radius)? } else { JsValue::NULL };
        out.push(&below);
        out.push(&self.fit(k as f64, index, iris_radius)?);
        out.push(&self.fit((k + 1) as f64, index, iris_radius)?);
        let above = if k < self.table.last_bucket { self.fit((k + 2) as f64, index, iris_radius)? } else { JsValue::NULL };
        out.push(&above);
        Ok(out)
    }

    /// Whether an emitter at unit direction (x, y, z) reaches the sensor (`fieldReach`): {vignetted, onSensor, paths, pupilFraction}.
    /// `sensor_width` and `sensor_height` NaN take the table context's sensor; `path_indices` undefined takes every path.
    #[wasm_bindgen(js_name = fieldReach)]
    #[allow(clippy::too_many_arguments)]
    pub fn field_reach(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        iris_radius: f64,
        sensor_width: f64,
        sensor_height: f64,
        margin_mm: f64,
        path_indices: Option<Vec<u32>>,
    ) -> Result<JsValue, JsError> {
        let options = ReachOptions {
            iris_radius: Some(iris_radius),
            sensor: (!sensor_width.is_nan()).then_some([sensor_width, sensor_height]),
            margin_mm,
            path_indices: path_indices.map(|p| p.into_iter().map(|i| i as usize).collect()),
        };
        let r = cutoff::field_reach(&mut self.table, &[x, y, z], &options).map_err(thrown)?;
        let o = Object::new();
        set(&o, "vignetted", r.vignetted);
        set(&o, "onSensor", r.on_sensor);
        let paths = Array::new();
        for p in &r.paths {
            let e = Object::new();
            set(&e, "index", p.index as f64);
            set(&e, "survives", p.survives);
            set(&e, "onSensor", p.on_sensor);
            paths.push(&e);
        }
        set(&o, "paths", paths);
        set(&o, "pupilFraction", r.pupil_fraction.map_or(JsValue::NULL, JsValue::from_f64));
        Ok(o.into())
    }
}
