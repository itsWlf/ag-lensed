// GPU memory of the engine (docs/RENDERING.md, GPU memory): the budget it keeps under, the model of a scene's GPU bytes stage by stage, and the cuts that fit a scene's work to a budget.
// The model's terms are the sizes the stages allocate: the depth of field buffers and the trace's chunk buffers are computed here and allocated from these functions (dof.rs, trace.rs), so the model and the allocations cannot disagree.
// Cuts change how the work is divided (kernel batches, trace chunks, export passes, cached layers, the scratch pool), never the picture.

use crate::scene::PackedScene;

pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

// Levels of the depth of field stage's Hi-Z pyramid above the plate.
pub const DOF_HIZ_LEVELS: usize = 5;
// Sources per mesh dispatch of the depth of field stage's exact splat.
pub const DOF_MESH_CHUNK: usize = 64;
// Chief map nodes across and down the plate.
pub const DOF_CHIEF_NODES: [u32; 2] = [129, 73];
// The largest transform side of the depth of field stage's kernel batches.
pub const DOF_CONV_N_MAX: usize = 512;
// Kernels per batch of the depth of field band passes with every cut lifted.
pub const DOF_KERNEL_BATCH: u32 = 32;
// Blocks per batch of the depth of field band passes at most.
pub const DOF_TILE_MAX: usize = 1024;
// Words of the depth of field stage's uniform.
pub const DOF_WORDS: usize = 64;
// The kernel extent table starts at this entry of the depth of field band geometry buffer (EXT_BASE in kernels/dof.wgsl), and holds at most this many depth bands.
pub const DOF_EXT_BASE: usize = 4096;
pub const DOF_EXT_MAX_BANDS: usize = 4096;
// Words of the depth of field stage's band work buffer.
pub const DOF_BAND_WORK_WORDS: usize = 4 << 20;

// Bytes of the trace's grid and Jacobian buffers for one chunk with every cut lifted.
pub const TRACE_GRID_BYTES: u64 = 512 * MIB;
// The vertices a chunk's start must be a multiple of to be bound in place: the storage offset alignment of 256 bytes over 4 (trace.rs, Draft::fits).
const CHUNK_ALIGN_VERTICES: u64 = 64;
// Bytes of a vertex of the trace grid, a Jacobian entry, and a density entry (pack.rs, kernels/ghost_grid.wgsl).
const VERTEX_BYTES: u64 = 24;
const JACOBIAN_BYTES: u64 = 16;

// Bytes of the per ghost textures of one export pass with every cut lifted.
pub const EXPORT_GHOST_BYTES: u64 = GIB;

// Bytes of free textures the scratch pool keeps between frames with every cut lifted.
pub const POOL_BYTES: u64 = GIB;

// Environment variable that sets the budget: bytes with a K, M, or G suffix ("6G", "4096M"), or a fraction of the adapter's memory ("0.5").
pub const BUDGET_VAR: &str = "LENSED_GPU_BUDGET";
// Environment variable that makes every texture and buffer creation check the device's allocated bytes against the budget, and panic past it (for tests).
pub const STRICT_VAR: &str = "LENSED_GPU_BUDGET_STRICT";

// The kind of host, which sets the default share of the adapter's memory: the desktop app shares the device with the page's engine, the command line has it alone, and a compositor plugin shares it with its host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HostKind {
    #[default]
    App,
    Cli,
    Plugin,
}

impl HostKind {
    // The default share of a dedicated adapter's memory.
    pub fn fraction(self) -> f64 {
        match self {
            HostKind::App => 0.7,
            HostKind::Cli => 0.8,
            HostKind::Plugin => 0.7,
        }
    }
}

// The share of system memory a shared memory adapter (integrated graphics, unified memory) may use, and its cap.
pub const SHARED_FRACTION: f64 = 0.25;
pub const SHARED_CAP: u64 = 2 * GIB;

// Memory of an adapter as its platform reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdapterMemory {
    // Dedicated memory in bytes, or None when the platform reports none.
    pub dedicated: Option<u64>,
    // The memory the operating system lets this process use now, after other processes, where the platform reports it (the DXGI budget).
    pub available: Option<u64>,
    // True for an adapter that shares system memory.
    pub shared: bool,
    // Where the numbers came from.
    pub source: String,
}

// A host's or user's setting of the budget: bytes, a fraction of the adapter's memory, or neither for the default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BudgetSetting {
    pub bytes: Option<u64>,
    pub fraction: Option<f64>,
    pub host: HostKind,
}

impl BudgetSetting {
    // The setting of LENSED_GPU_BUDGET over this one, when it is set and parses.
    pub fn with_env(self) -> BudgetSetting {
        match std::env::var(BUDGET_VAR).ok().and_then(|v| parse_budget(&v)) {
            Some(Ok(bytes)) => BudgetSetting { bytes: Some(bytes), fraction: None, ..self },
            Some(Err(fraction)) => BudgetSetting { bytes: None, fraction: Some(fraction), ..self },
            None => self,
        }
    }
}

