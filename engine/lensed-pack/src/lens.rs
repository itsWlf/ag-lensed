// Lens tables of kernels/trace.wgsl: the Surface array, the medium indices with the coatings table, LensInfo, and encounter codes (host/web/gpu/lensBuffers.js).
// Glass dispersion stays on the CPU: indices are evaluated per wavelength and uploaded.

use lensed_core::coatings::{equivalent_layer, resolve_coating_typed, table_reflectance, Coating, CoatingLayer};
use lensed_core::trace::{
    asphere_a2_term, asphere_odd_terms, asphere_rho_scale, asphere_terms, medium_indices, Encounter, ASPHERE_MAX_COEFFICIENTS, ASPHERE_MAX_ODD_COEFFICIENTS,
};
use lensed_core::{Lens, SurfaceType};

use crate::bytes::Words;
use crate::Error;

// Byte size of the Surface struct in trace.wgsl.
pub const SURFACE_BYTES: usize = 160;

// Byte size of the LensInfo uniform in trace.wgsl.
pub const LENS_INFO_BYTES: usize = 96;

// Flag bit marking a reflecting encounter, ENCOUNTER_REFLECT in trace.wgsl.
pub const ENCOUNTER_REFLECT: u32 = 0x8000_0000;

// Bits 20 to 30 of an encounter code hold its groove order as an 11 bit two's complement integer, ENCOUNTER_ORDER_* in trace.wgsl.
pub const ENCOUNTER_ORDER_SHIFT: u32 = 20;
pub const ENCOUNTER_ORDER_MASK: u32 = 0x7ff;

// Coating kinds, COATING_NONE through COATING_TABLE in trace.wgsl.
const COATING_NONE: u32 = 0;
const COATING_QUARTERWAVE: u32 = 1;
const COATING_STACK: u32 = 2;
const COATING_TABLE: u32 = 3;

// A coatings table entry: the layers of a stack, or the measured curve of a table.
enum Entry {
    Stack(Vec<CoatingLayer>),
    Table(Vec<f64>, Vec<f64>),
}

// The stack and table coatings of a lens in surface order as (surface, entry), with presets resolved.
// Entry c of the coatings table belongs to the c-th surface with a stack or table coating.
fn stack_coatings(lens: &Lens) -> Vec<(usize, Entry)> {
    let mut out = vec![];
    for (k, s) in lens.surfaces.iter().enumerate() {
        match resolve_coating_typed(&s.coating) {
            Coating::Stack { layers, .. } => out.push((k, Entry::Stack(layers))),
            Coating::Table { wavelengths_nm, reflectance, .. } => out.push((k, Entry::Table(wavelengths_nm, reflectance))),
            _ => {}
        }
    }
    out
}

