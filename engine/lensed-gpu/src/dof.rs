// Depth of field of a layered plate through the lens (rig.depthOfField): the host of kernels/dof.wgsl, kernels/dof_conv.wgsl, and kernels/dof_fft.wgsl.
// render convolves each depth band's light and coverage with kernels traced through the lens at every wavelength, composites the bands over each other nearest in front, in full mode splats the brightest pixels one by one, and reads back the frame.
// The per frame values come from lensed_pack::stages::depth_of_field; docs/schema/depthoffield.md describes the method and its constants.

use std::cell::RefCell;
use std::collections::HashMap;

use lensed_core::progress::{Progress, CANCELED};
use lensed_core::Rig;
use lensed_pack::scene::DepthOfField as DofFrame;
use lensed_pack::stages::depth_of_field::{dof_exact_share, dof_extent_nodes, dof_flat_points, dof_frame, DofExtents, DofFlatField, DofFlatPoint, DofGeometry, DofShot};

use crate::gpu::Gpu;
use crate::kernels::Kernels;
use crate::Error;

use crate::budget::{DofSizes, DOF_CHIEF_NODES as CHIEF_NODES, DOF_CONV_N_MAX as CONV_N_MAX, DOF_HIZ_LEVELS as HIZ_LEVELS, DOF_MESH_CHUNK as MESH_CHUNK, DOF_TILE_MAX, DOF_WORDS};
// Largest mesh cell of the exact splat's raster in output pixels.
const MESH_CELL_PX: f32 = 1.5;
// A source's own layer is skipped by its visibility walk where nearer than this factor times its inverse depth.
const SELF_TOL: f32 = 1.05;
// Activity cells of the convolution, in output pixels.
const CELL_OUT: f64 = 128.0;
// Kernel batches of the band passes the GPU may hold at once; the renderer waits for the oldest beyond this, counts it finished, and asks whether the frame is canceled.
const BATCHES_IN_FLIGHT: usize = 2;
// Window side and scale (window pixels per output pixel) of the kernels of the flat field of depthOfField.compensateVignetting, which hold an in focus kernel 64 output pixels from its chief ray.
const FLAT_WINDOW: usize = 64;
const FLAT_SCALE: f32 = 0.5;
// Window side of the center kernel that normalizes every kernel.
const CENTER_N: usize = 256;
// Rays per axis of the pupil grid of the center kernel, whose sum normalizes the frame.
const CENTER_PUPIL_GRID: usize = 128;
// The kernel extent table starts at this entry of the band geometry buffer (EXT_BASE in kernels/dof.wgsl), and holds at most this many depth bands.
use crate::budget::{DOF_EXT_BASE as EXT_BASE, DOF_EXT_MAX_BANDS as EXT_MAX_BANDS};
// The field nodes lie at most the output's shorter side over this count apart, so a small frame still samples the vignetting across the field.
pub const DOF_MIN_NODES_ACROSS: f64 = 6.0;
pub use crate::budget::{replication as plate_replication, DOF_MAX_PLATE_REPLICATION, DOF_REPLICATED_PLATE_PER_OUT};

// A layered plate: up to three layers nearest first, premultiplied RGBA and inverse depth per pixel (1 / m from the plate camera center, 0 at infinity, -1 where a pixel holds nothing).
// id names the plate's content; a render with the id of the plate held does not upload it again.
pub struct DofPlate {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub rgba: Vec<f32>,
    pub inv_z: Vec<f32>,
}

impl DofPlate {
    // Inverse depth from a depth in mm along the axis from the plate camera center: 0 at infinity (depth not finite or not positive), -1 where the pixel holds no light and no coverage.
    pub fn inverse_depth(depth_mm: f32, rgba: [f32; 4]) -> f32 {
        if rgba[0] <= 0.0 && rgba[1] <= 0.0 && rgba[2] <= 0.0 && rgba[3] <= 0.0 {
            return -1.0;
        }
        if depth_mm.is_finite() && depth_mm > 0.0 {
            1000.0 / depth_mm
        } else {
            0.0
        }
    }
}

// Times of the last render's parts in seconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct DofTimes {
    pub setup: f64,
    pub conv: f64,
    pub exact: f64,
    // The flat field: its trace, and with depthOfField.compensateVignetting its application.
    pub flat: f64,
    pub total: f64,
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn f(v: f64) -> u32 {
    (v as f32).to_bits()
}

// The sizes a Held set is made for: output and plate sizes, plate layers, wavelengths, pupil samples, dust bytes, and kernels per batch.
type Key = (u32, u32, u32, u32, u32, usize, usize, usize, usize);

// The buffers of one geometry (plate and output sizes, wavelengths, settings); a buffer only a bind group reads is held here with the others.
#[allow(dead_code)]
struct Held {
    key: Key,
    plate_id: u64,
    surfaces: wgpu::Buffer,
    media: wgpu::Buffer,
    encounters: wgpu::Buffer,
    waves: wgpu::Buffer,
    lens_info: wgpu::Buffer,
    cfg: wgpu::Buffer,
    cfg_k: wgpu::Buffer,
    plate_rgba: wgpu::Buffer,
    plate_inv_z: wgpu::Buffer,
    // The hideable shares of the plate (dof_hideable), and the plate id and parallax rate bits they were found for.
    plate_hideable: wgpu::Buffer,
    hideable_key: Option<(u64, u64)>,
    scattered: wgpu::Buffer,
    stats: wgpu::Buffer,
    frame: wgpu::Buffer,
    hiz: wgpu::Buffer,
    mesh_verts: wgpu::Buffer,
    mesh_strides: wgpu::Buffer,
    src_recs: wgpu::Buffer,
    kernel_recs: wgpu::Buffer,
    chief: wgpu::Buffer,
    conv_src: wgpu::Buffer,
    band_list: wgpu::Buffer,
    band_geom: wgpu::Buffer,
    band_work: wgpu::Buffer,
    conv_side: wgpu::Buffer,
    slots: wgpu::Buffer,
    dust: wgpu::Buffer,
    kernel_acc: wgpu::Buffer,
    fft_data: wgpu::Buffer,
    accum: [wgpu::Buffer; 4],
    // The band image, the composite of the bands, and the coverage sums per output pixel.
    layer: [wgpu::Buffer; 3],
    tile_info: wgpu::Buffer,
    conv_params: wgpu::Buffer,
    g0: wgpu::BindGroup,
    g1: wgpu::BindGroup,
    g1k: wgpu::BindGroup,
    gc: [wgpu::BindGroup; 4],
    lit_sources: usize,
    // The plate pixels the band list holds two entries for.
    band_capacity: usize,
    band_work_words: usize,
    // The byte lengths of the lens tables the set was made for: surfaces, media, encounters, wavelengths, and lens info.
    lens_bytes: [usize; 5],
}

impl Held {
    // Every buffer of the set by label, and its textures (none).
    fn resources(&self) -> (Vec<(&'static str, wgpu::Buffer)>, Vec<wgpu::Texture>) {
        let mut buffers = vec![
            ("dofSurfaces", self.surfaces.clone()),
            ("dofMedia", self.media.clone()),
            ("dofEncounters", self.encounters.clone()),
            ("dofWaves", self.waves.clone()),
            ("dofLensInfo", self.lens_info.clone()),
            ("dofCfg", self.cfg.clone()),
            ("dofCfgKernel", self.cfg_k.clone()),
            ("dofPlateRgba", self.plate_rgba.clone()),
            ("dofPlateInvZ", self.plate_inv_z.clone()),
            ("dofPlateHideable", self.plate_hideable.clone()),
            ("dofScattered", self.scattered.clone()),
            ("dofStats", self.stats.clone()),
            ("dofFrame", self.frame.clone()),
            ("dofHiz", self.hiz.clone()),
            ("dofMeshVerts", self.mesh_verts.clone()),
            ("dofMeshStrides", self.mesh_strides.clone()),
            ("dofSrcRecs", self.src_recs.clone()),
            ("dofKernelRecs", self.kernel_recs.clone()),
            ("dofChief", self.chief.clone()),
            ("dofConvSrc", self.conv_src.clone()),
            ("dofBandList", self.band_list.clone()),
            ("dofBandGeom", self.band_geom.clone()),
            ("dofBandWork", self.band_work.clone()),
            ("dofConvSide", self.conv_side.clone()),
            ("dofSlots", self.slots.clone()),
            ("dofDust", self.dust.clone()),
            ("dofKernelAcc", self.kernel_acc.clone()),
            ("dofFftData", self.fft_data.clone()),
            ("dofTileInfo", self.tile_info.clone()),
            ("dofConvParams", self.conv_params.clone()),
        ];
        for (label, a) in ["dofAccum1", "dofAccum2", "dofAccum4", "dofAccum8"].into_iter().zip(&self.accum) {
            buffers.push((label, a.clone()));
        }
        for (label, a) in ["dofBandImage", "dofComposite", "dofPending"].into_iter().zip(&self.layer) {
            buffers.push((label, a.clone()));
        }
        (buffers, vec![])
    }
}

pub struct DofRenderer {
    l0: wgpu::BindGroupLayout,
    l1: wgpu::BindGroupLayout,
    l2: wgpu::BindGroupLayout,
    lc: wgpu::BindGroupLayout,
    lf: wgpu::BindGroupLayout,
    pipes: HashMap<&'static str, wgpu::ComputePipeline>,
    cpipes: HashMap<&'static str, wgpu::ComputePipeline>,
    fft: wgpu::ComputePipeline,
    held: Option<Held>,
    // Kernels per batch of the band passes at transform sides up to CONV_N_MAX (budget::Cuts::kernel_batch), fewer above it; the picture does not depend on it.
    pub kernel_batch: usize,
    // Runs the hideable green's transform for every block, for tests that compare it with the green result the other blocks take; the picture does not depend on it beyond float rounding.
    pub always_hide_transform: bool,
    // The blocks of the last render's band passes whose hideable green took its own transform, and those that took their green.
    pub hide_blocks: [usize; 2],
    // The replicated copy of the last plate coarser than its output, under its own id.
    replicated: Option<DofPlate>,
    // The hideable shares of the last plate before replication (dof_hideable), under its id and parallax rate bits.
    hideable: Option<((u64, u64), Vec<f32>)>,
    pub times: DofTimes,
    // The kernel extent table of the last full mode render, None when it traced every bright pixel or had none.
    pub extents: Option<DofExtents>,
    // The handle each render reports its steps to: setup, bands (kernel batches finished), exact (chunks finished), and resolve.
    // A render asks it between its units of GPU work (each wait, each group of kernel reaches, each kernel batch, each exact chunk) whether the frame is canceled, and returns an error with the message lensed_core::progress::CANCELED when it is.
    pub progress: Progress,
    // The kernel reaches and pupil windows of the last render (ReachCache).
    reach_cache: std::sync::Mutex<Option<ReachCache>>,
}

// The kernel reaches and pupil windows per traced wavelength of the points of a render (kernelReach), by the point's bits (plate u, plate v, inverse depth), under the key of everything else kernelReach reads (reach_key).
// The next render takes the entries of the points it shares with this one while its key is the same.
struct ReachCache {
    key: Vec<u8>,
    known: HashMap<[u32; 3], (f32, Vec<[f32; 4]>)>,
    // The points of the render traced and those taken from the render before.
    counts: [usize; 2],
}

// The inputs of kernelReach besides its point: the frame's Dof uniform, the chief map's node counts and margin (convSide), the chief map, and the lens tables.
fn reach_key(cw: &[u32], conv_side: &[u32], chief: &[f32], fr: &DofFrame) -> Vec<u8> {
    let mut key = vec![];
    let parts: [&[u8]; 8] = [&words(cw), &words(conv_side), &floats(chief), &fr.surfaces.0, &fr.media.0, &fr.encounters.0, &fr.waves.0, &fr.lens_info.0];
    for part in parts {
        key.extend((part.len() as u64).to_le_bytes());
        key.extend_from_slice(part);
    }
    key
}

// The parallax rate of a frame: how far in plate pixels a ray through the edge of the entrance pupil moves across the plate per unit of inverse depth (1 / m), the 550 nm paraxial entrance pupil radius at the rig's iris times the larger of the plate's focal lengths in pixels.
pub fn parallax_rate(fr: &DofFrame) -> f64 {
    fr.entrance_pupil_radius * fr.fx.max(fr.fy) / 1000.0
}

// The chamfer steps of the search for nearer content (dof_hideable): offsets of the 5 by 5 neighborhood already visited by a pass in raster order, with their lengths.
const CHAMFER: [(isize, isize, f32); 8] = [
    (-1, 0, 1.0),
    (0, -1, 1.0),
    (-1, -1, std::f32::consts::SQRT_2),
    (1, -1, std::f32::consts::SQRT_2),
    (-2, -1, 2.236_068),
    (2, -1, 2.236_068),
    (-1, -2, 2.236_068),
    (1, -2, 2.236_068),
];

// Per plate pixel of every layer, the share of its light that nearer content can hide in the band composite (`plateHideable` in kernels/dof.wgsl).
// A ray from a plate point at parallax h (the rate times its inverse depth) through the pupil's edge crosses the depth of a nearer point at parallax h' at most h' - h plate pixels from it, so only nearer content within that distance can hide its light.
// A pixel holding light or coverage takes 1 where a nearer pixel of another layer lies at its plate position, else the greatest of h' - d over the other positions' nearest pixels at distance d, less its own parallax, plus half a pixel (the distance from a pixel's center to its edge), clamped to [0, 1].
// The distances are 5 by 5 chamfer distances (lengths 1, sqrt 2, sqrt 5), two passes over the plate.
pub fn dof_hideable(width: u32, height: u32, layers: u32, rgba: &[f32], inv_z: &[f32], rate: f64) -> Vec<f32> {
    let (w, h, layers) = (width as usize, height as usize, layers as usize);
    let n = w * h;
    let holds = |i: usize| inv_z[i] >= 0.0 && (rgba[4 * i + 3] > 0.0 || rgba[4 * i] > 0.0 || rgba[4 * i + 1] > 0.0 || rgba[4 * i + 2] > 0.0);
    let rate = rate as f32;
    // The parallax of the nearest pixel at each plate position, minus infinity where no layer holds anything.
    let mut near = vec![f32::NEG_INFINITY; n];
    for l in 0..layers {
        for (p, v) in near.iter_mut().enumerate() {
            if holds(l * n + p) {
                *v = v.max(rate * inv_z[l * n + p]);
            }
        }
    }
    // The greatest of h' - d over every position (its upper envelope of cones), a pass in raster order and one in reverse.
    let mut env = near.clone();
    let at = |x: usize, y: usize, dx: isize, dy: isize| -> Option<usize> {
        let (xx, yy) = (x as isize + dx, y as isize + dy);
        (xx >= 0 && yy >= 0 && (xx as usize) < w && (yy as usize) < h).then(|| yy as usize * w + xx as usize)
    };
    for y in 0..h {
        for x in 0..w {
            let mut v = env[y * w + x];
            for &(dx, dy, len) in &CHAMFER {
                if let Some(j) = at(x, y, dx, dy) {
                    v = v.max(env[j] - len);
                }
            }
            env[y * w + x] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let mut v = env[y * w + x];
            for &(dx, dy, len) in &CHAMFER {
                if let Some(j) = at(x, y, -dx, -dy) {
                    v = v.max(env[j] - len);
                }
            }
            env[y * w + x] = v;
        }
    }
    let mut share = vec![0.0f32; layers * n];
    for y in 0..h {
        for x in 0..w {
            let p = y * w + x;
            // The greatest of h' - d over the other positions.
            let mut others = f32::NEG_INFINITY;
            for &(dx, dy, len) in &CHAMFER {
                for sg in [1isize, -1] {
                    if let Some(j) = at(x, y, sg * dx, sg * dy) {
                        others = others.max(env[j] - len);
                    }
                }
            }
            for l in 0..layers {
                let i = l * n + p;
                if !holds(i) {
                    continue;
                }
                let covered = (0..layers).any(|m| m != l && holds(m * n + p) && inv_z[m * n + p] > inv_z[i]);
                share[i] = if covered { 1.0 } else { (others - rate * inv_z[i] + 0.5).clamp(0.0, 1.0) };
            }
        }
    }
    share
}

// Per pixel values of a plate's layers, each pixel replicated into k by k pixels.
fn replicate_values(v: &[f32], pw: usize, ph: usize, layers: usize, k: usize) -> Vec<f32> {
    let (w, h) = (pw * k, ph * k);
    let mut out = vec![0.0f32; w * h * layers];
    for l in 0..layers {
        for y in 0..h {
            for x in 0..w {
                out[l * w * h + y * w + x] = v[l * pw * ph + (y / k) * pw + x / k];
            }
        }
    }
    out
}

// A plate with each pixel replicated into k by k pixels of the same RGBA and inverse depth, under `id`.
fn replicate_plate(p: &DofPlate, k: u32, id: u64) -> DofPlate {
    let (pw, ph, k) = (p.width as usize, p.height as usize, k as usize);
    let (w, h) = (pw * k, ph * k);
    let n = w * h * p.layers as usize;
    let mut rgba = vec![0.0f32; 4 * n];
    let mut inv_z = vec![0.0f32; n];
    for l in 0..p.layers as usize {
        for y in 0..h {
            for x in 0..w {
                let s = l * pw * ph + (y / k) * pw + x / k;
                let d = l * w * h + y * w + x;
                rgba[4 * d..4 * d + 4].copy_from_slice(&p.rgba[4 * s..4 * s + 4]);
                inv_z[d] = p.inv_z[s];
            }
        }
    }
    DofPlate { id, width: w as u32, height: h as u32, layers: p.layers, rgba, inv_z }
}

// The entries of dof.wgsl, the three that trace pupil windows first.
const MAIN_ENTRIES: &[&str] = &[
    "meshWindow",
    "kernelReach",
    "exactExtent",
    "meshVerts",
    "meshShape",
    "meshBox",
    "meshRaster",
    "hizBuild",
    "kernelSum",
    "chiefBuild",
    "depthRange",
    "bandCount",
    "bandFill",
    "bandSplat",
    "resolve",
];

const CONV_ENTRIES: &[&str] = &["kernelLoad", "blockScale", "tileRows", "tileMultiply", "tileRowsAccum", "upsample", "layerComposite", "layerFinish"];

// Threads that compile the renderer's pipelines at once: half the logical cores, from 1 to 4.
fn compile_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4)
}

