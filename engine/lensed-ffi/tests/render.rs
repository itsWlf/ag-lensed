// Renders the Double Gauss with one emitter through the C ABI and compares the beauty sum with `lensed render` of the same scene.
// The reference is the gate scene lensed-pack packs from the same rig and emitter, drawn by the engine as `lensed render` draws it; when the `lensed` binary is built, `lensed render --packed --stats` of that packed scene runs as well.

use lensed_ffi::*;
use lensed_pack::gate::{self, STAGE_FLAGS};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};

// Relative tolerance of the beauty sum, that of the engine equivalence gate.
const TOLERANCE: f64 = 1e-4;

fn repo() -> PathBuf {
    std::env::var_os("LENSED_REPO").map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), PathBuf::from)
}

fn last_error() -> String {
    unsafe { CStr::from_ptr(lensed_last_error()) }.to_string_lossy().into_owned()
}

fn check(status: LensedStatus, what: &str) {
    assert_eq!(status, LENSED_OK, "{what}: {}", last_error());
}

fn sum(v: &[f32]) -> f64 {
    v.iter().map(|x| *x as f64).sum()
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-30)
}

fn dgauss() -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/dgauss.50mm.json")).unwrap()).unwrap()
}

// One layer of the last render through lensed_layer_get.
fn layer(engine: *mut LensedEngine, name: &str) -> (u32, u32, Vec<f32>) {
    let c = CString::new(name).unwrap();
    let (mut w, mut h, mut ch) = (0u32, 0u32, 0u32);
    unsafe {
        check(lensed_layer_get(engine, c.as_ptr(), &mut w, &mut h, &mut ch, std::ptr::null_mut(), 0), "layer size");
        assert_eq!(ch, 3);
        let mut data = vec![0f32; (w * h * ch) as usize];
        check(lensed_layer_get(engine, c.as_ptr(), &mut w, &mut h, &mut ch, data.as_mut_ptr(), data.len()), "layer data");
        (w, h, data)
    }
}

fn layer_names(engine: *mut LensedEngine) -> Vec<String> {
    let mut len = 0usize;
    unsafe {
        check(lensed_layer_names(engine, std::ptr::null_mut(), 0, &mut len), "layer names length");
        let mut buf = vec![0u8; len + 1];
        check(lensed_layer_names(engine, buf.as_mut_ptr() as *mut _, buf.len(), &mut len), "layer names");
        CStr::from_bytes_until_nul(&buf).unwrap().to_str().unwrap().lines().map(String::from).collect()
    }
}

// The `lensed` binary next to this test's build, if it was built.
fn lensed_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let profile_dir = exe.parent()?.parent()?;
    let name = if cfg!(windows) { "lensed.exe" } else { "lensed" };
    let p = profile_dir.join(name);
    p.is_file().then_some(p)
}

// Beauty sum of a packed scene drawn by the engine as `lensed render` draws it.
fn engine_beauty(scene: lensed_gpu::PackedScene) -> f64 {
    let mut e = lensed_gpu::Engine::new(lensed_gpu::EngineOptions::default()).unwrap();
    e.set_scene(scene).unwrap();
    let set = e.read_layers(&lensed_gpu::LayerRequest::only(&["beauty".to_string()], false)).unwrap();
    sum(&set.layers.iter().find(|l| l.key == "beauty").unwrap().floats())
}

#[test]
fn double_gauss_emitter_matches_lensed_render() {
    let input = gate::scene("emitter", &dgauss(), &STAGE_FLAGS, 512, 3).unwrap();
    let rig = CString::new(input.rig.to_json()).unwrap();
    let e = &input.emitters[0];
    let emitter = LensedEmitter { dir: e.dir, distance_mm: e.distance_mm.unwrap_or(0.0), radiance: e.radiance, angular_radius: e.angular_radius };

    let engine = unsafe { lensed_engine_create(std::ptr::null()) };
    assert!(!engine.is_null(), "lensed_engine_create: {}", last_error());
    unsafe {
        eprintln!("engine: {}", CStr::from_ptr(lensed_engine_info(engine)).to_string_lossy());
        check(lensed_scene_set_rig_json(engine, rig.as_ptr()), "rig");
        check(lensed_scene_set_emitters(engine, &emitter, 1), "emitters");
        check(lensed_scene_set_frame(engine, input.frame), "frame");
        check(lensed_render(engine, std::ptr::null()), "render");
    }
    let (w, h, beauty) = layer(engine, "beauty");
    assert_eq!((w, h), (input.rig.sensor.cols, input.rig.sensor.rows));
    let got = sum(&beauty);
    eprintln!("ABI beauty sum {got:.6}");
    assert!(got > 0.0);

    let names = layer_names(engine);
    for n in ["beauty", "primary", "ghosts", "starburst", "glare", "bloom", "halation", "dust", "response", "noise", "grain", "composite"] {
        assert!(names.iter().any(|x| x == n), "layer {n} missing from {names:?}");
    }

    let packed = lensed_pack::pack_scene(&input).unwrap();
    let packed_text = serde_json::to_string(&packed).unwrap();
    let reference = engine_beauty(packed);
    eprintln!("lensed render path on the packed gate scene: beauty sum {reference:.6}");
    assert!(rel(got, reference) <= TOLERANCE, "beauty sum {got} differs from {reference} by {:.3e}", rel(got, reference));

    if let Some(lensed) = lensed_binary() {
        let out = std::env::temp_dir().join(format!("lensed-ffi-render-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let dump = out.join("emitter.json");
        std::fs::write(&dump, packed_text).unwrap();
        let stats = out.join("stats.json");
        let status = std::process::Command::new(&lensed)
            .args([
                "render".as_ref(),
                "--packed".as_ref(),
                dump.as_os_str(),
                "--out".as_ref(),
                out.as_os_str(),
                "--layers".as_ref(),
                "primary".as_ref(),
                "--stats".as_ref(),
                stats.as_os_str(),
            ])
            .current_dir(repo())
            .status()
            .unwrap();
        assert!(status.success(), "lensed render failed");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&stats).unwrap()).unwrap();
        let r = v["layers"]["beauty"]["sum"].as_f64().unwrap();
        eprintln!("{} render --packed: beauty sum {r:.6}", lensed.display());
        let _ = std::fs::remove_dir_all(&out);
        assert!(rel(got, r) <= TOLERANCE, "beauty sum {got} differs from lensed render {r} by {:.3e}", rel(got, r));
    } else {
        eprintln!("lensed binary not built: build it with cargo build -p lensed-cli to compare with its EXR as well");
    }

    // The composite with unit gains and no plate is the beauty frame rebuilt from its layers.
    let (_, _, composite) = layer(engine, "composite");
    let c = sum(&composite);
    eprintln!("composite sum {c:.6} ({:.3e} from beauty)", rel(c, got));
    assert!(rel(c, got) < 1e-2);

    // A zero gain on every light layer leaves only the difference layers of the sensor response in the composite.
    let names_c: Vec<CString> = ["primary", "ghosts", "barrel", "starburst", "glare", "contamination", "edgeScatter", "bloom", "halation"]
        .iter()
        .map(|n| CString::new(*n).unwrap())
        .collect();
    let gains: Vec<LensedLayerGain> = names_c.iter().map(|n| LensedLayerGain { name: n.as_ptr(), gain: 0.0 }).collect();
    let view = LensedView {
        exposure: 0.0,
        use_rig_exposure: 1,
        per_ghost: 0,
        gains: gains.as_ptr(),
        gain_count: gains.len(),
        cancel: None,
        cancel_user: std::ptr::null_mut(),
        layers: std::ptr::null(),
        layer_count: 0,
    };
    unsafe { check(lensed_render(engine, &view), "render with gains") };
    let dark = sum(&layer(engine, "composite").2);
    let differences: f64 = ["response", "noise", "grain"].iter().map(|n| sum(&layer(engine, n).2)).sum();
    eprintln!("composite with the light layers off {dark:.6}, difference layers {differences:.6}");
    assert!((dark - differences).abs() <= 1e-4 * differences.abs().max(1.0));

    unsafe { lensed_engine_destroy(engine) };
}

