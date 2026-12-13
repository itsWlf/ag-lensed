// pack_incremental against pack_scene: after each edit of a sequence of rig, iris, emitter, and plate edits, the scene packed with the cache kept from the steps before is bit identical to the scene packed from nothing.
// The scenes are the gate scenes of the Double Gauss with every artifact section on: several emitters on a spiral, and the window plate with its extracted emitters.

mod common;

use common::*;
use lensed_pack::gate::{self, STAGE_FLAGS};
use lensed_pack::{pack_incremental, pack_scene, PackCache, SceneInput};

// One edit of the sequence: a label and the change it makes to the scene.
type Edit = (&'static str, fn(&mut SceneInput));

// Packs the scene both ways and compares the JSON of the two packed scenes, whose tables are base64 of their bytes.
fn check(cache: &mut PackCache, input: &SceneInput, label: &str) {
    let full = serde_json::to_string(&pack_scene(input).expect("full pack")).unwrap();
    let incremental = serde_json::to_string(&pack_incremental(cache, input).expect("incremental pack")).unwrap();
    assert!(full == incremental, "{label}: the incremental pack differs from the full pack");
}

fn run(mut input: SceneInput, edits: &[Edit]) {
    let mut cache = PackCache::default();
    check(&mut cache, &input, "first pack");
    for (label, edit) in edits {
        edit(&mut input);
        input.rig = input.rig.normalize().expect("normalized rig");
        check(&mut cache, &input, label);
    }
}

fn move_emitter(input: &mut SceneInput, k: usize, x_deg: f64, y_deg: f64) {
    let r = input.emitters[k].angular_radius.to_degrees();
    input.emitters[k] = gate::emitter_at(x_deg, y_deg, r, input.emitters[k].radiance[0]);
}

#[test]
fn incremental_matches_full_with_emitters() {
    let input = gate::scene("many", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    let edits: &[Edit] = &[
        ("same scene", |_| {}),
        ("emitter drag", |s| move_emitter(s, 2, 5.0, 3.0)),
        ("emitter drag again", |s| move_emitter(s, 2, 5.5, 2.5)),
        ("another emitter", |s| move_emitter(s, 0, -3.0, 1.0)),
        ("emitter added", |s| s.emitters.push(gate::emitter_at(9.0, -2.0, 0.3, 4.0))),
        ("emitter removed", |s| {
            s.emitters.remove(1);
        }),
        ("exposure", |s| s.rig.render.exposure = 2.0),
        ("ghosts off", |s| s.rig.render.ghosts = false),
        ("ghosts on", |s| s.rig.render.ghosts = true),
        ("primary off", |s| s.rig.render.primary = false),
        ("primary on", |s| s.rig.render.primary = true),
        ("ghost scale, as draft quality sets it", |s| s.rig.render.ghost_scale = 0.125),
        ("emitter drag in draft", |s| move_emitter(s, 2, 4.0, 3.0)),
        ("ghost scale back", |s| s.rig.render.ghost_scale = 0.25),
        ("flare output 1/4", |s| s.rig.render.flare_output = 0.25),
        ("emitter drag at flare output 1/4", |s| move_emitter(s, 2, 4.5, 2.0)),
        ("plate effects output 1/2", |s| s.rig.render.plate_effects_output = 0.5),
        ("flare output 1/8", |s| s.rig.render.flare_output = 0.125),
        ("flare output and plate effects output back", |s| {
            s.rig.render.flare_output = 1.0;
            s.rig.render.plate_effects_output = 1.0;
        }),
        ("glare gain and veil", |s| {
            s.rig.glare.gain = 3.0;
            s.rig.glare.veil = 0.2;
        }),
        ("iris f-number", |s| s.rig.iris.f_number = 4.0),
        ("iris blades", |s| s.rig.iris.blades = 6),
        ("iris rotation", |s| s.rig.iris.rotation = 15.0),
        ("starburst falloff", |s| s.rig.starburst.falloff = 1.0),
        ("starburst gain", |s| s.rig.starburst.gain = 2.0),
        ("lens blur mix", |s| s.rig.lens_blur.mix = 0.5),
        ("lens blur edge", |s| s.rig.lens_blur.edge = "black".into()),
        ("contamination off", |s| s.rig.contamination.front.dust.enabled = false),
        ("ghost override gain", |s| {
            let id = lensed_core::enumerate_ghosts(&s.rig.lens, s.rig.ghosts.max_reflections)[3].id.clone();
            s.rig.ghosts.overrides.entry(id).or_insert_with(|| serde_json::from_value(serde_json::json!({})).unwrap()).gain = Some(0.5);
        }),
        ("min energy", |s| s.rig.ghosts.min_energy = 1e-3),
        ("wavelengths", |s| s.rig.render.wavelengths = 3),
        ("grid size", |s| s.rig.ghosts.grid_size = 16),
        ("sensor resolution", |s| {
            s.rig.sensor.cols = 960;
            s.rig.sensor.rows = 640;
        }),
        ("frame", |s| s.frame = 4),
        ("emitter drag after rig edits", |s| move_emitter(s, 3, 1.0, 1.0)),
        ("assumed distance", |s| s.rig.sources.assumed_distance_mm = 600.0),
        ("emitter drag at the assumed distance", |s| move_emitter(s, 3, 1.5, 0.5)),
        ("assumed distance back", |s| s.rig.sources.assumed_distance_mm = 1e9),
    ];
    run(input, edits);
}

#[test]
fn incremental_matches_full_with_a_plate() {
    let input = gate::scene("plate", &dgauss(), &STAGE_FLAGS, 512, 3).expect("gate scene");
    let edits: &[Edit] = &[
        ("same scene", |_| {}),
        ("plate value", |s| {
            let p = s.plate.as_mut().unwrap();
            let n = p.data.len();
            p.data[n / 2] += 1.0;
        }),
        ("relensed", |s| s.rig.render.primary_source = "relensed".into()),
        ("emitters source", |s| s.rig.render.primary_source = "emitters".into()),
        ("threshold", |s| s.rig.sources.threshold = 2.0),
        ("assumed distance", |s| s.rig.sources.assumed_distance_mm = 600.0),
        ("depth of field on without depth layers", |s| s.rig.depth_of_field.enabled = true),
        ("use depth off", |s| s.rig.depth_of_field.use_depth = false),
        ("plate value without depth", |s| {
            let p = s.plate.as_mut().unwrap();
            p.data[7] += 1.0;
        }),
        ("flat depth", |s| s.rig.depth_of_field.flat_depth_mm = 1200.0),
        ("use depth on", |s| s.rig.depth_of_field.use_depth = true),
        ("emitter dropped", |s| {
            s.emitters.pop();
        }),
        ("plate removed", |s| s.plate = None),
    ];
    run(input, edits);
}

// The edge scene with every section on, a depth plate, and the depth of field stage on: the splats, the depth of field section, and the contamination section a pack keeps are those a full pack makes after each edit.
#[test]
fn incremental_matches_full_with_kept_stage_sections() {
    let mut input = gate::scene("edge", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    let depth = lensed_pack::DepthPlateImage { width: 4, height: 2, layers: 1, rgba: vec![0.5; 32], depth_mm: vec![2000.0; 8] };
    input.depth_plate = Some(std::sync::Arc::new(depth));
    input.rig.depth_of_field.enabled = true;
    let edits: &[Edit] = &[
        ("same scene", |_| {}),
        ("grain radius", |s| s.rig.sensor.grain.radius_um = [0.3, 0.25, 0.4]),
        ("bloom gain", |s| s.rig.sensor.bloom.gain = 0.05),
        ("halation gain", |s| s.rig.sensor.halation.gain = 0.02),
        ("sensor dust off", |s| s.rig.sensor.dust.enabled = false),
        ("flare tint", |s| {
            s.rig.render.flare_tint.enabled = true;
            s.rig.render.flare_tint.color = [1.0, 0.8, 0.6];
        }),
        ("exposure", |s| s.rig.render.exposure = 1.5),
        ("edge scatter gain", |s| {
            s.rig.extra.get_mut("edgeScatter").and_then(|v| v.as_object_mut()).unwrap().insert("gain".into(), serde_json::json!(2.5));
        }),
        ("edge scatter splat size", |s| {
            s.rig.extra.get_mut("edgeScatter").and_then(|v| v.as_object_mut()).unwrap().insert("splatPixels".into(), serde_json::json!(3.0));
        }),
        ("starburst size", |s| s.rig.starburst.size = 20.0),
        ("contamination gain", |s| s.rig.contamination.gain = 0.5),
        ("emitter drag", |s| move_emitter(s, 1, -12.0, 8.0)),
        ("focus distance", |s| s.rig.sensor.focus_distance_mm = 2500.0),
        ("depth of field quality", |s| s.rig.depth_of_field.quality = "preview".into()),
        ("depth plate replaced", |s| {
            let depth = lensed_pack::DepthPlateImage { width: 6, height: 2, layers: 1, rgba: vec![0.25; 48], depth_mm: vec![3000.0; 12] };
            s.depth_plate = Some(std::sync::Arc::new(depth));
        }),
        ("wavelengths", |s| s.rig.render.wavelengths = 5),
        ("frame", |s| s.frame = 7),
        ("emitter drag back", |s| move_emitter(s, 1, -16.0, 10.0)),
        ("depth plate with an edge", |s| s.depth_plate = Some(std::sync::Arc::new(edge_plate()))),
        ("depth fill on", |s| s.rig.depth_of_field.fill = true),
        ("focus distance with the fill", |s| s.rig.sensor.focus_distance_mm = 4000.0),
        ("iris f-number with the fill", |s| s.rig.iris.f_number = 4.0),
        ("depth fill off", |s| s.rig.depth_of_field.fill = false),
        ("extend edges off", |s| s.rig.depth_of_field.extend_edges = false),
        ("plate overscan without extended edges", |s| s.rig.depth_of_field.plate_overscan = 0.2),
        ("extend edges on", |s| s.rig.depth_of_field.extend_edges = true),
        ("compensate distortion on", |s| s.rig.depth_of_field.compensate_distortion = true),
        ("focus distance with distortion compensation", |s| s.rig.sensor.focus_distance_mm = 3000.0),
        ("extend edges off with distortion compensation", |s| s.rig.depth_of_field.extend_edges = false),
        ("extend edges on with distortion compensation", |s| s.rig.depth_of_field.extend_edges = true),
        ("use depth off", |s| s.rig.depth_of_field.use_depth = false),
        ("flat depth", |s| s.rig.depth_of_field.flat_depth_mm = 1200.0),
        ("depth fill on without depth", |s| s.rig.depth_of_field.fill = true),
        ("use depth on with the fill", |s| s.rig.depth_of_field.use_depth = true),
        ("compensate distortion off", |s| s.rig.depth_of_field.compensate_distortion = false),
    ];
    run(input, edits);
}

// A one layer depth plate of 48 by 16 pixels: a square 0.1 m away over a wall 10 m away, an edge of several plate pixels of blur for the gate scene's lens on its frame.
fn edge_plate() -> lensed_pack::DepthPlateImage {
    let (w, h) = (48usize, 16usize);
    let mut rgba = vec![0.0f32; 4 * w * h];
    let mut depth_mm = vec![0.0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let near = (16..32).contains(&x) && (4..12).contains(&y);
            let i = y * w + x;
            rgba[4 * i..4 * i + 4].copy_from_slice(&if near { [0.1, 0.1, 0.1, 1.0] } else { [0.4, 0.3, 0.2, 1.0] });
            depth_mm[i] = if near { 100.0 } else { 10000.0 };
        }
    }
    lensed_pack::DepthPlateImage { width: w as u32, height: h as u32, layers: 1, rgba, depth_mm }
}

// depthOfField.fill gives a one layer plate its fill layer, keeps the packed plate over a focus change, makes it again for an iris change, and leaves a plate of two layers as it is.
#[test]
fn the_depth_fill_adds_a_layer_kept_over_a_focus_change() {
    let mut input = gate::scene("edge", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    input.depth_plate = Some(std::sync::Arc::new(edge_plate()));
    input.rig.depth_of_field.enabled = true;
    let mut cache = PackCache::default();
    let off = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert_eq!(off.layers, 1);
    input.rig.depth_of_field.fill = true;
    let on = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert_eq!(on.layers, 2, "the fill adds a layer");
    input.rig.sensor.focus_distance_mm = 3000.0;
    input.rig = input.rig.normalize().unwrap();
    let refocused = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert!(std::sync::Arc::ptr_eq(&on.rgba.0, &refocused.rgba.0), "a focus change keeps the packed plate");
    input.rig.iris.f_number = 4.0;
    input.rig = input.rig.normalize().unwrap();
    let stopped = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert!(!std::sync::Arc::ptr_eq(&on.rgba.0, &stopped.rgba.0), "an iris change makes the fill again");
    let mut two = edge_plate();
    two.layers = 2;
    two.rgba.extend(two.rgba.clone());
    two.depth_mm.extend(two.depth_mm.clone());
    input.depth_plate = Some(std::sync::Arc::new(two));
    let layered = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert_eq!(layered.layers, 2, "a plate of two layers is left as it is");
}

// depthOfField.extendEdges extends the packed plate past its edges by the same pixels on every side, keeps it over a focus change, and is not in the key of the depth of field section, whose plate center moves with the extension.
#[test]
fn extended_edges_are_in_the_key_of_the_packed_plate_only() {
    let mut input = gate::scene("edge", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    input.depth_plate = Some(std::sync::Arc::new(edge_plate()));
    input.rig.depth_of_field.enabled = true;
    input.rig.depth_of_field.extend_edges = false;
    let mut cache = PackCache::default();
    let off = pack_incremental(&mut cache, &input).unwrap();
    let (plate_off, section_off) = (off.depth_plate.unwrap(), off.stages.depth_of_field.unwrap());
    assert_eq!((plate_off.width, plate_off.height), (48, 16));
    let mut on_rig = input.rig.clone();
    on_rig.depth_of_field.extend_edges = true;
    assert_eq!(lensed_pack::incremental::depth_of_field_key(&input.rig), lensed_pack::incremental::depth_of_field_key(&on_rig), "the section's key leaves the field out");
    input.rig = on_rig;
    let on = pack_incremental(&mut cache, &input).unwrap();
    let (plate_on, section_on) = (on.depth_plate.unwrap(), on.stages.depth_of_field.unwrap());
    let e = (plate_on.width - 48) / 2;
    assert!(e > 0, "the plate is extended");
    assert_eq!(plate_on.height, 16 + 2 * e, "the same pixels on every side");
    assert_eq!((section_on.cx - section_off.cx, section_on.cy - section_off.cy), (e as f64, e as f64), "the plate center moves with the extension");
    assert_eq!((section_on.fx, section_on.plate_per_out), (section_off.fx, section_off.plate_per_out), "the plate camera keeps its focal length");
    input.rig.sensor.focus_distance_mm = 3000.0;
    input.rig = input.rig.normalize().unwrap();
    let refocused = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert!(std::sync::Arc::ptr_eq(&plate_on.rgba.0, &refocused.rgba.0), "a focus change keeps the packed plate");
}

// depthOfField.compensateDistortion takes the packed plate through the direction map (stages::depth_of_field::distort_plate), which extends it as extendEdges does, makes it again over a focus change, and is not in the key of the depth of field section.
#[test]
fn distortion_compensation_is_in_the_key_of_the_packed_plate_only() {
    let mut input = gate::scene("edge", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    input.depth_plate = Some(std::sync::Arc::new(edge_plate()));
    input.rig.depth_of_field.enabled = true;
    let mut cache = PackCache::default();
    let off = pack_incremental(&mut cache, &input).unwrap();
    let (plate_off, section_off) = (off.depth_plate.unwrap(), off.stages.depth_of_field.unwrap());
    let mut on_rig = input.rig.clone();
    on_rig.depth_of_field.compensate_distortion = true;
    assert_eq!(lensed_pack::incremental::depth_of_field_key(&input.rig), lensed_pack::incremental::depth_of_field_key(&on_rig), "the section's key leaves the field out");
    input.rig = on_rig;
    let on = pack_incremental(&mut cache, &input).unwrap();
    let (plate_on, section_on) = (on.depth_plate.unwrap(), on.stages.depth_of_field.unwrap());
    assert_eq!(section_on, section_off, "the section is the same");
    assert_eq!((plate_on.width, plate_on.height), (plate_off.width, plate_off.height), "the map extends the plate by the same pixels");
    assert!(plate_on.rgba.0 != plate_off.rgba.0, "the map moves the plate's pixels");
    let again = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert!(std::sync::Arc::ptr_eq(&plate_on.rgba.0, &again.rgba.0), "the same frame keeps the packed plate");
    input.rig.sensor.focus_distance_mm = 3000.0;
    input.rig = input.rig.normalize().unwrap();
    let refocused = pack_incremental(&mut cache, &input).unwrap().depth_plate.unwrap();
    assert!(refocused.rgba.0 != plate_on.rgba.0, "a focus change makes the packed plate again");
}

// depthOfField.useDepth off packs the plate as one layer at depthOfField.flatDepthMm, the composite of its layers nearest first, without the fill; a flatDepthMm edit makes the packed plate again and keeps the section, and with useDepth on a flatDepthMm edit changes nothing.
#[test]
fn use_depth_off_packs_a_flat_plate_keyed_on_the_flat_depth() {
    let mut input = gate::scene("edge", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    let mut two = edge_plate();
    two.layers = 2;
    let back: Vec<f32> = (0..two.rgba.len()).map(|i| if i % 4 == 3 { 1.0 } else { 0.25 }).collect();
    two.rgba.extend(back);
    two.depth_mm.extend(vec![20000.0; two.depth_mm.len()]);
    input.depth_plate = Some(std::sync::Arc::new(two.clone()));
    input.rig.depth_of_field.enabled = true;
    input.rig.depth_of_field.fill = true;
    input.rig.depth_of_field.extend_edges = false;
    let mut cache = PackCache::default();
    let layered = pack_incremental(&mut cache, &input).unwrap();
    assert_eq!(layered.depth_plate.as_ref().unwrap().layers, 2);
    input.rig.depth_of_field.use_depth = false;
    let flat = pack_incremental(&mut cache, &input).unwrap();
    let p = flat.depth_plate.as_ref().unwrap();
    assert_eq!(p.layers, 1, "one flat layer, without the fill");
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let (rgba, inv_z) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
    let n = (two.width * two.height) as usize;
    for i in 0..n {
        let a0 = two.rgba[4 * i + 3];
        for k in 0..4 {
            let want = two.rgba[4 * i + k] + (1.0 - a0) * two.rgba[4 * (n + i) + k];
            assert_eq!(rgba[4 * i + k], want, "pixel {i} channel {k}: the composite nearest first");
        }
        assert_eq!(inv_z[i], 1000.0 / 3000.0, "pixel {i}: the flat depth");
    }
    assert_eq!(flat.stages.depth_of_field, layered.stages.depth_of_field, "useDepth does not change the section");
    input.rig.depth_of_field.flat_depth_mm = 1200.0;
    let moved = pack_incremental(&mut cache, &input).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&p.rgba.0, &moved.depth_plate.as_ref().unwrap().rgba.0), "a flat depth edit makes the plate again");
    assert_eq!(f32s(&moved.depth_plate.as_ref().unwrap().inv_z.0)[0], 1000.0 / 1200.0);
    assert_eq!(moved.stages.depth_of_field, flat.stages.depth_of_field, "a flat depth edit keeps the section");
    input.rig.sensor.focus_distance_mm = 4000.0;
    input.rig = input.rig.normalize().unwrap();
    let refocused = pack_incremental(&mut cache, &input).unwrap();
    assert!(std::sync::Arc::ptr_eq(&moved.depth_plate.as_ref().unwrap().rgba.0, &refocused.depth_plate.as_ref().unwrap().rgba.0), "a focus change keeps the flat plate");
    input.rig.depth_of_field.use_depth = true;
    let deep = pack_incremental(&mut cache, &input).unwrap();
    input.rig.depth_of_field.flat_depth_mm = 5000.0;
    let same = pack_incremental(&mut cache, &input).unwrap();
    assert!(std::sync::Arc::ptr_eq(&deep.depth_plate.as_ref().unwrap().rgba.0, &same.depth_plate.as_ref().unwrap().rgba.0), "with useDepth a flat depth edit keeps the plate");
    assert_eq!(serde_json::to_string(&deep).unwrap(), serde_json::to_string(&same).unwrap(), "with useDepth a flat depth edit changes nothing");
}

// A plate without depth layers is imaged by the depth of field stage only with useDepth off, as one opaque layer at flatDepthMm, kept while the plate holds.
#[test]
fn use_depth_off_images_a_plate_without_depth_layers() {
    let mut input = gate::scene("edge", &dgauss(), &STAGE_FLAGS, 6, 3).expect("gate scene");
    let (w, h) = (24u32, 16u32);
    input.plate = Some(lensed_pack::PlateImage { width: w, height: h, data: (0..3 * w * h).map(|i| (i % 7) as f32 * 0.1).collect() });
    input.rig.depth_of_field.enabled = true;
    input.rig.depth_of_field.extend_edges = false;
    let mut cache = PackCache::default();
    let on = pack_incremental(&mut cache, &input).unwrap();
    assert!(on.depth_plate.is_none() && !on.enabled.depth_of_field && on.stages.depth_of_field.is_none(), "useDepth on needs depth layers");
    input.rig.depth_of_field.use_depth = false;
    let off = pack_incremental(&mut cache, &input).unwrap();
    assert!(off.enabled.depth_of_field && off.stages.depth_of_field.is_some(), "useDepth off images the plate");
    let p = off.depth_plate.as_ref().unwrap();
    assert_eq!((p.width, p.height, p.layers), (w, h, 1));
    let f32s = |b: &[u8]| -> Vec<f32> { b.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
    let (rgba, inv_z) = (f32s(&p.rgba.0), f32s(&p.inv_z.0));
    let plate = input.plate.clone().unwrap();
    for i in 0..(w * h) as usize {
        assert_eq!(&rgba[4 * i..4 * i + 4], &[plate.data[3 * i], plate.data[3 * i + 1], plate.data[3 * i + 2], 1.0], "pixel {i}: the plate, opaque");
        assert_eq!(inv_z[i], 1000.0 / 3000.0, "pixel {i}: the flat depth");
    }
    let again = pack_incremental(&mut cache, &input).unwrap();
    assert!(std::sync::Arc::ptr_eq(&p.rgba.0, &again.depth_plate.as_ref().unwrap().rgba.0), "the same plate keeps the packed plate");
    input.plate.as_mut().unwrap().data[0] += 1.0;
    let edited = pack_incremental(&mut cache, &input).unwrap();
    assert_eq!(f32s(&edited.depth_plate.as_ref().unwrap().rgba.0)[0], plate.data[0] + 1.0, "a plate edit makes the packed plate again");
    let full = serde_json::to_string(&pack_scene(&input).unwrap()).unwrap();
    assert_eq!(serde_json::to_string(&edited).unwrap(), full, "the incremental pack equals the full pack");
}

// The depth of field section's key leaves out useDepth and flatDepthMm, and every other section's key leaves out the whole depth of field section.
#[test]
fn use_depth_and_flat_depth_are_only_in_the_packed_plate() {
    let a = lensed_core::Rig::from_value(&dgauss()).unwrap();
    let mut b = a.clone();
    b.depth_of_field.use_depth = false;
    b.depth_of_field.flat_depth_mm = 1234.0;
    assert_eq!(lensed_pack::incremental::depth_of_field_key(&a), lensed_pack::incremental::depth_of_field_key(&b));
    assert_eq!(lensed_pack::incremental::contamination_section_key(&a), lensed_pack::incremental::contamination_section_key(&b));
    assert_eq!(lensed_pack::incremental::halation_key(&a), lensed_pack::incremental::halation_key(&b));
}

#[test]
fn incremental_matches_full_after_a_lens_change() {
    let mut other = dgauss();
    other["sensor"]["z"] = serde_json::json!(70.0);
    let input = gate::scene("emitter", &dgauss(), &["starburst", "lensBlur"], 512, 3).expect("gate scene");
    let changed = gate::scene("emitter", &other, &["starburst", "lensBlur"], 512, 3).expect("gate scene");
    let mut cache = PackCache::default();
    check(&mut cache, &input, "first pack");
    check(&mut cache, &changed, "sensor z");
    let mut fewer = input.clone();
    fewer.rig.ghosts.max_reflections = 0;
    check(&mut cache, &fewer, "no ghosts");
    check(&mut cache, &input, "back to the first scene");
}

// The textured scene: packed before its images arrive, with them, and with one replaced, the incremental pack matches the full pack, and the images change the scene.
#[test]
fn incremental_matches_full_as_texture_images_arrive() {
    let loaded = gate::scene_with_images("textured", &dgauss(), &STAGE_FLAGS, 512, 3, &repo_dir()).expect("gate scene");
    let mut input = loaded.clone();
    input.images = Default::default();
    let mut cache = PackCache::default();
    check(&mut cache, &input, "without images");
    let without = serde_json::to_string(&pack_scene(&input).unwrap()).unwrap();
    input.images = loaded.images.clone();
    check(&mut cache, &input, "with images");
    let with = serde_json::to_string(&pack_scene(&input).unwrap()).unwrap();
    assert!(with != without, "the images change the packed scene");
    let flat = lensed_pack::GrayImage::new(2, 2, vec![0.5; 4]).unwrap();
    input.images.insert(gate::GATE_TEXTURE, flat);
    check(&mut cache, &input, "image replaced");
    input.images = loaded.images.clone();
    check(&mut cache, &input, "image back");
}

// The rim loss ledger of a rig with barrel walls: a wall path's encounters with a wall have no entry, and the ledger lists the surfaces and the sensor plane.
#[test]
fn rim_loss_reads_a_rig_with_barrel_walls() {
    let mut rig = dgauss();
    rig["lens"]["barrel"] = serde_json::json!({ "enabled": true, "clearanceMm": 0.25 });
    let mut input = gate::scene("emitter", &rig, &[], 512, 3).expect("gate scene");
    input.emitters = vec![gate::emitter_at(17.0, 9.0, 0.3, 40.0)];
    assert!(input.rig.lens.walls.as_ref().is_some_and(|w| !w.is_empty()), "the barrel gives the lens walls");
    let mut cache = PackCache::default();
    let packed = pack_incremental(&mut cache, &input).expect("pack");
    assert!(packed.paths.ghosts.iter().any(|g| g.id.starts_with("w-")), "the scene has wall paths");
    let ledger = cache.rim_loss(&packed.paths.ghosts, &input.emitters, 1).expect("rim loss");
    assert_eq!(ledger.len(), 1);
}

// to_bytes and from_bytes carry a packed scene with its tables as raw bytes; the scene read back has the JSON of the scene written.
#[test]
fn a_packed_scene_survives_to_bytes_and_from_bytes() {
    let input = gate::scene("relensed", &dgauss(), &STAGE_FLAGS, 512, 3).expect("gate scene");
    let packed = pack_scene(&input).expect("pack");
    let bytes = packed.to_bytes().expect("to_bytes");
    let json = serde_json::to_string(&packed).unwrap();
    assert!(bytes.len() < json.len(), "the bytes are shorter than the JSON with base64 tables");
    let back = lensed_pack::PackedScene::from_bytes(bytes).expect("from_bytes");
    assert!(serde_json::to_string(&back).unwrap() == json, "the scene read back differs from the scene written");
}

// The Double Gauss with every coating removed, and with another sensor reflectance: the same geometry, other throughput.
fn bare_glass() -> serde_json::Value {
    let mut rig = dgauss();
    for s in rig["lens"]["surfaces"].as_array_mut().expect("surfaces") {
        s["coating"] = serde_json::json!({ "type": "none" });
    }
    rig
}

#[test]
fn incremental_matches_full_across_coatings_and_lenses() {
    let stages = ["starburst", "lensBlur"];
    let scene = |rig: &serde_json::Value| gate::scene("emitter", rig, &stages, 512, 3).expect("gate scene");
    let mut reflective = dgauss();
    reflective["sensor"]["reflectance"] = serde_json::json!(0.2);
    let mut moved = dgauss();
    moved["sensor"]["z"] = serde_json::json!(70.0);
    let mut cache = PackCache::default();
    check(&mut cache, &scene(&dgauss()), "first pack");
    check(&mut cache, &scene(&bare_glass()), "coatings removed");
    check(&mut cache, &scene(&dgauss()), "coatings back");
    check(&mut cache, &scene(&reflective), "sensor reflectance");
    check(&mut cache, &scene(&moved), "another lens geometry");
    check(&mut cache, &scene(&bare_glass()), "back to the first geometry with other coatings");
    let mut dragged = scene(&bare_glass());
    move_emitter(&mut dragged, 0, 7.0, -4.0);
    check(&mut cache, &dragged, "emitter drag after the return");
    check(&mut cache, &scene(&moved), "back to the second geometry");
}

// Packs with the probes left to jobs, runs every job the scene waits for on a tracer of the rig, and returns the number of packs that were provisional.
fn settle(cache: &mut PackCache, input: &SceneInput, label: &str) -> usize {
    use lensed_pack::probes::ProbeTracer;
    let full = serde_json::to_string(&pack_scene(input).expect("full pack")).unwrap();
    let tracer = ProbeTracer::for_rig(&input.rig).expect("tracer");
    let mut provisional = 0;
    loop {
        let packed = serde_json::to_string(&pack_incremental(cache, input).expect("incremental pack")).unwrap();
        if !cache.provisional() {
            assert!(full == packed, "{label}: the settled pack differs from the full pack");
            return provisional;
        }
        provisional += 1;
        assert!(provisional < 10000, "{label}: the pack never settles");
        // The starburst pattern the pack drew without, built from the rig as a Worker builds it.
        let mut grids = std::collections::HashMap::new();
        while let Some(job) = cache.next_pattern_job() {
            // A job is built from the rig as its JSON text carries it to a Worker.
            let rig = lensed_core::Rig::from_json(&serde_json::to_string(&input.rig).unwrap()).expect("rig text");
            let bytes = match (job.bucket, job.lamp) {
                (None, None) => lensed_pack::stages::starburst::texture_job(&rig, &input.images, &job.lambdas).expect("starburst job"),
                (None, Some(sp)) => lensed_pack::stages::starburst::lamp_job(&rig, &input.images, &job.lambdas, sp).expect("lamp job"),
                (Some((sp, k, b)), _) => lensed_pack::stages::starburst::field_job(&rig, &input.images, &job.lambdas, sp, k, b, &mut grids).expect("field job"),
            };
            assert!(cache.insert_pattern(job.id, Some(&bytes)).expect("insert"), "the pack waited for the pattern");
        }
        if let Some((id, geometry)) = cache.next_kernel_job() {
            let bytes = lensed_pack::stages::glare::kernel_job(&geometry).expect("glare job");
            assert!(cache.insert_kernel(id, Some(&bytes)).expect("insert"), "the pack waited for the kernel");
        }
        if let Some(id) = cache.next_model_job() {
            let rig = lensed_core::Rig::from_json(&serde_json::to_string(&input.rig).unwrap()).expect("rig text");
            let bytes = lensed_pack::stages::contamination::model_job(&rig, &input.images).expect("contamination job");
            assert!(cache.insert_model(id, Some(&bytes), &input.images).expect("insert"), "the pack waited for the model");
        }
        if let Some(id) = cache.next_atlas_job() {
            let rig = lensed_core::Rig::from_json(&serde_json::to_string(&input.rig).unwrap()).expect("rig text");
            let bytes = lensed_pack::stages::lens_blur::atlas_job(&rig).expect("lens blur job");
            assert!(cache.insert_atlas(id, Some(&bytes)).expect("insert"), "the pack waited for the atlas");
        }
        // A few jobs between two packs, as a pool of workers lands them.
        for _ in 0..3 {
            let Some(job) = cache.next_probe_job() else { break };
            let input_bytes = cache.probe_job_input(&job);
            assert_eq!(input_bytes.is_none(), job.geometry);
            let bytes = tracer.trace(job.k, job.from, job.to, input_bytes.as_deref()).expect("trace");
            cache.insert_probes(&job, Some(&bytes)).expect("insert");
        }
    }
}

#[test]
fn deferred_probes_settle_on_the_full_pack() {
    let stages = ["starburst", "glare", "bloom"];
    let scene = |rig: &serde_json::Value| gate::scene("many", rig, &stages, 4, 3).expect("gate scene");
    let mut cache = PackCache::default();
    cache.defer_probes(true);
    let first = scene(&dgauss());
    assert!(settle(&mut cache, &first, "first pack") > 0, "the first pack waits for probes");
    assert_eq!(settle(&mut cache, &first, "same scene"), 0);
    let mut dragged = first.clone();
    move_emitter(&mut dragged, 1, 11.0, -6.0);
    settle(&mut cache, &dragged, "emitter drag");
    let bare = scene(&bare_glass());
    assert!(settle(&mut cache, &bare, "coatings removed") > 0, "a coating change waits for throughput");
    assert_eq!(settle(&mut cache, &first, "coatings back"), 0, "a return to a coating state traces nothing");
    let mut exposed = first.clone();
    exposed.rig.render.exposure = 1.5;
    assert_eq!(settle(&mut cache, &exposed, "exposure"), 0);
    // Another iris waits for its starburst pattern alone, and a return to the first iris for nothing.
    let mut stopped = exposed.clone();
    stopped.rig.iris.f_number = 5.6;
    stopped.rig = stopped.rig.normalize().expect("normalized rig");
    assert_eq!(settle(&mut cache, &stopped, "iris f-number"), 1);
    assert_eq!(settle(&mut cache, &exposed, "iris back"), 0);
    // The field dependent starburst waits for its buckets, and for nothing once it has them.
    let mut field = exposed.clone();
    field.rig.starburst.field_dependent = true;
    assert_eq!(settle(&mut cache, &field, "field dependent starburst"), 1);
    assert_eq!(settle(&mut cache, &field, "field dependent starburst again"), 0);
    // With lens contamination the iris pattern and the contamination model are jobs as well.
    let dusty = gate::scene("many", &dgauss(), &STAGE_FLAGS, 4, 3).expect("gate scene");
    assert!(settle(&mut cache, &dusty, "every gate stage") > 0);
    assert_eq!(settle(&mut cache, &dusty, "every gate stage again"), 0);
    let mut dusty_drag = dusty.clone();
    move_emitter(&mut dusty_drag, 1, 9.0, -5.0);
    assert_eq!(settle(&mut cache, &dusty_drag, "emitter drag with lens contamination"), 0, "an emitter move waits for no model");
    let mut dirtier = dusty_drag.clone();
    dirtier.rig.contamination.front.dust.level = 700.0;
    dirtier.rig = dirtier.rig.normalize().expect("normalized rig");
    assert_eq!(settle(&mut cache, &dirtier, "dust level"), 1, "a contamination change waits for its model alone");
    // The iris patterns of lamp spectra are jobs, and the pack draws the smooth pattern for a lamp emitter until its pattern lands.
    let lamps = gate::scene("lamps", &dgauss(), &STAGE_FLAGS, 4, 3).expect("gate scene");
    assert!(settle(&mut cache, &lamps, "lamp spectra") > 0);
    assert_eq!(settle(&mut cache, &lamps, "lamp spectra again"), 0);
    // A model with texture images takes them from the packer's images by their digests.
    let mut textured = gate::scene_with_images("textured", &dgauss(), &STAGE_FLAGS, 512, 3, &repo_dir()).expect("gate scene");
    textured.emitters.truncate(2);
    assert!(settle(&mut cache, &textured, "texture images") > 0);
    assert_eq!(settle(&mut cache, &textured, "texture images again"), 0);
    // Jobs left over trace the buckets around the emitters and change nothing the scene reads.
    while let Some(job) = cache.next_probe_job() {
        let tracer = lensed_pack::probes::ProbeTracer::for_rig(&exposed.rig).expect("tracer");
        let bytes = tracer.trace(job.k, job.from, job.to, cache.probe_job_input(&job).as_deref()).expect("trace");
        assert!(!cache.insert_probes(&job, Some(&bytes)).expect("insert"), "a job ahead of the emitters changes no pack");
    }
    assert_eq!(cache.probe_jobs(), 0);
    assert_eq!(settle(&mut cache, &exposed, "after the jobs ahead"), 0);
}

// to_delta and from_delta carry a stream of scenes: each scene read back has the JSON of the scene written, and a scene after the first carries only the tables that changed.
#[test]
fn a_stream_of_scenes_leaves_out_the_tables_the_receiver_holds() {
    use lensed_pack::scene::{Held, PackedScene, Sent};
    let mut input = gate::scene("plate", &dgauss(), &STAGE_FLAGS, 512, 3).expect("gate scene");
    let mut cache = PackCache::default();
    let (mut sent, mut held) = (Sent::default(), Held::default());
    let mut sizes = vec![];
    let step = |cache: &mut PackCache, input: &SceneInput, sent: &mut Sent, held: &mut Held| {
        let packed = pack_incremental(cache, input).expect("pack");
        let bytes = packed.to_delta(sent).expect("to_delta");
        let back = PackedScene::from_delta(&bytes, held).expect("from_delta");
        assert!(serde_json::to_string(&packed).unwrap() == serde_json::to_string(&back).unwrap(), "the scene read back differs");
        // A shared table read back twice in a row is the receiver's one allocation.
        (bytes.len(), back.stages.starburst.and_then(|s| s.texture).map(|t| t.levels[0].0.clone()))
    };
    let (first, texture) = step(&mut cache, &input, &mut sent, &mut held);
    sizes.push(first);
    move_emitter(&mut input, 0, 4.0, 1.0);
    let (moved, again) = step(&mut cache, &input, &mut sent, &mut held);
    sizes.push(moved);
    assert!(std::sync::Arc::ptr_eq(texture.as_ref().expect("starburst texture"), again.as_ref().expect("starburst texture")));
    input.plate = None;
    let (bare, _) = step(&mut cache, &input, &mut sent, &mut held);
    sizes.push(bare);
    assert!(moved * 20 < first, "an emitter move carries {moved} of {first} bytes");
    // A receiver that missed a scene cannot read the next one, and reads it once the sender has forgotten what it sent.
    let mut fresh = Held::default();
    let packed = pack_incremental(&mut cache, &input).expect("pack");
    assert!(PackedScene::from_delta(&packed.to_delta(&mut sent).expect("to_delta"), &mut fresh).is_err());
    sent = Sent::default();
    assert!(PackedScene::from_delta(&packed.to_delta(&mut sent).expect("to_delta"), &mut fresh).is_ok());
    let _ = sizes;
}

// A model with drops and diffuse dust on both elements, built by a job and carried as bytes (contamination::model_job), packs as the model built in place does.
#[test]
fn deferred_drops_and_diffuse_dust_settle_on_the_full_pack() {
    let mut raw = dgauss();
    raw["iris"]["fNumber"] = serde_json::json!(8);
    let mut input = gate::scene("many", &raw, &[], 4, 3).expect("gate scene");
    for e in [&mut input.rig.contamination.front, &mut input.rig.contamination.rear] {
        e.drops.enabled = true;
        e.drops.coverage = 0.1;
        e.dust.enabled = true;
        e.dust.min_size_um = 150.0;
        e.dust.diffuse = 0.5;
    }
    input.rig.contamination.enabled = true;
    input.rig = input.rig.normalize().expect("normalized rig");
    let packed = pack_scene(&input).expect("pack");
    assert!(packed.stages.dust.as_ref().and_then(|d| d.lens.as_ref()).and_then(|l| l.disks.as_ref()).is_some(), "the scene draws disks");
    let mut cache = PackCache::default();
    cache.defer_probes(true);
    assert!(settle(&mut cache, &input, "drops") > 0, "the first pack waits for its jobs");
}
