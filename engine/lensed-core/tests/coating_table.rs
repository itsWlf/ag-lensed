// The measured reflectance coating, {type: "table"}: interpolation, validation, and its equivalent quarter wave layer.

use lensed_core::coatings::{coating_errors, equivalent_layer, preset_layers, table_reflectance, Coating};
use lensed_core::trace::fresnel_sp;
use lensed_core::{index_at, Glass};
use serde_json::json;

fn bk7(lambda_nm: f64) -> f64 {
    index_at(&Glass::Name("N-BK7".into()), lambda_nm).unwrap()
}

fn table(wavelengths: Vec<f64>, reflectance: Vec<f64>) -> Coating {
    serde_json::from_value(json!({ "type": "table", "wavelengthsNm": wavelengths, "reflectance": reflectance })).unwrap()
}

fn single_mgf2() -> Coating {
    serde_json::from_value(json!({ "type": "stack", "layers": preset_layers("single-mgf2").unwrap() })).unwrap()
}

// Normal incidence R of the bare interface from air onto ns.
fn bare(ns: f64) -> f64 {
    ((ns - 1.0) / (ns + 1.0)).powi(2)
}

// Cosine of the refracted angle from n1 into n2.
fn cos_t(n1: f64, n2: f64, cos_i: f64) -> f64 {
    (1.0 - (n1 / n2).powi(2) * (1.0 - cos_i * cos_i)).sqrt()
}

#[test]
fn table_parses_and_round_trips() {
    let c = table(vec![400.0, 700.0], vec![0.01, 0.02]);
    let Coating::Table { wavelengths_nm, reflectance, source, .. } = &c else { panic!("not a table: {c:?}") };
    assert_eq!(wavelengths_nm, &[400.0, 700.0]);
    assert_eq!(reflectance, &[0.01, 0.02]);
    assert_eq!(source, &None);
    let with_source: Coating = serde_json::from_value(json!({ "type": "table", "wavelengthsNm": [550], "reflectance": [0.005], "source": "datasheet" })).unwrap();
    let back: Coating = serde_json::from_value(serde_json::to_value(&with_source).unwrap()).unwrap();
    assert_eq!(back, with_source);
    assert_eq!(serde_json::to_value(&with_source).unwrap()["type"], "table");
}

#[test]
fn interpolation_is_linear_and_holds_the_ends() {
    let w = [400.0, 500.0, 700.0];
    let r = [0.02, 0.01, 0.03];
    assert_eq!(table_reflectance(&w, &r, 400.0), 0.02);
    assert_eq!(table_reflectance(&w, &r, 500.0), 0.01);
    assert_eq!(table_reflectance(&w, &r, 700.0), 0.03);
    assert!((table_reflectance(&w, &r, 450.0) - 0.015).abs() < 1e-15);
    assert!((table_reflectance(&w, &r, 650.0) - 0.025).abs() < 1e-15);
    assert_eq!(table_reflectance(&w, &r, 380.0), 0.02);
    assert_eq!(table_reflectance(&w, &r, 750.0), 0.03);
    for lambda in [300.0, 550.0, 900.0] {
        assert_eq!(table_reflectance(&[550.0], &[0.012], lambda), 0.012);
    }
}