// The packed Surface array, packSurfaces in host/web/gpu/lensBuffers.js.
// Words 8 to 11 hold the asphere conic, the cylinder power direction (cos axis, sin axis), and the asphere rhoScale.
// Words 12 to 21 hold the normalized asphere terms B4 to B22, rounded to float32 from float64.
// A biconic holds radiusX in word 1, conicX in word 8, its frame rotation in words 9 and 10, and radiusY and conicY in words 12 and 13.
// Word 22 holds the coatings table entry of a stack or table coating, and word 23 is zero.
// Words 24 to 33 hold the normalized odd asphere terms C3 to C21, word 34 the normalized A2 term B2, both rounded to float32 from float64.
// Word 35 holds the figure error's seed, and words 36 to 39 its ripple amplitude in mm, its ripple wavenumber 2 pi / period in 1 / mm, its irregularity amplitude (rms over FIGURE_NOISE_RMS) in mm, and the inverse of its cell length in 1 / mm, all zero for a perfect surface.
pub fn pack_surfaces(lens: &Lens) -> Vec<u8> {
    let stacks = stack_coatings(lens);
    let stride = SURFACE_BYTES / 4;
    let walls = lens.wall_list();
    let entries = lens.surfaces.len() + if walls.is_empty() { 0 } else { 1 + walls.len() };
    let mut w = Words::zeros(entries * stride);
    for (k, s) in lens.surfaces.iter().enumerate() {
        let o = k * stride;
        w.u(o, s.kind.kernel_kind());
        let curved = matches!(s.kind, SurfaceType::Sphere | SurfaceType::Asphere | SurfaceType::Cylinder);
        w.f(o + 1, if curved { s.radius } else { 0.0 });
        w.f(o + 2, s.vz());
        w.f(o + 3, s.thickness);
        w.f(o + 4, s.semi_diameter);
        let quarter = match &s.coating {
            Coating::Quarterwave { n, lambda, .. } => Some((*n, *lambda)),
            _ => None,
        };
        let stack = stacks.iter().position(|(surface, _)| *surface == k);
        w.u(
            o + 5,
            if let Some(c) = stack {
                match stacks[c].1 {
                    Entry::Stack(_) => COATING_STACK,
                    Entry::Table(..) => COATING_TABLE,
                }
            } else if quarter.is_some() {
                COATING_QUARTERWAVE
            } else {
                COATING_NONE
            },
        );
        if let Some(c) = stack {
            w.u(o + 22, c as u32);
        }
        w.f(o + 6, quarter.map_or(0.0, |q| q.0));
        w.f(o + 7, quarter.map_or(0.0, |q| q.1));
        if s.kind == SurfaceType::Asphere {
            w.f(o + 8, s.conic.unwrap_or(0.0));
            w.f(o + 11, asphere_rho_scale(s));
            let b = asphere_terms(s);
            for i in 0..ASPHERE_MAX_COEFFICIENTS {
                w.f(o + 12 + i, b[i]);
            }
            let odd = asphere_odd_terms(s);
            for i in 0..ASPHERE_MAX_ODD_COEFFICIENTS {
                w.f(o + 24 + i, odd[i]);
            }
            w.f(o + 34, asphere_a2_term(s));
        }
        if let Some(f) = &s.figure {
            w.u(o + 35, f.seed);
            if f.rings_period_mm > 0.0 {
                w.f(o + 36, f.rings_nm * 1e-6);
                w.f(o + 37, 2.0 * std::f64::consts::PI / f.rings_period_mm);
            }
            if f.irregularity_mm > 0.0 {
                w.f(o + 38, f.irregularity_nm * 1e-6 / lensed_core::trace::FIGURE_NOISE_RMS);
                w.f(o + 39, 1.0 / f.irregularity_mm);
            }
        }
        if matches!(s.kind, SurfaceType::Cylinder | SurfaceType::Biconic) {
            let a = s.axis.unwrap_or(0.0);
            w.f(o + 9, a.cos());
            w.f(o + 10, a.sin());
        }
        if s.kind == SurfaceType::Biconic {
            w.f(o + 1, s.radius_x.unwrap_or(0.0));
            w.f(o + 8, s.conic_x.unwrap_or(0.0));
            w.f(o + 12, s.radius_y.unwrap_or(0.0));
            w.f(o + 13, s.conic_y.unwrap_or(0.0));
        }
    }
    // With walls, entry surface count is a zero entry for the sensor plane and entry surface count + 1 + n is wall n (kind 6): radius, zStartMm, length, the radius again, in words 6 and 7 the index of its dielectric and its rms roughness in nanometers, and its surface in words 12 to 15, 22, and 23.
    for (n, wall) in walls.iter().enumerate() {
        let o = (lens.surfaces.len() + 1 + n) * stride;
        let root = wall.reflectance.sqrt();
        w.u(o, SURFACE_WALL);
        w.f(o + 1, wall.radius_mm);
        w.f(o + 2, wall.z_start_mm);
        w.f(o + 3, wall.z_end_mm - wall.z_start_mm);
        w.f(o + 4, wall.radius_mm);
        w.f(o + 6, (1.0 + root) / (1.0 - root));
        w.f(o + 7, wall.roughness_nm);
        // The wall's surface in words 12 to 15, its seed in word 22, and its lattice cells around in word 23, as packSurfaces in host/web/gpu/lensBuffers.js.
        w.f(o + 12, wall.waviness_rad);
        w.f(o + 13, wall.waviness_mm);
        w.f(o + 14, wall.groove_mm);
        w.f(o + 15, wall.groove_depth_um);
        w.u(o + 22, wall.seed);
        w.u(o + 23, lensed_core::wallsurface::wall_cells(wall.radius_mm, wall.waviness_mm));
    }
    w.bytes()
}

// Surface kind of a wall of lens.walls, SURFACE_WALL in trace.wgsl.
const SURFACE_WALL: u32 = 6;