// Parses a budget: Ok(bytes) for a number with a K, M, or G suffix or a plain byte count above 1, Err(fraction) for a number in (0, 1].
pub fn parse_budget(text: &str) -> Option<Result<u64, f64>> {
    let t = text.trim().to_ascii_uppercase();
    let (num, unit) = match t.chars().last()? {
        'K' => (&t[..t.len() - 1], 1u64 << 10),
        'M' => (&t[..t.len() - 1], MIB),
        'G' => (&t[..t.len() - 1], GIB),
        _ => (t.as_str(), 1),
    };
    let v: f64 = num.trim().parse().ok()?;
    if !v.is_finite() || v <= 0.0 {
        return None;
    }
    if unit == 1 && v <= 1.0 {
        return Some(Err(v));
    }
    Some(Ok((v * unit as f64) as u64))
}

// The bytes the engine keeps its GPU work under, and how they were chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Budget {
    pub bytes: u64,
    // The adapter memory the budget is a share of, 0 when it was set in bytes.
    pub adapter: u64,
    pub source: String,
    // False when the adapter's memory is a tier guessed from its limits (a browser, Metal, OpenGL): a scene that fits no rung of the ladder is then drawn at the last rung instead of refused.
    pub known: bool,
}

// The adapter memory a budget is taken from when the platform reports none: a dedicated adapter whose device takes buffers of 4 GiB or more counts as 4 GiB, any other as 2 GiB.
pub fn tier_of_limits(max_buffer_size: u64) -> u64 {
    if max_buffer_size >= 4 * GIB - 1 {
        4 * GIB
    } else {
        2 * GIB
    }
}

impl Budget {
    // The budget of an adapter under a setting: bytes when set, else the fraction (the host's default when none is set) of the memory this process may use.
    // A shared memory adapter takes SHARED_FRACTION of its reported memory, at most SHARED_CAP, unless a setting names the budget.
    pub fn choose(memory: &AdapterMemory, max_buffer_size: u64, setting: &BudgetSetting) -> Budget {
        if let Some(bytes) = setting.bytes {
            return Budget { bytes, adapter: 0, source: "set".into(), known: true };
        }
        let known = memory.dedicated.is_some();
        let (total, source) = match memory.dedicated {
            Some(d) => (memory.available.map_or(d, |a| a.min(d)), memory.source.clone()),
            None => (tier_of_limits(max_buffer_size), "tier from the device limits".to_string()),
        };
        if memory.shared && setting.fraction.is_none() {
            let bytes = ((total as f64 * SHARED_FRACTION) as u64).min(SHARED_CAP);
            return Budget { bytes, adapter: total, source: format!("{source}, shared memory"), known };
        }
        let fraction = setting.fraction.unwrap_or(setting.host.fraction()).clamp(0.01, 1.0);
        Budget { bytes: (total as f64 * fraction) as u64, adapter: total, source, known }
    }

    // A budget of `bytes`, for tests and hosts that set it.
    pub fn fixed(bytes: u64) -> Budget {
        Budget { bytes, adapter: 0, source: "set".into(), known: true }
    }
}

// How long a modeled resource lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifetime {
    // Held while the scene is set: the layers, the stage tables, and the working buffers the stages keep.
    Scene,
    // Held between frames so an edit is quick, and released by the cuts and by an idle trim: the depth of field buffers between renders, the layer cache, the readback texture.
    Cache,
    // Taken from the scratch pool for one stage of a frame and given back after it.
    Stage,
    // Taken for the whole frame and given back after it (a layer an export reads after the stages).
    Frame,
    // The working set of the depth of field render, which runs while the scene is set; held between renders while the layer cache is kept.
    Render,
    // Made for one export and released after it.
    Export,
}

// One modeled resource: its stage (a Stage id of registry.rs, or "layers", "trace", "engine"), what it is, its bytes, and its lifetime.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub stage: &'static str,
    pub what: &'static str,
    pub bytes: u64,
    pub life: Lifetime,
}

// How the work is cut to fit a budget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cuts {
    // Kernels per batch of the depth of field band passes.
    pub kernel_batch: u32,
    // Bytes of the trace's grid and Jacobian buffers for one chunk.
    pub grid_bytes: u64,
    // Whether results are kept between frames: the layer cache and the depth of field buffers.
    pub cache: bool,
    // Bytes of free textures the scratch pool keeps between frames.
    pub pool_bytes: u64,
    // Bytes of the per ghost textures of one export pass.
    pub export_ghost_bytes: u64,
}

impl Cuts {
    // Every cut lifted.
    pub const NONE: Cuts = Cuts { kernel_batch: DOF_KERNEL_BATCH, grid_bytes: TRACE_GRID_BYTES, cache: true, pool_bytes: POOL_BYTES, export_ghost_bytes: EXPORT_GHOST_BYTES };