#[test]
fn validation_messages() {
    let ok = json!({ "type": "table", "wavelengthsNm": [400, 550, 700], "reflectance": [0.01, 0.005, 0.02], "source": "measured" });
    assert!(coating_errors(Some(&ok)).is_empty());
    assert!(coating_errors(Some(&json!({ "type": "table", "wavelengthsNm": [550], "reflectance": [0.99] }))).is_empty());
    let cases = [
        (json!({ "type": "table", "wavelengthsNm": [400, 700], "reflectance": [0.01, 0.02], "anglesDeg": [0, 45] }), "anglesDeg: angle columns are not supported yet"),
        (json!({ "type": "table", "wavelengthsNm": [], "reflectance": [0.01] }), "wavelengthsNm: must be an array of one or more numbers"),
        (json!({ "type": "table", "reflectance": [0.01] }), "wavelengthsNm: must be an array of one or more numbers"),
        (json!({ "type": "table", "wavelengthsNm": [400] }), "reflectance: must be an array of one or more numbers"),
        (json!({ "type": "table", "wavelengthsNm": [0, 700], "reflectance": [0.01, 0.02] }), "wavelengthsNm[0]: must be a number > 0"),
        (json!({ "type": "table", "wavelengthsNm": [400, "a"], "reflectance": [0.01, 0.02] }), "wavelengthsNm[1]: must be a number > 0"),
        (json!({ "type": "table", "wavelengthsNm": [400, 400], "reflectance": [0.01, 0.02] }), "wavelengthsNm[1]: must be greater than the one before"),
        (json!({ "type": "table", "wavelengthsNm": [500, 400], "reflectance": [0.01, 0.02] }), "wavelengthsNm[1]: must be greater than the one before"),
        (json!({ "type": "table", "wavelengthsNm": [400, 700], "reflectance": [0.01, 0.995] }), "reflectance[1]: must be a number from 0 to 0.99"),
        (json!({ "type": "table", "wavelengthsNm": [400, 700], "reflectance": [-0.01, 0.02] }), "reflectance[0]: must be a number from 0 to 0.99"),
        (json!({ "type": "table", "wavelengthsNm": [400, 700], "reflectance": [0.01] }), "reflectance: must have one value per wavelength"),
        (json!({ "type": "table", "wavelengthsNm": [400], "reflectance": [0.01], "source": 3 }), "source: must be a string"),
    ];
    for (value, message) in cases {
        let errs = coating_errors(Some(&value));
        assert_eq!(errs, vec![message.to_string()], "{value}");
    }
    assert_eq!(coating_errors(Some(&json!({ "type": "curve" }))), vec!["type: must be none, quarterwave, preset, stack, or table".to_string()]);
}

#[test]
fn equivalent_layer_limits() {
    for ns in [1.45, 1.5168, 1.9] {
        let zero = equivalent_layer(0.0, ns, 550.0);
        assert!((zero.n.unwrap() - ns.sqrt()).abs() < 1e-15);
        let at_bare = equivalent_layer(bare(ns), ns, 550.0);
        assert!((at_bare.n.unwrap() - ns).abs() < 1e-12);
        assert!((at_bare.thickness_nm - 550.0 / (4.0 * at_bare.n.unwrap())).abs() < 1e-12);
    }
}

#[test]
fn equivalent_layer_reproduces_the_reflectance_at_normal_incidence() {
    for ns in [1.0, 1.45, 1.5168, 1.9] {
        let rb = bare(ns);
        let mut values = vec![0.0, 1e-6, 0.001, 0.0123, 0.03, 0.05, 0.1, 0.3, 0.6, 0.9, 0.99, rb];
        values.retain(|&r| r <= 0.99);
        for r in values {
            for lambda in [420.0, 550.0, 680.0] {
                let c = table(vec![lambda], vec![r]);
                let (rs, rp) = fresnel_sp(1.0, ns, 1.0, &c, lambda, true);
                assert!((rs - r).abs() < 1e-12 && (rp - r).abs() < 1e-12, "ns {ns} R {r}: {rs} {rp}");
                let (rs, rp) = fresnel_sp(ns, 1.0, 1.0, &c, lambda, false);
                assert!((rs - r).abs() < 1e-12 && (rp - r).abs() < 1e-12, "from the glass, ns {ns} R {r}: {rs} {rp}");
            }
        }
    }
}

#[test]
fn at_the_bare_reflectance_the_layer_is_bare_glass_at_every_angle() {
    let ns = 1.62;
    let c = table(vec![550.0], vec![bare(ns)]);
    let none = Coating::None;
    for deg in [0.0, 20.0, 45.0, 70.0, 85.0_f64] {
        let ci = deg.to_radians().cos();
        let (rs, rp) = fresnel_sp(1.0, ns, ci, &c, 550.0, true);
        let (bs, bp) = fresnel_sp(1.0, ns, ci, &none, 550.0, true);
        assert!((rs - bs).abs() < 1e-12 && (rp - bp).abs() < 1e-12, "{deg}: {rs} {rp} against {bs} {bp}");
    }
}