// The coatings table trace.wgsl reads through coatingWord, packCoatings in host/web/gpu/lensBuffers.js.
// Word c is the offset o of entry c; a stack's entry holds at o the layer count L, at o + 1 whether the substrate is the medium after the surface, at o + 2 + l the thickness of layer l in nanometers, and at o + 2 + L + w * L + l the index of layer l at lambdas[w].
// A table's entry holds at o + w the offset of a one layer stack entry for lambdas[w], which follow it in wavelength order: the equivalent layer of the table at lambdas[w] on the substrate's index there, its index in every index word.
pub fn pack_coatings(lens: &Lens, lambdas: &[f64]) -> Vec<f64> {
    let stacks = stack_coatings(lens);
    let waves = lambdas.len();
    let sizes: Vec<usize> = stacks
        .iter()
        .map(|(_, entry)| match entry {
            Entry::Stack(layers) => 2 + layers.len() * (1 + waves),
            Entry::Table(..) => waves * (1 + 3 + waves),
        })
        .collect();
    let total = stacks.len() + sizes.iter().sum::<usize>();
    let mut f = vec![0.0; total];
    let mut o = stacks.len();
    for (c, (surface, entry)) in stacks.iter().enumerate() {
        let flag = if lens.surfaces[*surface].glass.is_air() { 0.0 } else { 1.0 };
        f[c] = o as f64;
        match entry {
            Entry::Stack(layers) => {
                let count = layers.len();
                f[o] = count as f64;
                f[o + 1] = flag;
                for (l, layer) in layers.iter().enumerate() {
                    f[o + 2 + l] = layer.thickness_nm;
                    for (wi, &lambda) in lambdas.iter().enumerate() {
                        f[o + 2 + count + wi * count + l] = layer.index_at(lambda);
                    }
                }
            }
            Entry::Table(wavelengths, reflectance) => {
                for (wi, &lambda) in lambdas.iter().enumerate() {
                    let sub = o + waves + wi * (3 + waves);
                    let ns = medium_indices(lens, lambda).map_or(f64::NAN, |m| if flag == 1.0 { m[surface + 1] } else { m[*surface] });
                    let layer = equivalent_layer(table_reflectance(wavelengths, reflectance, lambda), ns, lambda);
                    f[o + wi] = sub as f64;
                    f[sub] = 1.0;
                    f[sub + 1] = flag;
                    f[sub + 2] = layer.thickness_nm;
                    for slot in 0..waves {
                        f[sub + 3 + slot] = layer.n.unwrap_or(f64::NAN);
                    }
                }
            }
        }
        o += sizes[c];
    }
    f
}

// Medium indices for every wavelength, media[w * (surfaceCount + 1) + k], followed by the coatings table, packMedia in host/web/gpu/lensBuffers.js.
pub fn pack_media(lens: &Lens, lambdas: &[f64]) -> Result<Vec<u8>, Error> {
    let mut out: Vec<f64> = vec![];
    for &lambda in lambdas {
        out.extend(medium_indices(lens, lambda)?);
    }
    out.extend(pack_coatings(lens, lambdas));
    Ok(crate::bytes::f64_as_f32_bytes(&out))
}