    // The cuts in the order a smaller budget takes them: drop the cache, empty the pool, then halve the trace chunks and the export passes, then halve the kernel batches.
    pub fn ladder() -> Vec<Cuts> {
        let mut out = vec![Cuts::NONE];
        let mut c = Cuts { cache: false, ..Cuts::NONE };
        out.push(c);
        c.pool_bytes = 0;
        out.push(c);
        for _ in 0..4 {
            c.grid_bytes /= 2;
            c.export_ghost_bytes /= 2;
            out.push(c);
        }
        while c.kernel_batch > 1 {
            c.kernel_batch /= 2;
            out.push(c);
        }
        out
    }
}

// The sizes of a depth of field render that set its buffers (dof.rs Held).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DofSizes {
    pub out: [u32; 2],
    pub plate: [u32; 2],
    pub layers: u32,
    // Plate pixels with an inverse depth and with coverage or light, which the band list holds two entries for.
    pub lit: usize,
    pub lambdas: usize,
    pub pupil_samples: usize,
    pub dust_bytes: usize,
    pub kernel_batch: usize,
}

// A buffer size as the depth of field stage makes it: a multiple of 16 bytes, at least 16.
fn dof_size(bytes: usize) -> u64 {
    (bytes.div_ceil(16) * 16).max(16) as u64
}

// The buffers of a depth of field render by label, in bytes, as dof.rs allocates them.
pub fn dof_buffers(k: &DofSizes) -> Vec<(&'static str, u64)> {
    let (ow, oh) = (k.out[0] as usize, k.out[1] as usize);
    let (pw, ph, layers) = (k.plate[0] as usize, k.plate[1] as usize, k.layers as usize);
    let plane = pw * ph * layers;
    let extra = ow / 2;
    let (cw, ch) = (ow + extra, oh + extra);
    let hiz: usize = (1..=DOF_HIZ_LEVELS).map(|l| pw.div_ceil(1 << l) * ph.div_ceil(1 << l)).sum();
    let side = k.pupil_samples + 1;
    let batch = k.kernel_batch.max(1);
    let mesh_sources = DOF_MESH_CHUNK.max(batch);
    let n2 = DOF_CONV_N_MAX * DOF_CONV_N_MAX;
    let en = lensed_pack::stages::depth_of_field::dof_extent_nodes(k.plate[0], k.plate[1]);
    let ext = (en[0] * en[1]) as usize;
    let s = |b: usize| dof_size(b);
    vec![
        ("dofPlateRgba", s(plane * 16)),
        ("dofPlateInvZ", s(plane * 4)),
        ("dofPlateHideable", s(plane * 4)),
        ("dofCfg", s(DOF_WORDS * 4)),
        ("dofCfgKernel", s(DOF_WORDS * 4)),
        ("dofScattered", s(ow * oh * 12)),
        ("dofStats", s(8 * 4)),
        ("dofFrame", s(ow * oh * 12)),
        ("dofHiz", s(hiz * 16)),
        ("dofMeshVerts", s(mesh_sources * side * side * 64)),
        ("dofMeshStrides", s(mesh_sources * 4 * (1 + 4 * k.lambdas))),
        ("dofSrcRecs", s(DOF_MESH_CHUNK * 32)),
        // Two values of 16 bytes per kernel record, then a pupil window of 16 bytes per record.
        ("dofKernelRecs", s(batch * k.lambdas * 48)),
        ("dofChief", s((DOF_CHIEF_NODES[0] * DOF_CHIEF_NODES[1]) as usize * 8)),
        ("dofConvSrc", s(cw * ch * 20)),
        ("dofBandList", s((2 * k.lit).max(1) * 8)),
        ("dofBandGeom", s(DOF_EXT_BASE * 16 + DOF_EXT_MAX_BANDS * ext * 4)),
        ("dofBandWork", s(DOF_BAND_WORK_WORDS * 4)),
        ("dofSlots", s(k.lambdas * 16)),
        ("dofDust", s(k.dust_bytes.max(16))),
        // The kernel buffer also takes the kernel extent table before it is copied to the band geometry buffer.
        ("dofKernelAcc", s((batch * n2 * 12).max(DOF_EXT_MAX_BANDS * ext * 4))),
        ("dofFftData", s(4 * batch * n2 * 8)),
        ("dofAccum1", s(cw * ch * 20)),
        ("dofAccum2", s(cw.div_ceil(2) * ch.div_ceil(2) * 20)),
        ("dofAccum4", s(cw.div_ceil(4) * ch.div_ceil(4) * 20)),
        ("dofAccum8", s(cw.div_ceil(8) * ch.div_ceil(8) * 20)),
        ("dofTileInfo", s(DOF_TILE_MAX * 32)),
        ("dofBandImage", s(ow * oh * 32)),
        ("dofComposite", s(ow * oh * 12)),
        ("dofPending", s(ow * oh * 8)),
    ]
}

// The size in bytes of the depth of field buffer `label`, 0 for a label dof_buffers does not list.
pub fn dof_buffer(k: &DofSizes, label: &str) -> u64 {
    dof_buffers(k).into_iter().find(|(l, _)| *l == label).map_or(0, |(_, b)| b)
}