#[test]
fn continuous_in_reflectance_across_the_bare_value_between_two_glasses() {
    // A cemented surface: the layer is derived in air against ns = 1.75 and placed between 1.62 and 1.75.
    let (n1, ns) = (1.62, 1.75);
    let rb = bare(ns);
    for deg in [0.0, 30.0, 60.0_f64] {
        let ci = deg.to_radians().cos();
        let below = fresnel_sp(n1, ns, ci, &table(vec![550.0], vec![rb - 1e-9]), 550.0, true);
        let at = fresnel_sp(n1, ns, ci, &table(vec![550.0], vec![rb]), 550.0, true);
        let above = fresnel_sp(n1, ns, ci, &table(vec![550.0], vec![rb + 1e-9]), 550.0, true);
        for (a, b) in [(below, at), (at, above)] {
            assert!((a.0 - b.0).abs() < 1e-8 && (a.1 - b.1).abs() < 1e-8, "{deg}: {a:?} {b:?}");
        }
        let bare_cemented = fresnel_sp(n1, ns, ci, &Coating::None, 550.0, true);
        assert!((at.0 - bare_cemented.0).abs() < 1e-12 && (at.1 - bare_cemented.1).abs() < 1e-12);
    }
}

#[test]
fn grazing_incidence_reflects_everything() {
    let c = table(vec![400.0, 700.0], vec![0.005, 0.02]);
    let (rs, rp) = fresnel_sp(1.0, 1.5168, 1e-6, &c, 550.0, true);
    assert!(rs > 0.999 && rp > 0.999, "{rs} {rp}");
}

#[test]
fn s_and_p_separate_off_axis() {
    let c = table(vec![400.0, 700.0], vec![0.005, 0.02]);
    let (rs, rp) = fresnel_sp(1.0, 1.5168, 45.0_f64.to_radians().cos(), &c, 550.0, true);
    assert!(rs - rp > 0.005, "{rs} {rp}");
}

