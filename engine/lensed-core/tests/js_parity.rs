//! Pins lensed-core to the JavaScript core: every expected value here is a value of the JavaScript modules of core/, frozen in tests/fixtures/js_core.json.
//! tests/fixtures/js_core.json is frozen: this file reads it and nothing writes it.
//! tests/fixtures/sources.json is written by dump_sources_fixture.py.

use std::path::PathBuf;
use std::sync::OnceLock;

use lensed_core::color::{cmf, luminance, rgb_to_spectrum_weights, spectral_rgb_weights, spectrum_to_rgb, wavelength_samples, WorkingSpace};
use lensed_core::cutoff::{field_reach, rim_loss_at, FieldTable, ReachOptions};
use lensed_core::ghosts::enumerate_ghosts;
use lensed_core::glass::Glass;
use lensed_core::iris::{iris_area, iris_scale};
use lensed_core::lens::{Surface, SurfaceType};
use lensed_core::migrate::migrate_rig;
use lensed_core::prescription::{stop_index, surfaces_from_pbrt, surfaces_from_zemax_text, surfaces_to_pbrt, PBRT_DEFAULT_ABBE};
use lensed_core::rig::{normalize_rig_value, validate_rig, with_written_by, Rig, LENSED_VERSION};
use lensed_core::scene::{default_scene, document_warnings, normalize_scene, validate_scene};
use lensed_core::sensor::{focus_z, lens_squeeze, paraxial_trace};
use lensed_core::sources::{emitters_from_luminance, emitters_from_positions, plate_pixel_emitter, ImageView};
use lensed_core::trace::{trace_ray, GhostPath, TraceOptions};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn read_json(path: &str) -> Value {
    let text = std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

fn fixture() -> &'static Value {
    static F: OnceLock<Value> = OnceLock::new();
    F.get_or_init(|| {
        let mut v = read_json("engine/lensed-core/tests/fixtures/js_core.json");
        paraxial_focus(&mut v);
        v
    })
}

/// Sets sensor.focusPlane to "paraxial" in every rig document within a value (an object with a lens object, or with a sensor object), the plane the JavaScript focused sensor.z "auto" on when the fixture was frozen.
fn paraxial_focus(v: &mut Value) {
    match v {
        Value::Object(m) => {
            let rig_like =
                m.get("lens").is_some_and(Value::is_object) || m.get("sensor").is_some_and(|s| s.get("focusDistanceMm").is_some() || s.get("z").is_some());
            if rig_like {
                let sensor = m.entry("sensor").or_insert_with(|| serde_json::json!({}));
                if let Value::Object(s) = sensor {
                    s.entry("focusPlane").or_insert_with(|| Value::String("paraxial".into()));
                }
            }
            for (_, child) in m.iter_mut() {
                paraxial_focus(child);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(paraxial_focus),
        _ => {}
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn arr3(v: &Value) -> [f64; 3] {
    [f(&v[0]), f(&v[1]), f(&v[2])]
}

/// Largest error seen in a test, printed at the end of it.
#[derive(Default)]
struct MaxErr(f64, String);

impl MaxErr {
    fn check(&mut self, actual: f64, expected: &Value, tol: f64, label: &str) {
        // JSON null stands for a value JSON.stringify cannot write (NaN or an infinity).
        if expected.is_null() {
            assert!(!actual.is_finite(), "{label}: expected a non finite value, got {actual}");
            return;
        }
        let e = f(expected);
        let err = (actual - e).abs();
        assert!(err <= tol, "{label}: expected {e}, got {actual} (error {err:e}, tolerance {tol:e})");
        if err > self.0 {
            self.0 = err;
            self.1 = label.to_string();
        }
    }
}

/// True for a rig field added with a default after the fixture was frozen, which the fixture's documents lack: contamination.front.drops and contamination.rear.drops, dust.diffuse of either element, contamination.pane, contamination.inner, render.waveImage, render.flareOutput, render.plateEffectsOutput, render.outputFilter, iris.mechanism, depthOfField, and sensor.focusPlane.
/// lens.squeeze, the stated squeeze written into the lens files after the freeze, is such a field too.
/// sources.usd.occlusion and sources.usd.occlusionIgnore are such fields too.
fn added_after_freeze(at: &str, key: &str) -> bool {
    let element = at.ends_with("contamination.front") || at.ends_with("contamination.rear");
    let dust = at.ends_with("contamination.front.dust") || at.ends_with("contamination.rear.dust");
    (element && key == "drops")
        || (dust && key == "diffuse")
        || (at.ends_with("contamination") && (key == "pane" || key == "inner"))
        || (at.ends_with("render") && ["waveImage", "flareOutput", "plateEffectsOutput", "outputFilter"].contains(&key))
        || (at.ends_with("iris") && key == "mechanism")
        || key == "depthOfField"
        || (at.ends_with("sensor") && key == "focusPlane")
        || (at.ends_with(".lens") && key == "squeeze")
        || (at.ends_with("sources.usd") && (key == "occlusion" || key == "occlusionIgnore"))
}

/// A frozen validation message with the values added to a field after the fixture was frozen: sources.mode luminance+usd.
fn with_values_added_after_freeze(message: &str) -> String {
    message.replace("sources.mode: must be one of luminance, position, usd", "sources.mode: must be one of luminance, position, usd, luminance+usd")
}

/// Deep comparison of two JSON values with a relative and absolute number tolerance; returns the first difference.
fn diff(a: &Value, b: &Value, tol: f64, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            let err = (x - y).abs();
            if err <= tol * (1.0 + y.abs()) {
                None
            } else {
                Some(format!("{at}: {x} != {y}"))
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            let mut kx: Vec<_> = x.keys().filter(|k| y.contains_key(*k) || !added_after_freeze(at, k)).collect();
            let mut ky: Vec<_> = y.keys().filter(|k| x.contains_key(*k) || !(at.ends_with("sensor") && *k == "focusPlane")).collect();
            kx.sort();
            ky.sort();
            if kx != ky {
                return Some(format!("{at}: keys {kx:?} != {ky:?}"));
            }
            y.iter().filter(|(k, _)| x.contains_key(*k)).find_map(|(k, v)| diff(&x[k], v, tol, &format!("{at}.{k}")))
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{at}: length {} != {}", x.len(), y.len()));
            }
            x.iter().zip(y).enumerate().find_map(|(i, (p, q))| diff(p, q, tol, &format!("{at}[{i}]")))
        }
        _ => {
            if a == b {
                None
            } else {
                Some(format!("{at}: {a} != {b}"))
            }
        }
    }
}

fn assert_same(a: &Value, b: &Value, tol: f64, label: &str) {
    if let Some(d) = diff(a, b, tol, label) {
        panic!("{d}");
    }
}

fn path_of(v: &Value) -> Option<GhostPath> {
    if let Some(n) = v.get("wallAt").and_then(|n| n.as_u64()) {
        let m = v.get("order").and_then(|m| m.as_i64()).unwrap_or(0);
        return Some(GhostPath::wall_order(n as usize, m as i32));
    }
    v.as_array().map(|a| GhostPath::reflections(a.iter().map(|x| x.as_u64().unwrap() as usize).collect()))
}

#[test]
fn dgauss_ray_fixture_matches() {
    let fx = read_json("tests/fixtures/dgauss_rays.json");
    let rig = Rig::from_value(&read_json(fx["rig"].as_str().unwrap())).unwrap();
    let rays = fx["rays"].as_array().unwrap();
    assert!(rays.len() > 100);
    let mut pos = MaxErr::default();
    let mut other = MaxErr::default();
    for (k, ray) in rays.iter().enumerate() {
        let path = path_of(&ray["path"]["reflectAt"]);
        let r = trace_ray(&rig.lens, &arr3(&ray["origin"]), &arr3(&ray["dir"]), f(&ray["lambdaNm"]), path.as_ref(), TraceOptions::default()).unwrap();
        let e = &ray["expected"];
        assert_eq!(r.alive, e["alive"].as_bool().unwrap(), "ray {k} alive");
        other.check(r.throughput, &e["throughput"], 1e-12, &format!("ray {k} throughput"));
        for c in 0..3 {
            pos.check(r.pos[c], &e["pos"][c], 1e-9, &format!("ray {k} pos {c}"));
            other.check(r.dir[c], &e["dir"][c], 1e-12, &format!("ray {k} dir {c}"));
        }
        match r.stop_uv {
            None => assert!(e["stopUV"].is_null(), "ray {k} stopUV"),
            Some(uv) => {
                for c in 0..2 {
                    other.check(uv[c], &e["stopUV"][c], 1e-12, &format!("ray {k} stopUV {c}"));
                }
            }
        }
    }
    println!("dgauss_rays: {} rays, max pos error {:e} mm ({}), max dir/throughput/stopUV error {:e} ({})", rays.len(), pos.0, pos.1, other.0, other.1);
}

/// The rig document of a lens entry: inline for the synthetic rigs, else read from the lens file at its path; None when that file does not exist.
fn raw_rig(entry: &Value) -> Option<Value> {
    if let Some(rig) = entry.get("rig") {
        return Some(rig.clone());
    }
    let path = entry["path"].as_str().unwrap();
    // The fixture froze each lens file without moving groups: a file that has since gained lens.zoom or lens.focus is compared as the prescription it lists, at rest (engine/lensed-core/tests/motion.rs covers the motion).
    // A file that gained lens.zoom or lens.focus with sensor.z "auto", so the image follows the moving groups, is compared with the sensor plane the fixture froze.
    root().join(path).exists().then(|| {
        let mut rig = read_json(path);
        paraxial_focus(&mut rig);
        let moved = rig.pointer("/lens/zoom").is_some() || rig.pointer("/lens/focus").is_some();
        if let Some(Value::Object(lens)) = rig.get_mut("lens") {
            lens.remove("zoom");
            lens.remove("focus");
        }
        let frozen = entry.pointer("/normalized/sensor/z").filter(|z| z.is_number());
        if let (true, Some(z), Some(Value::String(now))) = (moved, frozen, rig.pointer("/sensor/z")) {
            if now == "auto" {
                rig["sensor"]["z"] = z.clone();
            }
        }
        rig
    })
}

/// Surface fields that make up a prescription: a lens file whose values of these differ from the frozen normalized surfaces is a different lens.
const PRESCRIPTION_FIELDS: [&str; 14] = ["type", "radius", "thickness", "glass", "semiDiameter", "conic", "coefficients", "oddCoefficients", "a2", "axis", "radiusX", "radiusY", "conicX", "conicY"];

/// Equality of a field a lens file gives against the frozen normalized value: numbers to 1e-12 relative, arrays with the zeros normalization pads.
fn same_field(file: &Value, frozen: &Value) -> bool {
    match (file, frozen) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            (a - b).abs() <= 1e-12 * (1.0 + b.abs())
        }
        (Value::Array(a), Value::Array(b)) => (0..a.len().max(b.len())).all(|i| same_field(a.get(i).unwrap_or(&Value::from(0)), b.get(i).unwrap_or(&Value::from(0)))),
        (Value::Object(a), Value::Object(b)) => a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same_field(v, w))),
        _ => file == frozen,
    }
}

