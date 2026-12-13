// The grid placer on the Double Gauss: what it places as an emitter moves to and past the field where the lens cuts it off (docs/EDGE.md).
// Every setting comes from lenses/dgauss.50mm.json through lensed_core::cutoff::field_context.

mod common;

use common::*;
use lensed_core::cutoff::{field_context, rig_paths, ReachOptions};
use lensed_pack::bounds::GridPlacer;

// Unit direction toward an emitter at field angle `deg` degrees along the azimuth `phi` of the ray slope.
fn dir_at(deg: f64, phi: f64) -> [f64; 3] {
    let t = deg.to_radians().tan();
    let l = t.hypot(1.0);
    [-t * phi.cos() / l, -t * phi.sin() / l, -1.0 / l]
}

// The placer of the Double Gauss, its iris radius, and its path count.
fn placer() -> (GridPlacer, f64, usize) {
    let rig = gate_input("bare").rig;
    let ctx = field_context(&rig).expect("field context");
    let (paths, _) = rig_paths(&rig);
    let count = paths.len();
    (GridPlacer::new(rig.lens.clone(), paths, ctx), ctx.iris_radius, count)
}

fn options(iris_radius: f64) -> ReachOptions {
    ReachOptions { iris_radius: Some(iris_radius), sensor: None, margin_mm: 0.0, path_indices: None }
}

#[test]
fn an_emitter_beyond_the_last_surviving_field_angle_is_vignetted_and_skipped() {
    let (mut placer, iris, count) = placer();
    let r = placer.reach(&dir_at(80.0, 0.0), &options(iris)).expect("reach");
    assert!(r.vignetted);
    assert!(!r.on_sensor);
    assert_eq!(r.pupil_fraction, Some(0.0));
    for i in 0..count {
        assert!(placer.place(i, &dir_at(80.0, 0.0), iris).expect("place").is_none(), "path {i} is placed at 80 degrees");
    }
    let behind = placer.reach(&[0.0, 0.0, 1.0], &options(iris)).expect("reach");
    assert!(behind.vignetted);
}

#[test]
fn an_emitter_whose_direct_path_is_vignetted_still_reaches_the_sensor_through_its_ghosts() {
    let (mut placer, iris, _) = placer();
    let r = placer.reach(&dir_at(32.0, 0.0), &options(iris)).expect("reach");
    assert!(!r.paths[0].survives);
    assert!(r.on_sensor);
    // Every path that survives is placed.
    for p in r.paths.iter().filter(|p| p.survives) {
        assert!(placer.place(p.index, &dir_at(32.0, 0.0), iris).expect("place").is_some(), "path {} survives and is not placed", p.index);
    }
}

#[test]
fn the_rectangle_is_continuous_across_a_probed_field_angle() {
    let (mut placer, iris, count) = placer();
    let eps = 1e-6f64.to_degrees();
    let mut compared = 0;
    for deg in [5.0, 12.0, 20.0, 24.0, 31.0] {
        for i in 0..count {
            let a = placer.place(i, &dir_at(deg - eps, 0.0), iris).expect("place");
            let b = placer.place(i, &dir_at(deg + eps, 0.0), iris).expect("place");
            let (Some(a), Some(b)) = (a, b) else { continue };
            let scale = a.half_r.max(a.half_t).max(1e-9);
            let d = (a.center[0] - b.center[0]).abs().max((a.center[1] - b.center[1]).abs()).max((a.half_r - b.half_r).abs()).max((a.half_t - b.half_t).abs())
                / scale;
            assert!(d < 1e-4, "path {i} at {deg} degrees moves {d} of its size");
            compared += 1;
        }
    }
    assert!(compared > 20, "the test compares placements");
}

#[test]
fn the_placer_covers_the_surviving_pupil_of_every_path_with_at_least_35_percent_of_its_grid_live() {
    use lensed_core::trace::{propagate_to_z, trace_ray, TraceOptions};

    let rig = gate_input("bare").rig;
    let ctx = field_context(&rig).expect("field context");
    let (paths, _) = rig_paths(&rig);
    let mut placer = GridPlacer::new(rig.lens.clone(), paths.clone(), ctx);
    let lens = &rig.lens;
    let phi = 0.6f64;
    let (ax, ay) = (phi.cos(), phi.sin());
    let n = 48;
    for deg in [3.3f64, 19.9, 23.65, 29.3, 40.2, 55.5] {
        let dir = dir_at(deg, phi);
        let tan = deg.to_radians().tan();
        // A pupil grid of parallel rays that covers every ray that can clear the first surface, n by n samples.
        let sd0 = lens.surfaces[0].semi_diameter;
        let half = sd0 + 3.0 * tan;
        let c = ctx.entrance_z * tan;
        let dr = 2.0 * half / n as f64;
        let dt = 2.0 * sd0 / n as f64;
        let cell = dr * dt;
        let back = ctx.start_z - ctx.entrance_z;
        let ray = [tan * ax, tan * ay, 1.0];
        let (mut total, mut covered, mut surviving, mut grid) = (0.0, 0.0, 0.0, 0.0);
        for (i, path) in paths.iter().enumerate() {
            let place = placer.place(i, &dir, ctx.iris_radius).expect("place");
            if let Some(p) = &place {
                grid += 4.0 * p.half_r * p.half_t;
            }
            for j in 0..n {
                for k in 0..n {
                    let r = c - half + (k as f64 + 0.5) * dr;
                    let t = -sd0 + (j as f64 + 0.5) * dt;
                    let x = ax * r - ay * t;
                    let y = ay * r + ax * t;
                    let res =
                        trace_ray(lens, &[x + back * ray[0], y + back * ray[1], ctx.start_z], &ray, ctx.lambda_nm, path.as_ref(), TraceOptions::default())
                            .expect("trace");
                    // A sample counts when its ray passes the iris and reaches the image plane.
                    let Some(uv) = res.stop_uv else { continue };
                    if !res.alive || uv[0].hypot(uv[1]) > ctx.iris_radius || propagate_to_z(&res.pos, &res.dir, ctx.sensor_z).is_none() {
                        continue;
                    }
                    total += res.throughput;
                    surviving += cell;
                    let Some(p) = &place else { continue };
                    let (dx, dy) = (x - p.center[0], y - p.center[1]);
                    let u = dx * p.axis[0] + dy * p.axis[1];
                    let v = -dx * p.axis[1] + dy * p.axis[0];
                    if u.abs() <= p.half_r && v.abs() <= p.half_t {
                        covered += res.throughput;
                    }
                }
            }
        }
        assert!(total > 0.0, "something survives at {deg} degrees");
        assert!(covered / total >= 0.999, "coverage {} at {deg} degrees", covered / total);
        assert!(surviving / grid >= 0.35, "grid efficiency {} at {deg} degrees", surviving / grid);
        println!("{deg} degrees: coverage {:.6}, grid efficiency {:.3}", covered / total, surviving / grid);
    }
}