extern "C" fn cancel_now(_: *mut std::ffi::c_void) -> i32 {
    1
}

#[test]
fn errors_are_reported_not_raised() {
    unsafe {
        assert_eq!(lensed_scene_set_rig_json(std::ptr::null_mut(), c"{}".as_ptr()), LENSED_INVALID_ARGUMENT);
        assert!(!last_error().is_empty());
        assert_eq!(lensed_abi_check(1, 2, 3, 4), LENSED_INVALID_ARGUMENT);
        assert_eq!(lensed_abi_version(), LENSED_ABI_VERSION);
        assert!(CStr::from_ptr(lensed_version()).to_str().unwrap().starts_with("lensed"));
        let count = lensed_registry_layer_count();
        assert!(count >= 11);
        assert!(lensed_registry_layer_name(count).is_null());
        assert!(lensed_registry_layer_mix(count).is_null());
        let mix = |name: &str| {
            let i = (0..count).find(|&i| CStr::from_ptr(lensed_registry_layer_name(i)).to_str().unwrap() == name).unwrap();
            CStr::from_ptr(lensed_registry_layer_mix(i)).to_str().unwrap().to_string()
        };
        assert_eq!(mix("ghosts"), "light");
        assert_eq!(mix("barrel"), "light");
        assert_eq!(mix("edgeScatter"), "light");
        assert_eq!(mix("grain"), "difference");
        assert_eq!(mix("plate"), "plate");
        assert_eq!(mix("dust"), "mask");
        assert_eq!(lensed_view_row_count(), 15);
        assert_eq!(CStr::from_ptr(lensed_view_row_name(0)).to_str().unwrap(), "lensBlur");
        assert!(lensed_view_row_name(lensed_view_row_count()).is_null());

        let engine = lensed_engine_create(std::ptr::null());
        assert!(!engine.is_null(), "{}", last_error());
        assert_eq!(lensed_scene_set_rig_json(engine, c"{not json".as_ptr()), LENSED_INVALID_ARGUMENT);
        assert!(last_error().contains("JSON"), "{}", last_error());
        assert_eq!(lensed_scene_set_view_rows(engine, c"[1]".as_ptr()), LENSED_INVALID_ARGUMENT);
        assert_eq!(lensed_scene_set_view_rows(engine, c"{\"halation\": true}".as_ptr()), LENSED_OK);
        assert_eq!(lensed_render(engine, std::ptr::null()), LENSED_ERROR);
        assert_eq!(
            lensed_layer_get(engine, c"beauty".as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0),
            LENSED_NO_SCENE
        );
        let bad = LensedEmitter { dir: [0.0; 3], ..Default::default() };
        assert_eq!(lensed_scene_set_emitters(engine, &bad, 1), LENSED_INVALID_ARGUMENT);
        assert_eq!(lensed_scene_set_plate(engine, 4, 4, 2, [0f32; 32].as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), LENSED_INVALID_ARGUMENT);
        assert_eq!(lensed_scene_extract_emitters(engine, 1.0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut()), LENSED_ERROR);

        let rig = CString::new(gate::scene("emitter", &dgauss(), &[], 1, 0).unwrap().rig.to_json()).unwrap();
        assert_eq!(lensed_scene_set_rig_json(engine, rig.as_ptr()), LENSED_OK);
        let view = LensedView {
            exposure: 0.0,
            use_rig_exposure: 1,
            per_ghost: 0,
            gains: std::ptr::null(),
            gain_count: 0,
            cancel: Some(cancel_now),
            cancel_user: std::ptr::null_mut(),
            layers: std::ptr::null(),
            layer_count: 0,
        };
        assert_eq!(lensed_render(engine, &view), LENSED_CANCELLED);
        // A render cancelled part way returns cancelled, and the engine destroyed straight after leaves the other engines of the process drawing.
        static CANCEL_ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        extern "C" fn cancel_once(_: *mut std::ffi::c_void) -> i32 {
            i32::from(CANCEL_ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1)
        }
        let once = LensedView { cancel: Some(cancel_once), ..view };
        assert_eq!(lensed_render(engine, &once), LENSED_CANCELLED);
        lensed_engine_destroy(engine);
    }
}