// The compute pipelines of `entries` (entry, pipeline layout, module), compiled on compile_threads threads at once, each entry by the first thread free, in the order given.
// Each thread catches the GPU errors of its compiles in error scopes of its own (Gpu::catch_errors), and the first error caught is returned.
// The compile reports the step "compile" to `progress`, its parts the pipelines compiled.
fn compile(gpu: &Gpu, entries: &[(&'static str, &wgpu::PipelineLayout, &wgpu::ShaderModule)], progress: &Progress) -> Result<Vec<wgpu::ComputePipeline>, Error> {
    progress.step("compile", entries.len() as u32, true);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = compile_threads().min(entries.len()).max(1);
    let parts: Vec<Result<Vec<(usize, wgpu::ComputePipeline)>, Error>> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut made = vec![];
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(e, layout, module)) = entries.get(i) else { break };
                        let t = std::time::Instant::now();
                        let (p, caught) = gpu.catch_errors(|| gpu.compute(e, Some(layout), module, e));
                        lensed_core::profile::record(format!("dof.compile.{e}"), t.elapsed().as_secs_f64() * 1e3);
                        if let Some(m) = caught.validation.or(caught.out_of_memory) {
                            return Err(Error::new(format!("depthOfField: compiling {e}: {m}")));
                        }
                        progress.part();
                        made.push((i, p));
                    }
                    Ok(made)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p))).collect()
    });
    let mut all = vec![];
    for part in parts {
        all.extend(part?);
    }
    all.sort_by_key(|(i, _)| *i);
    Ok(all.into_iter().map(|(_, p)| p).collect())
}

impl DofRenderer {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Result<DofRenderer, Error> {
        Self::with_progress(gpu, k, Progress::default())
    }

