// The defocused disks of drops and diffuse dust on the front element and on a pane in front of the lens (lensed-pack stages::disks, kernels/contamination.wgsl fsDropSource and fsDisks).
// Each case packs a scene with one source, draws the contamination layer with and without the disk tables, and takes the difference as the disks.
// The disks must agree pixel by pixel with the CPU reference of the same tables (disks::disk_glow_at and disks::drops_light_at), and their energy with a sum over the particles and the pixels whose rays, traced through the lens with every rim and the iris, pass, so the pass table and its interpolation are checked against the trace.
// The trace takes each particle as a disc of its radius: 32 points of equal weight on 4 rings of equal area, 8 to a ring, or its center for a speck of 0.05 mm or less.
// The disks never carry more than the light the particles take times the share their angular function sends on (the drop cone's share, or 1 for the Lambertian lobe of the share `diffuse`).
// On the Singlet, whose first surface is the stop, every particle that lights the frame lies inside the beam, so the frame with drops must not exceed the frame without them.
// Runs on the first backend with an adapter.

use std::path::PathBuf;

use lensed_core::trace::{encounter_sequence, medium_indices, propagate_to_z, surface_sag_z, trace_sequence};
use lensed_core::Rig;
use lensed_gpu::{Engine, EngineOptions, LayerRequest};
use lensed_pack::scene::{DustDisks, PackedScene};
use lensed_pack::stages::disks::{self, Cone, DiskFrame, DiskGlow, DiskParticle, DiskSource, DiskTable};
use lensed_pack::{gate, pack_scene, SceneInput};

const SIZE: [u32; 2] = [240, 160];

fn scene(lens: &str, f_number: f64, dir_deg: [f64; 2], drops: bool, dust: bool) -> SceneInput {
    scene_with(lens, f_number, dir_deg, drops, dust, Place::Front)
}

// Where `scene_with` puts the particles: on the front element, the drops on a pane 30 mm in front of the lens, or the dust on lens surface 1 (its air side).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Front,
    Pane,
    Inner,
}

// The scene of `scene`, with the particles at `place`.
fn scene_with(lens: &str, f_number: f64, dir_deg: [f64; 2], drops: bool, dust: bool, place: Place) -> SceneInput {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut raw: serde_json::Value = if lens == "default" {
        lensed_core::rig::default_rig_value()
    } else {
        serde_json::from_str(&std::fs::read_to_string(root.join(lens)).unwrap()).unwrap()
    };
    raw["sensor"]["cols"] = serde_json::json!(SIZE[0]);
    raw["sensor"]["rows"] = serde_json::json!(SIZE[1]);
    raw["iris"]["fNumber"] = serde_json::json!(f_number);
    let mut input = gate::scene("emitter", &raw, &["contamination"], 1, 3).expect("gate scene");
    let c = &mut input.rig.contamination;
    c.enabled = drops || dust;
    for side in [&mut c.front, &mut c.rear] {
        side.dust.enabled = false;
        side.scratches.enabled = false;
        side.smudge.enabled = false;
        side.haze.enabled = false;
        side.drops.enabled = false;
    }
    c.front.drops.enabled = drops && place == Place::Front;
    c.front.drops.coverage = 0.1;
    c.pane.drops.enabled = drops && place == Place::Pane;
    c.pane.drops.coverage = 0.01;
    c.pane.distance_mm = 30.0;
    c.front.dust.enabled = dust && place == Place::Front;
    c.front.dust.min_size_um = 150.0;
    c.front.dust.diffuse = 0.5;
    c.inner.surface = 1;
    c.inner.dust.enabled = dust && place == Place::Inner;
    c.inner.dust.min_size_um = 150.0;
    c.inner.dust.diffuse = 0.5;
    input.emitters = vec![gate::emitter_at(dir_deg[0], dir_deg[1], 0.25, 2000.0)];
    input.rig = input.rig.normalize().expect("normalized rig");
    input
}

fn layer(engine: &mut Engine, packed: PackedScene, name: &str) -> Vec<f32> {
    engine.set_scene(packed).expect("set_scene");
    let set = engine.read_layers(&LayerRequest::only(&[name.to_string()], false)).expect("read_layers");
    set.layers[0].floats()
}

