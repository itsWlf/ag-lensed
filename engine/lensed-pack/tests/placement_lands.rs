// A USD light placed on its picture position (lensed_pack::placement) has its direct path image (chief_ray_image) on that position, across the frame and at near and far distances, on the Canon EF 24mm f/1.4L II of US 7,715,117 fitted to a 24 mm CG camera and on the Cooke Anamorphic/i Special Flare 50mm lookalike.
// Its direction is continuous across the edges of the frame and the overscan, and it keeps its direction while the plate goes through the lens or the lens fit is physical.
// A plate source lands on its pixel and takes the solid angle its pixels see through the lens.
use std::path::PathBuf;

use lensed_core::sensor::{rig_camera_sensor_width, sensor_to_pixel};
use lensed_core::sources::from_entrance_pupil;
use lensed_core::{Emitter, Rig};
use lensed_pack::optics::chief_ray_image;
use lensed_pack::placement::{placed_emitters, PlacementCache};
use lensed_pack::SceneInput;

fn read(path: &str) -> serde_json::Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    serde_json::from_str(&std::fs::read_to_string(root.join(path)).unwrap()).unwrap()
}

// The Canon EF 24mm f/1.4L II on a 1920 by 1080 frame whose width Fit to camera sets for a camera of 20.955 mm horizontal aperture and 24 mm focal length.
pub fn canon() -> Rig {
    let mut raw = read("lenses/patents/photo/US007715117_Example01P.json");
    raw["sensor"]["cols"] = serde_json::json!(1920);
    raw["sensor"]["rows"] = serde_json::json!(1080);
    let rig = Rig::from_value(&raw).unwrap();
    let width = rig_camera_sensor_width(20.955, 24.0, &rig);
    raw["sensor"]["width"] = serde_json::json!(width);
    raw["sensor"]["height"] = serde_json::json!(width * 1080.0 / 1920.0);
    Rig::from_value(&raw).unwrap()
}

// The Cooke Anamorphic/i Special Flare 50mm lookalike as its file sets it.
pub fn cooke() -> Rig {
    Rig::from_value(&read("lenses/lookalike/cooke-anamorphic-i-special-flare/cooke-anamorphic-i-special-flare.50mm.json")).unwrap()
}

fn input(rig: &Rig) -> SceneInput {
    SceneInput {
        rig: rig.clone(),
        emitters: vec![],
        plate: None,
        depth_plate: None,
        frame: 1,
        source: serde_json::Value::Null,
        options: Default::default(),
        images: Default::default(),
    }
}

// A USD light whose camera puts it at pixel (col, row), `distance` mm from the camera center, moved to the lens frame as hosts move it (from_entrance_pupil).
fn light_at(rig: &Rig, col: f64, row: f64, distance: f64) -> Emitter {
    let [across, down] = lensed_core::sensor::image_scale(rig, Some(rig.sources.assumed_distance_mm)).unwrap();
    let [x, y] = lensed_core::sensor::pixel_to_sensor(rig, col, row);
    let s = [-x / across.abs(), -y / down.abs(), -1.0];
    let n = (s[0] * s[0] + s[1] * s[1] + 1.0).sqrt();
    let mut list = vec![Emitter {
        dir: [s[0] / n, s[1] / n, s[2] / n],
        distance_mm: Some(distance),
        radiance: [1.0; 3],
        angular_radius: 0.001,
        light_path: Some("/light".into()),
        ..Default::default()
    }];
    from_entrance_pupil(&mut list, rig).unwrap();
    list.pop().unwrap()
}

// The pixels of a 13 by 9 grid over the frame from corner to corner, at fractions of its size that fall between the chief ray map's nodes.
fn frame_pixels(rig: &Rig) -> Vec<[f64; 2]> {
    let (cols, rows) = (rig.sensor.cols as f64, rig.sensor.rows as f64);
    let at = |k: usize, n: usize| {
        if k == 0 {
            0.0
        } else if k == n - 1 {
            1.0
        } else {
            (k as f64 + 0.37) / (n as f64 - 0.63)
        }
    };
    (0..9).flat_map(|j| (0..13).map(move |i| [at(i, 13) * cols, at(j, 9) * rows])).collect()
}

// The pixel chief_ray_image draws emitter `e` at, or None.
fn drawn(rig: &Rig, e: &Emitter) -> Option<[f64; 2]> {
    chief_ray_image(rig, e, 550.0).unwrap().map(|h| sensor_to_pixel(rig, h.x, h.y))
}