// The device limits the trace's chunk buffers are cut to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceLimits {
    pub max_binding: u64,
    pub max_buffer: u64,
    pub max_groups: u64,
}

impl TraceLimits {
    // The WebGPU defaults most adapters exceed: 128 MiB bindings, 256 MiB buffers, 65535 workgroups per dimension.
    pub const DEFAULT: TraceLimits = TraceLimits { max_binding: 128 * MIB, max_buffer: 256 * MIB, max_groups: 65535 };
}

// The trace's chunk buffers for meshes of grid size `g`: the meshes one chunk holds, and the bytes of the grid, cells, density, and Jacobian buffers (trace.rs).
pub fn trace_buffers(g: u64, meshes: u64, grid_bytes: u64, l: &TraceLimits) -> (u64, [u64; 4]) {
    let g2 = g * g;
    let budget = grid_bytes.min(l.max_binding).min(l.max_buffer);
    let chunk = (budget / (g2 * (VERTEX_BYTES + JACOBIAN_BYTES))).min(l.max_groups).max(1);
    let needed = chunk.min(meshes.max(1));
    let cap = chunk.min(needed.next_power_of_two());
    let bytes = [cap * g2 * VERTEX_BYTES, (cap * (g - 1) * (g - 1) * 4).max(256), cap * g2 * 4, cap * g2 * JACOBIAN_BYTES];
    (cap, bytes.map(|b| b.max(16)))
}

// What the model needs of a scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    // Bytes per texel of the layer format: 16 for rgba32float, 8 for rgba16float.
    pub layer_bytes: u64,
    pub sensor: [u32; 2],
    pub ghost: [u32; 2],
    pub pattern: [u32; 2],
    pub ghost_drawn: [u32; 2],
    pub pattern_drawn: [u32; 2],
    pub plate_effects: [u32; 2],
    pub plate: Option<[u32; 2]>,
    pub relensed: bool,
    // The largest grid size of a mesh span, and the meshes the scene draws or expects.
    pub grid: u64,
    pub meshes: u64,
    // The grid, density, and Jacobian bytes of the meshes at grid sizes that put chunk starts at offsets a storage binding cannot take (g * g not a multiple of CHUNK_ALIGN_VERTICES), whose chunks the trace copies to its second set of chunk buffers.
    pub copy_bytes: u64,
    pub limits: TraceLimits,
    // The depth of field render's sizes with every cut lifted, None when the stage is off.
    pub dof: Option<DofSizes>,
    pub lens_blur: Option<u64>,
    pub starburst: u64,
    pub glare: bool,
    pub contamination: u64,
    pub disks: bool,
    pub edge_scatter: u64,
    pub bloom: bool,
    pub halation: bool,
    pub sensor_dust: bool,
    pub response: bool,
    pub ahd: bool,
    pub wave: u64,
    pub tables: u64,
    // Layers an export reads at the sensor and pattern sizes, and the per ghost textures it asks for; 0 for a viewport.
    pub export_layers: u64,
    pub export_ghosts: u64,
}

fn px(s: [u32; 2]) -> u64 {
    s[0] as u64 * s[1] as u64
}

