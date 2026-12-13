// Plate input: EXR files in the layouts the reader supports (half and float, scanline and tiled, single and multi part, layered channels, zip, zips, piz, dwaa), and PNG and JPEG, written here and read back with lensed_pack::plate.

use std::path::{Path, PathBuf};

use exr::meta::attribute::Chromaticities;
use exr::prelude::*;
use lensed_core::WorkingSpace;
use lensed_pack::plate::{conversion_matrix, read_plate, srgb_to_linear, PlateOptions};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lensed-pack-plate-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

// A test pattern of `w` by `h` RGB pixels with distinct values per channel and position.
fn pattern(w: usize, h: usize, scale: f32) -> Vec<[f32; 3]> {
    (0..w * h).map(|i| [(i % w) as f32 * scale, (i / w) as f32 * scale, 0.25 + (i % 7) as f32]).collect()
}

fn rgb_channels(prefix: &str, px: &[[f32; 3]], half: bool) -> AnyChannels<FlatSamples> {
    let name = |c: &str| if prefix.is_empty() { c.to_string() } else { format!("{prefix}.{c}") };
    let samples = |c: usize| {
        if half {
            FlatSamples::F16(px.iter().map(|p| f16::from_f32(p[c])).collect())
        } else {
            FlatSamples::F32(px.iter().map(|p| p[c]).collect())
        }
    };
    AnyChannels::sort(
        vec![AnyChannel::new(name("R").as_str(), samples(0)), AnyChannel::new(name("G").as_str(), samples(1)), AnyChannel::new(name("B").as_str(), samples(2))]
            .into(),
    )
}

fn encoding(compression: Compression, tiled: bool) -> Encoding {
    Encoding { compression, blocks: if tiled { Blocks::Tiles(Vec2(16, 16)) } else { Blocks::ScanLines }, line_order: LineOrder::Increasing }
}

fn single(path: &Path, px: &[[f32; 3]], w: usize, h: usize, half: bool, compression: Compression, tiled: bool) {
    let layer = Layer::new((w, h), LayerAttributes::default(), encoding(compression, tiled), rgb_channels("", px, half));
    Image::from_layer(layer).write().to_file(path).unwrap();
}

fn check(label: &str, got: &[f32], want: &[[f32; 3]], tolerance: f32) {
    assert_eq!(got.len(), want.len() * 3, "{label}: size");
    for (i, p) in want.iter().enumerate() {
        for c in 0..3 {
            let (a, b) = (got[i * 3 + c], p[c]);
            assert!((a - b).abs() <= tolerance * b.abs().max(1.0), "{label}: pixel {i} channel {c}: {a} vs {b}");
        }
    }
}

fn read(path: &Path, layer: Option<&str>) -> lensed_pack::plate::PlateFile {
    read_plate(path, &PlateOptions { layer: layer.map(String::from), colorspace: None }, WorkingSpace::Rec709).unwrap()
}

#[test]
fn exr_float_and_half_scanline_and_tiled() {
    let (w, h) = (37, 21);
    let px = pattern(w, h, 0.5);
    for (name, half, compression, tiled) in [
        ("float_zip.exr", false, Compression::ZIP16, false),
        ("float_zips.exr", false, Compression::ZIP1, false),
        ("half_piz_tiled.exr", true, Compression::PIZ, true),
        ("float_rle_tiled.exr", false, Compression::RLE, true),
        ("half_none.exr", true, Compression::Uncompressed, false),
    ] {
        let path = temp(name);
        single(&path, &px, w, h, half, compression, tiled);
        let p = read(&path, None);
        assert_eq!((p.image.width, p.image.height), (w as u32, h as u32), "{name}");
        // The pattern's values are exact in float16.
        check(name, &p.image.data, &px, 0.0);
        assert_eq!(p.colorspace, "linear_rec709");
    }
}

#[test]
fn exr_dwaa_decodes_within_its_loss() {
    let (w, h) = (64, 48);
    let px: Vec<[f32; 3]> = (0..w * h).map(|i| [0.2 + 0.001 * (i % w) as f32, 0.3, 0.4 + 0.002 * (i / w) as f32]).collect();
    for compression in [Compression::DWAA(None), Compression::DWAB(None)] {
        let path = temp(&format!("half_{compression}.exr"));
        single(&path, &px, w, h, true, compression, false);
        let p = read(&path, None);
        assert_eq!((p.image.width, p.image.height), (w as u32, h as u32));
        check(&format!("{compression}"), &p.image.data, &px, 0.02);
    }
}