// True when chief_ray_image jumps by more than a pixel between directions 1e-6 apart in slope on either side of emitter `e`: no direction draws its image in the gap between.
fn at_gap(rig: &Rig, e: &Emitter) -> bool {
    let d = lensed_pack::optics::normalize3(e.dir);
    let s = [d[0] / -d[2], d[1] / -d[2]];
    let at = |dx: f64, dy: f64| drawn(rig, &Emitter { dir: lensed_pack::optics::normalize3([s[0] + dx, s[1] + dy, -1.0]), ..e.clone() });
    let h = 1e-6;
    [(h, 0.0), (0.0, h)].iter().any(|&(dx, dy)| match (at(-dx, -dy), at(dx, dy)) {
        (Some(a), Some(b)) => (a[0] - b[0]).hypot(a[1] - b[1]) > 1.0,
        _ => true,
    })
}

// The farthest any light of frame_pixels lands from its pixel at the given distances, leaving out the lights at a gap of chief_ray_image (at_gap), with the count of those.
fn worst(rig: &Rig, distances: &[f64]) -> (f64, usize) {
    let mut cache = PlacementCache::default();
    let input = input(rig);
    let (mut worst, mut gaps) = (0.0f64, 0);
    for &d in distances {
        let lights: Vec<Emitter> = frame_pixels(rig).iter().map(|p| light_at(rig, p[0], p[1], d)).collect();
        let placed = placed_emitters(&mut cache, rig, &input, &lights).unwrap();
        for (p, e) in frame_pixels(rig).iter().zip(placed.iter()) {
            let off = drawn(rig, e).map_or(f64::INFINITY, |[c, r]| (c - p[0]).hypot(r - p[1]));
            if off > 0.05 && at_gap(rig, e) {
                gaps += 1;
                continue;
            }
            worst = worst.max(off);
        }
    }
    (worst, gaps)
}

#[test]
fn a_usd_light_lands_on_its_picture_position() {
    // On the Cooke the direct path image jumps from the chief ray to the centroid of the rays the rims pass at two points of the frame's top and bottom edges for a light 6 m away.
    for (name, rig, most_gaps) in [("canon", canon(), 0), ("cooke", cooke(), 2)] {
        let (w, gaps) = worst(&rig, &[300.0, 1000.0, 6000.0, 1e9]);
        println!("{name}: worst {w:.4} px, {gaps} at a gap");
        assert!(w <= 0.05, "{name}: a light lands {w} px from its picture position");
        assert!(gaps <= most_gaps, "{name}: {gaps} lights at a gap of the direct path image");
    }
}

// The slopes of an emitter's direction from the lens origin.
fn slopes(e: &Emitter) -> [f64; 2] {
    [e.dir[0] / -e.dir[2], e.dir[1] / -e.dir[2]]
}