impl Footprint {
    // The footprint of a packed scene at the engine's layer format.
    pub fn of(s: &PackedScene, layer_bytes: u64, limits: TraceLimits) -> Footprint {
        let st = &s.stages;
        let blob = |b: &lensed_pack::scene::Blob| b.0.len() as u64;
        let starburst = st.starburst.as_ref().map_or(0, |sb| {
            let tex = |t: &lensed_pack::scene::StarburstTexture| t.levels.iter().map(|l| l.0.len() as u64).sum::<u64>();
            sb.texture.iter().chain(sb.fields.iter()).map(tex).sum::<u64>() + blob(&sb.billboards) + blob(&sb.outlines)
        });
        let contamination = st.dust.as_ref().map_or(0, |d| {
            let screen = d.screen.as_ref().map_or(0, |sc| blob(&sc.discs) + blob(&sc.segs) + blob(&sc.cells) + sc.composed.as_ref().map_or(0, |c| blob(&c.data)));
            let lens = d.lens.as_ref().map_or(0, |l| {
                blob(&l.kernel.data) + blob(&l.halos) + blob(&l.scatter) + blob(&l.waves) + blob(&l.fractions) + l.disks.as_ref().map_or(0, |k| blob(&k.particles) + blob(&k.sources) + blob(&k.table) + blob(&k.tables) + blob(&k.cone))
            });
            screen + lens
        });
        let disks = st.dust.as_ref().and_then(|d| d.lens.as_ref()).is_some_and(|l| l.disks.is_some());
        let wave = st.wave.as_ref().map_or(0, |w| w.images.iter().map(|p| 3 * p.grid as u64 * p.grid as u64 * 8 + 2 * p.out as u64 * p.out as u64 * 12).sum());
        let dof = st.depth_of_field.as_ref().zip(s.depth_plate.as_ref()).filter(|_| s.enabled.depth_of_field).map(|(d, p)| {
            let inv = p.inv_z.0.as_slice();
            let rgba = p.rgba.0.as_slice();
            let f = |b: &[u8], i: usize| f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
            let n = inv.len() / 4;
            let lit = (0..n).filter(|&i| f(inv, i) >= 0.0 && (f(rgba, 4 * i + 3) > 0.0 || f(rgba, 4 * i) > 0.0 || f(rgba, 4 * i + 1) > 0.0 || f(rgba, 4 * i + 2) > 0.0)).count();
            let out = s.plate_effects_size();
            let k = crate::budget::replication(d.plate_per_out);
            DofSizes {
                out,
                plate: [p.width * k, p.height * k],
                layers: p.layers,
                lit: lit * (k * k) as usize,
                lambdas: d.lambdas.len(),
                pupil_samples: d.pupil_samples as usize,
                dust_bytes: d.dust.as_ref().map_or(0, |x| x.screens.0.len()),
                kernel_batch: DOF_KERNEL_BATCH as usize,
            }
        });
        let grid = s.meshes.ranges.iter().flat_map(|r| r.spans.iter().map(|q| q[2])).fold(s.grid.grid_size, u32::max) as u64;
        let tables = blob(&s.meshes.table) + blob(&s.emitters.table) + blob(&s.emitters.kernels) + st.glare.as_ref().map_or(0, |g| blob(&g.halos) + blob(&g.kernel.data))
            + st.sensor_dust.as_ref().map_or(0, |d| blob(&d.particles) + d.image.as_ref().map_or(0, |i| blob(&i.data)))
            + st.response.as_ref().map_or(0, |r| blob(&r.grain_table))
            + st.sensor_stage.as_ref().and_then(|x| x.halation.as_ref()).map_or(0, |h| blob(&h.splats));
        let ahd = st.response.is_some() && s.enabled.response && crate::stages::response::wants_ahd(st.response.as_ref().unwrap());
        Footprint {
            layer_bytes,
            sensor: s.layer_size(),
            ghost: s.ghost_layer_size(),
            pattern: s.pattern_layer_size(),
            ghost_drawn: s.ghost_drawn_size(),
            pattern_drawn: s.pattern_drawn_size(),
            plate_effects: s.plate_effects_size(),
            plate: s.plate.as_ref().map(|p| [p.width, p.height]),
            relensed: s.relensed(),
            grid,
            meshes: s.meshes.count.max(s.meshes.expected) as u64,
            copy_bytes: copy_bytes(s),
            limits,
            dof,
            lens_blur: st.lens_blur.as_ref().filter(|_| s.enabled.lens_blur).map(|lb| lb.atlas.field_cols as u64 * lb.atlas.field_rows as u64 * lb.atlas.tap_count as u64 * 8 + blob(&lb.taps)),
            starburst,
            glare: st.glare.is_some(),
            contamination,
            disks,
            edge_scatter: st.edge_scatter.as_ref().map_or(0, |e| blob(&e.splats)),
            bloom: st.sensor_stage.as_ref().is_some_and(|x| x.bloom.is_some()),
            halation: st.sensor_stage.as_ref().is_some_and(|x| x.halation.is_some()),
            sensor_dust: st.sensor_dust.is_some(),
            response: st.response.is_some(),
            ahd,
            wave,
            tables,
            export_layers: 0,
            export_ghosts: 0,
        }
    }
}

// The grid, density, and Jacobian bytes of a scene's meshes whose grid size puts a chunk at an offset a binding cannot take: the kept spans of every path and the coarse range at the culled grid size.
fn copy_bytes(s: &PackedScene) -> u64 {
    let bad = |g: u64| g > 0 && !(g * g).is_multiple_of(CHUNK_ALIGN_VERTICES);
    let per = VERTEX_BYTES + 4 + JACOBIAN_BYTES;
    let spans: u64 = s.meshes.ranges.iter().flat_map(|r| r.spans.iter()).filter(|q| bad(q[2] as u64)).map(|q| (q[1] - q[0]) as u64 * (q[2] as u64).pow(2) * per).sum();
    let cg = s.grid.culled_grid_size as u64;
    let coarse = if bad(cg) { (s.meshes.coarse[1] - s.meshes.coarse[0]) as u64 * cg * cg * per } else { 0 };
    spans + coarse
}

// A plate coarser than the depth of field output is replicated to at least this many plate pixels per output pixel, at most by DOF_MAX_PLATE_REPLICATION.
pub const DOF_REPLICATED_PLATE_PER_OUT: f64 = 2.0;
pub const DOF_MAX_PLATE_REPLICATION: u32 = 32;

// The factor a plate is replicated by before it is imaged: 1 for a plate with at least one pixel per output pixel, else the smallest integer that gives DOF_REPLICATED_PLATE_PER_OUT, at most DOF_MAX_PLATE_REPLICATION.
pub fn replication(plate_per_out: f64) -> u32 {
    if plate_per_out >= 1.0 || plate_per_out <= 0.0 {
        return 1;
    }
    ((DOF_REPLICATED_PLATE_PER_OUT / plate_per_out - 1e-9).ceil() as u32).clamp(1, DOF_MAX_PLATE_REPLICATION)
}

