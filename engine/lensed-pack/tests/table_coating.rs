// Layout of a {type: "table"} coating in the coatings table and the Surface array, as packCoatings and packSurfaces in host/web/gpu/lensBuffers.js lay it out (tests/surfaces.test.js checks the JavaScript side).

use lensed_core::coatings::{equivalent_layer, table_reflectance};
use lensed_core::trace::medium_indices;
use lensed_core::{Coating, Glass, Lens, Surface, SurfaceType};
use lensed_pack::lens::{pack_coatings, pack_surfaces, SURFACE_BYTES};
use serde_json::json;

fn table() -> Coating {
    serde_json::from_value(json!({ "type": "table", "wavelengthsNm": [400, 550, 700], "reflectance": [0.02, 0.004, 0.03] })).unwrap()
}

fn stack() -> Coating {
    serde_json::from_value(json!({ "type": "preset", "name": "v-coat" })).unwrap()
}

// A cemented doublet: a stack on the front, a table on the cemented surface, a table on the back.
fn doublet() -> Lens {
    let mut surfaces = vec![
        Surface::new(SurfaceType::Sphere, 40.0, 5.0, Glass::Name("N-BK7".into()), 12.0),
        Surface::new(SurfaceType::Sphere, -30.0, 2.0, Glass::Name("N-SF5".into()), 12.0),
        Surface::new(SurfaceType::Sphere, -90.0, 40.0, Glass::air(), 12.0),
    ];
    surfaces[0].coating = stack();
    surfaces[1].coating = table();
    surfaces[2].coating = table();
    let mut z = 0.0;
    for s in &mut surfaces {
        s.vertex_z = Some(z);
        z += s.thickness;
    }
    Lens::new(surfaces)
}

fn word_u32(bytes: &[u8], word: usize) -> u32 {
    u32::from_le_bytes(bytes[word * 4..word * 4 + 4].try_into().unwrap())
}

#[test]
fn surfaces_name_the_table_kind_and_entry() {
    let lens = doublet();
    let bytes = pack_surfaces(&lens);
    let stride = SURFACE_BYTES / 4;
    let kinds: Vec<u32> = (0..3).map(|k| word_u32(&bytes, k * stride + 5)).collect();
    let entries: Vec<u32> = (0..3).map(|k| word_u32(&bytes, k * stride + 22)).collect();
    assert_eq!(kinds, vec![2, 3, 3]);
    assert_eq!(entries, vec![0, 1, 2]);
}

#[test]
fn coatings_table_holds_one_layer_per_wave() {
    let lens = doublet();
    let lambdas = [450.0, 550.0, 650.0];
    let waves = lambdas.len();
    let f = pack_coatings(&lens, &lambdas);
    let stack_size = 2 + 2 * (1 + waves);
    let table_size = waves * (1 + 3 + waves);
    assert_eq!(f.len(), 3 + stack_size + 2 * table_size);
    assert_eq!(f[0], 3.0);
    assert_eq!(f[1], (3 + stack_size) as f64);
    assert_eq!(f[2], (3 + stack_size + table_size) as f64);
    // Both tables sit on a surface with glass after it, so the substrate is the medium after the surface.
    for (c, surface, flag) in [(1, 1, 1.0), (2, 2, 0.0)] {
        let o = f[c] as usize;
        for (w, &lambda) in lambdas.iter().enumerate() {
            let sub = f[o + w] as usize;
            assert_eq!(sub, o + waves + w * (3 + waves));
            let media = medium_indices(&lens, lambda).unwrap();
            let ns = if flag == 1.0 { media[surface + 1] } else { media[surface] };
            let layer = equivalent_layer(table_reflectance(&[400.0, 550.0, 700.0], &[0.02, 0.004, 0.03], lambda), ns, lambda);
            assert_eq!(f[sub], 1.0);
            assert_eq!(f[sub + 1], flag);
            assert_eq!(f[sub + 2], layer.thickness_nm);
            for slot in 0..waves {
                assert_eq!(f[sub + 3 + slot], layer.n.unwrap());
            }
        }
    }
}

#[test]
fn a_lens_without_tables_packs_as_before() {
    let mut lens = doublet();
    lens.surfaces[1].coating = Coating::None;
    lens.surfaces[2].coating = serde_json::from_value(json!({ "type": "quarterwave", "n": 1.38 })).unwrap();
    let f = pack_coatings(&lens, &[550.0]);
    assert_eq!(f.len(), 1 + 2 + 2 * 2);
    let bytes = pack_surfaces(&lens);
    let stride = SURFACE_BYTES / 4;
    assert_eq!((0..3).map(|k| word_u32(&bytes, k * stride + 5)).collect::<Vec<_>>(), vec![2, 0, 1]);
}