    // A renderer that reports to `progress`, its pipeline compile included (step "compile").
    pub fn with_progress(gpu: &Gpu, k: &Kernels, progress: Progress) -> Result<DofRenderer, Error> {
        let dof = k.find("dof.wgsl").ok_or_else(|| Error::new("kernels/dof.wgsl is missing"))?;
        let conv = k.find("dof_conv.wgsl").ok_or_else(|| Error::new("kernels/dof_conv.wgsl is missing"))?;
        let fft = k.find("dof_fft.wgsl").ok_or_else(|| Error::new("kernels/dof_fft.wgsl is missing"))?;
        let c = wgpu::ShaderStages::COMPUTE;
        let buf = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: c,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let ro = wgpu::BufferBindingType::Storage { read_only: true };
        let rw = wgpu::BufferBindingType::Storage { read_only: false };
        let un = wgpu::BufferBindingType::Uniform;
        let l0 = gpu.layout("dof lens", &[buf(0, ro), buf(1, ro), buf(2, ro), buf(3, ro), buf(4, un)]);
        // The access of each binding of group 1, in binding order (kernels/dof.wgsl).
        let kinds = [un, ro, ro, rw, rw, rw, rw, rw, rw, ro, rw, rw, rw, ro, rw, un, ro, ro, ro];
        let e1: Vec<wgpu::BindGroupLayoutEntry> = kinds.iter().enumerate().map(|(i, &t)| buf(i as u32, t)).collect();
        let l1 = gpu.layout("dof", &e1);
        let l2 = gpu.layout("dof chunk", &[buf(0, un)]);
        let lc = gpu.layout("dof conv", &[buf(0, un), buf(1, rw), buf(2, rw), buf(3, rw), buf(4, rw), buf(5, rw), buf(6, rw), buf(7, rw), buf(8, rw), buf(9, rw)]);
        let lf = gpu.layout("dof fft", &[buf(0, un), buf(1, rw)]);
        let span = lensed_core::profile::span("dof.new.modules");
        let module = gpu.module("trace.wgsl + dof.wgsl", &format!("{}\n{}", k.get("trace.wgsl"), dof));
        let conv_module = gpu.module("dof_conv.wgsl", conv);
        let fft_module = gpu.module("dof_fft.wgsl", fft);
        span.end();
        let pl = gpu.pipeline_layout("dof", &[&l0, &l1, &l2]);
        let plc = gpu.pipeline_layout("dof conv", &[&lc]);
        let plf = gpu.pipeline_layout("dof fft", &[&lf]);
        // The stage's pipelines, compiled at once: the main entries, the convolution's, and the transform's.
        let span = lensed_core::profile::span("dof.new.pipelines");
        let jobs: Vec<(&'static str, &wgpu::PipelineLayout, &wgpu::ShaderModule)> = MAIN_ENTRIES
            .iter()
            .map(|&e| (e, &pl, &module))
            .chain(CONV_ENTRIES.iter().map(|&e| (e, &plc, &conv_module)))
            .chain(std::iter::once(("fftLines", &plf, &fft_module)))
            .collect();
        let mut made = compile(gpu, &jobs, &progress)?;
        span.end();
        let fft = made.pop().unwrap();
        let cpipes = CONV_ENTRIES.iter().copied().zip(made.split_off(MAIN_ENTRIES.len())).collect();
        let pipes = MAIN_ENTRIES.iter().copied().zip(made).collect();
        Ok(DofRenderer { l0, l1, l2, lc, lf, pipes, cpipes, fft, held: None, kernel_batch: crate::budget::DOF_KERNEL_BATCH as usize, always_hide_transform: false, hide_blocks: [0; 2], replicated: None, hideable: None, times: DofTimes::default(), extents: None, progress, reach_cache: std::sync::Mutex::new(None) })
    }

    // Renders one frame of a normalized rig in a shot: the plate through the lens at `out` pixels, RGB rows top first.
    pub fn render_rig(&mut self, gpu: &Gpu, rig: &Rig, shot: &DofShot, plate: &DofPlate, out: [u32; 2]) -> Result<Vec<f32>, Error> {
        let g = DofGeometry { out, plate: [plate.width, plate.height], overscan: rig.depth_of_field.plate_overscan };
        let mut fr = dof_frame(rig, shot, &g)?;
        fr.dust = lensed_pack::stages::depth_of_field::dof_dust(rig, &lensed_pack::TextureImages::default())?;
        self.render(gpu, &fr, plate, out)
    }

    // Renders one frame of a packed depth of field section: the plate through the lens at `out` pixels, RGB rows top first.
    // A plate coarser than the output is replicated first (plate_replication), each pixel into k by k pixels of its value, with the plate camera's focal length and center scaled by k.
    // The hideable shares (dof_hideable) are found on the plate before it is replicated and replicated with it.
    pub fn render(&mut self, gpu: &Gpu, fr: &DofFrame, plate: &DofPlate, out: [u32; 2]) -> Result<Vec<f32>, Error> {
        let rate = parallax_rate(fr);
        let hideable_key = (plate.id, rate.to_bits());
        if self.hideable.as_ref().is_none_or(|o| o.0 != hideable_key) {
            let _span = lensed_core::profile::span("dof.hideable");
            self.hideable = Some((hideable_key, dof_hideable(plate.width, plate.height, plate.layers, &plate.rgba, &plate.inv_z, rate)));
        }
        let k = plate_replication(fr.plate_per_out);
        if k == 1 {
            let shares = self.hideable.take().unwrap();
            let result = self.render_plate(gpu, fr, plate, shares.0, &|| shares.1.clone(), out);
            self.hideable = Some(shares);
            return result;
        }
        let id = plate.id ^ ((k as u64) << 56);
        let fine = match self.replicated.take() {
            Some(p) if p.id == id => p,
            _ => replicate_plate(plate, k, id),
        };
        let mut scaled = fr.clone();
        let kf = k as f64;
        scaled.fx *= kf;
        scaled.fy *= kf;
        scaled.cx *= kf;
        scaled.cy *= kf;
        scaled.plate_per_out *= kf;
        let shares = self.hideable.take().unwrap();
        let (pw, ph, layers) = (plate.width as usize, plate.height as usize, plate.layers as usize);
        let result = self.render_plate(gpu, &scaled, &fine, (id, rate.to_bits()), &|| replicate_values(&shares.1, pw, ph, layers, k as usize), out);
        self.hideable = Some(shares);
        self.replicated = Some(fine);
        result
    }

    // hideable_key names the hideable shares of the plate, and `hideable` makes them when the shares held are not those.
    fn render_plate(&mut self, gpu: &Gpu, fr: &DofFrame, plate: &DofPlate, hideable_key: (u64, u64), hideable: &dyn Fn() -> Vec<f32>, out: [u32; 2]) -> Result<Vec<f32>, Error> {
        let t_total = std::time::Instant::now();
        let fr = fr.clone();
        let full = fr.full;
        let mesh_grid = fr.pupil_samples as usize;
        let key = (out[0], out[1], plate.width, plate.height, plate.layers, fr.lambdas.len(), mesh_grid, fr.dust.as_ref().map_or(0, |d| d.screens.0.len()), self.kernel_batch.max(1));
        // A lens whose tables differ in length from those the set holds (another surface count) makes the set again.
        if self.held.as_ref().is_none_or(|h| h.key != key || h.lens_bytes != lens_bytes(&fr)) {
            let _span = lensed_core::profile::span("dof.allocate");
            let old = self.held.take();
            self.held = Some(self.allocate(gpu, key, &fr, plate, old)?);
        }
        let lit = band_sources(plate);
        if self.held.as_ref().is_some_and(|h| lit > h.band_capacity) {
            let old = self.held.take();
            self.held = Some(self.allocate(gpu, key, &fr, plate, old)?);
        }
        let held = self.held.as_mut().unwrap();
        if held.plate_id != plate.id {
            gpu.write(&held.plate_rgba, 0, &floats(&plate.rgba));
            gpu.write(&held.plate_inv_z, 0, &floats(&plate.inv_z));
            held.plate_id = plate.id;
            held.lit_sources = lit;
        }
        if held.hideable_key != Some(hideable_key) {
            gpu.write(&held.plate_hideable, 0, &floats(&hideable()));
            held.hideable_key = Some(hideable_key);
        }
        let held = self.held.as_ref().unwrap();
        let r = Run { gpu, me: self, h: held };
        let (frame, times, extents, hide_blocks) = r.frame(&fr, plate, out, full, mesh_grid, t_total)?;
        self.times = times;
        self.extents = extents;
        self.hide_blocks = hide_blocks;
        Ok(frame)
    }

    // The normalization sum of the last render: the center kernel's sum per channel.
    pub fn normalization(&self, gpu: &Gpu) -> Result<[f32; 3], Error> {
        let Some(h) = self.held.as_ref() else { return Ok([0.0; 3]) };
        let r = Run { gpu, me: self, h };
        let st = r.read_u32(&h.stats, 8)?;
        Ok([f32::from_bits(st[4]), f32::from_bits(st[5]), f32::from_bits(st[6])])
    }

    // Releases the buffers of the last render; the next render makes them again.
    pub fn release(&mut self, gpu: &Gpu) {
        if let Some(h) = self.held.take() {
            let (buffers, textures) = h.resources();
            gpu.release(&buffers.into_iter().map(|(_, b)| b).collect::<Vec<_>>());
            gpu.release(&textures);
        }
        self.replicated = None;
        self.hideable = None;
        *self.reach_cache.lock().unwrap() = None;
    }

    // Drops the kept reaches and pupil windows (ReachCache), so the next render traces every kernel point.
    pub fn forget_reaches(&self) {
        *self.reach_cache.lock().unwrap() = None;
    }

    // The kernel points of the last render whose reach and pupil windows were traced, and those taken from the render before (ReachCache).
    pub fn reach_counts(&self) -> [usize; 2] {
        self.reach_cache.lock().unwrap().as_ref().map_or([0; 2], |c| c.counts)
    }

    // The bytes of the buffers held between renders.
    pub fn held_bytes(&self) -> u64 {
        self.held.as_ref().map_or(0, |h| {
            let (buffers, textures) = h.resources();
            buffers.iter().map(|(_, b)| b.size()).sum::<u64>() + textures.iter().map(crate::gpu::texture_bytes).sum::<u64>()
        })
    }

    // Makes the buffers of `key` from the sizes of budget::dof_buffers.
    // A buffer of `old` with the same label and size is kept, and the rest of `old` is released before any new buffer is made, so the old set and the new one are never held together.
    fn allocate(&self, gpu: &Gpu, key: Key, fr: &DofFrame, plate: &DofPlate, old: Option<Held>) -> Result<Held, Error> {
        let (pw, ph, layers) = (plate.width as usize, plate.height as usize, plate.layers as usize);
        let mesh_grid = key.6;
        let st = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let uni = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        let empty = |label: &str, size: usize, usage: wgpu::BufferUsages| gpu.buffer(label, (size.div_ceil(16) * 16).max(16) as u64, usage);
        let plane = pw * ph * layers;
        let lit = band_sources(plate);
        let band_work_words = crate::budget::DOF_BAND_WORK_WORDS;
        let sizes = DofSizes {
            out: [key.0, key.1],
            plate: [key.2, key.3],
            layers: key.4,
            lit,
            lambdas: key.5,
            pupil_samples: key.6,
            dust_bytes: key.7,
            kernel_batch: key.8,
        };
        let batch = key.8;
        let size_of = |label: &str| crate::budget::dof_buffer(&sizes, label);
        let mut kept = Vec::new();
        if let Some(h) = old {
            let (buffers, _) = h.resources();
            for (label, b) in buffers {
                if b.size() == size_of(label) && size_of(label) > 0 {
                    kept.push((label, b));
                } else {
                    gpu.release(&b);
                }
            }
        }
        let kept = std::cell::RefCell::new(kept);
        // A buffer of the model's size for `label`, kept from the set before when one of that label and size is there.
        let sized = |label: &'static str, usage: wgpu::BufferUsages| -> wgpu::Buffer {
            let mut k = kept.borrow_mut();
            if let Some(i) = k.iter().position(|(l, _)| *l == label) {
                return k.swap_remove(i).1;
            }
            gpu.buffer(label, size_of(label), usage)
        };
        let surfaces = empty("dofSurfaces", fr.surfaces.0.len(), st);
        let media = empty("dofMedia", fr.media.0.len(), st);
        let encounters = empty("dofEncounters", fr.encounters.0.len(), st);
        let waves = empty("dofWaves", fr.waves.0.len(), st);
        let lens_info = empty("dofLensInfo", fr.lens_info.0.len(), uni);
        let side = mesh_grid + 1;
        let mesh_sources = MESH_CHUNK.max(batch);
        let limit = gpu.limits.max_storage_buffer_binding_size as usize;
        for (what, bytes) in [
            ("depthOfField.pupilSamples", mesh_sources * side * side * 64),
            ("the plate", plane * 16),
        ] {
            if bytes > limit {
                return Err(Error::new(format!("depthOfField: {what} needs a {} MB buffer, over the device's {} MB", bytes >> 20, limit >> 20)));
            }
        }
        let rgba_buf = sized("dofPlateRgba", st);
        let invz_buf = sized("dofPlateInvZ", st);
        gpu.write(&rgba_buf, 0, &floats(&plate.rgba));
        gpu.write(&invz_buf, 0, &floats(&plate.inv_z));
        let hideable_buf = sized("dofPlateHideable", st);
        let cfg = sized("dofCfg", uni);
        let cfg_k = sized("dofCfgKernel", uni);
        let scattered = sized("dofScattered", st);
        let stats = sized("dofStats", st);
        let frame = sized("dofFrame", st);
        let hiz = sized("dofHiz", st);
        let mesh_verts = sized("dofMeshVerts", st);
        let mesh_strides = sized("dofMeshStrides", st);
        let src_recs = sized("dofSrcRecs", st);
        let kernel_recs = sized("dofKernelRecs", st);
        let chief = sized("dofChief", st);
        let conv_src = sized("dofConvSrc", st);
        let band_list = sized("dofBandList", st);
        let band_geom = sized("dofBandGeom", st);
        let band_work = sized("dofBandWork", st);
        let conv_side = empty("dofConvSide", 32, uni);
        let slots = sized("dofSlots", st);
        let dust = sized("dofDust", st);
        if let Some(d) = &fr.dust {
            gpu.write(&dust, 0, &d.screens.0);
        }
        let kernel_acc = sized("dofKernelAcc", st);
        let fft_data = sized("dofFftData", st);
        let accum = [
            sized("dofAccum1", st),
            sized("dofAccum2", st),
            sized("dofAccum4", st),
            sized("dofAccum8", st),
        ];
        let tile_info = sized("dofTileInfo", st);
        let conv_params = empty("dofConvParams", 64, uni);
        let bind = |layout: &wgpu::BindGroupLayout, bufs: &[&wgpu::Buffer]| {
            let entries: Vec<wgpu::BindGroupEntry> = bufs.iter().enumerate().map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() }).collect();
            gpu.bind_group("dof", layout, &entries)
        };
        let g0 = bind(&self.l0, &[&surfaces, &media, &encounters, &waves, &lens_info]);
        let group1 = |c: &wgpu::Buffer, out: &wgpu::Buffer, recs: &wgpu::Buffer| {
            bind(
                &self.l1,
                &[
                    c, &rgba_buf, &invz_buf, out, &stats, &frame, &hiz, &mesh_verts, &mesh_strides, recs, &chief, &conv_src, &band_list, &band_geom, &band_work, &conv_side, &slots, &dust, &hideable_buf,
                ],
            )
        };
        let g1 = group1(&cfg, &scattered, &src_recs);
        let g1k = group1(&cfg_k, &kernel_acc, &kernel_recs);
        // The band image (RGBA and the hideable green), the composite (RGB), and the coverage sums per output pixel.
        let layer_band = sized("dofBandImage", st);
        let layer_comp = sized("dofComposite", st);
        let layer_pending = sized("dofPending", st);
        let gc_for = |acc: &wgpu::Buffer| bind(&self.lc, &[&conv_params, &conv_src, &fft_data, &tile_info, &kernel_acc, acc, &scattered, &layer_band, &layer_comp, &layer_pending]);
        let gc = [gc_for(&accum[0]), gc_for(&accum[1]), gc_for(&accum[2]), gc_for(&accum[3])];
        // A buffer of the set before that no new buffer took is released.
        for (_, b) in kept.into_inner() {
            gpu.release(&b);
        }
        Ok(Held {
            key,
            plate_id: plate.id,
            surfaces,
            media,
            encounters,
            waves,
            lens_info,
            cfg,
            cfg_k,
            plate_rgba: rgba_buf,
            plate_inv_z: invz_buf,
            plate_hideable: hideable_buf,
            hideable_key: None,
            scattered,
            stats,
            frame,
            hiz,
            mesh_verts,
            mesh_strides,
            src_recs,
            kernel_recs,
            chief,
            conv_src,
            band_list,
            band_geom,
            band_work,
            conv_side,
            slots,
            dust,
            kernel_acc,
            fft_data,
            accum,
            layer: [layer_band, layer_comp, layer_pending],
            tile_info,
            conv_params,
            g0,
            g1,
            g1k,
            gc,
            lit_sources: lit,
            band_capacity: lit,
            band_work_words,
            lens_bytes: lens_bytes(fr),
        })
    }
}

// The plate pixels that are band sources (bandSource in kernels/dof.wgsl): with content, and with coverage or light.
fn band_sources(plate: &DofPlate) -> usize {
    (0..plate.inv_z.len()).filter(|&i| plate.inv_z[i] >= 0.0 && (plate.rgba[4 * i + 3] > 0.0 || plate.rgba[4 * i] > 0.0 || plate.rgba[4 * i + 1] > 0.0 || plate.rgba[4 * i + 2] > 0.0)).count()
}

// The byte lengths of a frame's lens tables: surfaces, media, encounters, wavelengths, and lens info.
fn lens_bytes(fr: &DofFrame) -> [usize; 5] {
    [fr.surfaces.0.len(), fr.media.0.len(), fr.encounters.0.len(), fr.waves.0.len(), fr.lens_info.0.len()]
}

// One band pass: its band, scale weight, band inverse depth, conv scale, the free margin on each side of a block and the node spacing in conv pixels, transform side, block side, and field nodes.
struct BandPass {
    band: usize,
    wgt: f32,
    qb: f64,
    s: f32,
    rc: usize,
    node: usize,
    n: usize,
    block: usize,
    nodes: Vec<PassNode>,
}

// A field node of a band pass: its hat center in conv pixels, the plate point its kernel is traced from, and the offsets in its hat's support of the blocks that hold sources, each with whether its hideable green takes its own transform.
struct PassNode {
    cx: f32,
    cy: f32,
    pu: f32,
    pv: f32,
    blocks: Vec<(u32, u32, bool)>,
}

// Transform sides a band pass may take.
const CONV_SIDES: [usize; 4] = [128, 256, 512, 1024];
// The smallest block side in conv pixels.
const MIN_BLOCK: usize = 32;
// Conv pixels kept free past the kernel margin on each side of a block's transform.
const BLOCK_SLACK: usize = 8;
// Log2 of the smallest conv scale of a band.
const MIN_CONV_SCALE: f64 = -3.0;

// The error of a band whose kernel margin of rc conv pixels no transform of CONV_SIDES holds.
fn margin_error(rc: usize) -> Error {
    Error::new(format!("depthOfField: a band's kernel margin of {rc} conv pixels does not fit a transform; lower depthOfField.maxConvRadiusPx"))
}

struct Run<'a> {
    gpu: &'a Gpu,
    me: &'a DofRenderer,
    h: &'a Held,
}

