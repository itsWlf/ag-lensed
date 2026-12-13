// The iris mechanism (crate::iris::mechanism_shape, docs/schema/iris.md): on the Double Gauss with the default mechanism, normalization sets the opening's scale, rotation, and roundness from the f-number.
// Wide open the opening is the stop's full circle; stopped down it turns one way and grows more polygonal; the drawn opening has the area of the circle the f-number asks for at every stop and lies within 4 percent of the scale of the blades' own outline; and normalizing again leaves the rig as it is.

use std::path::PathBuf;

use lensed_core::iris::{iris_area, lens_iris_scale, mechanism_shape};
use lensed_core::{paraxial_trace, Rig};

fn rig(f_number: f64, mechanism: bool) -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("lenses/dgauss.50mm.json")).unwrap()).unwrap();
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    raw["iris"]["blades"] = serde_json::json!(8);
    raw["iris"]["mechanism"] = serde_json::json!({ "enabled": mechanism });
    Rig::from_value(&raw).expect("rig")
}

#[test]
fn the_mechanism_turns_and_shapes_the_opening_with_the_stop() {
    let open = rig(0.5, true);
    let wide = {
        let r = rig(0.5, false);
        let para = paraxial_trace(&r.lens, 550.0).unwrap();
        lensed_core::iris::open_f_number(&r.lens, &para)
    };
    let mut last_rotation: Option<f64> = None;
    let mut last_roundness = 2.0;
    let mut total_turn = 0.0;
    for f in [wide, 2.8, 4.0, 5.6, 8.0, 11.0, 16.0, 22.0] {
        let r = rig(f, true);
        let plain = rig(f, false);
        let para = paraxial_trace(&r.lens, 550.0).unwrap();
        let circle = lens_iris_scale(&plain.lens, &para, f);
        let scale = lens_iris_scale(&r.lens, &para, f);
        let shape = mechanism_shape(8, &r.iris.mechanism, circle).unwrap();
        let area = iris_area(&r.iris, scale);
        println!(
            "f/{f:.2}: scale {scale:.4} (circle {circle:.4}), rotation {:.2} deg, roundness {:.3}, arm angle {:.1} deg, area over pi circle^2 {:.5}, outline gap {:.2} percent",
            r.iris.rotation.to_degrees(),
            r.iris.roundness,
            shape.arm_angle.to_degrees(),
            area / (std::f64::consts::PI * circle * circle),
            100.0 * shape.fit_error
        );
        assert_eq!((scale, r.iris.rotation, r.iris.roundness), (shape.scale, shape.rotation, shape.roundness), "f/{f}: the rig carries the mechanism's shape");
        assert!((area / (std::f64::consts::PI * circle * circle) - 1.0).abs() < 2e-3, "f/{f}: the opening's area over pi circle^2 is {}", area / (std::f64::consts::PI * circle * circle));
        assert!(shape.fit_error < 0.04, "f/{f}: the outline lies {} of the scale from the mechanism's", shape.fit_error);
        assert!(r.iris.roundness <= last_roundness + 1e-9, "f/{f}: roundness {} after {last_roundness}", r.iris.roundness);
        // The edge centers' turn about the axis, unfolded: atan2(L sin a, P - L cos a) of the arm angle a.
        let m = &r.iris.mechanism;
        let turned = (m.arm_length * shape.arm_angle.sin()).atan2(m.pivot_radius - m.arm_length * shape.arm_angle.cos());
        if let Some(prev) = last_rotation {
            assert!(turned >= prev - 1e-9, "f/{f}: the opening turns back by {} degrees", (turned - prev).to_degrees());
            total_turn = turned;
        }
        last_rotation = Some(turned);
        last_roundness = r.iris.roundness;
        assert_eq!(r.normalize().unwrap(), r, "f/{f}: normalize again");
    }
    println!("the opening turns {:.1} degrees from wide open to f/22", total_turn.to_degrees());
    assert!(open.iris.roundness > 0.999, "wide open the opening is round, roundness {}", open.iris.roundness);
    assert!(last_roundness < 0.2, "at f/22 the opening is a polygon, roundness {last_roundness}");
    assert!(total_turn.to_degrees() > 5.0, "the opening turns {} degrees", total_turn.to_degrees());
}