#[test]
fn exr_parts_and_layers_by_name() {
    let (w, h) = (16, 9);
    let beauty = pattern(w, h, 1.0);
    let matte = pattern(w, h, 0.125);
    let diffuse = pattern(w, h, 2.0);
    let part = |name: &str, channels| Layer::new((w, h), LayerAttributes::named(name), encoding(Compression::ZIP16, false), channels);
    let mut layered = rgb_channels("", &beauty, false).list;
    layered.extend(rgb_channels("diffuse", &diffuse, true).list);
    let image = Image::from_layers(
        ImageAttributes::new(IntegerBounds::from_dimensions((w, h))),
        vec![part("beauty", AnyChannels::sort(layered)), part("matte", rgb_channels("", &matte, false))],
    );
    let path = temp("multipart.exr");
    image.write().to_file(&path).unwrap();
    let p = read(&path, None);
    assert_eq!(p.layer, "beauty");
    check("default part", &p.image.data, &beauty, 0.0);
    let p = read(&path, Some("matte"));
    assert_eq!(p.layer, "matte");
    check("matte part", &p.image.data, &matte, 0.0);
    let p = read(&path, Some("diffuse"));
    assert_eq!(p.layer, "beauty/diffuse");
    check("diffuse layer", &p.image.data, &diffuse, 0.0);
    let e = read_plate(&path, &PlateOptions { layer: Some("specular".into()), colorspace: None }, WorkingSpace::Rec709).unwrap_err();
    assert!(e.0.contains("no part or layer named specular"), "{e}");
}

#[test]
fn exr_data_window_lands_in_the_display_window() {
    let (w, h) = (8, 4);
    let px = pattern(w, h, 1.0);
    let attributes = LayerAttributes { layer_position: Vec2(3, 2), ..LayerAttributes::default() };
    let layer = Layer::new((w, h), attributes, encoding(Compression::ZIP16, false), rgb_channels("", &px, false));
    let image = Image::from_layers(ImageAttributes::new(IntegerBounds::from_dimensions((20, 10))), vec![layer]);
    let path = temp("datawindow.exr");
    image.write().to_file(&path).unwrap();
    let p = read(&path, None);
    assert_eq!((p.image.width, p.image.height), (20, 10));
    for y in 0..10 {
        for x in 0..20 {
            let inside = (3..11).contains(&x) && (2..6).contains(&y);
            let want = if inside { px[(y - 2) * w + (x - 3)] } else { [0.0; 3] };
            let o = (y * 20 + x) * 3;
            assert_eq!(&p.image.data[o..o + 3], &want, "pixel {x} {y}");
        }
    }
}

#[test]
fn exr_primaries_hint_converts_to_the_working_space() {
    let (w, h) = (4, 3);
    let px = pattern(w, h, 0.25);
    let layer = Layer::new((w, h), LayerAttributes::default(), encoding(Compression::ZIP16, false), rgb_channels("", &px, false));
    let mut attributes = ImageAttributes::new(IntegerBounds::from_dimensions((w, h)));
    attributes.chromaticities =
        Some(Chromaticities { red: Vec2(0.713, 0.293), green: Vec2(0.165, 0.830), blue: Vec2(0.128, 0.044), white: Vec2(0.32168, 0.33767) });
    let path = temp("acescg.exr");
    Image::from_layers(attributes, vec![layer]).write().to_file(&path).unwrap();
    let p = read(&path, None);
    assert_eq!(p.colorspace, "acescg");
    let m = conversion_matrix("acescg", "rec709").unwrap();
    let want: Vec<[f32; 3]> = px.iter().map(|v| [0, 1, 2].map(|i| (m[i][0] * v[0] as f64 + m[i][1] * v[1] as f64 + m[i][2] * v[2] as f64) as f32)).collect();
    check("acescg to rec709", &p.image.data, &want, 1e-6);
    // An ACEScg working space keeps the values.
    let q = read_plate(&path, &PlateOptions::default(), WorkingSpace::Acescg).unwrap();
    check("acescg kept", &q.image.data, &px, 0.0);
    // A space that needs OpenColorIO is refused with a message naming the sidecar.
    let e = read_plate(&path, &PlateOptions { layer: None, colorspace: Some("logc4_awg4".into()) }, WorkingSpace::Rec709).unwrap_err();
    assert!(e.0.contains("sidecar"), "{e}");
}