impl Run<'_> {
    fn wait(&self) {
        let _ = self.gpu.wait_own();
    }

    // An error with the message CANCELED when the frame is canceled (Progress::canceled), asked between the units of GPU work.
    fn go_on(&self) -> Result<(), Error> {
        if self.me.progress.canceled() {
            return Err(Error::new(CANCELED));
        }
        Ok(())
    }

    fn chunk(&self, v: [u32; 4]) -> wgpu::BindGroup {
        let b = self.gpu.buffer_with("dofChunk", &words(&v), wgpu::BufferUsages::UNIFORM);
        self.gpu.bind_group(
            "dof chunk",
            &self.me.l2,
            &[wgpu::BindGroupEntry { binding: 0, resource: b.as_entire_binding() }],
        )
    }

    fn pass(&self, enc: &mut wgpu::CommandEncoder, entry: &str, g1: &wgpu::BindGroup, g2: &wgpu::BindGroup, groups: [u32; 3]) {
        let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(entry), timestamp_writes: None });
        p.set_pipeline(&self.me.pipes[entry]);
        p.set_bind_group(0, &self.h.g0, &[]);
        p.set_bind_group(1, g1, &[]);
        p.set_bind_group(2, g2, &[]);
        p.dispatch_workgroups(groups[0], groups[1], groups[2]);
    }

    fn run(&self, entry: &str, g2: &wgpu::BindGroup, groups: [u32; 3]) {
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        self.pass(&mut enc, entry, &self.h.g1, g2, groups);
        self.gpu.queue_submit([enc.finish()]);
    }

    fn read_u32(&self, buf: &wgpu::Buffer, n_words: usize) -> Result<Vec<u32>, Error> {
        let size = (n_words.max(1) * 4) as u64;
        let staging = self.gpu.buffer("dofRead", size, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(buf, 0, &staging, 0, size);
        self.gpu.queue_submit([enc.finish()]);
        pollster::block_on(self.gpu.map_wait(&staging, size))?;
        // The staging buffer is at least 16 bytes (Gpu::buffer), and only the bytes copied are mapped.
        let v = staging.slice(..size).get_mapped_range().unwrap().chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        staging.unmap();
        self.gpu.release(&staging);
        Ok(v)
    }

    fn clear(&self, buf: &wgpu::Buffer, size: Option<u64>) {
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        enc.clear_buffer(buf, 0, size);
        self.gpu.queue_submit([enc.finish()]);
    }

    // The Dof uniform of a frame.
    #[allow(clippy::too_many_arguments)]
    fn uniform(&self, fr: &DofFrame, plate: &DofPlate, out: [u32; 2], full: bool, mesh_grid: usize, q_max: f64) -> Vec<u32> {
        let flags = 1u32 | if full { 2 } else { 0 };
        let mut w = vec![0u32; DOF_WORDS];
        let ext = dof_extent_nodes(plate.width, plate.height);
        let ints = [out[0], out[1], plate.width, plate.height, plate.layers, (fr.encounters.0.len() / 4) as u32, mesh_grid as u32, ext[0] | (ext[1] << 16)];
        w[..8].copy_from_slice(&ints);
        let fl = [fr.sensor_width_mm, fr.sensor_height_mm, fr.fx, fr.fy, fr.cx, fr.cy, fr.reach, fr.entrance_pupil_z, fr.front_z, fr.sensor_z, q_max, fr.plate_per_out, fr.iris_scale, fr.iris_rotation, fr.iris_roundness];
        for (i, v) in fl.iter().enumerate() {
            w[8 + i] = f(*v);
        }
        w[23] = fr.iris_blades;
        w[24] = SELF_TOL.to_bits();
        w[25] = HIZ_LEVELS as u32;
        w[26] = f(fr.focus_q);
        w[27] = f(fr.entrance_pupil_z_x);
        w[28] = f(fr.blur_slope);
        w[31] = flags;
        w[37] = 0;
        w[38] = 1.0f32.to_bits();
        w[39] = MESH_CELL_PX.to_bits();
        w[40] = fr.wave_center;
        w[42] = f(fr.anchor_dz);
        w[43] = f(fr.entrance_pupil_radius);
        w[44..47].copy_from_slice(&[f(1.0), f(1.0), f(1.0)]);
        w[47] = f(fr.exact_threshold);
        w[48] = fr.wave_center;
        w[49] = (fr.lambdas.len() - 1) as u32;
        w[51] = f(fr.exact_blur_px);
        w[52..55].copy_from_slice(&[f(fr.luma[0]), f(fr.luma[1]), f(fr.luma[2])]);
        if let Some(d) = &fr.dust {
            w[56] = d.size;
            w[57] = 1;
            w[58..62].copy_from_slice(&[f(d.front_radius_mm), f(d.front_half), f(d.rear_radius_mm), f(d.rear_half)]);
        }
        w
    }

    // Returns the frame, its times, its kernel extent table, and its blocks that transformed their hideable green and that took their green.
    fn frame(&self, fr: &DofFrame, plate: &DofPlate, out: [u32; 2], full: bool, mesh_grid: usize, t_total: std::time::Instant) -> Result<FrameOut, Error> {
        let h = self.h;
        let gpu = self.gpu;
        let (ow, oh) = (out[0] as usize, out[1] as usize);
        let t0 = std::time::Instant::now();
        let q_max = plate.inv_z.iter().fold(0.0f32, |m, &q| m.max(q)) as f64 * 1.001 + 1e-6;
        let mut cw = self.uniform(fr, plate, out, full, mesh_grid, q_max);
        gpu.write(&h.cfg, 0, &words(&cw));
        gpu.write(&h.surfaces, 0, &fr.surfaces.0);
        gpu.write(&h.media, 0, &fr.media.0);
        gpu.write(&h.encounters, 0, &fr.encounters.0);
        gpu.write(&h.waves, 0, &fr.waves.0);
        gpu.write(&h.lens_info, 0, &fr.lens_info.0);
        if let Some(d) = &fr.dust {
            gpu.write(&h.dust, 0, &d.screens.0);
        }
        // Per traced wavelength: its channel weights and index (exactExtent).
        let n_waves = fr.lambdas.len() - 1;
        let slots: Vec<f32> = (0..n_waves).flat_map(|i| [fr.weights[i][0] as f32, fr.weights[i][1] as f32, fr.weights[i][2] as f32, i as f32]).collect();
        gpu.write(&h.slots, 0, &floats(&slots));
        self.clear(&h.stats, None);
        self.clear(&h.scattered, None);
        let zero = self.chunk([0; 4]);

        // The convolution's setup: bands, the chief map and its inverse, the band lists, and the field nodes of every band pass.
        self.me.progress.step("setup", 0, false);
        let span = lensed_core::profile::span("dof.setup");
        let setup = self.conv_setup(fr, plate, out, &zero, &mut cw)?;
        span.end();
        let setup_s = t0.elapsed().as_secs_f64();
        self.go_on()?;

        // depthOfField.compensateVignetting: the flat field, traced before the center kernel takes the kernel buffer.
        let t_flat = std::time::Instant::now();
        let span = lensed_core::profile::span("dof.flat");
        let flat = if setup.flat.is_empty() { None } else { Some(self.flat_field(fr, &cw, &setup.flat, out, mesh_grid)?) };
        span.end();
        let flat_s = t_flat.elapsed().as_secs_f64();
        // The center kernel: an on axis point at the focus distance, every wavelength, whose sum per channel normalizes the kernels and the exact splat.
        let t_conv = std::time::Instant::now();
        if setup.chief_built {
            let _span = lensed_core::profile::span("dof.center");
            self.center_kernel(fr, &cw, plate, mesh_grid)?;
            // While profiling, the render waits for the center kernel's GPU work inside its span.
            if lensed_core::profile::enabled() {
                self.wait();
            }
        }
        // The band passes, composited from the farthest band forward.
        let span = lensed_core::profile::span("dof.bands");
        let hide_blocks = self.conv_passes(fr, &cw, &setup, out, mesh_grid)?;
        span.end();
        let conv_s = t_conv.elapsed().as_secs_f64();

        // Full mode: the exact splat of the pixels over the threshold.
        let t_exact = std::time::Instant::now();
        if full && setup.chief_built {
            let _span = lensed_core::profile::span("dof.exact");
            self.exact_splat(fr, &cw, plate, mesh_grid, setup.extents.as_ref())?;
        }
        let exact_s = t_exact.elapsed().as_secs_f64();
        self.go_on()?;

        self.me.progress.step("resolve", 0, false);
        let _span = lensed_core::profile::span("dof.resolve");
        let mut cr = cw.clone();
        cr[50] = f(setup.in_focus_area);
        gpu.write(&h.cfg, 0, &words(&cr));
        let rg = (ow * oh * 3).div_ceil(64);
        self.run("resolve", &zero, [rg.min(65535) as u32, rg.div_ceil(65535) as u32, 1]);
        let bytes = self.read_u32(&h.frame, ow * oh * 3)?;
        let mut frame: Vec<f32> = bytes.into_iter().map(f32::from_bits).collect();
        let t_apply = std::time::Instant::now();
        if let Some(f) = &flat {
            f.apply(&mut frame);
        }
        let flat_s = flat_s + t_apply.elapsed().as_secs_f64();
        let times = DofTimes { setup: setup_s, conv: conv_s, exact: exact_s, flat: flat_s, total: t_total.elapsed().as_secs_f64() };
        Ok((frame, times, setup.extents, hide_blocks))
    }

    // The flat field of depthOfField.compensateVignetting: the light of each of its plate points at the focus distance, the sum of its kernel as the band passes trace it (kernel_meshes, every traced wavelength) times cosPlate of the point.
    // Each kernel takes a window of FLAT_WINDOW pixels at FLAT_SCALE window pixels per output pixel; as many windows as the kernel buffer holds are traced, kernel_batch kernels per call, then read back and summed.
    fn flat_field(&self, fr: &DofFrame, cw: &[u32], points: &[DofFlatPoint], out: [u32; 2], mesh_grid: usize) -> Result<DofFlatField, Error> {
        let h = self.h;
        let n = FLAT_WINDOW;
        let plane = 3 * n * n;
        let per = h.key.8.max(1);
        let room = ((h.kernel_acc.size() as usize / (plane * 4)) / per * per).max(per);
        let q = fr.focus_q.max(1e-4) as f32;
        let mut light = Vec::with_capacity(points.len());
        for group in points.chunks(room) {
            self.clear(&h.kernel_acc, Some((group.len() * plane * 4) as u64));
            for (c, part) in group.chunks(per).enumerate() {
                let kernels: Vec<[f32; 4]> = part.iter().enumerate().map(|(k, p)| [p.u as f32, p.v as f32, q, (c * per + k) as f32]).collect();
                self.kernel_meshes(fr, cw, &kernels, None, n, FLAT_SCALE, mesh_grid)?;
            }
            let raw = self.read_u32(&h.kernel_acc, group.len() * plane)?;
            for (k, p) in group.iter().enumerate() {
                let (a, b) = ((p.u - fr.cx) / fr.fx, (p.v - fr.cy) / fr.fy);
                let cos_c = 1.0 / (1.0 + a * a + b * b).sqrt();
                let mut l = [0.0f64; 3];
                for (c, v) in l.iter_mut().enumerate() {
                    let o = k * plane + c * n * n;
                    *v = raw[o..o + n * n].iter().map(|&x| f32::from_bits(x) as f64).sum::<f64>() * cos_c;
                }
                light.push(l);
            }
            self.go_on()?;
        }
        Ok(DofFlatField::new(out, fr.flat_nodes, points, &light))
    }

    // The center kernel into window 0 of the kernel buffer, every wavelength, then its sum per channel into stats[4 + c].
    fn center_kernel(&self, fr: &DofFrame, cw: &[u32], plate: &DofPlate, mesh_grid: usize) -> Result<(), Error> {
        let h = self.h;
        let n = CENTER_N;
        self.clear(&h.kernel_acc, Some((3 * n * n * 4) as u64));
        // The sums of stats[4..7] are added by kernelSum, so they start at 0 for each center kernel.
        {
            let mut enc = self.gpu.device.create_command_encoder(&Default::default());
            enc.clear_buffer(&h.stats, 16, Some(16));
            self.gpu.queue_submit([enc.finish()]);
        }
        // The center kernel's window is centered on the chief map like every kernel, so the chief map is built first by conv_setup.
        // The center kernel's pupil grid: CENTER_PUPIL_GRID per axis, or pupilSamples when finer, held to the rays the mesh buffers hold for its traced wavelengths.
        let n_waves = (fr.lambdas.len() - 1).max(1);
        let room = MESH_CHUNK.max(h.key.8) * (mesh_grid + 1) * (mesh_grid + 1) / n_waves;
        let mut grid = CENTER_PUPIL_GRID.max(mesh_grid);
        while grid > mesh_grid && (grid + 1) * (grid + 1) > room {
            grid -= 1;
        }
        let mut cg = cw.to_vec();
        cg[6] = grid as u32;
        self.kernel_meshes(fr, &cg, &[[fr.cx as f32, fr.cy as f32, fr.focus_q.max(1e-4) as f32, 0.0]], None, n, 1.0, grid)?;
        let g = (3 * n * n).div_ceil(64);
        let mut kw = cw.to_vec();
        kw[37] = n as u32;
        kw[38] = 1.0f32.to_bits();
        self.gpu.write(&h.cfg_k, 0, &words(&kw));
        let zero = self.chunk([0; 4]);
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        self.pass(&mut enc, "kernelSum", &h.g1k, &zero, [g.min(65535) as u32, g.div_ceil(65535) as u32, 1]);
        self.gpu.queue_submit([enc.finish()]);
        let _ = plate;
        Ok(())
    }

    // The reach in output pixels of the kernel of each of `points` (plate u, plate v, inverse depth) as the band passes draw it (kernelReach in kernels/dof.wgsl), with its pupil window at every traced wavelength, as many per dispatch as the kernel record buffer holds.
    // The reaches and windows of as many points as the kernel buffer holds are read back together.
    fn kernel_reach(&self, cw: &[u32], points: &[[f32; 3]], n_waves: usize) -> Result<Vec<Reach>, Error> {
        let h = self.h;
        if points.is_empty() {
            return Ok(vec![]);
        }
        self.gpu.write(&h.cfg_k, 0, &words(cw));
        let per = (h.kernel_recs.size() as usize / 32).clamp(1, 65535);
        let held = (h.kernel_acc.size() as usize / 4 / (1 + 4 * n_waves)).max(1);
        let mut out = Vec::with_capacity(points.len());
        for group in points.chunks(held) {
            let base = group.len();
            for start in (0..group.len()).step_by(per) {
                let count = per.min(group.len() - start);
                let recs: Vec<f32> = group[start..start + count].iter().flat_map(|p| [p[0], p[1], p[2], 0.0, 0.0, 0.0, 0.0, 0.0]).collect();
                self.gpu.write(&h.kernel_recs, 0, &floats(&recs));
                let g = self.chunk([base as u32, 0, start as u32, count as u32]);
                let mut enc = self.gpu.device.create_command_encoder(&Default::default());
                self.pass(&mut enc, "kernelReach", &h.g1k, &g, [count as u32, 1, 1]);
                self.gpu.queue_submit([enc.finish()]);
                self.wait();
                self.go_on()?;
            }
            let raw: Vec<f32> = self.read_u32(&h.kernel_acc, base * (1 + 4 * n_waves))?.into_iter().map(f32::from_bits).collect();
            for k in 0..base {
                let windows = (0..n_waves).map(|w| {
                    let o = base + 4 * (n_waves * k + w);
                    [raw[o], raw[o + 1], raw[o + 2], raw[o + 3]]
                });
                out.push((raw[k], windows.collect()));
            }
        }
        Ok(out)
    }

    // The mesh kernels of `kernels` (plate u, plate v, inverse depth, window) into windows of side n at conv scale s, at every traced wavelength with its channel weights.
    // Each kernel and wavelength is one source of the mesh, up to the mesh buffer's sources per dispatch, all in one submission.
    // `pupil` gives each kernel's pupil window per traced wavelength (kernel_reach); without it meshWindow searches them.
    #[allow(clippy::too_many_arguments)]
    fn kernel_meshes(&self, fr: &DofFrame, cw: &[u32], kernels: &[[f32; 4]], pupil: Option<&[&[[f32; 4]]]>, n: usize, s: f32, mesh_grid: usize) -> Result<(), Error> {
        let h = self.h;
        let n_waves = fr.lambdas.len() - 1;
        let coarse = (mesh_grid / (mesh_grid / 16).max(1) + 1).pow(2);
        let fine = (mesh_grid + 1).pow(2);
        let cells = mesh_grid * mesh_grid;
        let mut recs: Vec<f32> = kernels
            .iter()
            .flat_map(|k| fr.weights.iter().take(n_waves).enumerate().flat_map(move |(wv, wt)| [k[0], k[1], k[2], wv as f32, wt[0] as f32, wt[1] as f32, wt[2] as f32, k[3]]))
            .collect();
        let mut kw = cw.to_vec();
        // The windows follow the records, one per record in record order (windowRecs in kernels/dof.wgsl).
        kw[29] = 0;
        if let Some(p) = pupil {
            kw[29] = (2 * kernels.len() * n_waves) as u32;
            recs.extend(p.iter().flat_map(|w| w.iter().take(n_waves).flatten().copied()));
        }
        self.gpu.write(&h.kernel_recs, 0, &floats(&recs));
        kw[37] = n as u32;
        kw[38] = s.to_bits();
        kw[44..47].copy_from_slice(&[f(1.0), f(1.0), f(1.0)]);
        self.gpu.write(&h.cfg_k, 0, &words(&kw));
        let total = kernels.len() * n_waves;
        let per = MESH_CHUNK.max(h.key.8);
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        for start in (0..total).step_by(per) {
            let count = per.min(total - start);
            let g0c = self.chunk([0, 1, start as u32, count as u32]);
            let g1c = self.chunk([1, 1, start as u32, count as u32]);
            self.pass(&mut enc, "meshWindow", &h.g1k, &g0c, [count as u32, 1, 1]);
            self.pass(&mut enc, "meshVerts", &h.g1k, &g0c, [coarse.div_ceil(64) as u32, count as u32, 1]);
            self.pass(&mut enc, "meshBox", &h.g1k, &g0c, [count as u32, 1, 1]);
            self.pass(&mut enc, "meshVerts", &h.g1k, &g1c, [fine.div_ceil(64) as u32, count as u32, 1]);
            self.pass(&mut enc, "meshShape", &h.g1k, &g0c, [fine.div_ceil(64) as u32, count as u32, 1]);
            self.pass(&mut enc, "meshRaster", &h.g1k, &g0c, [cells.div_ceil(64) as u32, count as u32, 1]);
        }
        self.gpu.queue_submit([enc.finish()]);
        Ok(())
    }

    // cw is the frame's Dof uniform; the kernel extent table's words are written into it and into the uniform buffers.
    fn conv_setup(&self, fr: &DofFrame, plate: &DofPlate, out: [u32; 2], zero: &wgpu::BindGroup, cw: &mut [u32]) -> Result<Setup, Error> {
        let h = self.h;
        let gpu = self.gpu;
        let (ow, oh) = (out[0] as usize, out[1] as usize);
        let (w, hh, layers) = (plate.width as usize, plate.height as usize, plate.layers);
        let conv_rmax = fr.max_conv_radius_px as f64;
        let node_out = node_spacing(fr.node_px, out);
        let canvas_extra = ow / 2;
        let qf = fr.focus_q;
        // The thin lens blur radius in output pixels across, the larger of the lens's two sections (dof_frame).
        let radius = |q: f64| fr.blur_slope * (q - qf).abs();
        let dq = fr.band_dq;
        let plate_groups = [(w as u32).div_ceil(8), (hh as u32).div_ceil(8), layers];
        gpu.write(&h.band_work, 0, &words(&[u32::MAX, 0]));
        let span = lensed_core::profile::span("dof.setup.depthRange");
        self.run("depthRange", zero, plate_groups);
        let range = self.read_u32(&h.band_work, 2)?;
        span.end();
        let (qlo_p, qhi) = (f32::from_bits(range[0]) as f64, f32::from_bits(range[1]) as f64);
        if range[0] == u32::MAX {
            return Ok(Setup { in_focus_area: 1.0, passes: vec![], ranges: vec![], margin: 0.0, chief_built: false, extents: None, flat: vec![], windows: HashMap::new() });
        }
        let qlo = (qlo_p / dq).floor() * dq;
        let bands = ((qhi - qlo) / dq).floor() as usize + 2;
        if bands + 2 > 4096 {
            return Err(Error::new(format!("depthOfField: {bands} depth bands, more than 4094; raise depthOfField.bandPx")));
        }
        // The margin is the whole canvas allowance for every focus, so no source's light enters or leaves the canvas as the focus changes.
        let margin = (canvas_extra as f64 / 2.0 / 8.0).floor() * 8.0;
        // The largest kernel margin in conv pixels that a transform of CONV_SIDES holds with a block of MIN_BLOCK.
        let rc_fit = CONV_SIDES.iter().rev().find(|&&n| tile_room(h.key.8, n, 1) > 0).map_or(0, |&n| (n - 1 - MIN_BLOCK) / 2 - BLOCK_SLACK) as f64;
        // A band's conv scale: the largest power of two at most min(1, maxConvRadiusPx / r), drawn also at twice that scale over the top quarter of each octave, the two weighted to cross over continuously with the focus.
        // r is the thin lens margin (1.25 times the blur radius plus 6 pixels).
        // The level is also held a quarter octave under the one at which `reach`, the farthest reach of the band's kernels in output pixels, fills rc_fit, so both drawings fit a transform.
        let passes = |b: usize, reach: f64| -> Vec<(f32, f64, f32, usize, usize)> {
            let qb = qlo + b as f64 * dq;
            let ro = radius(qb) * 1.25 + 6.0;
            let fit = ((rc_fit - 2.0) / reach.max(1e-9)).log2() - 0.25;
            let lv = (conv_rmax / ro).min(1.0).log2().min(fit).max(MIN_CONV_SCALE);
            let base = lv.floor();
            let fl = lv - base;
            let mk = |s: f32, wgt: f32| {
                let rc = (ro * s as f64).ceil() as usize + 2;
                let node_conv = (node_out * s as f64).round() as usize;
                (wgt, qb, s, rc, node_conv)
            };
            let s0 = 2f32.powf(base as f32);
            let up = if base < 0.0 && fl > 0.75 { ((fl - 0.75) / 0.25) as f32 } else { 0.0 };
            let mut v = vec![];
            if up < 1.0 {
                v.push(mk(s0, 1.0 - up));
            }
            if up > 0.0 {
                v.push(mk(s0 * 2.0, up));
            }
            v
        };
        // The chief map, read back for the node placement; nodes whose ray fails are extrapolated from live neighbors.
        gpu.write(&h.conv_side, 0, &words(&[CHIEF_NODES[0], CHIEF_NODES[1], ow as u32, oh as u32, 1.0f32.to_bits(), 0, 0, 0]));
        let span = lensed_core::profile::span("dof.setup.chief");
        self.run("chiefBuild", zero, [CHIEF_NODES[0].div_ceil(8), CHIEF_NODES[1].div_ceil(8), 1]);
        let raw = self.read_u32(&h.chief, (CHIEF_NODES[0] * CHIEF_NODES[1] * 2) as usize)?;
        span.end();
        let mut chief: Vec<(f64, f64)> = raw.chunks(2).map(|c| (f32::from_bits(c[0]) as f64, f32::from_bits(c[1]) as f64)).collect();
        let chief_live: Vec<bool> = chief.iter().map(|p| p.0 > -1e8).collect();
        if !chief_live.iter().any(|&l| l) {
            return Err(Error::new("depthOfField: no chief ray of the plate reaches the sensor"));
        }
        fill_dead(&mut chief, CHIEF_NODES);
        let flat: Vec<f32> = chief.iter().flat_map(|p| [p.0 as f32, p.1 as f32]).collect();
        gpu.write(&h.chief, 0, &floats(&flat));
        let chief_flat = flat;
        // Full mode: the kernel extent table over the bands that hold a pixel over exactThreshold, read by exactShare from here on.
        let span = lensed_core::profile::span("dof.setup.extents");
        let extents = if fr.full && fr.exact_blur_px > 0.0 { self.kernel_extents(fr, plate, qlo, dq, cw)? } else { None };
        span.end();
        // Full mode: the Hi-Z pyramid of the exact splat's visibility walk.
        if fr.full {
            for l in 1..=HIZ_LEVELS {
                let g = self.chunk([l as u32, 0, 0, 0]);
                self.run("hizBuild", &g, [w.div_ceil(8 << l) as u32, hh.div_ceil(8 << l) as u32, 1]);
            }
        }
        let nodes = CHIEF_NODES;
        let chief_at = |u: f64, v: f64| -> (f64, f64) {
            let gx = (u / w as f64 * (nodes[0] - 1) as f64).clamp(0.0, (nodes[0] - 1) as f64 - 1e-4);
            let gy = (v / hh as f64 * (nodes[1] - 1) as f64).clamp(0.0, (nodes[1] - 1) as f64 - 1e-4);
            let (i, j) = (gx as usize, gy as usize);
            let (fx, fy) = (gx - i as f64, gy - j as f64);
            let at = |a: usize, b: usize| chief[b * nodes[0] as usize + a];
            let (a, b, c, dd) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
            ((a.0 * (1.0 - fx) + b.0 * fx) * (1.0 - fy) + (c.0 * (1.0 - fx) + dd.0 * fx) * fy, (a.1 * (1.0 - fx) + b.1 * fx) * (1.0 - fy) + (c.1 * (1.0 - fx) + dd.1 * fx) * fy)
        };
        let mut geo: Vec<u32> = vec![f(qlo), f(dq), bands as u32, 0];
        // Activity cells: a grid of CELL_OUT output pixels anchored at the frame origin, the same for every band and scale.
        let k0 = (-margin / CELL_OUT).floor() - 1.0;
        let tx = (((ow as f64 + margin) / CELL_OUT).ceil() - k0 + 2.0) as u32;
        let ty = (((oh as f64 + margin) / CELL_OUT).ceil() - k0 + 2.0) as u32;
        let mut flags_n = 0usize;
        let mut grid = vec![];
        for _ in 0..=bands {
            geo.extend_from_slice(&[(CELL_OUT as f32).to_bits(), f(k0), tx | (ty << 16), flags_n as u32]);
            grid.push(flags_n);
            flags_n += (tx * ty) as usize;
        }
        let flag_base = (2 * (bands + 1)).div_ceil(4);
        geo[3] = flag_base as u32;
        if 4 * (flag_base + flags_n) > h.band_work_words {
            return Err(Error::new("depthOfField: too many depth bands for the band work buffer; raise depthOfField.bandPx"));
        }
        gpu.write(&h.band_geom, 0, &words(&geo));
        let reach_side = [CHIEF_NODES[0], CHIEF_NODES[1], 0, 0, 1.0f32.to_bits(), f(margin), 0, 0];
        gpu.write(&h.conv_side, 0, &words(&reach_side));
        self.clear(&h.band_work, Some((4 * (flag_base + flags_n) * 4) as u64));
        let span = lensed_core::profile::span("dof.setup.bandCount");
        self.run("bandCount", zero, plate_groups);
        let work = self.read_u32(&h.band_work, 4 * (flag_base + flags_n))?;
        span.end();
        let mut starts = vec![];
        let mut ranges = vec![];
        let mut total = 0u32;
        for &count in &work[..=bands] {
            starts.push(total);
            ranges.push((total as usize, count as usize));
            total += count;
        }
        if total as usize > 2 * h.lit_sources.max(1) {
            return Err(Error::new("depthOfField: band list overflow"));
        }
        // A band whose thin lens margin does not fit a transform at the smallest conv scale fails the frame here, before its reaches are traced.
        for b in (0..=bands).filter(|&b| ranges[b].1 != 0) {
            let rc = ((radius(qlo + b as f64 * dq) * 1.25 + 6.0) * MIN_CONV_SCALE.exp2()).ceil() + 2.0;
            if rc > rc_fit {
                return Err(margin_error(rc as usize));
            }
        }
        gpu.write(&h.band_work, ((bands + 1) * 4) as u64, &words(&starts));
        self.run("bandFill", zero, plate_groups);
        // The plate point whose chief ray lands at an output point: the nearest live entry of a 16 plate pixel table, then Newton steps that keep the smallest residual among live cells.
        let live_at = |u: f64, v: f64| -> bool {
            let gx = ((u.max(0.0) / w as f64 * (nodes[0] - 1) as f64) as usize).min(nodes[0] as usize - 2);
            let gy = ((v.max(0.0) / hh as f64 * (nodes[1] - 1) as f64) as usize).min(nodes[1] as usize - 2);
            let nx = nodes[0] as usize;
            chief_live[gy * nx + gx] && chief_live[gy * nx + gx + 1] && chief_live[(gy + 1) * nx + gx] && chief_live[(gy + 1) * nx + gx + 1]
        };
        let inv_step = 16usize;
        let inv_table: Vec<(f64, f64, f64, f64)> = (0..=hh / inv_step)
            .flat_map(|j| (0..=w / inv_step).map(move |i| ((i * inv_step) as f64 + 0.5, (j * inv_step) as f64 + 0.5)))
            .filter(|&(u, v)| live_at(u, v))
            .map(|(u, v)| {
                let p = chief_at(u, v);
                (u, v, p.0, p.1)
            })
            .collect();
        if inv_table.is_empty() {
            return Err(Error::new("depthOfField: the chief map has no live cell"));
        }
        let inv_cell = 64.0f64;
        let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (k, e) in inv_table.iter().enumerate() {
            if e.2.is_finite() && e.3.is_finite() {
                buckets.entry(((e.2 / inv_cell).floor() as i64, (e.3 / inv_cell).floor() as i64)).or_default().push(k);
            }
        }
        let nearest = |ox: f64, oy: f64| -> (f64, f64, f64, f64) {
            let (bx, by) = ((ox / inv_cell).floor() as i64, (oy / inv_cell).floor() as i64);
            for ring in 0..64i64 {
                let mut best: Option<(f64, usize)> = None;
                for dy in -ring..=ring {
                    for dx in -ring..=ring {
                        if dx.abs() != ring && dy.abs() != ring {
                            continue;
                        }
                        if let Some(list) = buckets.get(&(bx + dx, by + dy)) {
                            for &k in list {
                                let e = &inv_table[k];
                                let dd = (e.2 - ox).powi(2) + (e.3 - oy).powi(2);
                                if best.is_none_or(|b| dd < b.0) {
                                    best = Some((dd, k));
                                }
                            }
                        }
                    }
                }
                if let Some((dd, k)) = best {
                    if dd.sqrt() <= (ring + 1) as f64 * inv_cell {
                        return inv_table[k];
                    }
                }
            }
            *inv_table.iter().min_by(|a, b| ((a.2 - ox).powi(2) + (a.3 - oy).powi(2)).total_cmp(&((b.2 - ox).powi(2) + (b.3 - oy).powi(2)))).unwrap()
        };
        let cache: RefCell<HashMap<(i64, i64), (f32, f32)>> = RefCell::new(HashMap::new());
        let invert = |ox: f64, oy: f64| -> (f32, f32) {
            let start = nearest(ox, oy);
            let (mut u, mut v) = (start.0, start.1);
            let mut best = (u, v, (start.2 - ox).hypot(start.3 - oy));
            for _ in 0..12 {
                let p = chief_at(u, v);
                let e = 0.5;
                let pu = chief_at(u + e, v);
                let pv = chief_at(u, v + e);
                let (a, b, c, dd) = ((pu.0 - p.0) / e, (pv.0 - p.0) / e, (pu.1 - p.1) / e, (pv.1 - p.1) / e);
                let det = a * dd - b * c;
                if !det.is_finite() || det.abs() < 1e-9 {
                    break;
                }
                let (rx, ry) = (ox - p.0, oy - p.1);
                u = (u + (dd * rx - b * ry) / det).clamp(0.5, w as f64 - 0.5);
                v = (v + (-c * rx + a * ry) / det).clamp(0.5, hh as f64 - 0.5);
                let q = chief_at(u, v);
                let res = (q.0 - ox).hypot(q.1 - oy);
                if live_at(u, v) && res < best.2 {
                    best = (u, v, res);
                }
            }
            (best.0 as f32, best.1 as f32)
        };
        let tile_room = |n: usize, k: usize| tile_room(h.key.8, n, k);
        // The field nodes of band b at conv scale s and node spacing `node` conv pixels whose hat reaches a cell that holds sources, at output positions node / s apart about the frame center, so both edges of each axis lie alike between nodes.
        let band_nodes = |b: usize, s: f32, node: usize| -> Vec<(f64, f64, f32, f32, f32, f32)> {
            let off = grid[b];
            let cell_on = |i: i64, j: i64| -> bool {
                if i < 0 || j < 0 || i >= tx as i64 || j >= ty as i64 {
                    return false;
                }
                work[4 * (flag_base + off + (j as u32 * tx + i as u32) as usize) + 2] != 0
            };
            let so = node as f64 / s as f64;
            let (fcx, fcy) = (0.5 * ow as f64, 0.5 * oh as f64);
            let mut found = vec![];
            let kx0 = ((k0 * CELL_OUT - so - fcx) / so).floor() as i64;
            let kx1 = (((k0 + tx as f64) * CELL_OUT + so - fcx) / so).ceil() as i64;
            let ky0 = ((k0 * CELL_OUT - so - fcy) / so).floor() as i64;
            let ky1 = (((k0 + ty as f64) * CELL_OUT + so - fcy) / so).ceil() as i64;
            for kx in kx0..=kx1 {
                for ky in ky0..=ky1 {
                    let (ox, oy) = (fcx + kx as f64 * so, fcy + ky as f64 * so);
                    let hw = so + 2.0 / s as f64;
                    let ci0 = ((ox - hw) / CELL_OUT).floor() as i64 - k0 as i64;
                    let ci1 = ((ox + hw) / CELL_OUT).floor() as i64 - k0 as i64;
                    let cj0 = ((oy - hw) / CELL_OUT).floor() as i64 - k0 as i64;
                    let cj1 = ((oy + hw) / CELL_OUT).floor() as i64 - k0 as i64;
                    let on = (cj0..=cj1).any(|cj| (ci0..=ci1).any(|ci| cell_on(ci, cj)));
                    if !on {
                        continue;
                    }
                    let (cx, cy) = ((ox + margin) * s as f64 - 0.5, (oy + margin) * s as f64 - 0.5);
                    // A node outside the frame takes the kernel of its own point, from the plate point nearest its chief ray (invert).
                    let (ocx, ocy) = (ox, oy);
                    let k = ((ocx * 8.0).floor() as i64, (ocy * 8.0).floor() as i64);
                    let hit = cache.borrow().get(&k).copied();
                    let (pu, pv) = match hit {
                        Some(p) => p,
                        None => {
                            let p = invert(ocx, ocy);
                            cache.borrow_mut().insert(k, p);
                            p
                        }
                    };
                    found.push((ox, oy, cx as f32, cy as f32, pu, pv));
                }
            }
            found
        };
        // The reach of each node's kernel in output pixels and its pupil windows (kernelReach), traced at the plate point the band pass traces it from, by the point's bits, each point traced once.
        // The entries of the render before are taken while everything else kernelReach reads is the same (ReachCache).
        let n_waves = fr.lambdas.len() - 1;
        let key = reach_key(cw, &reach_side, &chief_flat, fr);
        let before: HashMap<[u32; 3], (f32, Vec<[f32; 4]>)> = match self.me.reach_cache.lock().unwrap().take() {
            Some(c) if c.key == key => c.known,
            _ => HashMap::new(),
        };
        let mut known: HashMap<[u32; 3], (f32, Vec<[f32; 4]>)> = HashMap::new();
        let mut counts = [0usize; 2];
        let mut trace_reaches = |known: &mut HashMap<[u32; 3], (f32, Vec<[f32; 4]>)>, points: &[[f32; 3]]| -> Result<(), Error> {
            let mut missing: Vec<[f32; 3]> = vec![];
            for p in points {
                let key = p.map(f32::to_bits);
                if known.contains_key(&key) {
                    continue;
                }
                if let Some(r) = before.get(&key) {
                    known.insert(key, r.clone());
                    counts[1] += 1;
                } else {
                    known.insert(key, (0.0, vec![]));
                    missing.push(*p);
                }
            }
            counts[0] += missing.len();
            for (p, r) in missing.iter().zip(self.kernel_reach(cw, &missing, n_waves)?) {
                known.insert(p.map(f32::to_bits), r);
            }
            Ok(())
        };
        // The farthest reach of each band's kernels at its field nodes of conv scale 1, which bounds the band's conv scale with the thin lens margin.
        // These nodes do not depend on the conv scale, so the bound and the octave weights move continuously with the focus.
        let node_full = (node_out).round() as usize;
        let span = lensed_core::profile::span("dof.setup.probeNodes");
        let probes: Vec<(usize, [f32; 3])> = (0..grid.len())
            .filter(|&b| ranges[b].1 != 0)
            .flat_map(|b| {
                let qb = qlo + b as f64 * dq;
                band_nodes(b, 1.0, node_full).into_iter().map(move |t| (b, kernel_point(fr, t.4, t.5, qb)))
            })
            .collect();
        span.end();
        let span = lensed_core::profile::span("dof.setup.probeReach");
        trace_reaches(&mut known, &probes.iter().map(|p| p.1).collect::<Vec<_>>())?;
        span.end();
        let mut band_reach = vec![0.0f64; grid.len()];
        for (b, p) in &probes {
            band_reach[*b] = band_reach[*b].max(known[&p.map(f32::to_bits)].0 as f64);
        }
        let span = lensed_core::profile::span("dof.setup.passNodes");
        let mut pending: Vec<PendingPass> = vec![];
        for b in 0..grid.len() {
            if ranges[b].1 == 0 {
                continue;
            }
            for (wgt, qb, s, rc, node) in passes(b, band_reach[b]) {
                pending.push((b, wgt, qb, s, rc, node, band_nodes(b, s, node)));
            }
        }
        let points: Vec<[f32; 3]> = pending.iter().flat_map(|p| p.6.iter().map(move |t| kernel_point(fr, t.4, t.5, p.2))).collect();
        span.end();
        let span = lensed_core::profile::span("dof.setup.passReach");
        trace_reaches(&mut known, &points)?;
        span.end();
        lensed_core::profile::record("count.dofReachTraced", counts[0] as f64);
        lensed_core::profile::record("count.dofReachKept", counts[1] as f64);
        let span = lensed_core::profile::span("dof.setup.blocks");
        let reaches: Vec<f32> = points.iter().map(|p| known[&p.map(f32::to_bits)].0).collect();
        let mut at_reach = 0usize;
        let mut out_passes: Vec<BandPass> = vec![];
        for (b, wgt, qb, s, rc_blur, node, found) in pending {
            let off = grid[b];
            let cell_on = |i: i64, j: i64| -> bool {
                if i < 0 || j < 0 || i >= tx as i64 || j >= ty as i64 {
                    return false;
                }
                work[4 * (flag_base + off + (j as u32 * tx + i as u32) as usize) + 2] != 0
            };
            // Whether a cell holds a source with green light and a hideable share below 1 (bandCount in kernels/dof.wgsl).
            let cell_partial = |i: i64, j: i64| -> bool {
                if i < 0 || j < 0 || i >= tx as i64 || j >= ty as i64 {
                    return false;
                }
                work[4 * (flag_base + off + (j as u32 * tx + i as u32) as usize) + 3] != 0
            };
            // Whether a cell within 2 conv pixels of the conv pixels x0 to x1 and y0 to y1 (inclusive) passes `test`, at conv scale s.
            let rect_any = |x0: i64, x1: i64, y0: i64, y1: i64, s: f64, test: &dyn Fn(i64, i64) -> bool| -> bool {
                let to_cell = |c: f64| ((c / s - margin) / CELL_OUT).floor() as i64 - k0 as i64;
                let (ci0, ci1) = (to_cell(x0 as f64 - 2.0), to_cell(x1 as f64 + 3.0));
                let (cj0, cj1) = (to_cell(y0 as f64 - 2.0), to_cell(y1 as f64 + 3.0));
                (cj0..=cj1).any(|cj| (ci0..=ci1).any(|ci| test(ci, cj)))
            };
            let always_hide = self.me.always_hide_transform;
            // The kernel margin in conv pixels: the thin lens blur bound, or the farthest reach of the pass's kernels where the lens spreads its light wider.
            let reach = reaches[at_reach..at_reach + found.len()].iter().fold(0.0f32, |m, &r| m.max(r)) as f64;
            at_reach += found.len();
            let rc = rc_blur.max((reach * s as f64).ceil() as usize + 2);
            // A node is skipped where its hat plus the kernel margin misses the frame.
            let active: Vec<(f32, f32, f32, f32)> = found
                .iter()
                .filter(|t| {
                    let hw = node as f64 / s as f64 + 2.0 / s as f64;
                    let kr = rc as f64 / s as f64;
                    !(t.0 + hw + kr < 0.0 || t.0 - hw - kr > ow as f64 || t.1 + hw + kr < 0.0 || t.1 - hw - kr > oh as f64)
                })
                .map(|t| (t.2, t.3, t.4, t.5))
                .collect();
            // The node's hat covers 2 node + 1 conv pixels per axis from its origin; it is cut into blocks of side n - 2 (rc + BLOCK_SLACK) - 1, and a block runs when a cell under it holds sources.
            // A block's hideable green takes its own transform when a cell under it holds a source with green light and a hideable share below 1; elsewhere it equals the block's green.
            // The transform side is the one of CONV_SIDES whose blocks that hold sources cost the least to transform, with the node's kernel transformed once.
            let hat = 2 * node + 1;
            let blocks_of = |block: usize, t: &(f32, f32, f32, f32)| -> Vec<(u32, u32, bool)> {
                let (hx, hy) = (t.0.floor() as i64 - node as i64, t.1.floor() as i64 - node as i64);
                let nb = hat.div_ceil(block);
                let mut v = vec![];
                for by in 0..nb {
                    for bx in 0..nb {
                        let (ox, oy) = (bx * block, by * block);
                        let (wx, wy) = (block.min(hat - ox) as i64, block.min(hat - oy) as i64);
                        let (x0, x1, y0, y1) = (hx + ox as i64, hx + ox as i64 + wx - 1, hy + oy as i64, hy + oy as i64 + wy - 1);
                        if rect_any(x0, x1, y0, y1, s as f64, &cell_on) {
                            v.push((ox as u32, oy as u32, always_hide || rect_any(x0, x1, y0, y1, s as f64, &cell_partial)));
                        }
                    }
                }
                v
            };
            // A block keeps the kernel margin plus BLOCK_SLACK conv pixels free on each side of its transform, so no kernel's light wraps around the transform.
            let pad = rc + BLOCK_SLACK;
            let mut best: Option<(f64, usize, usize)> = None;
            for &n in &CONV_SIDES {
                if n < 2 * pad + 1 + MIN_BLOCK || tile_room(n, 1) == 0 {
                    continue;
                }
                let block = n - 2 * pad - 1;
                let count: usize = active.iter().map(|t| blocks_of(block, t).len()).sum();
                let cost = (4 * count + 2 * active.len()) as f64 * (n * n) as f64 * (n as f64).log2();
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, n, block));
                }
            }
            let Some((_, n, block)) = best else {
                return Err(margin_error(rc));
            };
            let nodes: Vec<PassNode> = active
                .iter()
                .map(|t| PassNode { cx: t.0, cy: t.1, pu: t.2, pv: t.3, blocks: blocks_of(block, t) })
                .filter(|p| !p.blocks.is_empty())
                .collect();
            if !nodes.is_empty() {
                out_passes.push(BandPass { band: b, wgt, qb, s, rc: pad, node, n, block, nodes });
            }
        }
        span.end();
        self.wait();
        // The chief ray map at the focus distance is the map at infinity with plate offsets scaled by 1 / (1 + dz q) (chiefAtQ in kernels/dof.wgsl).
        let e = 8.0;
        let ef = e / (1.0 + fr.anchor_dz / 1000.0 * qf).max(1e-3);
        let (cu, cv) = (fr.cx, fr.cy);
        let (a, b) = (chief_at(cu + ef, cv), chief_at(cu - ef, cv));
        let (c, dd) = (chief_at(cu, cv + ef), chief_at(cu, cv - ef));
        let (jx, jy) = (((a.0 - b.0) / (2.0 * e), (a.1 - b.1) / (2.0 * e)), ((c.0 - dd.0) / (2.0 * e), (c.1 - dd.1) / (2.0 * e)));
        let in_focus_area = (jx.0 * jy.1 - jx.1 * jy.0).abs();
        // The flat field's plate points from the chief map, extended linearly past the plate's edges as chiefAt in kernels/dof.wgsl.
        let flat = if fr.compensate_vignetting {
            let chief_lin = |u: f64, v: f64| -> Option<[f64; 2]> {
                let gx = u / w as f64 * (nodes[0] - 1) as f64;
                let gy = v / hh as f64 * (nodes[1] - 1) as f64;
                let i = gx.floor().clamp(0.0, (nodes[0] - 2) as f64) as usize;
                let j = gy.floor().clamp(0.0, (nodes[1] - 2) as f64) as usize;
                let (fx, fy) = (gx - i as f64, gy - j as f64);
                let at = |a: usize, b: usize| chief[b * nodes[0] as usize + a];
                let (a, b, c, dd) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
                Some([(a.0 * (1.0 - fx) + b.0 * fx) * (1.0 - fy) + (c.0 * (1.0 - fx) + dd.0 * fx) * fy, (a.1 * (1.0 - fx) + b.1 * fx) * (1.0 - fy) + (c.1 * (1.0 - fx) + dd.1 * fx) * fy])
            };
            dof_flat_points(fr, out, chief_lin)
        } else {
            vec![]
        };
        *self.me.reach_cache.lock().unwrap() = Some(ReachCache { key, known: known.clone(), counts });
        let windows = known.into_iter().map(|(k, v)| (k, v.1)).collect();
        Ok(Setup { in_focus_area, passes: out_passes, ranges, margin, chief_built: true, extents, flat, windows })
    }

    // The kernel extent table (exactExtent) over the depth bands from the lowest to one past the highest of the pixels over exactThreshold, on the band grid of qlo and dq.
    // The table is traced into the kernel buffer, copied to the band geometry buffer from EXT_BASE, and read back; its words go into cw and the uniform buffers.
    fn kernel_extents(&self, fr: &DofFrame, plate: &DofPlate, qlo: f64, dq: f64, cw: &mut [u32]) -> Result<Option<DofExtents>, Error> {
        let h = self.h;
        let t = fr.exact_threshold;
        let (mut lo, mut hi) = (usize::MAX, 0usize);
        for (i, &q) in plate.inv_z.iter().enumerate() {
            if q < 0.0 {
                continue;
            }
            let c = &plate.rgba[4 * i..4 * i + 3];
            let y = c[0] as f64 * fr.luma[0] + c[1] as f64 * fr.luma[1] + c[2] as f64 * fr.luma[2];
            if y <= t {
                continue;
            }
            let b = ((q as f64 - qlo) / dq).floor().max(0.0) as usize;
            lo = lo.min(b);
            hi = hi.max(b + 1);
        }
        if lo == usize::MAX {
            return Ok(None);
        }
        let bands = hi - lo + 1;
        if bands > EXT_MAX_BANDS {
            return Err(Error::new(format!("depthOfField: the pixels over exactThreshold span {bands} depth bands, more than {EXT_MAX_BANDS}; raise depthOfField.bandPx")));
        }
        let nodes = dof_extent_nodes(plate.width, plate.height);
        let n = (nodes[0] * nodes[1]) as usize;
        let q0 = qlo + lo as f64 * dq;
        cw[55] = bands as u32;
        cw[62] = f(q0);
        cw[63] = f(dq);
        self.gpu.write(&h.cfg, 0, &words(cw));
        self.gpu.write(&h.cfg_k, 0, &words(cw));
        let g = self.chunk([lo as u32, bands as u32, nodes[0], nodes[1]]);
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        self.pass(&mut enc, "exactExtent", &h.g1k, &g, [n as u32, bands as u32, 1]);
        enc.copy_buffer_to_buffer(&h.kernel_acc, 0, &h.band_geom, (EXT_BASE * 16) as u64, (bands * n * 4) as u64);
        self.gpu.queue_submit([enc.finish()]);
        let radius = self.read_u32(&h.kernel_acc, bands * n)?.into_iter().map(f32::from_bits).collect();
        Ok(Some(DofExtents { q0, dq, bands, nodes, radius }))
    }

    // Returns the blocks that transformed their hideable green and those that took their green.
    fn conv_passes(&self, fr: &DofFrame, cw: &[u32], setup: &Setup, out: [u32; 2], mesh_grid: usize) -> Result<[usize; 2], Error> {
        let h = self.h;
        let gpu = self.gpu;
        let (ow, oh) = (out[0] as usize, out[1] as usize);
        let margin = setup.margin;
        {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            for b in &h.layer {
                enc.clear_buffer(b, 0, None);
            }
            gpu.queue_submit([enc.finish()]);
        }
        {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            for a in &h.accum {
                enc.clear_buffer(a, 0, None);
            }
            gpu.queue_submit([enc.finish()]);
        }
        let scale_index = |s: f32| if s == 1.0 { 0 } else if s == 0.5 { 1 } else if s == 0.25 { 2 } else { 3 };
        let kernel_batch = h.key.8;
        // The batches of each pass: its nodes in kernel order, and its blocks as (kernel in the batch, node, block).
        let batches: Vec<Vec<Batch>> = setup.passes.iter().map(|p| pass_batches(p, kernel_batch)).collect();
        // Each kernel batch is one part of the bands step, counted once the GPU has finished it.
        let planned: usize = batches.iter().map(|b| b.len()).sum();
        let own: usize = batches.iter().flatten().map(|b| b.thirds).sum();
        let all: usize = batches.iter().flatten().map(|b| b.tiles.len()).sum();
        lensed_core::profile::record("count.dofPasses", setup.passes.len() as f64);
        lensed_core::profile::record("count.dofBatches", planned as f64);
        lensed_core::profile::record("count.dofBlocks", all as f64);
        self.me.progress.step("bands", planned as u32, true);
        // The last submission of each batch the GPU may not have finished, oldest first.
        let mut in_flight: std::collections::VecDeque<wgpu::SubmissionIndex> = std::collections::VecDeque::new();
        let finish_one = |q: &mut std::collections::VecDeque<wgpu::SubmissionIndex>| -> Result<(), Error> {
            if let Some(index) = q.pop_front() {
                gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None }).map_err(|e| Error::new(format!("GPU wait failed: {e}")))?;
                self.me.progress.part();
            }
            Ok(())
        };
        // The band passes from the nearest band to the farthest, and the band composited last.
        let order: Vec<usize> = (0..setup.passes.len()).rev().collect();
        let mut last_band: Option<usize> = None;
        for (oi, &pi) in order.iter().enumerate() {
            let (pass, pass_batches) = (&setup.passes[pi], &batches[pi]);
            let (start, count) = setup.ranges[pass.band];
            let (s, n) = (pass.s, pass.n);
            let (cwid, chgt) = (((ow as f64 + 2.0 * margin) * s as f64).ceil() as u32, ((oh as f64 + 2.0 * margin) * s as f64).ceil() as u32);
            gpu.write(&h.conv_side, 0, &words(&[CHIEF_NODES[0], CHIEF_NODES[1], cwid, chgt, s.to_bits(), f(margin), pass.wgt.to_bits(), 0]));
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            enc.clear_buffer(&h.conv_src, 0, Some((cwid * chgt * 20) as u64));
            for s0 in (0..count).step_by(4_000_000) {
                let m = 4_000_000usize.min(count - s0);
                let g = self.chunk([0, 0, (start + s0) as u32, m as u32]);
                let groups = m.div_ceil(64);
                let gx = groups.min(65535);
                self.pass(&mut enc, "bandSplat", &h.g1, &g, [gx as u32, groups.div_ceil(gx) as u32, 1]);
            }
            gpu.queue_submit([enc.finish()]);
            let gconv = &h.gc[scale_index(s)];
            for batch in pass_batches {
                let kcount = batch.nodes.len();
                let tiles = batch.tiles.len();
                let recs: Vec<[f32; 4]> = batch
                    .nodes
                    .iter()
                    .enumerate()
                    .map(|(k, &ni)| {
                        let t = &pass.nodes[ni];
                        let p = kernel_point(fr, t.pu, t.pv, pass.qb);
                        [p[0], p[1], p[2], k as f32]
                    })
                    .collect();
                // Each kernel's pupil windows are those the reach pass traced at its point.
                let pupil: Option<Vec<&[[f32; 4]]>> = recs.iter().map(|r| setup.windows.get(&[r[0].to_bits(), r[1].to_bits(), r[2].to_bits()]).map(|w| w.as_slice())).collect();
                self.clear(&h.kernel_acc, Some((kcount * 3 * n * n * 4) as u64));
                self.kernel_meshes(fr, cw, &recs, pupil.as_deref(), n, s, mesh_grid)?;
                // Images: two per block, then the hideable green of each of the first `thirds` blocks, then two per kernel.
                let thirds = batch.thirds;
                let images = 2 * tiles + thirds;
                let kbase = images;
                gpu.write(&h.conv_params, 0, &words(&[n as u32, pass.node as u32, pass.rc as u32, cwid, chgt, tiles as u32, kbase as u32, kcount as u32, ow as u32, oh as u32, s.to_bits(), f(margin), pass.block as u32, 0, thirds as u32, 0]));
                // Per block: the conv pixel of its first sample, its node's kernel in the batch, the hat center's fraction past its conv pixel (16 bits per axis), and the block's offset in the node's hat.
                let info: Vec<u32> = batch
                    .tiles
                    .iter()
                    .flat_map(|&(k, ni, (bx, by))| {
                        let t = &pass.nodes[ni];
                        let (fx0, fy0) = (t.cx.floor(), t.cy.floor());
                        let frac = ((((t.cx - fx0) * 65535.0).round() as u32) & 0xffff) | ((((t.cy - fy0) * 65535.0).round() as u32) << 16);
                        [(fx0 as i32 - pass.node as i32 + bx as i32) as u32, (fy0 as i32 - pass.node as i32 + by as i32) as u32, k as u32, frac, bx, by, 0, 0]
                    })
                    .collect();
                gpu.write(&h.tile_info, 0, &words(&info));
                let nn = (n as u32).div_ceil(16);
                let mut enc = gpu.device.create_command_encoder(&Default::default());
                {
                    let mut p = enc.begin_compute_pass(&Default::default());
                    let conv = |p: &mut wgpu::ComputePass, e: &str, groups: [u32; 3]| {
                        p.set_pipeline(&self.me.cpipes[e]);
                        p.set_bind_group(0, gconv, &[]);
                        p.dispatch_workgroups(groups[0], groups[1], groups[2]);
                    };
                    // Rows of the block images: 1024 / n lines per workgroup, up to three lines per row.
                    let lines = (3 * n * n / 1024) as u32;
                    conv(&mut p, "kernelLoad", [nn, nn, kcount as u32]);
                    self.fft_pass(&mut p, n, 0, kbase, 2 * kcount);
                    conv(&mut p, "blockScale", [tiles as u32, 1, 1]);
                    conv(&mut p, "tileRows", [lines, tiles as u32, 1]);
                    self.fft_lines(&mut p, n, 0, 0, images, 1);
                    conv(&mut p, "tileMultiply", [nn, nn, tiles as u32]);
                    self.fft_lines(&mut p, n, 1, 0, images, 1);
                    conv(&mut p, "tileRowsAccum", [lines, tiles as u32, 1]);
                }
                in_flight.push_back(gpu.queue_submit([enc.finish()]));
                while in_flight.len() > BATCHES_IN_FLIGHT {
                    finish_one(&mut in_flight)?;
                    self.go_on()?;
                }
            }
            // A band's passes done: its image composited under the nearer bands.
            if order.get(oi + 1).is_none_or(|&next| setup.passes[next].band != pass.band) {
                self.composite_band(out, margin, last_band.is_some_and(|b| b == pass.band + 1));
                last_band = Some(pass.band);
            }
        }
        while !in_flight.is_empty() {
            finish_one(&mut in_flight)?;
        }
        // The composite into the output sum.
        gpu.write(&h.conv_params, 0, &words(&[0, 0, 0, 0, 0, 0, 0, 0, ow as u32, oh as u32, 1.0f32.to_bits(), f(margin), 0, 0, 0, 0]));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut p = enc.begin_compute_pass(&Default::default());
            p.set_pipeline(&self.me.cpipes["layerFinish"]);
            p.set_bind_group(0, &h.gc[0], &[]);
            p.dispatch_workgroups((ow as u32).div_ceil(16), (oh as u32).div_ceil(16), 1);
        }
        gpu.queue_submit([enc.finish()]);
        self.wait();
        Ok([own, all - own])
    }

    // Every scale's conv sum into the band image, which is then composited under the nearer bands (layerComposite), and the sums cleared; `adjacent` when the band composited before is the next nearer band.
    fn composite_band(&self, out: [u32; 2], margin: f64, adjacent: bool) {
        let (h, gpu) = (self.h, self.gpu);
        let (ow, oh) = (out[0] as usize, out[1] as usize);
        let f = |x: f64| (x as f32).to_bits();
        for (i, scale) in [1.0f32, 0.5, 0.25, 0.125].into_iter().enumerate() {
            let (cwid, chgt) = (((ow as f64 + 2.0 * margin) * scale as f64).ceil() as u32, ((oh as f64 + 2.0 * margin) * scale as f64).ceil() as u32);
            gpu.write(&h.conv_params, 0, &words(&[0, 0, 0, cwid, chgt, 0, 0, 0, ow as u32, oh as u32, scale.to_bits(), f(margin), 0, 0, 0, 0]));
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            {
                let mut p = enc.begin_compute_pass(&Default::default());
                p.set_pipeline(&self.me.cpipes["upsample"]);
                p.set_bind_group(0, &h.gc[i], &[]);
                p.dispatch_workgroups((ow as u32).div_ceil(16), (oh as u32).div_ceil(16), 1);
            }
            gpu.queue_submit([enc.finish()]);
        }
        gpu.write(&h.conv_params, 0, &words(&[0, 0, 0, 0, 0, 0, 0, 0, ow as u32, oh as u32, 1.0f32.to_bits(), f(margin), 0, adjacent as u32, 0, 0]));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut p = enc.begin_compute_pass(&Default::default());
            p.set_pipeline(&self.me.cpipes["layerComposite"]);
            p.set_bind_group(0, &h.gc[0], &[]);
            p.dispatch_workgroups((ow as u32).div_ceil(16), (oh as u32).div_ceil(16), 1);
        }
        for a in &h.accum {
            enc.clear_buffer(a, 0, None);
        }
        gpu.queue_submit([enc.finish()]);
    }

    // The 2D transforms of `count` n by n images from image `first`: rows then columns, forward or inverse.
    fn fft_pass(&self, p: &mut wgpu::ComputePass, n: usize, inverse: u32, first: usize, count: usize) {
        self.fft_lines(p, n, inverse, first, count, 0);
        self.fft_lines(p, n, inverse, first, count, 1);
    }

    // The transforms along the rows (cols 0) or the columns (cols 1) of `count` n by n images from image `first`, forward or inverse.
    fn fft_lines(&self, p: &mut wgpu::ComputePass, n: usize, inverse: u32, first: usize, count: usize, cols: u32) {
        let wds: Vec<u32> = vec![n as u32, n.trailing_zeros(), cols, inverse, count as u32, first as u32, 0, 0];
        let ub = self.gpu.buffer_with("dofFftParams", &words(&wds), wgpu::BufferUsages::UNIFORM);
        let g = self.gpu.bind_group(
            "dof fft",
            &self.me.lf,
            &[wgpu::BindGroupEntry { binding: 0, resource: ub.as_entire_binding() }, wgpu::BindGroupEntry { binding: 1, resource: self.h.fft_data.as_entire_binding() }],
        );
        p.set_pipeline(&self.me.fft);
        p.set_bind_group(0, &g, &[]);
        // Each workgroup takes 1024 / n lines.
        p.dispatch_workgroups((n * n / 1024).max(1) as u32, count as u32, 1);
    }

    // Full mode: every plate pixel with an exact share (dof_exact_share: over exactThreshold, and with a kernel radius over exactBlurPx in the kernel extent table), splatted through its own traced mesh with a visibility walk per ray, its share of its light (exactShare) at every wavelength.
    fn exact_splat(&self, fr: &DofFrame, cw: &[u32], plate: &DofPlate, mesh_grid: usize, extents: Option<&DofExtents>) -> Result<(), Error> {
        let h = self.h;
        let (pw, ph) = (plate.width as usize, plate.height as usize);
        let plane = pw * ph;
        let t = fr.exact_threshold;
        let mut recs: Vec<f32> = vec![];
        for i in 0..plane * plate.layers as usize {
            let q = plate.inv_z[i];
            if q < 0.0 {
                continue;
            }
            let c = &plate.rgba[4 * i..4 * i + 4];
            let y = c[0] as f64 * fr.luma[0] + c[1] as f64 * fr.luma[1] + c[2] as f64 * fr.luma[2];
            let p = i % plane;
            let (u, v) = ((p % pw) as f64 + 0.5, (p / pw) as f64 + 0.5);
            let blur = if extents.is_some() { fr.exact_blur_px } else { 0.0 };
            let share = dof_exact_share(y, t, blur, || extents.map_or(0.0, |e| e.radius_at(u / pw as f64, v / ph as f64, q as f64)));
            if share <= 0.0 {
                continue;
            }
            let a = (u - fr.cx) / fr.fx;
            let b = (v - fr.cy) / fr.fy;
            let dz = fr.anchor_dz / 1000.0;
            let flux = ((1.0 + dz * fr.focus_q) / (1.0 + dz * (q as f64).max(0.0))).powi(2);
            let k = share * flux / (1.0 + a * a + b * b).sqrt();
            recs.extend_from_slice(&[u as f32, v as f32, q, (i / plane) as f32, (c[0] as f64 * k) as f32, (c[1] as f64 * k) as f32, (c[2] as f64 * k) as f32, 0.0]);
        }
        let count = recs.len() / 8;
        let n_waves = fr.lambdas.len() - 1;
        let side = mesh_grid + 1;
        let coarse = (mesh_grid / (mesh_grid / 16).max(1) + 1).pow(2);
        let fine = side * side;
        let cells = mesh_grid * mesh_grid;
        // Each chunk of pixels is one part of the exact step, counted once the GPU has finished it.
        self.me.progress.step("exact", count.div_ceil(MESH_CHUNK) as u32, true);
        for s0 in (0..count).step_by(MESH_CHUNK) {
            let m = MESH_CHUNK.min(count - s0);
            self.gpu.write(&h.src_recs, 0, &floats(&recs[s0 * 8..(s0 + m) * 8]));
            let g0c = self.chunk([0, 1, 0, m as u32]);
            let g1c = self.chunk([1, 1, 0, m as u32]);
            // The pupil windows of the chunk's sources at every traced wavelength (meshWindow in kernels/dof.wgsl).
            {
                let mut enc = self.gpu.device.create_command_encoder(&Default::default());
                self.pass(&mut enc, "meshWindow", &h.g1, &g0c, [m as u32, n_waves as u32, 1]);
                self.gpu.queue_submit([enc.finish()]);
            }
            for (wv, wt) in fr.weights.iter().enumerate().take(n_waves) {
                let mut kw = cw.to_vec();
                kw[40] = wv as u32;
                kw[44..47].copy_from_slice(&[f(wt[0]), f(wt[1]), f(wt[2])]);
                self.gpu.write(&h.cfg, 0, &words(&kw));
                let mut enc = self.gpu.device.create_command_encoder(&Default::default());
                self.pass(&mut enc, "meshVerts", &h.g1, &g0c, [coarse.div_ceil(64) as u32, m as u32, 1]);
                self.pass(&mut enc, "meshBox", &h.g1, &g0c, [m as u32, 1, 1]);
                self.pass(&mut enc, "meshVerts", &h.g1, &g1c, [fine.div_ceil(64) as u32, m as u32, 1]);
                self.pass(&mut enc, "meshShape", &h.g1, &g0c, [fine.div_ceil(64) as u32, m as u32, 1]);
                self.pass(&mut enc, "meshRaster", &h.g1, &g0c, [cells.div_ceil(64) as u32, m as u32, 1]);
                self.gpu.queue_submit([enc.finish()]);
            }
            self.wait();
            self.me.progress.part();
            if let Err(e) = self.go_on() {
                self.gpu.write(&h.cfg, 0, &words(cw));
                return Err(e);
            }
        }
        self.gpu.write(&h.cfg, 0, &words(cw));
        Ok(())
    }
}