// The model's prediction for one footprint under one set of cuts.
#[derive(Clone, Debug, PartialEq)]
pub struct Prediction {
    pub items: Vec<Item>,
    pub cuts: Cuts,
}

impl Prediction {
    // Bytes of the items with lifetime `life`.
    pub fn sum(&self, life: Lifetime) -> u64 {
        self.items.iter().filter(|i| i.life == life).map(|i| i.bytes).sum()
    }

    // Bytes held between frames: the scene, the cache while it is kept, the depth of field buffers while the cache is kept, and the pool's free textures up to its cap.
    pub fn held(&self) -> u64 {
        let cache = if self.cuts.cache { self.sum(Lifetime::Cache) + self.sum(Lifetime::Render) } else { 0 };
        self.sum(Lifetime::Scene) + cache + self.pool().min(self.cuts.pool_bytes)
    }

    // The bytes of the textures the scratch pool makes for a frame: one texture of each size the stages lend, since every pooled texture takes the same usage (gpu::SCRATCH_USAGE) and a stage lends at most one of a size.
    pub fn pool(&self) -> u64 {
        let mut sizes: Vec<u64> = self.items.iter().filter(|i| i.life == Lifetime::Stage).map(|i| i.bytes).collect();
        sizes.sort_unstable();
        sizes.dedup();
        sizes.iter().sum()
    }

    // The largest bytes the scratch pool lends for one stage.
    pub fn stage_peak(&self) -> u64 {
        let mut by: Vec<(&str, u64)> = Vec::new();
        for i in self.items.iter().filter(|i| i.life == Lifetime::Stage) {
            match by.iter_mut().find(|(s, _)| *s == i.stage) {
                Some(e) => e.1 += i.bytes,
                None => by.push((i.stage, i.bytes)),
            }
        }
        by.into_iter().map(|(_, b)| b).max().unwrap_or(0)
    }

    // The most bytes alive at once: what the scene holds and an export's textures, plus one frame's working set (its whole frame textures and the pool's textures) and the depth of field render's: both together while the cache keeps the render's buffers between frames, else the larger of the two, since the render runs before the frame's stages.
    pub fn peak(&self) -> u64 {
        let render = self.sum(Lifetime::Render);
        let frame = self.sum(Lifetime::Frame) + self.pool();
        let work = if self.cuts.cache { self.sum(Lifetime::Cache) + render + frame } else { render.max(frame) };
        self.sum(Lifetime::Scene) + work + self.sum(Lifetime::Export)
    }

