// merge_scene_sources keeps the plate sources a scene light does not stand for, with the case of tests/sources.test.js.

use lensed_core::sources::{merge_scene_sources, Emitter};

fn at(deg: f64, angular_radius: f64, name: &str) -> Emitter {
    let r = deg.to_radians();
    Emitter { dir: [r.sin(), 0.0, -r.cos()], radiance: [1.0; 3], angular_radius, light_path: Some(name.to_string()), ..Default::default() }
}

fn names(list: &[Emitter]) -> Vec<String> {
    list.iter().map(|e| e.light_path.clone().unwrap_or_default()).collect()
}

#[test]
fn drops_the_plate_sources_within_the_match_radius_beyond_a_scene_light() {
    let plate = vec![at(0.0, 0.0, "a"), at(2.0, 0.0, "b"), at(8.0, 0.0, "c"), at(13.5, 0.0, "d")];
    let scene = vec![at(1.5, 0.0, "s"), at(12.0, 2f64.to_radians(), "t")];
    assert_eq!(names(&merge_scene_sources(plate.clone(), scene.clone(), 1.0)), ["a", "c", "s", "t"]);
    assert_eq!(names(&merge_scene_sources(plate, Vec::new(), 1.0)), ["a", "b", "c", "d"]);
    assert_eq!(names(&merge_scene_sources(Vec::new(), scene, 1.0)), ["s", "t"]);
}