struct Setup {
    // The output pixels the in focus image of one plate pixel covers at the frame center: the Jacobian there of the chief ray map at the focus distance.
    in_focus_area: f64,
    passes: Vec<BandPass>,
    ranges: Vec<(usize, usize)>,
    margin: f64,
    chief_built: bool,
    // The kernel extent table of a full mode frame, None when every pixel over exactThreshold is traced.
    extents: Option<DofExtents>,
    // The plate points of the flat field (dof_flat_points), empty without depthOfField.compensateVignetting.
    flat: Vec<DofFlatPoint>,
    // The pupil windows per traced wavelength of every kernel point the reach pass traced (kernel_reach), by the point's bits.
    windows: HashMap<[u32; 3], Vec<[f32; 4]>>,
}

// The field node spacing of a render in output pixels: depthOfField.nodePx, at most the shorter output side over DOF_MIN_NODES_ACROSS, and at least the smallest nodePx.
pub fn node_spacing(node_px: u32, out: [u32; 2]) -> f64 {
    let cap = (out[0].min(out[1]) as f64 / DOF_MIN_NODES_ACROSS).max(lensed_core::rig::DEPTH_OF_FIELD_MIN_NODE_PX);
    (node_px as f64).min(cap)
}


// The plate point (u, v) and inverse depth a band pass at inverse depth qb traces the kernel of a node from, the node's plate point (pu, pv) at infinity.
// A band at q = 0 traces its kernels from 10 km.
// A node's kernel is traced from the plate point whose chief ray at the band's depth lands on the node: its point at infinity scaled about the plate center by 1 + dz q (chiefAtQ in kernels/dof.wgsl).
fn kernel_point(fr: &DofFrame, pu: f32, pv: f32, qb: f64) -> [f32; 3] {
    let qk = qb.max(1e-4);
    let grow = 1.0 + fr.anchor_dz / 1000.0 * qk;
    [(fr.cx + (pu as f64 - fr.cx) * grow) as f32, (fr.cy + (pv as f64 - fr.cy) * grow) as f32, qk as f32]
}