    // Bytes per stage, largest first.
    pub fn by_stage(&self) -> Vec<(&'static str, u64)> {
        let mut by: Vec<(&'static str, u64)> = Vec::new();
        for i in &self.items {
            match by.iter_mut().find(|(s, _)| *s == i.stage) {
                Some(e) => e.1 += i.bytes,
                None => by.push((i.stage, i.bytes)),
            }
        }
        by.sort_by_key(|e| std::cmp::Reverse(e.1));
        by
    }
}

// Predicts the GPU bytes of a footprint under `cuts`, item by item, from the sizes the stages allocate.
pub fn predict(f: &Footprint, cuts: &Cuts) -> Prediction {
    use Lifetime::*;
    let lb = f.layer_bytes;
    let (s, p, g) = (px(f.sensor), px(f.pattern), px(f.ghost));
    let mut items = Vec::new();
    let mut add = |stage: &'static str, what: &'static str, bytes: u64, life: Lifetime| {
        if bytes > 0 {
            items.push(Item { stage, what, bytes, life });
        }
    };
    add("engine", "iris mask and mips", (0..10).map(|l| (512u64 >> l).max(1).pow(2) * 2).sum(), Scene);
    add("layers", "primary layer", s * lb, Scene);
    add("layers", "plate layer", s * lb, Scene);
    add("layers", "pattern layer", p * lb, Scene);
    add("layers", "ghost layer", g * lb, Scene);
    if f.ghost_drawn != f.ghost {
        add("layers", "ghost layer drawn size", px(f.ghost_drawn) * lb, Scene);
    }
    if f.pattern_drawn != f.pattern {
        add("layers", "pattern layer drawn size", px(f.pattern_drawn) * lb, Scene);
    }
    if f.plate_effects != f.sensor {
        add("layers", "plate effects drawn size", px(f.plate_effects) * lb, Scene);
    }
    add("composite", "readback texture", s * 16, Cache);
    // The layer cache holds the layers the finishing stages change in place (sensor dust and the sensor stage).
    if f.sensor_dust || f.bloom || f.halation {
        add("layers", "layer cache", (3 * s + g) * lb, Cache);
    }
    let (_, tb) = trace_buffers(f.grid, f.meshes, cuts.grid_bytes, &f.limits);
    add("primary", "trace grid, cells, density, Jacobian", tb.iter().sum(), Scene);
    // The second set of chunk buffers holds the chunks of the grid sizes whose offset the device cannot bind, at most those meshes' grid, density, and Jacobian and at most one chunk's.
    add("primary", "copied chunk buffers", f.copy_bytes.min(tb[0] + tb[2] + tb[3]), Scene);
    add("primary", "primary scratch", s * lb, Scene);
    add("ghosts", "ghost scratch", px(f.ghost_drawn) * lb, Scene);
    add("primary", "mesh, emitter, and stage tables", f.tables, Scene);
    if let Some(pl) = f.plate {
        // The plate texture is uploaded only while a stage reads it: the plate draw and the lens blur, not the depth of field stage.
        if f.dof.is_none() {
            add("plate", "plate texture", px(pl) * 16, Scene);
        }
        if f.relensed {
            add("plate", "relensing maps", 2 * s * 16, Scene);
        }
    }
    if let Some(atlas) = f.lens_blur.filter(|_| f.plate.is_some() && f.dof.is_none()) {
        add("lensBlur", "PSF atlas and taps", atlas, Scene);
        add("lensBlur", "blur scratch", px(f.plate_effects) * lb, Stage);
    }
    if let Some(d) = f.dof {
        let d = DofSizes { kernel_batch: cuts.kernel_batch as usize, ..d };
        add("depthOfField", "render buffers and pyramids", dof_buffers(&d).iter().map(|(_, b)| b).sum(), Render);
        add("depthOfField", "frame read back", px(d.out) * 12, Render);
        add("depthOfField", "frame texture", px(f.plate_effects) * 16, Scene);
    }
    add("starburst", "patterns and billboards", f.starburst, Scene);
    if f.glare {
        add("glare", "glare layer", px(f.pattern_drawn) * lb, Stage);
    }
    add("dust", "contamination tables", f.contamination, Scene);
    if f.disks {
        add("dust", "drop light texture", 2 * px(f.pattern_drawn) * lb, Scene);
    }
    add("edgeScatter", "splats", f.edge_scatter, Scene);
    add("primary", "wave images", f.wave, Scene);
    if f.bloom {
        add("sensorStage", "bloom source", s * lb, Stage);
        add("sensorStage", "bloom layer", s * lb, Frame);
        add("sensorStage", "bloom tail", s.div_ceil(4) * lb, Stage);
    }
    if f.halation {
        add("sensorStage", "halation layer", s * lb, Frame);
    }
    if f.sensor_dust {
        add("sensorDust", "gain map", s * lb, Scene);
    }
    if f.response {
        add("response", "source, clean, noisy, image, response, noise, grain", 7 * s * 16, Scene);
        if f.ahd {
            add("response", "demosaic candidates", 3 * s * 16, Scene);
        }
    }
    if f.export_layers > 0 || f.export_ghosts > 0 {
        add("export", "export layers", f.export_layers * s * lb, Export);
        let per = px(f.ghost) * lb + if f.ghost_drawn == f.ghost { 0 } else { px(f.ghost_drawn) * lb };
        let batch = (cuts.export_ghost_bytes / per.max(1)).max(1).min(f.export_ghosts.max(1));
        add("export", "per ghost textures of one pass", batch * per, Export);
        add("export", "pack and staging buffers", 2 * (f.export_layers + 1) * s * 12, Export);
    }
    // Each allocation below the allocator's block size shares blocks with allocations of its size; the space of a block they leave free is held with them.
    let space: Vec<Item> = items.iter().filter_map(|i| {
        let w = block_space(i.bytes);
        (w > 0).then_some(Item { stage: i.stage, what: "allocator block space", bytes: w, life: i.life })
    }).collect();
    items.extend(space);
    Prediction { items, cuts: *cuts }
}

// The device memory block size of the allocator for allocations that do not take a block of their own (wgpu MemoryHints::MemoryUsage, the hint gpu.rs asks for).
pub const ALLOCATOR_BLOCK: u64 = 64 * MIB;

// The free space of the allocator's blocks that an allocation of `bytes` leaves, when blocks hold as many allocations of its size as fit: 0 for one of a block or more, which takes a block of its own.
pub fn block_space(bytes: u64) -> u64 {
    if bytes == 0 || bytes >= ALLOCATOR_BLOCK {
        return 0;
    }
    let per_block = ALLOCATOR_BLOCK / bytes;
    (ALLOCATOR_BLOCK - per_block * bytes) / per_block
}

// The cuts a footprint takes under a budget: the first rung of Cuts::ladder whose peak fits.
// Err holds the prediction at the last rung and a message that names the stage with the most bytes and the settings that lower it.
pub fn plan(f: &Footprint, budget: &Budget) -> Result<Prediction, (Prediction, String)> {
    let ladder = Cuts::ladder();
    for cuts in &ladder {
        let p = predict(f, cuts);
        if p.peak() <= budget.bytes {
            return Ok(p);
        }
    }
    let p = predict(f, ladder.last().unwrap());
    // A guessed budget cuts the work as far as it goes and draws the scene.
    if !budget.known {
        return Ok(p);
    }
    let message = refusal(&p, budget, f);
    Err((p, message))
}

// The settings that lower a stage's bytes, as a user names them.
pub fn lower_settings(stage: &str) -> &'static str {
    match stage {
        "depthOfField" => "depthOfField.quality, render.plateEffectsOutput, the depth layer count, or the plate size",
        "layers" | "composite" | "sensorStage" | "response" | "sensorDust" => "sensor.cols and sensor.rows (the output size)",
        "primary" | "ghosts" => "ghosts.gridSize or sources.maxEmitters",
        "plate" | "lensBlur" => "render.plateEffectsOutput or the plate size",
        "starburst" => "starburst.fieldDependent",
        "glare" | "dust" | "edgeScatter" => "render.patternScale or render.flareOutput",
        "export" => "the layers the export asks for",
        _ => "the output size",
    }
}