/// The first prescription field in which a lens file differs from the surfaces the fixture froze, or None when the prescription is the frozen one.
/// The file is read as raw_rig gives it, so a lens that gained moving groups is compared at rest.
fn prescription_change(raw: &Value, entry: &Value) -> Option<String> {
    let frozen = entry.pointer("/normalized/lens/surfaces")?.as_array()?;
    let file = raw.pointer("/lens/surfaces").and_then(Value::as_array)?;
    if file.len() != frozen.len() {
        return Some(format!("{} surfaces, the fixture froze {}", file.len(), frozen.len()));
    }
    file.iter().zip(frozen).enumerate().find_map(|(i, (s, f))| {
        PRESCRIPTION_FIELDS.iter().find(|k| s.get(**k).is_some_and(|v| !same_field(v, &f[**k]))).map(|k| format!("surface {i} {k}"))
    })
}

/// A fixture lens entry as the tests compare it: the rig document, or the reason it is skipped.
enum LensEntry {
    Rig(Value),
    /// A lens file the fixture lists that this checkout does not have.
    Missing,
    /// A lens file whose prescription differs from the one the fixture froze, with the first difference.
    Changed(String),
}

/// Reads a fixture lens entry: synthetic rigs as raw_rig gives them, a lens file only when its prescription is the frozen one.
fn lens_entry(entry: &Value) -> LensEntry {
    let Some(raw) = raw_rig(entry) else { return LensEntry::Missing };
    if entry.get("rig").is_none() {
        if let Some(why) = prescription_change(&raw, entry) {
            return LensEntry::Changed(why);
        }
    }
    LensEntry::Rig(raw)
}

/// The fixture entries a test skipped, by reason, printed at the end of the test.
#[derive(Default)]
struct Skipped {
    missing: Vec<String>,
    changed: Vec<String>,
}

impl Skipped {
    /// Returns the rig of an entry, or records why it is skipped and returns None.
    fn take(&mut self, entry: &Value) -> Option<Value> {
        let path = entry["path"].as_str().unwrap_or("?").to_string();
        match lens_entry(entry) {
            LensEntry::Rig(raw) => Some(raw),
            LensEntry::Missing => {
                self.missing.push(path);
                None
            }
            LensEntry::Changed(why) => {
                self.changed.push(format!("{path} ({why})"));
                None
            }
        }
    }