// The kernels a batch of the band passes holds at transform side n: the batch size up to CONV_N_MAX, fewer above it.
fn batch_kernels(kernel_batch: usize, n: usize) -> usize {
    if n > CONV_N_MAX { kernel_batch * CONV_N_MAX * CONV_N_MAX / (n * n) } else { kernel_batch }.max(1)
}

// The blocks a batch with k kernels at transform side n may hold: the transform buffer holds 4 kernel_batch CONV_N_MAX^2 complex values, two images per kernel and at most three per block, and the block table DOF_TILE_MAX blocks.
fn tile_room(kernel_batch: usize, n: usize, k: usize) -> usize {
    let images = 4 * kernel_batch * CONV_N_MAX * CONV_N_MAX / (n * n);
    (images.saturating_sub(2 * k) / 3).min(DOF_TILE_MAX)
}

// A kernel batch of a band pass: the pass's nodes whose kernels it traces, its blocks as (kernel in the batch, node, block offset), and how many of its first blocks transform their hideable green.
struct Batch {
    nodes: Vec<usize>,
    tiles: Vec<(usize, usize, (u32, u32))>,
    thirds: usize,
}

// The batches of a band pass: nodes in order, each batch holding at most batch_kernels kernels and the blocks tile_room allows; a node whose blocks do not fit is traced again in the next batch for the rest.
// Within a batch the blocks that transform their hideable green come first, in node order, then the others.
fn pass_batches(p: &BandPass, kernel_batch: usize) -> Vec<Batch> {
    let kmax = batch_kernels(kernel_batch, p.n);
    let mut out = vec![];
    let mut cur = Batch { nodes: vec![], tiles: vec![], thirds: 0 };
    let mut hide: Vec<bool> = vec![];
    let order = |b: Batch, hide: &mut Vec<bool>| -> Batch {
        let (first, rest): (Vec<_>, Vec<_>) = b.tiles.into_iter().zip(hide.drain(..)).partition(|t| t.1);
        let thirds = first.len();
        Batch { nodes: b.nodes, tiles: first.into_iter().chain(rest).map(|t| t.0).collect(), thirds }
    };
    for (ni, node) in p.nodes.iter().enumerate() {
        let mut rest = &node.blocks[..];
        while !rest.is_empty() {
            let room = tile_room(kernel_batch, p.n, cur.nodes.len() + 1).saturating_sub(cur.tiles.len());
            if cur.nodes.len() >= kmax || room == 0 {
                let full = std::mem::replace(&mut cur, Batch { nodes: vec![], tiles: vec![], thirds: 0 });
                out.push(order(full, &mut hide));
                continue;
            }
            let m = room.min(rest.len());
            let k = cur.nodes.len();
            cur.nodes.push(ni);
            cur.tiles.extend(rest[..m].iter().map(|&b| (k, ni, (b.0, b.1))));
            hide.extend(rest[..m].iter().map(|b| b.2));
            rest = &rest[m..];
        }
    }
    if !cur.nodes.is_empty() {
        out.push(order(cur, &mut hide));
    }
    out
}