#[test]
fn png_and_jpeg_are_linearized_from_srgb() {
    let (w, h) = (5u32, 4u32);
    let rgba = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x * 50) as u8, (y * 60) as u8, 200, if x == 0 { 128 } else { 255 }]));
    let path = temp("plate8.png");
    rgba.save(&path).unwrap();
    let p = read(&path, None);
    assert_eq!(p.colorspace, "srgb");
    let want: Vec<[f32; 3]> = rgba
        .pixels()
        .map(|q| {
            let a = q.0[3] as f32 / 255.0;
            [0, 1, 2].map(|c| srgb_to_linear(q.0[c] as f64 / 255.0) as f32 * a)
        })
        .collect();
    check("png 8 bit", &p.image.data, &want, 0.0);

    let gray = image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::from_fn(w, h, |x, y| image::Luma([(x * 9000 + y * 300) as u16]));
    let path = temp("plate16.png");
    gray.save(&path).unwrap();
    let p = read(&path, None);
    let want: Vec<[f32; 3]> = gray.pixels().map(|q| [srgb_to_linear(q.0[0] as f64 / 65535.0) as f32; 3]).collect();
    check("png 16 bit gray", &p.image.data, &want, 0.0);

    let rgb = image::RgbImage::from_fn(16, 16, |_, _| image::Rgb([128, 128, 128]));
    let path = temp("plate.jpg");
    rgb.save(&path).unwrap();
    let p = read(&path, None);
    assert_eq!((p.image.width, p.image.height), (16, 16));
    let mid = srgb_to_linear(128.0 / 255.0) as f32;
    check("jpeg", &p.image.data, &vec![[mid; 3]; 256], 0.03);
    // Linear Rec. 709 named explicitly skips the transfer.
    let q = read_plate(&path, &PlateOptions { layer: None, colorspace: Some("linear_rec709".into()) }, WorkingSpace::Rec709).unwrap();
    assert!((q.image.data[0] - 128.0 / 255.0).abs() < 0.02);
}

// EXR files written by other tools, from the folder LENSED_PLATE_SAMPLES names: each must read and match the 96 by 64 test gradient.
// A file whose name holds "dwa" or "pxr24" (lossy) may differ by 1 percent and one holding "b44" by 3 percent; half files by one float16 step, float files not at all.
// The gradient is x / 96 * 4 in red, y / 64 * 2 in green, and 0.5 in blue.
#[test]
fn exr_samples_from_other_writers() {
    let Ok(dir) = std::env::var("LENSED_PLATE_SAMPLES") else { return };
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "exr") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let p = read(&path, None);
        assert_eq!((p.image.width, p.image.height), (96, 64), "{name}");
        let want: Vec<[f32; 3]> = (0..96 * 64).map(|i| [(i % 96) as f32 / 96.0 * 4.0, (i / 96) as f32 / 64.0 * 2.0, 0.5]).collect();
        let lossy = ["dwa", "pxr24"].iter().any(|k| name.contains(k));
        let tolerance = if name.contains("b44") {
            0.03
        } else if lossy {
            0.01
        } else if name.contains("half") {
            1e-3
        } else {
            0.0
        };
        check(&name, &p.image.data, &want, tolerance);
        println!("{name}: read");
    }
}

#[test]
fn exr_samples_that_are_not_finite_follow_the_plate_rule() {
    let (w, h) = (8, 4);
    let mut px = pattern(w, h, 0.5);
    let mut want = px.clone();
    for (i, v) in [(1, f32::NAN), (5, f32::INFINITY), (9, f32::NEG_INFINITY)] {
        px[i] = [v, 2.0, v];
        let read = if v == f32::INFINITY { lensed_core::sources::PLATE_POSITIVE_INFINITY } else { 0.0 };
        want[i] = [read, 2.0, read];
    }
    for half in [false, true] {
        let path = temp(if half { "nonfinite_half.exr" } else { "nonfinite_float.exr" });
        single(&path, &px, w, h, half, Compression::ZIP16, false);
        let p = read(&path, None);
        assert!(p.image.data.iter().all(|v| v.is_finite()));
        check("non finite", &p.image.data, &want, 0.0);
        // The primaries conversion mixes channels, so a value that is not finite would spread to the others of its pixel.
        let ap1 = read_plate(&path, &PlateOptions { layer: None, colorspace: Some("acescg".into()) }, WorkingSpace::Rec709).unwrap();
        assert!(ap1.image.data.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn a_video_file_is_refused_with_what_to_do_instead() {
    let path = temp("clip.mp4");
    std::fs::write(&path, b"not decoded").unwrap();
    let message = read_plate(&path, &PlateOptions::default(), WorkingSpace::Rec709).unwrap_err().to_string();
    assert!(message.contains("does not decode video"), "{message}");
    assert!(message.contains("/api/video/import"), "{message}");
}