#[test]
fn reciprocal_from_both_sides() {
    let c = table(vec![400.0, 550.0, 700.0], vec![0.02, 0.004, 0.03]);
    for (outer, ns) in [(1.0, 1.5168), (1.62, 1.75)] {
        for deg in [0.0, 25.0, 50.0, 75.0_f64] {
            for lambda in [430.0, 550.0, 640.0] {
                let ci = deg.to_radians().cos();
                let ct = cos_t(outer, ns, ci);
                let a = fresnel_sp(outer, ns, ci, &c, lambda, true);
                let b = fresnel_sp(ns, outer, ct, &c, lambda, false);
                assert!((a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12, "{outer} {ns} {deg} {lambda}: {a:?} {b:?}");
            }
        }
    }
}

// The single MgF2 preset sampled every nanometer into a table.
fn sampled_mgf2() -> Coating {
    let preset = single_mgf2();
    let wavelengths: Vec<f64> = (380..=720).map(f64::from).collect();
    let reflectance: Vec<f64> = wavelengths.iter().map(|&l| fresnel_sp(1.0, bk7(l), 1.0, &preset, l, true).0).collect();
    table(wavelengths, reflectance)
}

#[test]
fn sampled_preset_matches_the_preset_at_normal_incidence() {
    let preset = single_mgf2();
    let sampled = sampled_mgf2();
    // Linear interpolation over 1 nm steps errs by about R'' / 8, largest half a nanometer off the samples.
    let r = |l: f64| fresnel_sp(1.0, bk7(l), 1.0, &preset, l, true).0;
    let bound = (400..=700).map(|l| (r(f64::from(l) + 1.0) - 2.0 * r(f64::from(l)) + r(f64::from(l) - 1.0)).abs() / 8.0).fold(0.0, f64::max) * 1.5;
    let mut worst = 0.0_f64;
    for step in 0..600 {
        let lambda = 400.5 + f64::from(step) * 0.5;
        let ns = bk7(lambda);
        let a = fresnel_sp(1.0, ns, 1.0, &preset, lambda, true);
        let b = fresnel_sp(1.0, ns, 1.0, &sampled, lambda, true);
        worst = worst.max((a.0 - b.0).abs()).max((a.1 - b.1).abs());
    }
    println!("largest difference {worst}, interpolation bound {bound}");
    assert!(worst < bound, "largest difference {worst}, interpolation bound {bound}");
}

#[test]
fn sampled_preset_matches_the_preset_at_its_design_wavelength_from_0_to_80_degrees() {
    // The single-mgf2 preset is a quarter wave of MgF2 at 550 nm with its thickness rounded to 0.01 nm (99.81 against 99.8068 nm).
    // The table of the preset follows the exact quarter wave at every angle, so it differs from the preset by that rounding and no more.
    let preset = single_mgf2();
    let sampled = sampled_mgf2();
    let n_mgf2 = lensed_core::coatings::material_index("MgF2", 550.0).unwrap();
    let exact: Coating = serde_json::from_value(json!({ "type": "stack", "layers": [{ "n": n_mgf2, "thicknessNm": 550.0 / (4.0 * n_mgf2) }] })).unwrap();
    let ns = bk7(550.0);
    let (mut from_preset, mut rounding, mut from_exact) = (0.0_f64, 0.0_f64, 0.0_f64);
    for deg in 0..=80 {
        let ci = f64::from(deg).to_radians().cos();
        let p = fresnel_sp(1.0, ns, ci, &preset, 550.0, true);
        let t = fresnel_sp(1.0, ns, ci, &sampled, 550.0, true);
        let e = fresnel_sp(1.0, ns, ci, &exact, 550.0, true);
        from_preset = from_preset.max((p.0 - t.0).abs()).max((p.1 - t.1).abs());
        rounding = rounding.max((p.0 - e.0).abs()).max((p.1 - e.1).abs());
        from_exact = from_exact.max((t.0 - e.0).abs()).max((t.1 - e.1).abs());
    }
    println!("table against preset {from_preset}, preset against exact quarter wave {rounding}, table against exact quarter wave {from_exact}");
    assert!(from_exact < 1e-8, "table against the exact quarter wave {from_exact}");
    assert!(from_preset <= rounding + 1e-8, "table against preset {from_preset}, rounding of the preset {rounding}");
}

#[test]
fn a_measured_quarter_wave_maps_onto_its_own_layer_at_every_angle() {
    // An exact quarter wave of MgF2 at 550 nm on N-BK7, measured at 550 nm, gives back the MgF2 layer itself, so the two agree at every angle in both polarizations.
    let n_mgf2 = lensed_core::coatings::material_index("MgF2", 550.0).unwrap();
    let exact: Coating = serde_json::from_value(json!({ "type": "stack", "layers": [{ "n": n_mgf2, "thicknessNm": 550.0 / (4.0 * n_mgf2) }] })).unwrap();
    let ns = bk7(550.0);
    let r = fresnel_sp(1.0, ns, 1.0, &exact, 550.0, true).0;
    let layer = equivalent_layer(r, ns, 550.0);
    assert!((layer.n.unwrap() - n_mgf2).abs() < 1e-12, "{:?} against {n_mgf2}", layer.n);
    let measured = table(vec![550.0], vec![r]);
    for deg in 0..=80 {
        let ci = f64::from(deg).to_radians().cos();
        let a = fresnel_sp(1.0, ns, ci, &exact, 550.0, true);
        let b = fresnel_sp(1.0, ns, ci, &measured, 550.0, true);
        assert!((a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12, "{deg} degrees: {a:?} {b:?}");
        let a = fresnel_sp(ns, 1.0, cos_t(1.0, ns, ci), &exact, 550.0, false);
        let b = fresnel_sp(ns, 1.0, cos_t(1.0, ns, ci), &measured, 550.0, false);
        assert!((a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12, "from the glass, {deg} degrees: {a:?} {b:?}");
    }
}