// Fills the chief map nodes whose ray failed (x below -1e8) by linear extrapolation from live neighbors, ring by ring.
fn fill_dead(chief: &mut [(f64, f64)], nodes: [u32; 2]) {
    let (nx, ny) = (nodes[0] as i64, nodes[1] as i64);
    let dead = |p: (f64, f64)| p.0 < -1e8;
    let mut count = chief.iter().filter(|p| dead(**p)).count();
    while count > 0 {
        let prev = chief.to_vec();
        for j in 0..ny {
            for i in 0..nx {
                let k = (j * nx + i) as usize;
                if !dead(prev[k]) {
                    continue;
                }
                let (mut sx, mut sy, mut c) = (0.0, 0.0, 0.0);
                for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)] {
                    let (i1, j1, i2, j2) = (i + di, j + dj, i + 2 * di, j + 2 * dj);
                    if i2 < 0 || j2 < 0 || i2 >= nx || j2 >= ny {
                        continue;
                    }
                    let (a, b) = (prev[(j1 * nx + i1) as usize], prev[(j2 * nx + i2) as usize]);
                    if dead(a) || dead(b) {
                        continue;
                    }
                    sx += 2.0 * a.0 - b.0;
                    sy += 2.0 * a.1 - b.1;
                    c += 1.0;
                }
                if c > 0.0 {
                    chief[k] = (sx / c, sy / c);
                }
            }
        }
        let now = chief.iter().filter(|p| dead(**p)).count();
        if now >= count {
            // Nodes no live pair reaches take the nearest filled value along their row.
            for j in 0..ny {
                for i in 0..nx {
                    let k = (j * nx + i) as usize;
                    if dead(chief[k]) {
                        if let Some(src) = (0..nx).map(|d| (j * nx + d) as usize).filter(|&q| !dead(chief[q])).min_by_key(|&q| (q as i64 - k as i64).abs()) {
                            chief[k] = chief[src];
                        }
                    }
                }
            }
            break;
        }
        count = now;
    }
}

// A frame of DofRenderer::frame: its pixels, its times, its kernel extent table, and its blocks that transformed their hideable green and that took their green.
type FrameOut = (Vec<f32>, DofTimes, Option<DofExtents>, [usize; 2]);

// The reach in output pixels of a point's kernel and its pupil window at every traced wavelength (kernelReach).
type Reach = (f32, Vec<[f32; 4]>);

// A field node of a band: its output position, its conv position, and the plate point its kernel is traced from.
type BandNode = (f64, f64, f32, f32, f32, f32);

// A band pass waiting for its kernel reaches: its band, weight, inverse depth, conv scale, kernel margin and node spacing in conv pixels, and its field nodes.
type PendingPass = (usize, f32, f64, f32, usize, usize, Vec<BandNode>);