#[test]
fn a_light_keeps_its_distance_and_size_and_moves_on_continuously_past_the_frame() {
    // On the Cooke the column crosses the frame's top edge where the map is not exact and Newton steps on the direct path image place the light; 1 m away its image jumps there, and far away it does not.
    for (rig, col, distance) in [(canon(), 960.0, 1000.0), (canon(), 1900.0, 1000.0), (cooke(), 1800.0, 1e9)] {
        let (rows, step) = (rig.sensor.rows as f64, 0.25);
        // A light moved up from inside the frame across its top edge and the overscan's (0.5 of the frame's height above it).
        let path: Vec<f64> = (0..).map(|k| 40.0 - k as f64 * step).take_while(|&r| r > -0.5 * rows - 40.0).collect();
        let lights: Vec<Emitter> = path.iter().map(|&r| light_at(&rig, col, r, distance)).collect();
        let placed = placed_emitters(&mut PlacementCache::default(), &rig, &input(&rig), &lights).unwrap();
        let center = lensed_core::sources::entrance_pupil_offset(&rig).unwrap();
        for (a, b) in lights.iter().zip(placed.iter()) {
            // The distance from the entrance pupil, the angular radius, and the radiance stay.
            let from_pupil = |e: &Emitter| {
                let d = e.distance_mm.unwrap();
                (e.dir[0] * d).hypot(e.dir[1] * d).hypot(e.dir[2] * d - center)
            };
            assert!((from_pupil(a) - from_pupil(b)).abs() < 1e-9 * from_pupil(a), "the distance from the camera center changed");
            assert_eq!((a.angular_radius, a.radiance), (b.angular_radius, b.radiance));
        }
        // Each step moves the direction by about what it moves the light's own direction, with no jump at either edge.
        // In the frame a larger move is one the direct path image makes: both lights land on their rows.
        let lands = |k: usize| path[k] < 0.0 || drawn(&rig, &placed[k]).is_some_and(|[c, r]| (c - col).hypot(r - path[k]) <= 0.05);
        for k in 1..placed.len() {
            let (p0, p1) = (slopes(&placed[k - 1]), slopes(&placed[k]));
            let (l0, l1) = (slopes(&lights[k - 1]), slopes(&lights[k]));
            let moved = (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
            let own = (l1[0] - l0[0]).hypot(l1[1] - l0[1]);
            let image_jumps = path[k - 1] >= 0.0 && path[k] >= 0.0 && lands(k - 1) && lands(k);
            if (moved - own).abs() >= 0.25 * own {
                println!(
                    "column {col}, row {}: the placed direction moves {moved:e} for a step of {own:e}{}",
                    path[k],
                    if image_jumps { ", both land" } else { "" }
                );
            }
            assert!(
                (moved - own).abs() < 0.25 * own || image_jumps,
                "column {col}, row {}: the placed direction moves {moved:e} for a step of {own:e}",
                path[k]
            );
        }
    }
}

#[test]
fn a_light_keeps_its_direction_while_the_plate_goes_through_the_lens() {
    let rig = canon();
    let lights = vec![light_at(&rig, 100.0, 540.0, 5000.0), light_at(&rig, 1900.0, 100.0, 1e9)];
    let moved = |rig: &Rig, input: &SceneInput| placed_emitters(&mut PlacementCache::default(), rig, input, &lights).unwrap().into_owned() != lights;
    assert!(moved(&rig, &input(&rig)), "the plate drawn as it is keeps the frame's geometry");
    let mut relensed = rig.clone();
    relensed.render.primary_source = "relensed".into();
    assert!(!moved(&relensed, &input(&relensed)), "a relensed plate");
    let mut physical = rig.clone();
    physical.camera.fit = "physical".into();
    assert!(!moved(&physical, &input(&physical)), "the lens fit physical");
    // The depth of field images a plate as one flat layer.
    let mut dof = rig.clone();
    dof.depth_of_field.enabled = true;
    dof.depth_of_field.use_depth = false;
    let mut plated = input(&dof);
    plated.plate = Some(lensed_pack::PlateImage { width: 4, height: 2, data: vec![0.0; 24] });
    assert!(!moved(&dof, &plated), "the depth of field without distortion compensation");
    dof.depth_of_field.compensate_distortion = true;
    plated.rig = dof.clone();
    assert!(moved(&dof, &plated), "the depth of field with distortion compensation");
}

#[test]
fn the_pack_draws_a_light_s_starburst_on_its_picture_position() {
    let mut rig = canon();
    rig.starburst.enabled = true;
    let mut scene = input(&rig);
    scene.emitters = vec![light_at(&rig, 100.0, 540.0, 5000.0), light_at(&rig, 1900.0, 100.0, 1e9)];
    let stages = lensed_pack::pack::pack_stages(&scene).unwrap();
    let starburst = stages.starburst.expect("the starburst is on");
    // Each billboard is 16 float32 values, its center in mm first.
    let words: Vec<f32> = starburst.billboards.0.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let mut centers: Vec<[f64; 2]> = words.chunks_exact(16).take(starburst.count as usize).map(|w| sensor_to_pixel(&rig, w[0] as f64, w[1] as f64)).collect();
    centers.sort_by(|a, b| a[0].total_cmp(&b[0]));
    for (got, want) in centers.iter().zip([[100.0, 540.0], [1900.0, 100.0]]) {
        let off = (got[0] - want[0]).hypot(got[1] - want[1]);
        assert!(off <= 0.05, "the starburst of the light at {want:?} is drawn at {got:?}");
    }
    assert_eq!(centers.len(), 2);
}

// A plate source at pixel (col, row): the emitter a host's manual source is (plate_pixel_emitter), with the pixel count of a plate component.
fn plate_source_at(rig: &Rig, col: f64, row: f64) -> Emitter {
    let e = lensed_core::sources::plate_pixel_emitter(rig, rig.sensor.cols as usize, rig.sensor.rows as usize, col, row, 2.0, [10.0; 3]).unwrap();
    Emitter { pixel: Some([col, row]), pixel_count: Some(12), ..e }
}

#[test]
fn a_plate_source_lands_on_its_pixel() {
    for (name, rig) in [("canon", canon()), ("cooke", cooke())] {
        let mut cache = PlacementCache::default();
        let (mut worst, mut gaps) = (0.0f64, 0);
        let sources: Vec<Emitter> = frame_pixels(&rig).iter().map(|p| plate_source_at(&rig, p[0], p[1])).collect();
        let placed = placed_emitters(&mut cache, &rig, &input(&rig), &sources).unwrap();
        for (p, e) in frame_pixels(&rig).iter().zip(placed.iter()) {
            let off = drawn(&rig, e).map_or(f64::INFINITY, |[c, r]| (c - p[0]).hypot(r - p[1]));
            if off > 0.05 && at_gap(&rig, e) {
                gaps += 1;
                continue;
            }
            worst = worst.max(off);
        }
        println!("{name}: plate sources land within {worst:.4} px, {gaps} at a gap");
        assert!(worst <= 0.05, "{name}: a plate source lands {worst} px from its pixel");
    }
}

// The solid angle of the patch of unit directions a, b, c spans (a parallelogram on the sphere, small).
fn patch(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]].iter().map(|x| x * x).sum::<f64>().sqrt()
}