    /// Returns the text of an entry's file, or records it as missing and returns None.
    fn read(&mut self, entry: &Value) -> Option<String> {
        let path = entry["path"].as_str().unwrap_or("?").to_string();
        let file = root().join(&path);
        if !file.is_file() {
            self.missing.push(path);
            return None;
        }
        Some(std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{path}: {e}")))
    }

    fn print(&self, test: &str) {
        println!("{test}: skipped {} entries, {} with no lens file in this checkout and {} whose prescription differs from the frozen one", self.missing.len() + self.changed.len(), self.missing.len(), self.changed.len());
        for p in &self.missing {
            println!("  missing {p}");
        }
        for p in &self.changed {
            println!("  changed {p}");
        }
    }
}

fn strip_meta(v: &mut Value) {
    if let Value::Object(m) = v {
        m.remove("meta");
    }
}

/// Removes the records of a solve (meta.fit, meta.lookalike), which a lens file may or may not carry and the fixture leaves out.
fn strip_records(v: &mut Value) {
    if let Some(Value::Object(meta)) = v.get_mut("meta") {
        meta.remove("fit");
        meta.remove("lookalike");
    }
}

#[test]
fn lenses_normalize_trace_and_focus_as_the_js() {
    let mut efl = MaxErr::default();
    let mut para = MaxErr::default();
    let mut pos = MaxErr::default();
    let mut dirs = MaxErr::default();
    let mut checked = 0;
    let mut skipped = Skipped::default();
    for entry in fixture()["lenses"].as_array().unwrap() {
        let path = entry["path"].as_str().unwrap();
        let Some(raw) = skipped.take(entry) else { continue };
        let result = Rig::from_value(&raw);
        if let Some(err) = entry.get("error").and_then(Value::as_str) {
            assert_eq!(result.err().map(|e| e.0).as_deref(), Some(err), "{path}: error");
            continue;
        }
        let rig = result.unwrap_or_else(|e| panic!("{path}: {e}"));
        let p = paraxial_trace(&rig.lens, 550.0).unwrap();
        checked += 1;

        // Normalization: the typed rig, its JSON, and the JSON normalization all equal the JavaScript normalizeRig.
        let mut expected = entry["normalized"].clone();
        let mut ours = rig.to_value();
        let mut ours_value = normalize_rig_value(&raw).unwrap();
        if expected.get("meta").is_none() {
            strip_meta(&mut ours);
            strip_meta(&mut ours_value);
        }
        strip_records(&mut ours);
        strip_records(&mut ours_value);
        assert_same(&ours, &expected, 1e-12, path);
        assert_same(&ours_value, &expected, 1e-12, path);
        strip_meta(&mut expected);
        let again = Rig::from_json(&rig.to_json()).unwrap();
        assert_eq!(again, rig, "{path}: JSON round trip");
        let v = validate_rig(&raw);
        assert_eq!(v.ok, entry["validation"]["ok"].as_bool().unwrap(), "{path}: validation");
        assert_eq!(v.warnings, strings(&entry["validation"]["warnings"]), "{path}: warnings");
        assert!(document_warnings(&raw).is_empty(), "{path}: the normalized rig has unknown fields: {:?}", document_warnings(&raw));

        efl.check(p.efl, &entry["paraxial550"]["efl"], 1e-6, &format!("{path} efl"));
        let pv = serde_json::to_value(p).unwrap();
        let pd = serde_json::to_value(paraxial_trace(&rig.lens, 587.56).unwrap()).unwrap();
        for (k, e) in entry["paraxial550"].as_object().unwrap() {
            para.check(f(&pv[k]), e, 1e-9 * (1.0 + f(e).abs()), &format!("{path} paraxial550.{k}"));
        }
        for (k, e) in entry["paraxialD"].as_object().unwrap() {
            para.check(f(&pd[k]), e, 1e-9 * (1.0 + f(e).abs()), &format!("{path} paraxialD.{k}"));
        }
        para.check(focus_z(&rig.lens, 1000.0, 550.0).unwrap(), &entry["focusZ"]["at1m"], 1e-9, &format!("{path} focusZ 1 m"));
        para.check(focus_z(&rig.lens, f64::INFINITY, 650.0).unwrap(), &entry["focusZ"]["atInfinity"], 1e-9, &format!("{path} focusZ infinity"));
        para.check(lens_squeeze(&rig.lens), &entry["squeeze"], 1e-12, &format!("{path} squeeze"));
        para.check(iris_scale(&p, rig.iris.f_number), &entry["irisScale"], 1e-12, &format!("{path} irisScale"));
        para.check(iris_area(&rig.iris, 0.7), &entry["irisArea"], 1e-12, &format!("{path} irisArea"));

        // Ghost ids, with the rig's maxReflections and with cavity ghosts up to 6 reflections.
        let ids: Vec<String> = enumerate_ghosts(&rig.lens, rig.ghosts.max_reflections).into_iter().map(|g| g.id).collect();
        let expected_ids: Vec<&str> = entry["ghostIds"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(ids, expected_ids, "{path}: ghost ids");
        let ids6: Vec<String> = enumerate_ghosts(&rig.lens, 6).into_iter().map(|g| g.id).skip(ids.len()).collect();
        let expected6: Vec<&str> = entry["ghostIds6"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(ids6, expected6, "{path}: cavity ghost ids");

        // Rays through the direct path, a lens ghost, a sensor ghost, and a cavity ghost, with and without Fresnel factors.
        for (k, ray) in entry["rays"].as_array().unwrap().iter().enumerate() {
            let label = format!("{path} ray {k}");
            let path_v = path_of(&ray["reflectAt"]);
            let (o, d, l) = (arr3(&ray["origin"]), arr3(&ray["dir"]), f(&ray["lambdaNm"]));
            let r = trace_ray(&rig.lens, &o, &d, l, path_v.as_ref(), TraceOptions::default()).unwrap();
            let g = trace_ray(&rig.lens, &o, &d, l, path_v.as_ref(), TraceOptions { geometry_only: true, ..Default::default() }).unwrap();
            assert_eq!(r.alive, ray["alive"].as_bool().unwrap(), "{label} alive");
            dirs.check(r.throughput, &ray["throughput"], 1e-12, &format!("{label} throughput"));
            dirs.check(g.throughput, &ray["geometryThroughput"], 0.0, &format!("{label} geometry throughput"));
            for c in 0..3 {
                pos.check(r.pos[c], &ray["pos"][c], 1e-9, &format!("{label} pos {c}"));
                dirs.check(r.dir[c], &ray["out"][c], 1e-12, &format!("{label} dir {c}"));
            }
            match r.stop_uv {
                None => assert!(ray["stopUV"].is_null(), "{label} stopUV"),
                Some(uv) => {
                    for c in 0..2 {
                        dirs.check(uv[c], &ray["stopUV"][c], 1e-12, &format!("{label} stopUV {c}"));
                    }
                }
            }
        }
    }
    skipped.print("lenses_normalize_trace_and_focus_as_the_js");
    assert!(checked >= 12, "only {checked} rigs in lenses/");
    println!(
        "lenses: {checked} lens files or synthetic; max efl error {:e} mm ({}); max paraxial error {:e} ({}); max ray pos error {:e} mm ({}); max dir/throughput/stopUV error {:e} ({})",
        efl.0, efl.1, para.0, para.1, pos.0, pos.1, dirs.0, dirs.1
    );
}

#[test]
fn field_reach_matches_the_js() {
    let mut err = MaxErr::default();
    let mut count = 0;
    let mut skipped = Skipped::default();
    for entry in fixture()["lenses"].as_array().unwrap() {
        if entry.get("field").is_none() {
            continue;
        }
        let path = entry["path"].as_str().unwrap();
        let Some(raw) = skipped.take(entry) else { continue };
        let rig = Rig::from_value(&raw).unwrap();
        let mut table = FieldTable::for_rig(&rig).unwrap();
        let ctx = &entry["field"]["ctx"];
        err.check(table.ctx.entrance_z, &ctx["entranceZ"], 1e-9, &format!("{path} entranceZ"));
        err.check(table.ctx.start_z, &ctx["startZ"], 0.0, &format!("{path} startZ"));
        err.check(table.ctx.sensor_z, &ctx["sensorZ"], 1e-9, &format!("{path} sensorZ"));
        err.check(table.ctx.iris_radius, &ctx["irisRadius"], 1e-12, &format!("{path} irisRadius"));
        for (k, case) in entry["field"]["reach"].as_array().unwrap().iter().enumerate() {
            let label = format!("{path} reach {k}");
            let indices: Vec<usize> = case["pathIndices"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as usize).collect();
            let options =
                ReachOptions { iris_radius: Some(table.ctx.iris_radius), sensor: Some(table.ctx.sensor), margin_mm: 0.0, path_indices: Some(indices) };
            let r = field_reach(&mut table, &arr3(&case["dir"]), &options).unwrap();
            assert_eq!(r.vignetted, case["vignetted"].as_bool().unwrap(), "{label} vignetted");
            assert_eq!(r.on_sensor, case["onSensor"].as_bool().unwrap(), "{label} onSensor");
            for (p, e) in r.paths.iter().zip(case["paths"].as_array().unwrap()) {
                assert_eq!(p.index as u64, e["index"].as_u64().unwrap(), "{label} index");
                assert_eq!(p.survives, e["survives"].as_bool().unwrap(), "{label} path {} survives", p.index);
                assert_eq!(p.on_sensor, e["onSensor"].as_bool().unwrap(), "{label} path {} onSensor", p.index);
            }
            err.check(r.pupil_fraction.unwrap(), &case["pupilFraction"], 1e-9, &format!("{label} pupilFraction"));
            // The rim loss ledger of the same paths, per surface.
            let iris = table.ctx.iris_radius;
            let rim = rim_loss_at(&mut table, &arr3(&case["dir"]), iris, Some(&r.paths.iter().map(|p| p.index).collect::<Vec<_>>())).unwrap();
            match (rim, case.get("rim").filter(|v| !v.is_null())) {
                (Some(rim), Some(js)) => {
                    for (key, values) in [("direct", &rim.direct), ("ghosts", &rim.ghosts)] {
                        let expected = js[key].as_array().unwrap();
                        assert_eq!(values.len(), expected.len(), "{label} rim {key} length");
                        for (s, (v, e)) in values.iter().zip(expected).enumerate() {
                            err.check(*v, e, 1e-9, &format!("{label} rim {key} surface {s}"));
                        }
                    }
                    err.check(rim.iris, &js["iris"], 1e-9, &format!("{label} rim iris"));
                }
                (None, None) => {}
                (a, b) => panic!("{label} rim: rust {} js {}", a.is_some(), b.is_some()),
            }
            count += 1;
        }
    }
    skipped.print("field_reach_matches_the_js");
    println!("field reach: {count} cases, max error {:e} ({})", err.0, err.1);
}

#[test]
fn spectral_weights_match_in_both_spaces() {
    let mut err = MaxErr::default();
    for case in fixture()["spectral"].as_array().unwrap() {
        let count = case["count"].as_u64().unwrap() as usize;
        let space = WorkingSpace::parse(case["space"].as_str().unwrap()).unwrap();
        let label = format!("{count} samples {}", space.name());
        let lambdas = wavelength_samples(count);
        for (i, l) in lambdas.iter().enumerate() {
            err.check(*l, &case["lambdas"][i], 0.0, &format!("{label} lambda {i}"));
        }
        let w = spectral_rgb_weights(&lambdas, space);
        for (i, wi) in w.iter().enumerate() {
            for c in 0..3 {
                err.check(wi[c], &case["weights"][i][c], 1e-12, &format!("{label} weight {i} {c}"));
            }
        }
        let rgb = [0.9, 0.35, 0.1];
        let s = rgb_to_spectrum_weights(rgb, &lambdas, space).unwrap();
        for (i, v) in s.iter().enumerate() {
            err.check(*v, &case["toSpectrum"][i], 1e-12, &format!("{label} toSpectrum {i}"));
        }
        for (k, c) in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.5, 0.0], [0.8, -0.1, 0.9]].iter().enumerate() {
            let s = rgb_to_spectrum_weights(*c, &lambdas, space).unwrap();
            for (i, v) in s.iter().enumerate() {
                assert!(*v >= 0.0, "{label} saturated {k}: weight {i} is {v}");
                err.check(*v, &case["saturated"][k][i], 1e-12, &format!("{label} saturated {k} weight {i}"));
            }
        }
        let values: Vec<f64> = (0..count).map(|i| 1.0 + 0.25 * i as f64).collect();
        let back = spectrum_to_rgb(&lambdas, &values, space);
        for c in 0..3 {
            err.check(back[c], &case["toRGB"][c], 1e-12, &format!("{label} toRGB {c}"));
        }
        err.check(luminance(rgb, space), &case["luminance"], 1e-15, &format!("{label} luminance"));
        for (k, name) in lensed_core::spectra::SPECTRUM_PRESETS.iter().enumerate() {
            let s = lensed_core::spectra::emitter_spectrum_weights(rgb, Some(name), &lambdas, space).unwrap();
            for (i, v) in s.iter().enumerate() {
                err.check(*v, &case["emitterSpectra"][k][i], 1e-12, &format!("{label} spectrum {name} weight {i}"));
            }
        }
    }
    for case in fixture()["cmf"].as_array().unwrap() {
        let xyz = cmf(f(&case["l"]));
        for c in 0..3 {
            err.check(xyz[c], &case["xyz"][c], 1e-15, &format!("cmf {}", case["l"]));
        }
    }
    println!("spectral: max error {:e} ({})", err.0, err.1);
}

// The strings of a JSON array.
fn strings(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

// The schema version rule: unknown fields are warnings in the JavaScript's words and order, and a written document records its writer.
// The version the fixture's writtenBy stamps were recorded at.
const FIXTURE_VERSION: &str = "0.1.0";

// A fixture document with its parity-host stamps moved from the recorded version to this build's version.
fn at_this_version(doc: &serde_json::Value) -> serde_json::Value {
    let recorded = format!("parity-host {FIXTURE_VERSION}");
    match doc {
        serde_json::Value::String(s) if *s == recorded => serde_json::Value::String(format!("parity-host {LENSED_VERSION}")),
        serde_json::Value::Array(a) => serde_json::Value::Array(a.iter().map(at_this_version).collect()),
        serde_json::Value::Object(o) => serde_json::Value::Object(o.iter().map(|(k, v)| (k.clone(), at_this_version(v))).collect()),
        other => other.clone(),
    }
}

#[test]
fn unknown_fields_and_written_by_match() {
    let cases = &fixture()["unknownFields"];
    assert_eq!(cases["version"].as_str(), Some(FIXTURE_VERSION), "the fixture was recorded at another version");
    let version_js = include_str!("../../../core/version.js");
    assert!(version_js.contains(&format!("'{LENSED_VERSION}'")), "core/version.js and the lensed-core crate state different versions");
    for (k, case) in cases["rigs"].as_array().unwrap().iter().enumerate() {
        let v = validate_rig(&case["rig"]);
        assert_eq!(v.ok, case["validation"]["ok"].as_bool().unwrap(), "rig {k}: ok");
        assert_eq!(v.errors, strings(&case["validation"]["errors"]), "rig {k}: errors");
        assert_eq!(v.warnings, strings(&case["validation"]["warnings"]), "rig {k}: warnings");
    }
    assert!(!validate_rig(&cases["rigs"][0]["rig"]).warnings.is_empty());
    for (k, case) in cases["scenes"].as_array().unwrap().iter().enumerate() {
        let v = validate_scene(&case["scene"]);
        assert_eq!(v.errors, strings(&case["validation"]["errors"]), "scene {k}: errors");
        assert_eq!(v.warnings, strings(&case["validation"]["warnings"]), "scene {k}: warnings");
    }
    for (k, case) in cases["writtenBy"].as_array().unwrap().iter().enumerate() {
        assert_same(&with_written_by(&case["doc"], "parity-host"), &at_this_version(&case["written"]), 0.0, &format!("writtenBy {k}"));
    }
    // An unknown field passes through normalization.
    let n = normalize_rig_value(&cases["rigs"][0]["rig"]).unwrap();
    assert_eq!(n["lensBlur"]["futureField"], serde_json::json!(3));
    assert_eq!(n["meta"]["writtenBy"], serde_json::json!("lensed-app 9.0.0"));
}

// The schema version rule (docs/ARCHITECTURE.md, Schema version), one check per case, as tests/migrate.test.js.
#[test]
fn schema_version_rule() {
    use lensed_core::rig::{default_rig_value, RIG_VERSION};
    use serde_json::json;
    // A field added with a default keeps the version: a version 1 document without lensBlur.edge migrates unchanged and takes the default.
    let mut old = default_rig_value();
    old["lensBlur"].as_object_mut().unwrap().remove("edge");
    assert_eq!(migrate_rig(&old).unwrap(), old);
    let n = normalize_rig_value(&old).unwrap();
    assert_eq!(n["lensed"], json!(RIG_VERSION));
    assert_eq!(n["lensBlur"]["edge"], default_rig_value()["lensBlur"]["edge"]);
    assert!(n.get("meta").is_none());
    let v = validate_rig(&old);
    assert!(v.ok && v.warnings.is_empty());
    // A change of meaning has a migration step: every version below the current one migrates, and a newer one is refused.
    for version in 0..RIG_VERSION {
        let mut doc = default_rig_value();
        doc["lensed"] = json!(version);
        assert_eq!(migrate_rig(&doc).unwrap()["lensed"], json!(RIG_VERSION), "version {version}");
    }
    let mut newer = default_rig_value();
    newer["lensed"] = json!(RIG_VERSION + 1);
    assert!(migrate_rig(&newer).unwrap_err().contains("newer than this build supports"));
    // Version 0 to 1: ghosts.minEnergy changed meaning, and the step notes it in meta.migrations.
    let mut v0 = default_rig_value();
    v0.as_object_mut().unwrap().remove("lensed");
    v0["render"].as_object_mut().unwrap().remove("primarySource");
    v0["ghosts"]["minEnergy"] = json!(0.05);
    let m = migrate_rig(&v0).unwrap();
    assert_eq!(m["ghosts"]["minEnergy"], json!(1e-5));
    assert!(m["meta"]["migrations"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().starts_with("ghosts.minEnergy")));
    // A written document records its writer, and migration and normalization keep it.
    let written = with_written_by(&default_rig_value(), "lensed-cli");
    let by = json!(format!("lensed-cli {LENSED_VERSION}"));
    assert_eq!(written["meta"]["writtenBy"], by);
    assert_eq!(migrate_rig(&written).unwrap()["meta"]["writtenBy"], by);
    assert_eq!(normalize_rig_value(&written).unwrap()["meta"]["writtenBy"], by);
    let scene = with_written_by(&default_scene(), "lensed-cli");
    assert_eq!(scene["meta"]["writtenBy"], by);
    assert_eq!(scene["rig"]["meta"]["writtenBy"], by);
    assert!(document_warnings(&scene).is_empty());
    // What a host reports for an opened document: the unknown fields of the normalized document, not a field migration removes.
    let mut doc = default_rig_value();
    doc["lensBlur"]["futureField"] = json!(3);
    doc["meta"] = json!({ "writtenBy": "lensed-app 9.0.0" });
    assert_eq!(document_warnings(&doc), vec!["lensBlur.futureField: unknown field".to_string(), "meta.writtenBy: written by lensed-app 9.0.0".to_string()]);
    let mut scene = default_scene();
    scene["rig"] = doc;
    assert_eq!(
        document_warnings(&scene),
        vec!["rig.lensBlur.futureField: unknown field".to_string(), "rig.meta.writtenBy: written by lensed-app 9.0.0".to_string()]
    );
    let removed = read_json("tests/fixtures/rigs/v0-4-source-samples.json");
    assert!(validate_rig(&removed).warnings.iter().any(|w| w.starts_with("render.sourceSamples")));
    assert!(document_warnings(&removed).is_empty());
}

#[test]
fn migrations_validation_and_scenes_match() {
    for case in fixture()["migrations"].as_array().unwrap() {
        let path = case["path"].as_str().unwrap();
        let mut raw = read_json(path);
        paraxial_focus(&mut raw);
        assert_same(&migrate_rig(&raw).unwrap(), &case["migrated"], 0.0, path);
        let v = validate_rig(&raw);
        let expected: Vec<String> = case["validation"]["errors"].as_array().unwrap().iter().map(|x| with_values_added_after_freeze(x.as_str().unwrap())).collect();
        assert_eq!(v.errors, expected, "{path}: validation");
        assert_eq!(v.warnings, strings(&case["validation"]["warnings"]), "{path}: warnings");
        match normalize_rig_value(&raw) {
            Ok(n) => assert_same(&n, &case["normalized"], 1e-12, path),
            Err(e) => assert_eq!(Some(e.0.as_str()), case["error"].as_str().map(with_values_added_after_freeze).as_deref(), "{path}: error"),
        }
        if case["error"].is_null() {
            assert_same(&Rig::from_value(&raw).unwrap().to_value(), &case["normalized"], 1e-12, path);
        }
    }
    for (k, case) in fixture()["validations"].as_array().unwrap().iter().enumerate() {
        let v = validate_rig(&case["rig"]);
        let expected: Vec<String> = case["validation"]["errors"].as_array().unwrap().iter().map(|x| with_values_added_after_freeze(x.as_str().unwrap())).collect();
        assert_eq!(v.errors, expected, "broken rig {k}: validation");
        assert_eq!(v.warnings, strings(&case["validation"]["warnings"]), "broken rig {k}: warnings");
        let err = Rig::from_value(&case["rig"]).err().map(|e| e.0);
        assert_eq!(err.as_deref(), case["error"].as_str().map(with_values_added_after_freeze).as_deref(), "broken rig {k}: normalize error");
    }
    for (k, case) in fixture()["scenes"].as_array().unwrap().iter().enumerate() {
        let v = validate_scene(&case["scene"]);
        let expected: Vec<String> = case["validation"]["errors"].as_array().unwrap().iter().map(|x| with_values_added_after_freeze(x.as_str().unwrap())).collect();
        assert_eq!(v.errors, expected, "scene {k}: validation");
        assert_eq!(v.warnings, strings(&case["validation"]["warnings"]), "scene {k}: warnings");
        match normalize_scene(&case["scene"]) {
            Ok(n) => assert_same(&n, &case["normalized"], 1e-12, &format!("scene {k}")),
            Err(e) => assert_eq!(Some(e.0.as_str()), case["error"].as_str().map(with_values_added_after_freeze).as_deref(), "scene {k}: error"),
        }
    }
}

#[test]
fn importers_match() {
    let mut skipped = Skipped::default();
    for case in fixture()["pbrt"].as_array().unwrap() {
        let path = case["path"].as_str().unwrap();
        let Some(text) = skipped.read(case) else { continue };
        let surfaces = surfaces_from_pbrt(&text).unwrap();
        assert_same(&serde_json::to_value(&surfaces).unwrap(), &case["surfaces"], 0.0, path);
        assert_eq!(surfaces_to_pbrt(&surfaces).unwrap(), case["written"].as_str().unwrap(), "{path}: written");
    }
    skipped.print("importers_match");
    let z = &fixture()["zemax"];
    let text = z["text"].as_str().unwrap();
    assert_same(&serde_json::to_value(surfaces_from_zemax_text(text).unwrap()).unwrap(), &z["surfaces"], 1e-15, "zemax");
    let inches = text.replace("UNIT MM", "UNIT IN");
    assert_same(&serde_json::to_value(surfaces_from_zemax_text(&inches).unwrap()).unwrap(), &z["inches"], 1e-15, "zemax inches");
    for case in fixture()["zemaxErrors"].as_array().unwrap() {
        let err = surfaces_from_zemax_text(case["text"].as_str().unwrap()).err();
        assert_eq!(err.as_deref(), case["error"].as_str());
    }
}

/// The pbrt importer on the synthetic triplet of tests/fixtures/pbrt, the same file tests/prescription.test.js reads.
#[test]
fn pbrt_importer_reads_the_triplet_fixture() {
    let text = std::fs::read_to_string(root().join("tests/fixtures/pbrt/triplet.txt")).unwrap();
    let s = surfaces_from_pbrt(&text).unwrap();
    assert_eq!(s.len(), 7);
    assert_eq!(stop_index(&s), Some(4));
    assert_eq!(s[4], Surface::new(SurfaceType::Stop, 0.0, 3.1, Glass::air(), 5.6));
    assert_eq!(s[0], Surface::new(SurfaceType::Sphere, 21.5, 3.6, Glass::index(1.62, Some(PBRT_DEFAULT_ABBE)), 8.0));
    assert_eq!(s[2].glass, Glass::index(1.6, Some(PBRT_DEFAULT_ABBE)));
    assert!(s[1].glass.is_air());
    assert_eq!((s[6].radius, s[6].thickness), (-31.5, 42.0));
    let rows = "21.5 3.6 1.62 16\n-380 3.9 1 16\n-44 1.25 1.6 12.5\n20.8 2.4 1 12.5\n0 3.1 0 11.2\n118 3.2 1.62 13\n-31.5 42 1 13\n";
    assert_eq!(surfaces_from_pbrt(rows).unwrap(), s, "plain rows");
    assert_eq!(surfaces_from_pbrt(&rows.replace(' ', ", ").replace('\n', "\r\n")).unwrap(), s, "commas and CRLF");
    assert_eq!(surfaces_from_pbrt(&surfaces_to_pbrt(&s).unwrap()).unwrap(), s, "round trip");
    assert!(surfaces_from_pbrt("1 2 3").unwrap_err().contains("multiple of four"));
    assert!(surfaces_from_pbrt("# only a comment").unwrap_err().contains("no values"));
    assert!(surfaces_from_pbrt("1 2 x 4").unwrap_err().contains("not a number"));
}

fn image_of(v: &Value) -> (usize, usize, Vec<f32>) {
    let data = v["data"].as_array().unwrap().iter().map(|x| f(x) as f32).collect();
    (v["width"].as_u64().unwrap() as usize, v["height"].as_u64().unwrap() as usize, data)
}

#[test]
fn source_extraction_matches_the_crosscheck_cases() {
    let mut cases = read_json("engine/lensed-core/tests/fixtures/sources.json");
    paraxial_focus(&mut cases);
    let mut err = MaxErr::default();
    for case in cases.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let job = &case["job"];
        let rig = Rig::from_value(&job["rig"]).unwrap();
        let ours = if job["kind"] == "luminance" {
            let (w, h, data) = image_of(&job["image"]);
            emitters_from_luminance(&ImageView { width: w, height: h, data: &data }, &rig).unwrap()
        } else {
            let (w, h, pd) = image_of(&job["positions"]);
            let (_, _, cd) = image_of(&job["colors"]);
            let m: Vec<f64> = job["cameraToWorld"].as_array().unwrap().iter().map(f).collect();
            let m: [f64; 16] = m.try_into().unwrap();
            emitters_from_positions(&ImageView { width: w, height: h, data: &pd }, &ImageView { width: w, height: h, data: &cd }, &m, &rig).unwrap()
        };
        let expected = case["expected"].as_array().unwrap();
        assert_eq!(ours.len(), expected.len(), "{name}: count");
        for (k, (a, b)) in ours.iter().zip(expected).enumerate() {
            let label = format!("{name} emitter {k}");
            assert_eq!(a.pixel_count.unwrap() as u64, b["pixelCount"].as_u64().unwrap(), "{label} pixelCount");
            assert_eq!(a.edge.unwrap(), b["edge"].as_bool().unwrap(), "{label} edge");
            assert_eq!(a.in_frame.unwrap(), b["inFrame"].as_bool().unwrap(), "{label} inFrame");
            let bbox: Vec<u64> = b["bbox"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
            assert_eq!(a.bbox.unwrap().map(|x| x as u64).to_vec(), bbox, "{label} bbox");
            err.check(a.hidden_fraction.unwrap(), &b["hiddenFraction"], 1e-12, &format!("{label} hiddenFraction"));
            for c in 0..2 {
                err.check(a.pixel.unwrap()[c], &b["pixel"][c], 1e-12, &format!("{label} pixel {c}"));
            }
            for c in 0..3 {
                err.check(a.dir[c], &b["dir"][c], 1e-12, &format!("{label} dir {c}"));
                err.check(a.radiance[c], &b["radiance"][c], 1e-9 * (1.0 + f(&b["radiance"][c]).abs()), &format!("{label} radiance {c}"));
            }
            err.check(a.distance_mm.unwrap(), &b["distanceMm"], 1e-9 * f(&b["distanceMm"]), &format!("{label} distanceMm"));
            err.check(a.angular_radius, &b["angularRadius"], 1e-15, &format!("{label} angularRadius"));
        }
    }
    println!("sources: max error {:e} ({})", err.0, err.1);
}

#[test]
fn coating_presets_and_fresnel_match() {
    for (name, layers) in fixture()["presets"].as_object().unwrap() {
        let ours = Value::Array(lensed_core::coatings::preset_layers(name).unwrap());
        assert_same(&ours, layers, 0.0, name);
    }
    let mut err = MaxErr::default();
    for (k, case) in fixture()["fresnelCases"].as_array().unwrap().iter().enumerate() {
        let coating: lensed_core::Coating = serde_json::from_value(case["coating"].clone()).unwrap();
        let r =
            lensed_core::trace::fresnel(f(&case["n1"]), f(&case["n2"]), f(&case["cosI"]), &coating, f(&case["lambdaNm"]), case["fromOuter"].as_bool().unwrap());
        err.check(r.r, &case["R"], 1e-14, &format!("fresnel case {k}"));
        assert_eq!(r.r + r.t, 1.0, "fresnel case {k}: R + T");
    }
    println!("fresnel: max error {:e} ({})", err.0, err.1);
}

#[test]
fn integral_floats_read_into_integer_fields() {
    let text = std::fs::read_to_string(root().join("lenses/dgauss.50mm.json")).unwrap();
    let rig = Rig::from_json(&text).unwrap();
    let mut v = rig.to_value();
    v["iris"]["blades"] = serde_json::json!(6.0);
    v["sensor"]["cols"] = serde_json::json!(640.0);
    let again = Rig::from_value(&v).unwrap();
    assert_eq!((again.iris.blades, again.sensor.cols), (6, 640));
}

#[test]
fn flicker_gains_match_the_js() {
    use lensed_core::flicker::{flicker_gain, flicker_source_key, flicker_unit, fnv1a32, mix32};
    use lensed_core::Emitter;
    let fl = &fixture()["flicker"];
    // The emitters whose source keys the generator wrote, in the same order.
    let emitters = [
        (Emitter { track_id: Some(12), ..Default::default() }, 0),
        (Emitter { track_id: Some(1000003), light_path: Some("/World/lamp".into()), ..Default::default() }, 1),
        (Emitter { light_path: Some("/World/street_lamp_04".into()), ..Default::default() }, 2),
        (Emitter { manual_index: Some(0), ..Default::default() }, 3),
        (Emitter::default(), 5),
        (Emitter { light_path: Some("/World/l\u{e4}mpchen".into()), ..Default::default() }, 6),
    ];
    let keys: Vec<String> = fl["keys"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string()).collect();
    assert_eq!(keys.len(), emitters.len());
    for ((e, i), key) in emitters.iter().zip(&keys) {
        assert_eq!(&flicker_source_key(e, *i), key, "source key");
    }
    for (key, h) in keys.iter().zip(fl["hashes"].as_array().unwrap()) {
        assert_eq!(fnv1a32(key) as u64, h.as_u64().unwrap(), "fnv1a32 {key}");
    }
    for m in fl["mix"].as_array().unwrap() {
        assert_eq!(mix32(m[0].as_u64().unwrap() as u32) as u64, m[1].as_u64().unwrap(), "mix32");
    }
    for u in fl["units"].as_array().unwrap() {
        let v = flicker_unit(u[0].as_u64().unwrap() as u32, u[1].as_u64().unwrap() as u32, u[2].as_u64().unwrap() as u32);
        assert_eq!(v, f(&u[3]), "flicker unit");
    }
    let frames: Vec<f64> = fl["frames"].as_array().unwrap().iter().map(f).collect();
    let base = Rig::default_normalized().to_value();
    let mut err = MaxErr::default();
    for (c, case) in fl["cases"].as_array().unwrap().iter().enumerate() {
        let mut raw = base.clone();
        raw["flicker"] = case["flicker"].clone();
        let rig = Rig::from_value(&raw).unwrap();
        for (k, key) in keys.iter().enumerate() {
            for (j, frame) in frames.iter().enumerate() {
                err.check(flicker_gain(&rig, key, *frame), &case["gains"][k][j], 1e-12, &format!("flicker case {c} {key} frame {frame}"));
            }
        }
    }
    println!("flicker: max gain error {:e} ({})", err.0, err.1);
}

#[test]
fn edge_scatter_matches_the_js() {
    use lensed_core::edgescatter::{edge_scatter_splats, ground_reflectance};
    use lensed_core::Emitter;
    let es = &fixture()["edgeScatter"];
    let mut err = MaxErr::default();
    for g in es["ground"].as_array().unwrap() {
        err.check(ground_reflectance(f(&g[0])), &g[1], 1e-12, &format!("ground reflectance at n {}", f(&g[0])));
    }
    let emitters: Vec<Emitter> = es["emitters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| Emitter { dir: arr3(&e["dir"]), radiance: arr3(&e["radiance"]), angular_radius: f(&e["angularRadius"]), ..Default::default() })
        .collect();
    for case in es["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let rig = Rig::from_value(&case["rig"]).unwrap();
        let (splats, acc) = edge_scatter_splats(&rig, &emitters, None, None).unwrap();
        let a = &case["accounting"];
        for (key, ours) in
            [("ledger", acc.ledger), ("redistributed", acc.redistributed), ("sampled", acc.sampled), ("landed", acc.landed), ("inFrame", acc.in_frame)]
        {
            for c in 0..3 {
                let want = f(&a[key][c]);
                err.check(ours[c], &a[key][c], 1e-9 * want.abs().max(1e-30), &format!("{name} {key}[{c}]"));
            }
        }
        assert_eq!(acc.points as u64, a["points"].as_u64().unwrap(), "{name}: scattering points");
        assert_eq!(acc.samples as u64, a["samples"].as_u64().unwrap(), "{name}: samples");
        assert_eq!(splats.len() as u64, case["count"].as_u64().unwrap(), "{name}: splat count");
        for (k, s) in case["splats"].as_array().unwrap().iter().enumerate() {
            err.check(splats[k].x, &s["x"], 1e-9, &format!("{name} splat {k} x"));
            err.check(splats[k].y, &s["y"], 1e-9, &format!("{name} splat {k} y"));
            err.check(splats[k].sigma, &s["sigma"], 1e-9 * s["sigma"].as_f64().unwrap_or(1.0).abs().max(1e-30), &format!("{name} splat {k} sigma"));
            for c in 0..3 {
                let want = f(&s["rgb"][c]);
                err.check(splats[k].rgb[c], &s["rgb"][c], 1e-9 * want.abs().max(1e-30), &format!("{name} splat {k} rgb[{c}]"));
            }
        }
        println!("edge scatter {name}: {} splats, in frame {:e} of ledger {:e}", splats.len(), acc.in_frame[1], acc.ledger[1]);
    }
    println!("edge scatter: max error {:e} ({})", err.0, err.1);
}

#[test]
fn barrel_walls_match_the_js() {
    let cases = fixture()["barrel"].as_array().unwrap();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let result = Rig::from_value(&case["rig"]);
        if let Some(err) = case.get("error").and_then(Value::as_str) {
            assert_eq!(result.err().map(|e| e.0).as_deref(), Some(err), "{name}: error");
            continue;
        }
        let rig = result.unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours = rig.lens.wall_list();
        let Some(want) = case["walls"].as_array() else {
            assert!(rig.lens.walls.is_none(), "{name}: the JS has no walls");
            continue;
        };
        assert_eq!(ours.len(), want.len(), "{name}: wall count");
        for (n, (w, j)) in ours.iter().zip(want).enumerate() {
            for (got, key) in [
                (w.radius_mm, "radiusMm"),
                (w.z_start_mm, "zStartMm"),
                (w.z_end_mm, "zEndMm"),
                (w.reflectance, "reflectance"),
                (w.roughness_nm, "roughnessNm"),
                (w.waviness_rad, "wavinessRad"),
                (w.waviness_mm, "wavinessMm"),
                (w.groove_mm, "grooveMm"),
                (w.groove_depth_um, "grooveDepthUm"),
                (w.groove_orders as f64, "grooveOrders"),
                (w.seed as f64, "seed"),
            ] {
                assert!((got - f(&j[key])).abs() <= 1e-12, "{name} wall {n} {key}: {got} against {}", f(&j[key]));
            }
            let finish = w.extra.get("finish").and_then(Value::as_str);
            assert_eq!(finish, j["finish"].as_str(), "{name} wall {n} finish");
        }
        println!("barrel {name}: {} walls", ours.len());
    }
}

#[test]
fn hood_aperture_and_pass_fraction_match_the_js() {
    // lens.hood (hoodAperture and hoodPassFraction in core/rig.js): the attached front opening and the share of each emitter direction it passes.
    for case in fixture()["hood"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let result = Rig::from_value(&case["rig"]);
        if let Some(err) = case.get("error").and_then(Value::as_str) {
            assert_eq!(result.err().map(|e| e.0).as_deref(), Some(err), "{name}: error");
            continue;
        }
        let rig = result.unwrap_or_else(|e| panic!("{name}: {e}"));
        match (rig.lens.hood_aperture, case["aperture"].as_object()) {
            (None, None) => {}
            (Some(h), Some(j)) => {
                for (got, key) in [(h.z, "z"), (h.radius, "radius"), (h.pupil_z, "pupilZ"), (h.pupil_radius, "pupilRadius")] {
                    assert!((got - j[key].as_f64().unwrap()).abs() <= 1e-9, "{name} {key}: {got} against {}", j[key]);
                }
            }
            (a, b) => panic!("{name}: aperture {a:?} against the JS {b:?}"),
        }
        for (d, want) in case["dirs"].as_array().unwrap().iter().zip(case["pass"].as_array().unwrap()) {
            let dir = [d[0].as_f64().unwrap(), d[1].as_f64().unwrap(), d[2].as_f64().unwrap()];
            let got = rig.lens.hood_pass_fraction(&dir);
            assert_eq!(got, want.as_f64().unwrap(), "{name} pass fraction at {dir:?}");
        }
        println!("hood {name}: {:?}", case["pass"]);
    }
}

#[test]
fn plate_sources_take_the_gain_and_manual_sources_come_from_plate_pixels() {
    let p = &fixture()["plateSources"];
    let mut err = MaxErr::default();
    let mut sums = Vec::new();
    for (k, case) in p["gains"].as_array().unwrap().iter().enumerate() {
        let rig = Rig::from_value(&case["rig"]).unwrap();
        let (w, h, data) = image_of(&case["image"]);
        let ours = emitters_from_luminance(&ImageView { width: w, height: h, data: &data }, &rig).unwrap();
        let expected = case["expected"].as_array().unwrap();
        assert_eq!(ours.len(), expected.len(), "gain case {k}: count");
        for (i, (a, b)) in ours.iter().zip(expected).enumerate() {
            for c in 0..3 {
                err.check(a.dir[c], &b["dir"][c], 1e-12, &format!("gain case {k} emitter {i} dir {c}"));
                err.check(a.radiance[c], &b["radiance"][c], 1e-9 * (1.0 + f(&b["radiance"][c]).abs()), &format!("gain case {k} emitter {i} radiance {c}"));
            }
            err.check(a.angular_radius, &b["angularRadius"], 1e-15, &format!("gain case {k} emitter {i} angularRadius"));
        }
        sums.push(ours.iter().map(|e| e.radiance[1]).sum::<f64>());
    }
    assert!((sums[1] / sums[0] - 3.0).abs() < 1e-9, "gain 3 triples the radiance: {sums:?}");
    for (k, case) in p["pixels"].as_array().unwrap().iter().enumerate() {
        let rig = Rig::from_value(&case["rig"]).unwrap();
        let rad: Vec<f64> = case["radiance"].as_array().unwrap().iter().map(f).collect();
        let e = plate_pixel_emitter(
            &rig,
            case["width"].as_u64().unwrap() as usize,
            case["height"].as_u64().unwrap() as usize,
            f(&case["col"]),
            f(&case["row"]),
            f(&case["radiusPx"]),
            [rad[0], rad[1], rad[2]],
        )
        .unwrap();
        let b = &case["expected"];
        for c in 0..3 {
            err.check(e.dir[c], &b["dir"][c], 1e-12, &format!("pixel case {k} dir {c}"));
            err.check(e.radiance[c], &b["radiance"][c], 0.0, &format!("pixel case {k} radiance {c}"));
        }
        err.check(e.angular_radius, &b["angularRadius"], 1e-15, &format!("pixel case {k} angularRadius"));
        err.check(e.distance_mm.unwrap(), &b["distanceMm"], 1e-9 * f(&b["distanceMm"]), &format!("pixel case {k} distanceMm"));
    }
    println!("plate sources: max error {:e} ({})", err.0, err.1);
}