fn floats(b: &[u8]) -> Vec<f32> {
    b.chunks(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

// The tables of a packed disk section, read back.
struct Tables {
    efl: f64,
    sensor: [f64; 2],
    pixel: f64,
    dust: [f64; 3],
    // The front element's table, then the inner surface's.
    tables: Vec<DiskTable>,
    particles: Vec<DiskParticle>,
    sources: Vec<DiskSource>,
    // How many of the sources, first in the list, carry speckle.
    points: usize,
    // The cone of each class: the front element's drops and the pane's.
    cones: Vec<Cone>,
    // The z of the table's plane relative to the first surface's vertex.
    plane: f64,
}

fn tables(d: &DustDisks, rig: &Rig) -> Tables {
    let p = floats(&d.params.0);
    let particles = floats(&d.particles.0)
        .chunks(disks::DISK_PARTICLE_FLOATS)
        .take(d.particle_count as usize)
        .map(|c| DiskParticle {
            x: c[0] as f64,
            y: c[1] as f64,
            drop: c[2] as f64,
            dust: c[3] as f64,
            radius: c[4] as f64,
            h: c[5] as f64,
            class: c[6] as usize,
            table: c[7] as usize,
            count: c[8] as f64,
        })
        .collect();
    let sources = floats(&d.sources.0)
        .chunks(8)
        .take(d.source_count as usize)
        .map(|c| DiskSource { x: c[0] as f64, y: c[1] as f64, edge: c[2] as f64, color: [c[4] as f64, c[5] as f64, c[6] as f64] })
        .collect();
    let texels = p[7].to_bits() as usize;
    let cone = floats(&d.cone.0);
    let cones = (0..disks::DISK_CONE_CLASSES)
        .map(|c| {
            let o = c * (texels + 1);
            Cone { max: cone[o] as f64, share: 0.0, bins: cone[o + 1..o + 1 + texels].iter().map(|&v| v as f64).collect() }
        })
        .collect();
    let data: Vec<f32> = d.table.0.chunks(2).map(|c| half::f16::from_le_bytes([c[0], c[1]]).to_f32()).collect();
    let nodes = d.table_nodes as usize;
    let tw = floats(&d.tables.0);
    let count = tw.len() / disks::DISK_TABLE_FLOATS;
    let tables = (0..count)
        .map(|i| {
            let v = &tw[i * disks::DISK_TABLE_FLOATS..];
            let base = v[4] as usize;
            let end = if i + 1 < count { tw[(i + 1) * disks::DISK_TABLE_FLOATS + 4] as usize } else { d.table_layers as usize };
            let layers = end - base;
            DiskTable {
                tau_max: v[3] as f64,
                sd: v[2] as f64,
                z: 0.0,
                surface: 0,
                start: 0,
                a: v[0] as f64,
                b: v[1] as f64,
                nodes,
                channels: layers / (p[4] as usize),
                data: data[base * nodes * nodes * 4..end * nodes * nodes * 4].to_vec(),
            }
        })
        .collect();
    Tables {
        efl: p[2] as f64,
        sensor: [p[0] as f64, p[1] as f64],
        pixel: p[13] as f64,
        dust: [p[16] as f64, p[17] as f64, p[18] as f64],
        tables,
        particles,
        sources,
        points: p[19] as usize,
        cones,
        plane: disks::disk_plane(rig, p[3] as f64).0,
    }
}

// The sensor point in mm of pixel (col, row).
fn sensor_point(t: &Tables, col: usize, row: usize) -> [f64; 2] {
    [(0.5 - (col as f64 + 0.5) / SIZE[0] as f64) * t.sensor[0], ((row as f64 + 0.5) / SIZE[1] as f64 - 0.5) * t.sensor[1]]
}

// The disks of one pixel from its particle weights per color channel, the drops' per cone class.
fn value(t: &Tables, x: [f64; 2], g: DiskGlow) -> [f64; 3] {
    let r = x[0].hypot(x[1]);
    let omega = disks::pixel_solid_angle(r, t.efl);
    let lobe = (r / t.efl).atan().cos() / std::f64::consts::PI;
    let mut out = [0.0; 3];
    for (k, cone) in t.cones.iter().enumerate() {
        let light = disks::drops_light_at(cone, &t.sources, t.efl, x[0], x[1]);
        for c in 0..3 {
            out[c] += g.drops[k][c] * light[c];
        }
    }
    [0, 1, 2].map(|c| omega * (out[c] + (g.dust[c] * t.dust[c] + g.dust_speckle[c]) * lobe) + g.inner[c] * t.dust[c] + g.inner_speckle[c])
}

// Whether the ray of an inner surface's speck at (px, py, z) in the direction of tangent (tx, ty), traced through the surfaces from `start` with every rim clipping, passes the iris and reaches the sensor.
#[allow(clippy::too_many_arguments, clippy::neg_cmp_op_on_partial_ord)]
fn passes_inner(rig: &Rig, n: &[f64], start: usize, scale: f64, px: f64, py: f64, z: f64, tx: f64, ty: f64) -> bool {
    use lensed_core::trace::{intersect_surface, normalize, refract, surface_normal};
    let lens = &rig.lens;
    let mut d = normalize(&[tx, ty, 1.0]);
    let mut pos = [px, py, z];
    let mut pass = false;
    for (k, s) in lens.surfaces.iter().enumerate().skip(start) {
        let t = intersect_surface(s, &pos, &d);
        if !(t >= 0.0) {
            return false;
        }
        pos = [pos[0] + t * d[0], pos[1] + t * d[1], pos[2] + t * d[2]];
        let r = pos[0].hypot(pos[1]);
        if s.kind == lensed_core::lens::SurfaceType::Stop {
            let (u, v) = (pos[0] / s.semi_diameter, pos[1] / s.semi_diameter);
            pass = u.hypot(v) <= 1.0 && u.hypot(v) <= lensed_core::iris_edge_radius(&rig.iris, scale, v.atan2(u));
            if !pass {
                return false;
            }
            if n[k] == n[k + 1] {
                continue;
            }
        } else if r > s.semi_diameter {
            return false;
        }
        match refract(&d, &surface_normal(s, &pos), n[k], n[k + 1]) {
            Some(o) => d = normalize(&o),
            None => return false,
        }
    }
    pass && d[2] > 0.0
}

// Whether the ray from point (px, py, z) in the direction of field tangent (tx, ty) passes every rim and the iris; z is the sag of the first surface there for a particle on it.
#[allow(clippy::too_many_arguments)]
fn passes(rig: &Rig, n: &[f64], seq: &[lensed_core::trace::Encounter], scale: f64, px: f64, py: f64, z: Option<f64>, tx: f64, ty: f64) -> bool {
    let lens = &rig.lens;
    let m = (tx * tx + ty * ty + 1.0).sqrt();
    let d = [tx / m, ty / m, 1.0 / m];
    let z = z.unwrap_or_else(|| surface_sag_z(&lens.surfaces[0], px, py));
    let o = [px - d[0], py - d[1], z - d[2]];
    let r = trace_sequence(lens, &o, &d, 550.0, n, seq, false);
    match r.stop_uv.filter(|_| r.alive) {
        Some([u, v]) => {
            let rho = u.hypot(v);
            rho <= 1.0 && rho <= lensed_core::iris_edge_radius(&rig.iris, scale, v.atan2(u)) && propagate_to_z(&r.pos, &r.dir, rig.sensor.z.mm()).is_some()
        }
        None => false,
    }
}

struct Case {
    disks: Vec<f32>,
    with_disks: Vec<f32>,
    beauty: f64,
    tables: Tables,
}

fn draw(engine: &mut Engine, input: &SceneInput) -> Case {
    let packed = pack_scene(input).expect("pack");
    let section = packed.stages.dust.as_ref().and_then(|d| d.lens.as_ref()).and_then(|l| l.disks.clone()).expect("a disk section");
    let tables = tables(&section, &input.rig);
    let with_disks = layer(engine, packed.clone(), "contamination");
    let beauty: f64 = layer(engine, packed.clone(), "beauty").iter().map(|&v| v as f64).sum();
    let mut bare = packed;
    bare.stages.dust.as_mut().unwrap().lens.as_mut().unwrap().disks = None;
    let without = layer(engine, bare, "contamination");
    let disks = with_disks.iter().zip(&without).map(|(a, b)| a - b).collect();
    Case { disks, with_disks, beauty, tables }
}

#[test]
fn defocused_disks_match_the_reference_and_the_trace() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    let cases = [
        ("lenses/dgauss.50mm.json", 8.0, Place::Front),
        ("lenses/dgauss.50mm.json", 2.0, Place::Front),
        ("lenses/distagon-1973.28mm.json", 8.0, Place::Front),
        ("lenses/distagon-1973.28mm.json", 8.0, Place::Pane),
        ("lenses/distagon-1973.28mm.json", 8.0, Place::Inner),
        ("lenses/dgauss.50mm.json", 4.0, Place::Inner),
    ];
    for (lens, f_number, place) in cases {
        for (drops, dust) in [(true, false), (false, true)] {
            if (place == Place::Pane && !drops) || (place == Place::Inner && !dust) {
                continue;
            }
            let input = scene_with(lens, f_number, [6.0, 4.0], drops, dust, place);
            let c = draw(&mut engine, &input);
            let t = &c.tables;
            let frame = DiskFrame {
                tables: &t.tables,
                particles: &t.particles,
                iris: &input.rig.iris,
                scale: lensed_pack::optics::iris_scale_of(&input.rig).unwrap(),
                efl: t.efl,
                pixel_mm: t.pixel,
                stop: disks::disk_stop(&input.rig),
                lambdas: disks::disk_wavelengths(&input.rig),
                sources: &t.sources,
                points: t.points,
            };
            let area = t.pixel * t.pixel;
            let n = medium_indices(&input.rig.lens, 550.0).unwrap();
            // The trace runs each color channel at its wavelength, as the table is traced.
            let channel_n: Vec<Vec<f64>> = disks::disk_wavelengths(&input.rig).iter().map(|&l| medium_indices(&input.rig.lens, l).unwrap()).collect();
            let seq = encounter_sequence(&input.rig.lens, None).unwrap();
            let scale = frame.scale;
            let (mut cpu_sum, mut gpu_sum, mut traced_sum, mut peak, mut worst) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
            let mut cpu = vec![[0.0f64; 3]; (SIZE[0] * SIZE[1]) as usize];
            for row in 0..SIZE[1] as usize {
                for col in 0..SIZE[0] as usize {
                    let x = sensor_point(t, col, row);
                    let v = value(t, x, disks::disk_glow_at(&frame, x[0], x[1]));
                    // The trace is taken at every second pixel along each axis, each standing for four.
                    let mut traced = [0.0; 3];
                    if row % 2 == 0 && col % 2 == 0 {
                        let mut g = DiskGlow { drops: [[0.0; 3]; disks::DISK_CONE_CLASSES], dust: [0.0; 3], inner: [0.0; 3], dust_speckle: [0.0; 3], inner_speckle: [0.0; 3] };
                        let j = input.rig.contamination.inner.surface as usize;
                        let start = disks::inner_start(&input.rig, j);
                        for (index, p) in t.particles.iter().enumerate() {
                            // A speck far smaller than a pixel's footprint over the element is traced at its center.
                            let points = if p.radius > 0.05 { 32 } else { 1 };
                            for (ch, cn) in channel_n.iter().enumerate() {
                                let mut share = 0.0;
                                for k in 0..points {
                                    let rr = if points == 1 { 0.0 } else { p.radius * ((k / 8) as f64 * 0.25 + 0.125).sqrt() };
                                    let a = std::f64::consts::PI * ((k % 8) as f64 + 0.5 * (k / 8) as f64) / 4.0;
                                    // A particle off the first surface starts at its own plane, h in front of the table's.
                                    let (qx, qy) = (p.x + rr * a.cos(), p.y + rr * a.sin());
                                    let hit = if p.table == 1 {
                                        // An inner speck sits on surface j at its sag; its direction toward the pixel is (x - a P) / b of its table.
                                        let tb = &t.tables[1];
                                        let z = input.rig.lens.surfaces[j].vz() + disks::surface_sag(&input.rig, j, qx, qy);
                                        passes_inner(&input.rig, cn, start.unwrap(), scale, qx, qy, z, (x[0] - tb.a * p.x) / tb.b, (x[1] - tb.a * p.y) / tb.b)
                                    } else {
                                        let z = if p.class == 0 { None } else { Some(input.rig.lens.surfaces[0].vz() + t.plane - p.h) };
                                        passes(&input.rig, cn, &seq, scale, qx, qy, z, x[0] / t.efl, x[1] / t.efl)
                                    };
                                    if hit {
                                        share += 1.0 / points as f64;
                                    }
                                }
                                // The speckle of the speck's light, which the trace does not draw: every point source's color times its speckle term.
                                let tb = &t.tables[p.table];
                                let mut speckle = 0.0;
                                if p.dust > 0.0 && share > 0.0 && p.count <= 1.0 {
                                    for s in &t.sources[..t.points] {
                                        speckle += s.color[ch]
                                            * disks::speckle_term(p.radius, index as u32, (x[0] - s.x) / tb.b, (x[1] - s.y) / tb.b, s.edge / tb.b.abs(), &frame.lambdas, ch);
                                    }
                                }
                                if p.table == 1 {
                                    let tt = ((x[0] - tb.a * p.x) / tb.b).hypot((x[1] - tb.a * p.y) / tb.b);
                                    let lobe = 1.0 / (std::f64::consts::PI * tb.b * tb.b * (1.0 + tt * tt).powi(2));
                                    g.inner[ch] += share * p.dust * lobe;
                                    g.inner_speckle[ch] += share * p.dust * lobe * speckle;
                                } else {
                                    g.drops[p.class][ch] += share * p.drop;
                                    g.dust[ch] += share * p.dust;
                                    g.dust_speckle[ch] += share * p.dust * speckle;
                                }
                            }
                        }
                        traced = value(t, x, g).map(|v| 4.0 * v);
                    }
                    let i = row * SIZE[0] as usize + col;
                    cpu[i] = v;
                    for ch in 0..3 {
                        cpu_sum += v[ch];
                        traced_sum += traced[ch];
                        gpu_sum += c.disks[i * 3 + ch] as f64;
                        peak = peak.max(c.disks[i * 3 + ch] as f64);
                    }
                }
            }
            // Pixels whose GPU value differs from the CPU reference by more than 2 percent of the peak.
            let mut off = 0usize;
            for (i, v) in cpu.iter().enumerate() {
                for (ch, &want) in v.iter().enumerate() {
                    let d = (c.disks[i * 3 + ch] as f64 - want).abs();
                    worst = worst.max(d);
                    if d > 0.02 * peak {
                        off += 1;
                    }
                }
            }
            let off_share = off as f64 / (cpu.len() * 3) as f64;
            println!(
                "{lens} f/{f_number} {place:?} drops {drops} dust {dust}: GPU energy {:.5e}, CPU {:.5e} ({:+.4}), traced {:.5e} ({:+.4}), peak {:.4e}, largest difference {:.3e} of the peak, {:.5} of the values beyond 2 percent",
                gpu_sum * area, cpu_sum * area, gpu_sum / cpu_sum - 1.0, traced_sum * area, gpu_sum / traced_sum - 1.0, peak, worst / peak, off_share
            );
            assert!(peak > 0.0, "{lens}: the disks draw nothing");
            assert!((gpu_sum / cpu_sum - 1.0).abs() < 2e-3, "{lens}: the GPU disks hold {gpu_sum:.6e} against {cpu_sum:.6e} on the CPU");
            assert!(off_share < 5e-3, "{lens}: {off_share:.4} of the values differ from the CPU by more than 2 percent of the peak");
            assert!((gpu_sum / traced_sum - 1.0).abs() < 0.03, "{lens}: the disks hold {gpu_sum:.6e} against {traced_sum:.6e} from the trace");
            // The light the particles take: the cone's share (at most 1) is in its bins and the dust's diffuse share in its weights.
            let taken: f64 = t.particles.iter().map(|p| p.drop).sum::<f64>() * t.sources.iter().map(|s| s.color.iter().sum::<f64>()).sum::<f64>()
                + t.particles.iter().map(|p| p.dust).sum::<f64>() * t.dust.iter().sum::<f64>();
            println!("  energy over the light the particles send on: {:.4}", gpu_sum * area / taken);
            assert!(gpu_sum * area <= taken, "{lens}: the disks carry {:.6e}, more than the particles send on ({taken:.6e})", gpu_sum * area);
            // Particles outside the source's beam light the frame with light the rims and the iris would have stopped, so the frame may exceed the clean frame by at most the light those particles take.
            let clean = scene_with(lens, f_number, [6.0, 4.0], false, false, place);
            let clean_sum: f64 = layer(&mut engine, pack_scene(&clean).unwrap(), "beauty").iter().map(|&v| v as f64).sum();
            let e = &input.emitters[0];
            let (tx, ty) = (e.dir[0] / e.dir[2], e.dir[1] / e.dir[2]);
            let outside: f64 = t
                .particles
                .iter()
                .filter(|p| {
                    // An inner surface's speck counts as outside the beam: its light reaches the frame by other paths than the source's.
                    p.table == 1
                        || !passes(
                            &input.rig,
                            &n,
                            &seq,
                            scale,
                            p.x,
                            p.y,
                            if p.class == 0 { None } else { Some(input.rig.lens.surfaces[0].vz() + t.plane - p.h) },
                            tx,
                            ty,
                        )
                })
                .map(|p| p.drop * t.sources.iter().map(|s| s.color.iter().sum::<f64>()).sum::<f64>() + p.dust * t.dust.iter().sum::<f64>())
                .sum();
            let sensor_px = (input.rig.sensor.width / SIZE[0] as f64) * (input.rig.sensor.height / SIZE[1] as f64);
            let excess = (c.beauty - clean_sum) * sensor_px;
            println!("  frame over the clean frame {:.6}, excess {:.4e} against the light outside the beam {:.4e}", c.beauty / clean_sum, excess, outside);
            assert!(
                excess <= outside + 1e-4 * clean_sum * sensor_px,
                "{lens}: the frame exceeds the clean frame by {excess:.6e}, more than the particles outside the beam take ({outside:.6e})"
            );
            let _ = c.with_disks.len();
        }
    }
}

#[test]
fn drops_inside_the_beam_never_add_light() {
    let backend = lensed_gpu::gpu::available_backends().expect("backends").into_iter().next().expect("an adapter");
    let mut engine = Engine::on_backends(EngineOptions::default(), Some(backend)).expect("engine");
    for f_number in [2.8, 8.0] {
        let clean = scene("default", f_number, [0.0, 0.0], false, false);
        let clean_sum: f64 = layer(&mut engine, pack_scene(&clean).unwrap(), "beauty").iter().map(|&v| v as f64).sum();
        let mut input = scene("default", f_number, [0.0, 0.0], true, false);
        let w = &mut input.rig.contamination.front.drops;
        w.coverage = 0.4;
        w.radius_min_mm = 0.1;
        w.radius_max_mm = 0.5;
        input.rig = input.rig.normalize().unwrap();
        let c = draw(&mut engine, &input);
        let disks: f64 = c.disks.iter().map(|&v| v as f64).sum();
        let ratio = c.beauty / clean_sum;
        println!(
            "Singlet f/{f_number}: frame with drops {:.6e} against {clean_sum:.6e}, ratio {ratio:.6}, disks {:.4} of the frame",
            c.beauty,
            disks / c.beauty
        );
        assert!(disks > 0.0, "the drops draw no disks");
        assert!(ratio <= 1.0 + 1e-4, "f/{f_number}: the frame with drops holds {ratio:.6} of the clean frame");
    }
}