#[test]
fn a_plate_source_takes_the_solid_angle_its_pixels_see_through_the_lens() {
    for rig in [canon(), cooke()] {
        let (cols, rows) = (rig.sensor.cols as f64, rig.sensor.rows as f64);
        for [col, row] in [[0.5 * cols, 0.5 * rows], [0.1 * cols, 0.15 * rows], [0.9 * cols, 0.8 * rows]] {
            let h = 2.0;
            let sources: Vec<Emitter> = [[col, row], [col + h, row], [col, row + h]].iter().map(|p| plate_source_at(&rig, p[0], p[1])).collect();
            let placed = placed_emitters(&mut PlacementCache::default(), &rig, &input(&rig), &sources).unwrap();
            let unit = |e: &Emitter| lensed_pack::optics::normalize3(e.dir);
            let ratio = patch(unit(&placed[0]), unit(&placed[1]), unit(&placed[2])) / patch(unit(&sources[0]), unit(&sources[1]), unit(&sources[2]));
            let got = (placed[0].angular_radius / sources[0].angular_radius).powi(2);
            assert!((got - ratio).abs() < 0.01 * ratio, "({col}, {row}): solid angle scaled by {got}, the placed pixels see {ratio} times the pinhole's");
            assert_eq!(placed[0].radiance, sources[0].radiance);
        }
    }
}

#[test]
fn plate_sources_extracted_from_a_plate_land_on_their_pixels() {
    let rig = canon();
    let (w, h) = (rig.sensor.cols as usize, rig.sensor.rows as usize);
    let mut data = vec![0.0f32; w * h * 3];
    for &(cx, cy) in &[(60.0, 520.0), (1850.0, 90.0), (960.0, 540.0), (300.0, 1000.0)] {
        for y in 0..h {
            for x in 0..w {
                if (x as f64 + 0.5 - cx).hypot(y as f64 + 0.5 - cy) <= 2.5 {
                    data[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[50.0; 3]);
                }
            }
        }
    }
    let plate = lensed_pack::PlateImage { width: w as u32, height: h as u32, data };
    let sources = lensed_core::sources::emitters_from_luminance(&plate.view(), &rig).unwrap();
    assert_eq!(sources.len(), 4);
    let mut scene = input(&rig);
    scene.plate = Some(plate);
    let placed = placed_emitters(&mut PlacementCache::default(), &rig, &scene, &sources).unwrap();
    for (s, e) in sources.iter().zip(placed.iter()) {
        let p = s.pixel.unwrap();
        let [c, r] = drawn(&rig, e).unwrap();
        assert!((c - p[0]).hypot(r - p[1]) <= 0.05, "the source at {p:?} lands at ({c}, {r})");
    }
    // The position pass's sources are measured from the camera and keep their direction with the lens fit physical; the plate's are placed under either fit.
    let mut physical = rig.clone();
    physical.camera.fit = "physical".into();
    assert_ne!(placed_emitters(&mut PlacementCache::default(), &physical, &scene, &sources).unwrap().into_owned(), sources);
    physical.sources.mode = "position".into();
    assert_eq!(placed_emitters(&mut PlacementCache::default(), &physical, &scene, &sources).unwrap().into_owned(), sources);
}