// The LensInfo uniform, packLensInfo in host/web/gpu/lensBuffers.js.
// The sensor reflectance and IR cut filter come from lens.sensor_plane; both are 0 for a lens without it, and the filter's reflectance is 0 when it is off.
pub fn pack_lens_info(lens: &Lens, wave_count: usize, sensor_z: f64) -> Vec<u8> {
    let mut w = Words::zeros(LENS_INFO_BYTES / 4);
    let stop = lens.stop_index();
    w.u(0, lens.surfaces.len() as u32);
    // stopIndex returns -1 for a lens without a stop.
    w.u(1, stop.map_or(u32::MAX, |s| s as u32));
    w.u(2, wave_count as u32);
    w.f(4, sensor_z);
    w.f(5, stop.map_or(0.0, |s| lens.surfaces[s].semi_diameter));
    let plane = lens.sensor_plane.as_ref();
    w.f(6, plane.map_or(0.0, |p| p.reflectance));
    let ir = plane.map(|p| &p.ir_cut);
    w.f(8, ir.map_or(0.0, |i| if i.enabled { i.reflectance } else { 0.0 }));
    w.f(9, ir.map_or(0.0, |i| i.edge_nm));
    w.f(10, ir.map_or(1.0, |i| i.width_nm));
    // The active area of the sensor plane, zero for the plane without an edge.
    if let Some(a) = plane.and_then(|p| p.active_area) {
        w.f(12, a.half_width);
        w.f(13, a.half_height);
        w.f(14, a.x);
        w.f(15, a.y);
    }
    // Word 11 is the number of walls, whose entries follow the sensor plane entry in the Surface array.
    w.f(11, lens.wall_list().len() as f64);
    // The iris front face: the blade count in word 3, the face reflectance in word 7, and the barrel radius over the stop semi diameter, rotation, roundness, and scale in words 16 to 19.
    if let (Some(face), Some(s)) = (lens.iris_face.as_ref(), stop) {
        w.u(3, face.blades);
        w.f(7, face.reflectance);
        w.f(16, face.barrel_radius / lens.surfaces[s].semi_diameter);
        w.f(17, face.rotation);
        w.f(18, face.roundness);
        w.f(19, face.scale);
    }
    // Words 20 and 21 are the lens hood's front opening, its z and radius in mm, packLensInfo in host/web/gpu/lensBuffers.js; a radius of 0 is no hood.
    if let Some(h) = lens.hood_aperture {
        w.f(20, h.z);
        w.f(21, h.radius);
    }
    w.bytes()
}

// Encodes an encounter sequence as u32 codes, encodeEncounters in host/web/gpu/lensBuffers.js.
pub fn encode_encounters(sequence: &[Encounter]) -> Vec<u32> {
    sequence
        .iter()
        .map(|e| e.surface as u32 | (((e.order as u32) & ENCOUNTER_ORDER_MASK) << ENCOUNTER_ORDER_SHIFT) | if e.reflect { ENCOUNTER_REFLECT } else { 0 })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lensed_core::Rig;
    use serde_json::json;

    // The packed words of an asphere with odd terms and A2, the surfaces of the packSurfaces test in tests/surfaces.test.js with glass after the asphere so the rig focuses.
    #[test]
    fn pack_surfaces_lays_out_the_odd_and_a2_asphere_terms() {
        let mut rig = lensed_core::rig::default_rig_value();
        rig["lens"] = json!({ "surfaces": [
            { "type": "asphere", "radius": 20, "conic": -0.5, "coefficients": [1, 2, 3, 4], "oddCoefficients": [5, 0, 6], "a2": 0.01, "thickness": 1, "glass": "N-BK7", "semiDiameter": 5 },
            { "type": "cylinder", "radius": -30, "axis": std::f64::consts::FRAC_PI_2, "thickness": 1, "glass": "air", "semiDiameter": 5 },
            { "type": "stop", "radius": 0, "thickness": 1, "glass": "air", "semiDiameter": 5 },
        ] });
        // The lens focuses paraxially only: every real ray past the axis region crosses the axis in front of the last surface, so the sensor sits on the paraxial image.
        rig["sensor"]["focusPlane"] = json!("paraxial");
        let rig = Rig::from_value(&rig).expect("rig");
        let bytes = pack_surfaces(&rig.lens);
        assert_eq!(SURFACE_BYTES, 160);
        assert_eq!(bytes.len(), 3 * SURFACE_BYTES);
        let f: Vec<f32> = bytes.chunks(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let u: Vec<u32> = bytes.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        assert_eq!([u[0], u[40], u[80]], [3, 4, 2]);
        let even: Vec<f32> =
            [625.0, 2.0 * 5f64.powi(6), 3.0 * 5f64.powi(8), 4.0 * 5f64.powi(10), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0].iter().map(|&v| v as f32).collect();
        assert_eq!(&f[12..22], &even[..]);
        let odd: Vec<f32> = [5.0 * 125.0, 0.0, 6.0 * 5f64.powi(7), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.25].iter().map(|&v| v as f32).collect();
        assert_eq!(&f[24..35], &odd[..]);
        // No figure error: seed and figure words zero.
        assert_eq!(u[35], 0);
        assert_eq!(&f[36..40], &[0.0f32; 4][..]);
        assert_eq!(&f[40 + 24..40 + 40], &[0.0f32; 16][..]);
    }
}