#[test]
fn plate_extraction_round_trip() {
    // The window plate of the gate scene: extraction through the ABI finds the emitters lensed-core finds.
    let input = gate::scene("plate", &dgauss(), &[], 512, 3).unwrap();
    let plate = input.plate.as_ref().unwrap();
    let rig = CString::new(input.rig.to_json()).unwrap();
    unsafe {
        let engine = lensed_engine_create(std::ptr::null());
        assert!(!engine.is_null(), "{}", last_error());
        check(lensed_scene_set_rig_json(engine, rig.as_ptr()), "rig");
        check(lensed_scene_set_plate(engine, plate.width, plate.height, 3, plate.data.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
        let mut found = vec![LensedEmitter::default(); 1024];
        let mut count = 0usize;
        check(lensed_scene_extract_emitters(engine, -1.0, 0, found.as_mut_ptr(), found.len(), &mut count), "extract");
        assert_eq!(count, input.emitters.len());
        for (a, b) in found.iter().zip(&input.emitters) {
            assert_eq!(a.dir, b.dir);
            assert_eq!(a.radiance, b.radiance);
        }
        check(lensed_scene_set_frame(engine, input.frame), "frame");
        check(lensed_render(engine, std::ptr::null()), "render");
        let got = sum(&layer(engine, "beauty").2);
        let reference = engine_beauty(lensed_pack::pack_scene(&input).unwrap());
        eprintln!("plate scene beauty {got:.6}, reference {reference:.6}");
        assert!(rel(got, reference) <= TOLERANCE);
        // The plate layer comes back as the plate stretched over the sensor.
        let p = sum(&layer(engine, "plate").2);
        assert!(p > 0.0);
        lensed_engine_destroy(engine);
    }
}

// Whether two reads of a layer agree within TOLERANCE: the GPU blends ghosts in no fixed order, so two draws of one scene differ in the last bits.
// Those bits can tip a sensor noise sample to the next quantum, so up to one pixel in 100000 may differ by more; two full reads of one scene show the same.
fn close(a: &[f32], b: &[f32]) -> bool {
    let peak = b.iter().fold(0f32, |m, v| m.max(v.abs())).max(1.0) as f64;
    let outliers = a.iter().zip(b).filter(|(x, y)| ((*x - *y).abs() as f64) > TOLERANCE * peak).count();
    a.len() == b.len() && rel(sum(a), sum(b)) <= TOLERANCE && outliers * 100_000 <= a.len()
}

// Renders the gate's window plate at `frame`, shifted right by `shift` pixels, with the view reading `names` (every layer when empty).
unsafe fn render_plate(engine: *mut LensedEngine, input: &lensed_pack::SceneInput, shift: usize, names: &[&str]) {
    let plate = input.plate.as_ref().unwrap();
    let (w, h) = (plate.width as usize, plate.height as usize);
    let mut data = vec![0f32; w * h * 3];
    for y in 0..h {
        for x in shift..w {
            let (o, i) = ((y * w + x) * 3, (y * w + x - shift) * 3);
            data[o..o + 3].copy_from_slice(&plate.data[i..i + 3]);
        }
    }
    let c: Vec<CString> = names.iter().map(|n| CString::new(*n).unwrap()).collect();
    let ptrs: Vec<*const std::ffi::c_char> = c.iter().map(|n| n.as_ptr()).collect();
    let view = LensedView {
        exposure: 0.0,
        use_rig_exposure: 1,
        per_ghost: 0,
        gains: std::ptr::null(),
        gain_count: 0,
        cancel: None,
        cancel_user: std::ptr::null_mut(),
        layers: ptrs.as_ptr(),
        layer_count: ptrs.len(),
    };
    unsafe {
        check(lensed_scene_set_plate(engine, plate.width, plate.height, 3, data.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
        check(lensed_scene_set_frame(engine, input.frame), "frame");
        check(lensed_scene_extract_emitters(engine, -1.0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut()), "extract");
        check(lensed_render(engine, &view), "render");
    }
}

#[test]
fn layer_subsets_match_a_full_read() {
    // A view that names its layers reads back the same values for them as a view that reads every layer.
    let input = gate::scene("plate", &dgauss(), &STAGE_FLAGS, 512, 3).unwrap();
    let rig = CString::new(input.rig.to_json()).unwrap();
    unsafe {
        let engine = lensed_engine_create(std::ptr::null());
        assert!(!engine.is_null(), "{}", last_error());
        check(lensed_scene_set_rig_json(engine, rig.as_ptr()), "rig");
        render_plate(engine, &input, 0, &[]);
        let full: Vec<(String, Vec<f32>)> = layer_names(engine).into_iter().map(|n| (n.clone(), layer(engine, &n).2)).collect();
        for names in [vec!["composite"], vec!["beauty"], vec!["ghosts"], vec!["noise"], vec!["primary", "dust"]] {
            render_plate(engine, &input, 0, &names);
            for name in &names {
                let want = &full.iter().find(|(n, _)| n == name).unwrap().1;
                assert!(close(&layer(engine, name).2, want), "layer {name} of the subset {names:?}");
            }
            if !names.contains(&"beauty") {
                assert_eq!(
                    lensed_layer_get(engine, c"beauty".as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0),
                    LENSED_NOT_FOUND
                );
            }
        }
        let unknown = [c"nope".as_ptr()];
        let view = LensedView {
            exposure: 0.0,
            use_rig_exposure: 1,
            per_ghost: 0,
            gains: std::ptr::null(),
            gain_count: 0,
            cancel: None,
            cancel_user: std::ptr::null_mut(),
            layers: unknown.as_ptr(),
            layer_count: 1,
        };
        assert_eq!(lensed_render(engine, &view), LENSED_INVALID_ARGUMENT);
        lensed_engine_destroy(engine);
    }
}

#[test]
fn incremental_packs_match_a_fresh_engine() {
    // An engine that packed earlier frames reuses their lens tables; its frame matches that of an engine that draws the frame first.
    let input = gate::scene("plate", &dgauss(), &STAGE_FLAGS, 512, 3).unwrap();
    let rig = CString::new(input.rig.to_json()).unwrap();
    unsafe {
        let warm = lensed_engine_create(std::ptr::null());
        let fresh = lensed_engine_create(std::ptr::null());
        assert!(!warm.is_null() && !fresh.is_null(), "{}", last_error());
        check(lensed_scene_set_rig_json(warm, rig.as_ptr()), "rig");
        check(lensed_scene_set_rig_json(fresh, rig.as_ptr()), "rig");
        for shift in [0, 8, 16] {
            render_plate(warm, &input, shift, &["composite"]);
        }
        render_plate(fresh, &input, 16, &["composite"]);
        assert!(close(&layer(warm, "composite").2, &layer(fresh, "composite").2));
        lensed_engine_destroy(warm);
        lensed_engine_destroy(fresh);
    }
}

// Merges a JSON patch into a value, objects key by key and everything else by replacement.
fn merge(target: &mut serde_json::Value, patch: &serde_json::Value) {
    match (target, patch) {
        (serde_json::Value::Object(t), serde_json::Value::Object(p)) => {
            for (k, v) in p {
                merge(t.entry(k.clone()).or_insert(serde_json::Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}

#[test]
fn scene_lights_set_the_emitters_lensed_core_maps() {
    // The every-type case of the lensed-core fixture: the ABI sets the emitters lensed_core::scene_lights maps, and they draw as the same emitters set one by one.
    let cases: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(repo().join("engine/lensed-core/tests/fixtures/scene_lights.json")).unwrap()).unwrap();
    let case = cases.as_array().unwrap().iter().find(|c| c["name"] == "every-type").unwrap();
    let mut raw = gate::scene("emitter", &dgauss(), &[], 1, 0).unwrap().rig.to_value();
    merge(&mut raw, &case["rig"]);
    let rig = lensed_core::Rig::from_value(&raw).unwrap();
    let scene: lensed_core::SceneLights = serde_json::from_value(case["scene"].clone()).unwrap();
    // The engine maps and draws the lights with the rig at the host's sensor size, as lensed_scene_set_sensor_size below sets it (Session::scene_rig).
    let mut sized = rig.clone();
    sized.sensor.cols = 96;
    sized.sensor.rows = 64;
    sized.sensor.height = lensed_core::sensor::frame_sensor_height(&sized, 96.0, 64.0, true);
    let mut want = lensed_core::emitters_from_scene_lights(&scene, &sized).unwrap();
    // The ABI puts the scene camera's center at the lens's entrance pupil.
    lensed_core::sources::from_entrance_pupil(&mut want, &sized).unwrap();
    assert_eq!(want.len(), case["expected"].as_array().unwrap().len());
    // The stages draw each light placed so that its direct image lands on its picture position (lensed_pack::placement), the plate keeping the frame's geometry here.
    let input = lensed_pack::SceneInput {
        rig: sized.clone(),
        emitters: want.clone(),
        plate: None,
        depth_plate: None,
        frame: 0,
        source: serde_json::Value::Null,
        options: Default::default(),
        images: Default::default(),
    };
    assert!(lensed_pack::placement::plate_keeps_geometry(&sized, &input));
    let drawn = lensed_pack::placement::placed_emitters(&mut Default::default(), &sized, &input, &want).unwrap().into_owned();
    assert!(drawn.iter().zip(&want).any(|(p, w)| p.dir != w.dir), "placement moves the lights");
    let rig_json = CString::new(rig.to_json()).unwrap();
    let scene_json = CString::new(case["scene"].to_string()).unwrap();
    unsafe {
        let engine = lensed_engine_create(std::ptr::null());
        assert!(!engine.is_null(), "{}", last_error());
        let mut count = 99usize;
        assert_eq!(lensed_scene_set_scene_lights(engine, scene_json.as_ptr(), &mut count), LENSED_ERROR);
        assert!(last_error().contains("no rig"), "{}", last_error());
        assert_eq!(count, 99, "a failed call leaves out_count alone");
        check(lensed_scene_set_rig_json(engine, rig_json.as_ptr()), "rig");
        check(lensed_scene_set_sensor_size(engine, 96, 64), "sensor size");
        assert_eq!(lensed_scene_set_scene_lights(engine, c"{not json".as_ptr(), &mut count), LENSED_INVALID_ARGUMENT);
        assert!(last_error().contains("scene lights"), "{}", last_error());
        assert_eq!(lensed_scene_set_scene_lights(engine, std::ptr::null(), &mut count), LENSED_INVALID_ARGUMENT);
        assert!(last_error().contains("scene_lights_json is null"), "{}", last_error());
        assert_eq!(lensed_scene_set_scene_lights(engine, c"{\"camera\": null, \"lights\": []}".as_ptr(), &mut count), LENSED_INVALID_ARGUMENT);
        assert!(last_error().contains("no camera"), "{}", last_error());

        check(lensed_scene_set_scene_lights(engine, scene_json.as_ptr(), &mut count), "scene lights");
        assert_eq!(count, want.len());
        assert!(last_error().is_empty(), "a success clears the last error");
        check(lensed_scene_set_scene_lights(engine, scene_json.as_ptr(), std::ptr::null_mut()), "scene lights without out_count");
        check(lensed_render(engine, std::ptr::null()), "render from scene lights");
        let (_, _, from_lights) = layer(engine, "ghosts");
        let (_, _, lights_primary) = layer(engine, "primary");

        // The same emitters, placed, set directly carry no light path, so they are not placed again and also draw their disks into the primary layer; scene lights are sources only.
        let list: Vec<LensedEmitter> = drawn
            .iter()
            .map(|e| LensedEmitter { dir: e.dir, distance_mm: e.distance_mm.unwrap(), radiance: e.radiance, angular_radius: e.angular_radius })
            .collect();
        check(lensed_scene_set_emitters(engine, list.as_ptr(), list.len()), "emitters");
        check(lensed_render(engine, std::ptr::null()), "render from emitters");
        let (_, _, from_emitters) = layer(engine, "ghosts");
        let (_, _, emitters_primary) = layer(engine, "primary");
        assert!(sum(&from_emitters) > 0.0);
        assert!(close(&from_lights, &from_emitters), "ghosts {} from scene lights, {} from the same emitters", sum(&from_lights), sum(&from_emitters));
        assert!(
            sum(&lights_primary) == 0.0 && sum(&emitters_primary) > 0.0,
            "primary {} from scene lights, {} from the same emitters",
            sum(&lights_primary),
            sum(&emitters_primary)
        );

        // Disabling every light through the rig's selection leaves no emitters.
        let mut off = raw.clone();
        for path in scene.lights.iter().filter_map(|l| l.path.clone()) {
            off["sources"]["usd"]["lights"][path] = serde_json::json!({ "enabled": false });
        }
        let off_json = CString::new(off.to_string()).unwrap();
        check(lensed_scene_set_rig_json(engine, off_json.as_ptr()), "rig with every light off");
        check(lensed_scene_set_scene_lights(engine, scene_json.as_ptr(), &mut count), "scene lights, every light off");
        assert_eq!(count, 0);
        lensed_engine_destroy(engine);
    }
}

// Sums of the ghost, starburst, and glare layers of one render of `rig` with one emitter at frame `frame`.
unsafe fn post_sums(rig: &serde_json::Value, emitter: &LensedEmitter, frame: u32) -> [f64; 3] {
    let engine = lensed_engine_create(std::ptr::null());
    assert!(!engine.is_null(), "lensed_engine_create: {}", last_error());
    let text = CString::new(rig.to_string()).unwrap();
    check(lensed_scene_set_rig_json(engine, text.as_ptr()), "rig");
    check(lensed_scene_set_emitters(engine, emitter, 1), "emitters");
    check(lensed_scene_set_frame(engine, frame), "frame");
    check(lensed_render(engine, std::ptr::null()), "render");
    let out = ["ghosts", "starburst", "glare"].map(|n| sum(&layer(engine, n).2));
    lensed_engine_destroy(engine);
    out
}

// A flickering emitter's ghost, starburst, and glare layers are its steady layers times its flicker gain (lensed_core::flicker), applied once to its radiance in lensed-pack.
#[test]
fn flickering_emitter_scales_its_layers_by_the_gain() {
    let mut rig = dgauss();
    rig["sensor"]["cols"] = serde_json::json!(480);
    rig["sensor"]["rows"] = serde_json::json!(320);
    rig["ghosts"]["minEnergy"] = serde_json::json!(0);
    rig["starburst"]["enabled"] = serde_json::json!(true);
    rig["glare"]["enabled"] = serde_json::json!(true);
    let flicker = serde_json::json!({
        "enabled": true, "fps": 23.976, "shutterAngle": 180, "seed": 5, "variation": 1,
        "mains": { "amount": 0.8, "lineHz": 60 }, "organic": { "amount": 0.5, "speedHz": 1.5 }, "twinkle": { "amount": 0.1, "speedHz": 12 },
    });
    let e = gate::emitter_at(6.0, 3.0, 0.05, 20.0);
    let emitter = LensedEmitter { dir: e.dir, distance_mm: e.distance_mm.unwrap_or(0.0), radiance: e.radiance, angular_radius: e.angular_radius };
    let mut on = rig.clone();
    on["flicker"] = flicker;
    let normalized = lensed_core::Rig::from_value(&on).unwrap();
    // A frame whose gain is far from 1, so the check cannot pass by accident.
    let (frame, g) = (0..200u32)
        .map(|n| (n, lensed_core::flicker::flicker_gain(&normalized, "emitter:0", n as f64)))
        .find(|(_, g)| (g - 1.0).abs() > 0.25)
        .expect("a frame with a gain far from 1");
    let steady = unsafe { post_sums(&rig, &emitter, frame) };
    let flickered = unsafe { post_sums(&on, &emitter, frame) };
    for (k, name) in ["ghosts", "starburst", "glare"].iter().enumerate() {
        assert!(steady[k] > 0.0, "{name}: the steady layer is empty");
        let ratio = flickered[k] / steady[k];
        eprintln!("frame {frame}: gain {g:.6}, {name} ratio {ratio:.6}");
        assert!(rel(ratio, g) <= TOLERANCE, "{name}: ratio {ratio} differs from the gain {g}");
    }
}

// Sums of the ghosts, barrel, glare, and edgeScatter layers and the beauty frame of one render of `rig` with one emitter.
unsafe fn split_sums(rig: &serde_json::Value, emitter: &LensedEmitter) -> [f64; 5] {
    let engine = lensed_engine_create(std::ptr::null());
    assert!(!engine.is_null(), "lensed_engine_create: {}", last_error());
    let text = CString::new(rig.to_string()).unwrap();
    check(lensed_scene_set_rig_json(engine, text.as_ptr()), "rig");
    check(lensed_scene_set_emitters(engine, emitter, 1), "emitters");
    check(lensed_render(engine, std::ptr::null()), "render");
    let names = layer_names(engine);
    let get = |n: &str| if names.iter().any(|x| x == n) { sum(&layer(engine, n).2) } else { 0.0 };
    let out = [get("ghosts"), get("barrel"), get("glare"), get("edgeScatter"), get("beauty")];
    lensed_engine_destroy(engine);
    out
}

// The wall paths draw into the barrel layer at lens.barrel.gain and the rim and wall scatter into the edgeScatter layer at edgeScatter.gain; the ghosts and glare layers keep the rest.
#[test]
fn barrel_and_edge_scatter_draw_into_layers_of_their_own() {
    let mut rig = dgauss();
    rig["sensor"]["cols"] = serde_json::json!(480);
    rig["sensor"]["rows"] = serde_json::json!(320);
    rig["ghosts"]["minEnergy"] = serde_json::json!(0);
    rig["glare"]["enabled"] = serde_json::json!(true);
    rig["lens"]["barrel"] = serde_json::json!({ "enabled": true, "clearanceMm": 0.25 });
    rig["lens"]["edgeFinish"] = serde_json::json!("anodized");
    let e = gate::emitter_at(19.0, 11.0, 0.05, 20.0);
    let emitter = LensedEmitter { dir: e.dir, distance_mm: e.distance_mm.unwrap_or(0.0), radiance: e.radiance, angular_radius: e.angular_radius };
    let on = unsafe { split_sums(&rig, &emitter) };
    let [ghosts, barrel, glare, edge, beauty] = on;
    assert!(ghosts > 0.0 && barrel > 0.0 && glare > 0.0 && edge > 0.0, "every layer draws: {on:?}");

    // Gains of 0 empty the barrel and edgeScatter layers and leave the ghosts and glare layers as they were.
    let mut quiet = rig.clone();
    quiet["lens"]["barrel"]["gain"] = serde_json::json!(0);
    quiet["edgeScatter"] = serde_json::json!({ "gain": 0 });
    let off = unsafe { split_sums(&quiet, &emitter) };
    assert_eq!(off[1], 0.0, "barrel at gain 0");
    assert_eq!(off[3], 0.0, "edgeScatter at gain 0");
    assert!(rel(off[0], ghosts) <= TOLERANCE, "ghosts {} against {ghosts}", off[0]);
    assert!(rel(off[2], glare) <= TOLERANCE, "glare {} against {glare}", off[2]);
    assert!(off[4] < beauty, "the beauty frame loses the two layers");

    // render.ghosts off leaves the wall paths in the barrel layer.
    let mut no_ghosts = rig.clone();
    no_ghosts["render"]["ghosts"] = serde_json::json!(false);
    let walls = unsafe { split_sums(&no_ghosts, &emitter) };
    assert!(rel(walls[1], barrel) <= TOLERANCE, "barrel {} against {barrel} with render.ghosts off", walls[1]);
}

// A scene lights document's camera gives the aperture and focal length a host sizes the sensor from.
#[test]
fn scene_lights_camera_reads_the_camera() {
    unsafe {
        let with =
            CString::new(r#"{"camera":{"cameraToWorld":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"focalLengthMm":32,"horizontalApertureMm":20.955},"lights":[]}"#)
                .unwrap();
        let (mut aperture, mut focal) = (0.0f64, 0.0f64);
        check(lensed_scene_lights_camera(with.as_ptr(), &mut aperture, &mut focal), "camera");
        assert!((aperture - 20.955).abs() < 1e-12 && (focal - 32.0).abs() < 1e-12, "{aperture} {focal}");
        let none = CString::new(r#"{"camera":null,"lights":[]}"#).unwrap();
        assert_eq!(lensed_scene_lights_camera(none.as_ptr(), &mut aperture, &mut focal), LENSED_NOT_FOUND);
    }
}

// The camera sensor width is the aperture over the lens's nominal squeeze without a camera focal length: the aperture itself for a spherical lens, and narrower for an anamorphic one.
// With one, it is the aperture times the rig's across image scale for a source at sources.assumedDistanceMm (lensed_core::sensor::image_scale) over the camera's focal length, the field the camera sees.
#[test]
fn camera_sensor_width_divides_by_the_lens_squeeze() {
    unsafe {
        let engine = lensed_engine_create(std::ptr::null());
        assert!(!engine.is_null(), "{}", last_error());
        let mut width = 0.0f64;
        assert_eq!(lensed_scene_camera_sensor_width(engine, 36.0, 0.0, &mut width), LENSED_ERROR);
        assert!(last_error().contains("no rig"), "{}", last_error());
        let rig = CString::new(dgauss().to_string()).unwrap();
        check(lensed_scene_set_rig_json(engine, rig.as_ptr()), "rig");
        check(lensed_scene_camera_sensor_width(engine, 36.0, 0.0, &mut width), "spherical");
        assert!((width - 36.0).abs() < 1e-12, "spherical width {width}");
        let dg = lensed_core::Rig::from_value(&dgauss()).unwrap();
        let scale_x = lensed_core::sensor::image_scale(&dg, Some(dg.sources.assumed_distance_mm)).unwrap()[0].abs();
        check(lensed_scene_camera_sensor_width(engine, 36.0, 32.0, &mut width), "spherical with a focal length");
        assert!((width - 36.0 * scale_x / 32.0).abs() < 1e-9, "spherical width {width} for a 32 mm camera, scale {scale_x}");
        // camera.fit "physical" ignores the camera's focal length: the aperture over the squeeze.
        let physical = CString::new(r#"{"camera":{"fit":"physical"}}"#).unwrap();
        check(lensed_scene_patch_rig(engine, physical.as_ptr()), "physical fit");
        check(lensed_scene_camera_sensor_width(engine, 36.0, 32.0, &mut width), "physical with a focal length");
        assert!((width - 36.0).abs() < 1e-12, "physical width {width} for a 32 mm camera");
        let fit_camera = CString::new(r#"{"camera":{"fit":"camera"}}"#).unwrap();
        check(lensed_scene_patch_rig(engine, fit_camera.as_ptr()), "camera fit");
        check(lensed_scene_camera_sensor_width(engine, 36.0, 32.0, &mut width), "fit with a focal length");
        assert!((width - 36.0 * scale_x / 32.0).abs() < 1e-9, "fit width {width}");
        assert_eq!(lensed_scene_camera_sensor_width(engine, 0.0, 0.0, &mut width), LENSED_INVALID_ARGUMENT);
        assert_eq!(lensed_scene_camera_sensor_width(engine, 36.0, 0.0, std::ptr::null_mut()), LENSED_INVALID_ARGUMENT);
        let sirui: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(repo().join("lenses/sirui-2019.35mm.json")).unwrap()).unwrap();
        let rig = lensed_core::Rig::from_value(&sirui).unwrap();
        let text = CString::new(rig.to_json()).unwrap();
        check(lensed_scene_set_rig_json(engine, text.as_ptr()), "anamorphic rig");
        check(lensed_scene_camera_sensor_width(engine, 36.0, 0.0, &mut width), "anamorphic");
        let squeeze = lensed_core::sensor::nominal_squeeze(&rig.lens);
        assert!(squeeze > 1.2 && (width - 36.0 / squeeze).abs() < 1e-12, "anamorphic width {width}, squeeze {squeeze}");
        lensed_engine_destroy(engine);
    }
}

// A black plate of 96 by 64 pixels with a disc of value 200 and radius 2 pixels at column x, row 30, rows top first.
fn disc_plate(x: f64) -> Vec<f32> {
    let (w, h) = (96usize, 64usize);
    let mut data = vec![0f32; w * h * 3];
    for row in 0..h {
        for col in 0..w {
            let (dx, dy) = (col as f64 + 0.5 - x, row as f64 + 0.5 - 30.0);
            if dx * dx + dy * dy <= 4.0 {
                data[(row * w + col) * 3..(row * w + col) * 3 + 3].fill(200.0);
            }
        }
    }
    data
}

// The tracked sources of frame f, tracked from the frames the engine is missing before it, as the OpenFX plugin renders a frame (docs/PLUGINS.md, Tracking).
unsafe fn tracked_frame(engine: *mut LensedEngine, f: u32) -> Vec<LensedTrackedSource> {
    let mut latest = 0i64;
    check(lensed_scene_track_latest_before(engine, -1.0, f, &mut latest), "latest before");
    let start = if latest >= 0 { latest as u32 + 1 } else { 1 };
    for t in start..=f {
        let plate = disc_plate(88.0 + t as f64);
        check(lensed_scene_set_plate(engine, 96, 64, 3, plate.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
        check(lensed_scene_set_frame(engine, t), "frame");
        check(lensed_scene_extract_emitters(engine, -1.0, 1, std::ptr::null_mut(), 0, std::ptr::null_mut()), "extract");
    }
    let mut n = 0usize;
    check(lensed_scene_tracked_sources(engine, std::mem::size_of::<LensedTrackedSource>(), std::ptr::null_mut(), 0, &mut n), "tracked count");
    let mut out = vec![LensedTrackedSource::default(); n];
    check(lensed_scene_tracked_sources(engine, std::mem::size_of::<LensedTrackedSource>(), out.as_mut_ptr(), n, &mut n), "tracked");
    out
}

#[test]
fn tracking_gives_each_frame_the_same_sources_in_any_render_order() {
    // A disc moving right one pixel per frame leaves the plate after frame 9 and is carried, dimming after 2 carried frames and dropped after 6.
    let mut rig = dgauss();
    merge(&mut rig, &serde_json::json!({ "sources": { "threshold": 100, "track": { "maxCarryFrames": 6, "fadeStartFrames": 2 } } }));
    let rig = CString::new(rig.to_string()).unwrap();
    unsafe {
        let make = || {
            let e = lensed_engine_create(std::ptr::null());
            assert!(!e.is_null(), "{}", last_error());
            check(lensed_scene_set_rig_json(e, rig.as_ptr()), "rig");
            check(lensed_scene_set_sensor_size(e, 96, 64), "sensor size");
            e
        };
        let in_order = make();
        let frames: Vec<Vec<LensedTrackedSource>> = (1..=18).map(|f| tracked_frame(in_order, f)).collect();
        let carried: Vec<&LensedTrackedSource> = frames.iter().flatten().filter(|t| t.carried != 0).collect();
        assert!(carried.iter().any(|t| t.x > 96.0), "a carried source off the plate");
        assert!(carried.iter().any(|t| t.fade < 1.0 && t.fade > 0.0), "a fading carried source");
        assert!(carried.iter().all(|t| t.carried_frames <= 6.0));
        assert!(frames[17].is_empty(), "the source is dropped after maxCarryFrames");
        let shuffled = make();
        for f in [12u32, 12, 5, 18, 9, 13, 1] {
            assert_eq!(tracked_frame(shuffled, f), frames[f as usize - 1], "frame {f}");
        }
        // A frame tracked again on another plate drops the frames after it.
        let other = disc_plate(40.0);
        check(lensed_scene_set_plate(shuffled, 96, 64, 3, other.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
        check(lensed_scene_set_frame(shuffled, 5), "frame");
        check(lensed_scene_extract_emitters(shuffled, -1.0, 1, std::ptr::null_mut(), 0, std::ptr::null_mut()), "extract");
        let mut latest = 0i64;
        check(lensed_scene_track_latest_before(shuffled, -1.0, 18, &mut latest), "latest before");
        assert_eq!(latest, 5);
        check(lensed_scene_track_clear(shuffled), "clear");
        check(lensed_scene_track_latest_before(shuffled, -1.0, 18, &mut latest), "latest before");
        assert_eq!(latest, -1);
        lensed_engine_destroy(in_order);
        lensed_engine_destroy(shuffled);
    }
}

#[test]
fn an_engine_kept_across_plates_extracts_and_draws_what_a_new_engine_does() {
    // One engine takes a sequence of plates, some repeating the last values, and after each its sources and plate layer match those of a new engine given only that plate.
    let mut rig = dgauss();
    merge(&mut rig, &serde_json::json!({ "sources": { "threshold": 100 } }));
    let rig = CString::new(rig.to_string()).unwrap();
    let make = || unsafe {
        let e = lensed_engine_create(std::ptr::null());
        assert!(!e.is_null(), "{}", last_error());
        check(lensed_scene_set_rig_json(e, rig.as_ptr()), "rig");
        check(lensed_scene_set_sensor_size(e, 96, 64), "sensor size");
        e
    };
    // Sets the plate in a color space, extracts at a threshold, renders, and returns the sources and the plate layer.
    let frame = |e: *mut LensedEngine, plate: &[f32], space: LensedColorspace, threshold: f64| unsafe {
        check(lensed_scene_set_plate(e, 96, 64, 3, plate.as_ptr(), space), "plate");
        let mut found = vec![LensedEmitter::default(); 64];
        let mut count = 0usize;
        check(lensed_scene_extract_emitters(e, threshold, 0, found.as_mut_ptr(), found.len(), &mut count), "extract");
        found.truncate(count);
        check(lensed_render(e, std::ptr::null()), "render");
        (found, layer(e, "plate").2.iter().map(|v| v.to_bits()).collect::<Vec<u32>>())
    };
    let (a, b) = (disc_plate(30.0), disc_plate(37.0));
    let steps: [(&[f32], LensedColorspace, f64); 7] = [
        (&a, LENSED_COLORSPACE_LINEAR_REC709, -1.0),
        (&a, LENSED_COLORSPACE_LINEAR_REC709, -1.0),
        (&b, LENSED_COLORSPACE_LINEAR_REC709, -1.0),
        (&a, LENSED_COLORSPACE_LINEAR_REC709, -1.0),
        (&a, LENSED_COLORSPACE_LINEAR_REC709, 150.0),
        (&a, LENSED_COLORSPACE_ACESCG, -1.0),
        (&a, LENSED_COLORSPACE_LINEAR_REC709, -1.0),
    ];
    let kept = make();
    for (i, (plate, space, threshold)) in steps.into_iter().enumerate() {
        let got = frame(kept, plate, space, threshold);
        let fresh = make();
        let want = frame(fresh, plate, space, threshold);
        unsafe { lensed_engine_destroy(fresh) };
        assert!(!want.0.is_empty(), "step {i} finds the disc");
        assert_eq!(got, want, "step {i}");
    }
    unsafe { lensed_engine_destroy(kept) };
}

// The tracked sources of frame f of a disc entering from the right, tracked both ways over frames 1 to `last` from the frames the engine is missing, as the OpenFX plugin renders a frame with Backward.
unsafe fn tracked_frame_both_ways(engine: *mut LensedEngine, f: u32, last: u32) -> Vec<LensedTrackedSource> {
    let set = |t: u32| {
        let plate = disc_plate(100.0 - t as f64);
        check(lensed_scene_set_plate(engine, 96, 64, 3, plate.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
        check(lensed_scene_set_frame(engine, t), "frame");
    };
    let mut latest = 0i64;
    check(lensed_scene_track_latest_before(engine, -1.0, f, &mut latest), "latest before");
    for t in (if latest >= 0 { latest as u32 + 1 } else { 1 })..f {
        set(t);
        check(lensed_scene_extract_emitters(engine, -1.0, 1, std::ptr::null_mut(), 0, std::ptr::null_mut()), "extract");
    }
    let mut earliest = 0i64;
    check(lensed_scene_track_backward_earliest_after(engine, -1.0, f, last, &mut earliest), "earliest after");
    let top = if earliest >= 0 { earliest as u32 - 1 } else { last };
    for t in (f + 1..=top).rev() {
        set(t);
        check(lensed_scene_track_backward(engine, -1.0, last), "backward");
    }
    set(f);
    check(lensed_scene_track_backward(engine, -1.0, last), "backward");
    check(lensed_scene_extract_emitters(engine, -1.0, 1, std::ptr::null_mut(), 0, std::ptr::null_mut()), "extract");
    let mut n = 0usize;
    check(lensed_scene_tracked_sources(engine, std::mem::size_of::<LensedTrackedSource>(), std::ptr::null_mut(), 0, &mut n), "tracked count");
    let mut out = vec![LensedTrackedSource::default(); n];
    check(lensed_scene_tracked_sources(engine, std::mem::size_of::<LensedTrackedSource>(), out.as_mut_ptr(), n, &mut n), "tracked");
    out
}

#[test]
fn backward_tracking_carries_an_entering_source_back_in_any_render_order() {
    // A disc entering through the right edge, moving left one pixel per frame: seen from frame 7, carried back before it.
    let mut rig = dgauss();
    merge(&mut rig, &serde_json::json!({ "sources": { "threshold": 100, "track": { "backward": true } } }));
    let with_backward = CString::new(rig.to_string()).unwrap();
    merge(&mut rig, &serde_json::json!({ "sources": { "track": { "backward": false } } }));
    let without = CString::new(rig.to_string()).unwrap();
    unsafe {
        let make = |rig: &CString| {
            let e = lensed_engine_create(std::ptr::null());
            assert!(!e.is_null(), "{}", last_error());
            check(lensed_scene_set_rig_json(e, rig.as_ptr()), "rig");
            check(lensed_scene_set_sensor_size(e, 96, 64), "sensor size");
            e
        };
        let last = 20;
        let in_order = make(&with_backward);
        let frames: Vec<Vec<LensedTrackedSource>> = (1..=last).map(|f| tracked_frame_both_ways(in_order, f, last)).collect();
        let back: Vec<usize> = frames.iter().map(|l| l.iter().filter(|t| t.backward != 0).count()).collect();
        assert!(back[0] == 1 && back[last as usize - 1] == 0, "carried back at the first frame only before entry: {back:?}");
        assert!(frames[0].iter().all(|t| t.backward == 0 || (t.carried != 0 && t.x > 96.0)), "a backward carried source is off the plate to the right");
        let shuffled = make(&with_backward);
        for f in [14u32, 2, 20, 1, 9] {
            assert_eq!(tracked_frame_both_ways(shuffled, f, last), frames[f as usize - 1], "frame {f}");
        }
        let forward_only = make(&without);
        assert!(tracked_frame_both_ways(forward_only, 1, last).iter().all(|t| t.backward == 0));
        for e in [in_order, shuffled, forward_only] {
            lensed_engine_destroy(e);
        }
    }
}

#[test]
fn rig_overrides_sit_on_the_rig_and_under_the_patch() {
    // A starburst gain override changes the render, the host patch wins over it, and an override the rig cannot read is refused and leaves the ones before.
    let rig = CString::new(dgauss().to_string()).unwrap();
    let emitter = LensedEmitter { dir: [0.05, 0.03, -0.998], distance_mm: f64::INFINITY, radiance: [500.0, 500.0, 500.0], angular_radius: 0.001 };
    unsafe {
        let e = lensed_engine_create(std::ptr::null());
        assert!(!e.is_null(), "{}", last_error());
        check(lensed_scene_set_rig_json(e, rig.as_ptr()), "rig");
        check(lensed_scene_set_emitters(e, &emitter, 1), "emitters");
        let starburst = |e| {
            check(lensed_render(e, std::ptr::null()), "render");
            sum(&layer(e, "starburst").2)
        };
        let base = starburst(e);
        let set = |text: &str| {
            let c = CString::new(text).unwrap();
            lensed_scene_set_rig_overrides(e, c.as_ptr())
        };
        check(set(r#"{"starburst":{"gain":0.4}}"#), "overrides");
        let raised = starburst(e);
        assert!(rel(raised, 4.0 * base) < 1e-3, "starburst {raised} against 4 x {base}");
        let patch = CString::new(r#"{"starburst":{"gain":0.2}}"#).unwrap();
        check(lensed_scene_patch_rig(e, patch.as_ptr()), "patch");
        assert!(rel(starburst(e), 2.0 * base) < 1e-3, "the patch wins over the overrides");
        check(lensed_scene_patch_rig(e, CString::new("null").unwrap().as_ptr()), "patch off");
        assert_ne!(set(r#"{"starburst":{"gain":"bright"}}"#), LENSED_OK);
        assert!(rel(starburst(e), 4.0 * base) < 1e-3, "the overrides before an invalid one stay");
        check(set("null"), "overrides off");
        assert!(rel(starburst(e), base) < 1e-3);
        lensed_engine_destroy(e);
    }
}

// `count` emitters at field slopes up to about 0.3 along a spiral, every third one extended (an angular radius of 0.01 rad).
fn spiral_emitters(count: usize) -> Vec<LensedEmitter> {
    (0..count)
        .map(|i| {
            let (a, r) = (i as f64 * 2.4, 0.05 + 0.25 * i as f64 / count.max(1) as f64);
            let d = [r * a.cos(), r * a.sin(), -1.0];
            let n = (d[0] * d[0] + d[1] * d[1] + 1.0).sqrt();
            LensedEmitter {
                dir: [d[0] / n, d[1] / n, d[2] / n],
                distance_mm: 0.0,
                radiance: [40.0, 30.0, 20.0],
                angular_radius: if i % 3 == 2 { 0.01 } else { 0.0 },
            }
        })
        .collect()
}

#[test]
fn an_engine_kept_across_scene_shapes_draws_what_a_new_engine_does() {
    // One engine draws a sequence whose source count, rig, size, and plate change between frames, and every layer of every frame matches that of a new engine given only that frame.
    // The plate repeats (steps 1 and 7), goes away (steps 2 and 8), comes back, and changes size (steps 4 and 6).
    // The thresholds per layer are relative RMS 1e-4 and largest difference over the peak 1e-3, ten times those of the perf harness gate, since two new engines differ by up to about 1.3e-5 relative RMS on these small layers (the order of additive blending).
    let read = |name: &str| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(repo().join(name)).unwrap()).unwrap().to_string();
    let rigs = [CString::new(read("lenses/dgauss.50mm.json")).unwrap(), CString::new(read("lenses/cooke-anamorphic-zoom-2013.40mm.json")).unwrap()];
    // (rig, columns, rows, source count, plate gain or 0 for no plate)
    let steps: [(usize, u32, u32, usize, f32); 9] = [
        (0, 320, 180, 2, 1.0),
        (0, 320, 180, 8, 1.0),
        (0, 320, 180, 1, 0.0),
        (1, 320, 180, 2, 2.0),
        (1, 480, 270, 3, 2.0),
        (0, 480, 270, 3, 3.0),
        (0, 320, 180, 2, 1.0),
        (0, 320, 180, 2, 1.0),
        (1, 320, 180, 1, 0.0),
    ];
    // A gradient plate of the frame's size, scaled by `gain`.
    let plate = |cols: u32, rows: u32, gain: f32| -> Vec<f32> {
        (0..rows * cols)
            .flat_map(|i| {
                let (x, y) = ((i % cols) as f32 / cols as f32, (i / cols) as f32 / rows as f32);
                [gain * 0.2 * x, gain * 0.1 * y, gain * 0.05 * (x + y)]
            })
            .collect()
    };
    let draw = |e: *mut LensedEngine, rig: usize, cols: u32, rows: u32, count: usize, gain: f32| unsafe {
        check(lensed_scene_set_rig_json(e, rigs[rig].as_ptr()), "rig");
        check(lensed_scene_set_sensor_size(e, cols, rows), "sensor size");
        if gain > 0.0 {
            let p = plate(cols, rows, gain);
            check(lensed_scene_set_plate(e, cols, rows, 3, p.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
        } else {
            check(lensed_scene_set_plate(e, 0, 0, 3, std::ptr::null(), LENSED_COLORSPACE_LINEAR_REC709), "no plate");
        }
        let emitters = spiral_emitters(count);
        check(lensed_scene_set_emitters(e, emitters.as_ptr(), emitters.len()), "emitters");
        check(lensed_render(e, std::ptr::null()), "render");
        layer_names(e).into_iter().map(|n| (n.clone(), layer(e, &n).2)).collect::<Vec<(String, Vec<f32>)>>()
    };
    let new_draw = |rig: usize, cols: u32, rows: u32, count: usize, gain: f32| {
        let e = unsafe { lensed_engine_create(std::ptr::null()) };
        assert!(!e.is_null(), "{}", last_error());
        let layers = draw(e, rig, cols, rows, count, gain);
        unsafe { lensed_engine_destroy(e) };
        layers
    };
    // Relative RMS and largest difference over the peak of each layer of `a` against `b`, with the finite values of both in the same places.
    let differ = |i: usize, a: &[(String, Vec<f32>)], b: &[(String, Vec<f32>)]| -> Vec<(String, f64, f64)> {
        assert_eq!(a.iter().map(|l| &l.0).collect::<Vec<_>>(), b.iter().map(|l| &l.0).collect::<Vec<_>>(), "step {i} layer names");
        a.iter()
            .zip(b)
            .map(|((name, a), (_, b))| {
                assert_eq!(a.len(), b.len(), "step {i} {name} size");
                assert!(a.iter().zip(b).all(|(x, y)| x.is_finite() == y.is_finite()), "step {i} {name} finite values");
                let (mut d2, mut r2, mut peak, mut most) = (0f64, 0f64, 0f64, 0f64);
                for (x, y) in a.iter().zip(b).filter(|(_, y)| y.is_finite()) {
                    let d = (*x as f64 - *y as f64).abs();
                    d2 += d * d;
                    r2 += (*y as f64) * (*y as f64);
                    peak = peak.max((*y as f64).abs());
                    most = most.max(d);
                }
                let relative = if r2 > 0.0 {
                    (d2 / r2).sqrt()
                } else if d2 > 0.0 {
                    f64::INFINITY
                } else {
                    0.0
                };
                let over_peak = if peak > 0.0 {
                    most / peak
                } else if most > 0.0 {
                    f64::INFINITY
                } else {
                    0.0
                };
                (name.clone(), relative, over_peak)
            })
            .collect()
    };
    let kept = unsafe { lensed_engine_create(std::ptr::null()) };
    assert!(!kept.is_null(), "{}", last_error());
    let mut worst = [0f64; 4];
    for (i, &(rig, cols, rows, count, gain)) in steps.iter().enumerate() {
        let got = draw(kept, rig, cols, rows, count, gain);
        let want = new_draw(rig, cols, rows, count, gain);
        let again = new_draw(rig, cols, rows, count, gain);
        assert_eq!(got.iter().any(|l| l.0 == "plate"), gain > 0.0, "step {i} plate layer");
        for (name, relative, over_peak) in differ(i, &got, &want) {
            assert!(relative <= 1e-4 && over_peak <= 1e-3, "step {i} {name}: relative RMS {relative:e}, max over peak {over_peak:e}");
            worst[0] = worst[0].max(relative);
            worst[1] = worst[1].max(over_peak);
        }
        for (_, relative, over_peak) in differ(i, &again, &want) {
            worst[2] = worst[2].max(relative);
            worst[3] = worst[3].max(over_peak);
        }
    }
    eprintln!("kept engine against a new engine: largest relative RMS {:e}, largest max over peak {:e}", worst[0], worst[1]);
    eprintln!("new engine against a new engine: largest relative RMS {:e}, largest max over peak {:e}", worst[2], worst[3]);
    unsafe { lensed_engine_destroy(kept) };
}

#[test]
fn depth_layers_render_through_the_depth_of_field_stage() {
    // A gray layer at the focus distance comes back as the plate layer at its own level at the frame center, and a clear goes back to the plate.
    // Draft mode's kernels are interpolated between field nodes, so at this small frame the nodes are 16 pixels apart, as in tests/dof_parity.rs of lensed-gpu.
    let (w, h) = (96u32, 54u32);
    let mut raw = dgauss();
    raw["sensor"]["cols"] = serde_json::json!(w);
    raw["sensor"]["rows"] = serde_json::json!(h);
    raw["sensor"]["focusDistanceMm"] = serde_json::json!(2000.0);
    raw["sensor"]["height"] = serde_json::json!(36.0 * h as f64 / w as f64);
    raw["render"]["wavelengths"] = serde_json::json!(3);
    raw["depthOfField"] = serde_json::json!({ "enabled": true, "mode": "draft", "nodePx": 16, "pupilSamples": 32});
    let rig = CString::new(lensed_core::Rig::from_value(&raw).unwrap().to_json()).unwrap();
    let n = (w * h) as usize;
    let rgba: Vec<f32> = (0..n).flat_map(|_| [0.5f32, 0.5, 0.5, 1.0]).collect();
    let depth = vec![2000.0f32; n];
    let plate = vec![0.1f32; n * 3];
    unsafe {
        let engine = lensed_engine_create(std::ptr::null());
        assert!(!engine.is_null(), "{}", last_error());
        check(lensed_scene_set_rig_json(engine, rig.as_ptr()), "rig");
        check(lensed_scene_set_plate(engine, w, h, 3, plate.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "plate");
        assert_ne!(lensed_scene_set_depth_plate(engine, w, h, 4, rgba.as_ptr(), depth.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), LENSED_OK, "4 layers are refused");
        check(lensed_scene_set_depth_plate(engine, w, h, 1, rgba.as_ptr(), depth.as_ptr(), LENSED_COLORSPACE_LINEAR_REC709), "depth plate");
        check(lensed_render(engine, std::ptr::null()), "render");
        let (lw, lh, p) = layer(engine, "plate");
        assert_eq!((lw, lh), (w, h));
        let mut center = 0.0;
        let mut count = 0;
        for y in h / 2 - 2..h / 2 + 2 {
            for x in w / 2 - 2..w / 2 + 2 {
                center += p[((y * w + x) * 3) as usize] as f64;
                count += 1;
            }
        }
        let level = center / count as f64;
        eprintln!("depth layer at focus: plate layer level {level:.4} at the center");
        assert!((level - 0.5).abs() < 0.03, "level {level}");
        check(lensed_scene_set_depth_plate(engine, 0, 0, 0, std::ptr::null(), std::ptr::null(), LENSED_COLORSPACE_LINEAR_REC709), "clear");
        check(lensed_render(engine, std::ptr::null()), "render without the layers");
        let p = layer(engine, "plate").2;
        let mid = p[(((h / 2) * w + w / 2) * 3) as usize];
        assert!((mid - 0.1).abs() < 0.01, "the plate again: {mid}");
        lensed_engine_destroy(engine);
    }
}