fn gb(b: u64) -> String {
    format!("{:.2} GB", b as f64 / 1e9)
}

// The message of a frame refused for its memory: what it needs, the budget, the stage with the most bytes, and the settings that lower it.
pub fn refusal(p: &Prediction, budget: &Budget, f: &Footprint) -> String {
    let (stage, bytes) = p.by_stage().into_iter().next().unwrap_or(("layers", 0));
    let mut m = format!(
        "GPU memory: this frame needs {} at least, over the budget of {}; the {} stage needs {}: lower {}",
        gb(p.peak()),
        gb(budget.bytes),
        stage,
        gb(bytes),
        lower_settings(stage)
    );
    if f.dof.is_some() {
        m.push_str(", or set depthOfField.quality to preview");
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgets_parse_bytes_and_fractions() {
        assert_eq!(parse_budget("6G"), Some(Ok(6 * GIB)));
        assert_eq!(parse_budget("4096m"), Some(Ok(4096 * MIB)));
        assert_eq!(parse_budget("0.5"), Some(Err(0.5)));
        assert_eq!(parse_budget("1"), Some(Err(1.0)));
        assert_eq!(parse_budget("2000000000"), Some(Ok(2_000_000_000)));
        assert_eq!(parse_budget("-1"), None);
        assert_eq!(parse_budget("lots"), None);
    }

    #[test]
    fn a_budget_is_a_share_of_the_memory_the_process_may_use() {
        let m = AdapterMemory { dedicated: Some(16 * GIB), available: Some(14 * GIB), shared: false, source: "test".into() };
        let b = Budget::choose(&m, 4 * GIB, &BudgetSetting::default());
        assert_eq!(b.bytes, (14.0 * GIB as f64 * 0.7) as u64);
        let plugin = Budget::choose(&m, 4 * GIB, &BudgetSetting { host: HostKind::Plugin, ..Default::default() });
        assert_eq!(plugin.bytes, (14.0 * GIB as f64 * HostKind::Plugin.fraction()) as u64);
        let set = Budget::choose(&m, 4 * GIB, &BudgetSetting { bytes: Some(3 * GIB), ..Default::default() });
        assert_eq!(set.bytes, 3 * GIB);
        let shared = AdapterMemory { dedicated: Some(32 * GIB), available: None, shared: true, source: "test".into() };
        assert_eq!(Budget::choose(&shared, 4 * GIB, &BudgetSetting::default()).bytes, SHARED_CAP);
        let none = AdapterMemory::default();
        assert_eq!(Budget::choose(&none, 256 * MIB, &BudgetSetting::default()).adapter, 2 * GIB);
    }

    #[test]
    fn the_ladder_drops_the_cache_before_cutting_the_work() {
        let l = Cuts::ladder();
        assert_eq!(l[0], Cuts::NONE);
        assert!(!l[1].cache && l[1].pool_bytes == POOL_BYTES && l[1].grid_bytes == TRACE_GRID_BYTES);
        assert_eq!(l[2].pool_bytes, 0);
        assert!(l[3].grid_bytes < TRACE_GRID_BYTES && l[3].kernel_batch == DOF_KERNEL_BATCH);
        assert_eq!(l.last().unwrap().kernel_batch, 1);
    }

    #[test]
    fn trace_buffers_follow_the_chunk_budget() {
        let l = TraceLimits { max_binding: 4 * GIB, max_buffer: 4 * GIB, max_groups: 65535 };
        let (cap, b) = trace_buffers(128, 100_000, TRACE_GRID_BYTES, &l);
        assert_eq!(cap, TRACE_GRID_BYTES / (128 * 128 * 40));
        assert_eq!(b[0], cap * 128 * 128 * 24);
        let (small, _) = trace_buffers(128, 3, TRACE_GRID_BYTES, &l);
        assert_eq!(small, 4);
        let (half, _) = trace_buffers(128, 100_000, TRACE_GRID_BYTES / 2, &l);
        assert_eq!(half, cap / 2);
    }
}
