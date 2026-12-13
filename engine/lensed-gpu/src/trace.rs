// The iris mask and the ghost trace: for every mesh (emitter, path, wavelength) a grid of rays over the entrance plane is traced (kernels/ghost_grid.wgsl), the live cells are listed (cullCells in kernels/ghost_quads.wgsl), and the cells are drawn as quads into a scratch target with one indirect draw per chunk.
// After the last chunk of a path the scratch target is resolved into the path's layer with the radiance cap (fsResolve).
// Chunks with an extended emitter also run buildJacobian and draw with the footprint kernels (vsQuadExtended).
// buildJacobian traces only the vertices markJacobian marks, the corners of cells that reach the iris, which are the only ones cullCells and the draws read (GridParams.markedJacobian 1).
// The GPU mesh table holds the scene's meshes grouped by grid size, each span, the direct path, and the coarse range kept whole (MeshOrder), so chunks of one grid size that follow each other in the table can be traced together.
// prepare groups consecutive chunks of a stage into batches that fit the grid and cell buffers: a batch runs buildGrid, buildJacobian, and vertexDensity once per run of adjacent meshes of one grid size, each run at its own region of the buffers, then cullCells for each chunk in one compute pass, each chunk listing its cells at its own region of the cell buffer, and then draws its chunks in the order of the ranges, each chunk in a render pass and a submission of its own.
// A chunk whose part of the buffers starts at an offset the device cannot bind is copied to a second set of buffers and culled and drawn from there.
// After each cull, listLiveMeshes writes which meshes listed a cell, and a frame that is read back records the meshes that listed none (DeadMeshes, learn).
// A later frame marks a mesh whose every input to the grid passes and the cull equals that of a recorded mesh with MESH_SKIP, and the grid passes and cullCells leave it out.

use crate::gpu::{bind, capped, entry, pass, view, Gpu, RenderDesc, SLOT_BYTES};
use crate::kernels::Kernels;
use crate::pack::{self, GRID_PARAMS_BYTES, IRIS_MIPS, IRIS_SIZE, JACOBIAN_BYTES, MESH_BYTES, VERTEX_BYTES};
use crate::scene::PackedScene;
use crate::timing::GpuTimer;
use lensed_core::profile;
use lensed_core::progress::Progress;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use wgpu::ShaderStages as S;


// Natively, a kept grid, cell, density, or Jacobian buffer is made again smaller when it holds more than SHRINK_FACTOR times the bytes a scene needs and more than SHRINK_BYTES; a browser keeps it.
const SHRINK_FACTOR: u64 = 4;
const SHRINK_BYTES: u64 = 64 * 1024 * 1024;

// Compute workgroup size of the grid, density, and cull passes (TRACE_WORKGROUP).
const WORKGROUP: u32 = 64;

// Workgroups of listLiveMeshes per chunk.
const LIVE_GROUPS: u32 = 64;

// Mesh.wave bit of a mesh the grid passes and cullCells leave out (MESH_SKIP in kernels/ghost_grid.wgsl).
const MESH_SKIP: u32 = 0x8000_0000;

pub const IRIS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

// The two trace stages: the direct path into the primary layer and the ghost paths into the ghost layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceStage {
    Primary,
    Ghosts,
}

// A run of one path's meshes of one grid size and the layer the path's capped sum is added to.
// The radiance cap is resolved per path: the path's first range clears the scratch target and its last resolves it.
pub struct Range {
    pub stage: TraceStage,
    pub target: wgpu::Texture,
    pub start: u32,
    pub end: u32,
    // The grid size every mesh of the range is traced at (a span of scene::MeshRange, or scene::Grid culled_grid_size for culled meshes).
    pub grid_size: u32,
    pub clears: bool,
    pub resolves: bool,
}

// One chunk of a range: meshes base .. base + count of the GPU mesh table, with its uniform and indirect slot at offset.
pub struct Chunk {
    range: usize,
    first: bool,
    last: bool,
    base: u32,
    count: u32,
    // The grid size of every mesh of the chunk, its range's.
    grid_size: u32,
    offset: u32,
    // Whether the chunk holds a mesh of an extended emitter.
    extended: bool,
    // The first grid vertex of the chunk in its batch's layout of the grid, density, and Jacobian buffers.
    source: u32,
    // The first grid vertex the chunk is culled and drawn from: source, or its place in the second set of buffers when it is copied.
    vertex: u32,
    // Whether the chunk is copied to the second set of buffers before it is culled and drawn.
    copy: bool,
    // The first entry of the chunk's cell list in the cell buffer.
    cells: u32,
}

// Adjacent meshes of one grid size traced by one dispatch of each grid pass, from grid vertex `vertex` of the buffers, with its uniform at offset.
struct Run {
    base: u32,
    count: u32,
    grid_size: u32,
    vertex: u32,
    offset: u32,
    extended: bool,
}

// Chunks traced together: their runs, the chunks first .. first + count of the plan, and the bind groups of their parts of the buffers.
struct Batch {
    stage: TraceStage,
    runs: Vec<Run>,
    first: usize,
    count: usize,
    grid: wgpu::BindGroup,
    mark: wgpu::BindGroup,
    jacobian: wgpu::BindGroup,
    density: wgpu::BindGroup,
    cull: wgpu::BindGroup,
    draw: wgpu::BindGroup,
    // Cull and draw bind groups of the second set of buffers, when a chunk of the batch is copied.
    copy_cull: Option<wgpu::BindGroup>,
    copy_draw: Option<wgpu::BindGroup>,
    // listLiveMeshes over the batch's cell lists.
    live: wgpu::BindGroup,
}

// The chunks and batches of one frame, from prepare.
#[derive(Default)]
pub struct Plan {
    chunks: Vec<Chunk>,
    batches: Vec<Batch>,
}

impl Plan {
    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    // The submissions Trace::encode makes for one trace stage: one per batch for its compute passes, and one per chunk it draws.
    pub fn parts(&self, stage: TraceStage) -> u32 {
        self.batches
            .iter()
            .filter(|b| b.stage == stage)
            // The compute passes of a batch, then each chunk's draw (PART_PER_CHUNK).
            .map(|b| 1 + b.count as u32)
            .sum()
    }
}

// The position of every scene mesh in the GPU mesh table: blocks [start, end) of the scene's table moved whole to `to`.
// Blocks are the direct path, each span of a kept range, and the coarse range, ordered by grid size and then by their place in the scene's table.
struct MeshOrder {
    // (start, end, to), sorted by start.
    blocks: Vec<(u32, u32, u32)>,
}

impl MeshOrder {
    fn identity(count: u32) -> MeshOrder {
        MeshOrder { blocks: vec![(0, count, 0)] }
    }

    // The blocks of a scene; the identity when its ranges do not tile the table.
    fn of(s: &PackedScene) -> MeshOrder {
        let m = &s.meshes;
        let mut blocks: Vec<(u32, u32, u32)> = Vec::new();
        if m.primary > 0 {
            blocks.push((0, m.primary, s.grid.grid_size));
        }
        for r in &m.ranges {
            if r.spans.is_empty() {
                if r.end > r.start {
                    blocks.push((r.start, r.end, s.grid.grid_size));
                }
            } else {
                blocks.extend(r.spans.iter().filter(|q| q[1] > q[0]).map(|q| (q[0], q[1], q[2])));
            }
        }
        if m.coarse[1] > m.coarse[0] {
            blocks.push((m.coarse[0], m.coarse[1], s.grid.culled_grid_size));
        }
        MeshOrder::from_blocks(m.count, blocks)
    }

    // The order of blocks (start, end, grid size) of a table of `count` meshes; the identity when they do not tile it.
    fn from_blocks(count: u32, mut blocks: Vec<(u32, u32, u32)>) -> MeshOrder {
        blocks.sort_by_key(|b| b.0);
        let mut at = 0;
        for b in &blocks {
            if b.0 != at {
                return MeshOrder::identity(count);
            }
            at = b.1;
        }
        if at != count {
            return MeshOrder::identity(count);
        }
        let mut by_grid: Vec<usize> = (0..blocks.len()).collect();
        by_grid.sort_by_key(|&i| (blocks[i].2, blocks[i].0));
        let mut to = vec![0u32; blocks.len()];
        let mut next = 0;
        for &i in &by_grid {
            to[i] = next;
            next += blocks[i].1 - blocks[i].0;
        }
        MeshOrder { blocks: blocks.iter().zip(to).map(|(b, t)| (b.0, b.1, t)).collect() }
    }

    // The scene meshes start .. start + count as (GPU table position, count), one per block they cross.
    fn pieces(&self, start: u32, count: u32) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let (mut s, end) = (start, start + count);
        while s < end {
            let i = self.blocks.partition_point(|b| b.1 <= s);
            match self.blocks.get(i) {
                Some(&(b0, b1, to)) if b0 <= s => {
                    let e = end.min(b1);
                    out.push((to + (s - b0), e - s));
                    s = e;
                }
                _ => {
                    out.push((s, end - s));
                    s = end;
                }
            }
        }
        out
    }

    // The scene's mesh table in GPU order.
    fn table(&self, bytes: &[u8]) -> Vec<u8> {
        if self.blocks.len() <= 1 {
            return bytes.to_vec();
        }
        let mb = MESH_BYTES as usize;
        let mut out = vec![0u8; bytes.len()];
        for &(b0, b1, to) in &self.blocks {
            let (b0, b1, to) = (b0 as usize, b1 as usize, to as usize);
            out[to * mb..(to + b1 - b0) * mb].copy_from_slice(&bytes[b0 * mb..b1 * mb]);
        }
        out
    }
}

struct Pipelines {
    trace: wgpu::BindGroupLayout,
    grid: wgpu::BindGroupLayout,
    mark: wgpu::BindGroupLayout,
    jacobian: wgpu::BindGroupLayout,
    density: wgpu::BindGroupLayout,
    cull: wgpu::BindGroupLayout,
    draw: wgpu::BindGroupLayout,
    resolve: wgpu::BindGroupLayout,
    live: wgpu::BindGroupLayout,
    live_pipeline: wgpu::ComputePipeline,
    grid_pipeline: wgpu::ComputePipeline,
    mark_pipeline: wgpu::ComputePipeline,
    jacobian_pipeline: wgpu::ComputePipeline,
    density_pipeline: wgpu::ComputePipeline,
    cull_pipeline: wgpu::ComputePipeline,
    quad_pipeline: wgpu::RenderPipeline,
    quad_extended_pipeline: wgpu::RenderPipeline,
    resolve_pipeline: wgpu::RenderPipeline,
    resolve_uncapped_pipeline: wgpu::RenderPipeline,
    iris_layout: wgpu::BindGroupLayout,
    iris_pipeline: wgpu::RenderPipeline,
    iris_mip_layout: wgpu::BindGroupLayout,
    iris_mip_pipeline: wgpu::RenderPipeline,
}

// A table buffer and the padded bytes it holds.
struct Table {
    buffer: wgpu::Buffer,
    bytes: Vec<u8>,
}

impl Table {
    // The table of `bytes` padded to 16 bytes, as Gpu::buffer_with builds it: the old table when it holds the same bytes, and a new buffer otherwise, which releases the old one.
    fn upload(gpu: &Gpu, old: Option<Table>, label: &str, bytes: &[u8], usage: wgpu::BufferUsages) -> Table {
        let size = (bytes.len().div_ceil(16) * 16).max(16);
        if let Some(t) = old {
            if t.bytes.len() == size && t.bytes[..bytes.len()] == *bytes && t.bytes[bytes.len()..].iter().all(|&b| b == 0) {
                return t;
            }
            gpu.release(&t.buffer);
        }
        let mut padded = bytes.to_vec();
        padded.resize(size, 0);
        let buffer =
            gpu.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: &padded, usage: usage | wgpu::BufferUsages::COPY_DST });
        Table { buffer, bytes: padded }
    }
}

// The words of a GPU mesh record (Mesh in kernels/ghost_grid.wgsl) that the grid passes and the cull read besides the emitter index, and the grid size of its chunk: path, wave, footprint, the grid rectangle, and the grid size.
type MeshKey = [u32; 8];

// Meshes that listed no cell in the last frame read back, by every input the grid passes and cullCells read.
// For one mesh those passes read the lens, media, encounter, wavelength, lens info, path, and grid parameter tables (global), the chunk's grid size, the mesh record's path, wave, footprint, and grid words, and its emitter's record and footprint kernel record.
// Their results depend on nothing else, so a mesh whose inputs all equal those of a recorded mesh lists no cell either.
#[derive(Default)]
struct DeadMeshes {
    global: Vec<u8>,
    // Keys of the meshes that listed no cell, by the bytes of their emitter's record and footprint kernel record.
    by_emitter: HashMap<Vec<u8>, HashSet<MeshKey, BuildHasherDefault<WordHasher>>>,
}

// A multiply and rotate hash of words for the mesh keys; the sets compare whole keys, so a collision costs a comparison only.
#[derive(Default)]
struct WordHasher(u64);

impl Hasher for WordHasher {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u32(*b as u32);
        }
    }

    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ i as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_usize(&mut self, i: usize) {
        self.write_u32(i as u32);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

// The emitter index of mesh `m` of the GPU table and the mesh's key at grid size `g`.
fn mesh_key(st: &SceneState, m: usize, g: u32) -> (usize, MeshKey) {
    let r = &st.meshes.bytes[m * MESH_BYTES as usize..(m + 1) * MESH_BYTES as usize];
    let w = |i: usize| u32::from_le_bytes([r[4 * i], r[4 * i + 1], r[4 * i + 2], r[4 * i + 3]]);
    (w(0) as usize, [w(1), w(2), w(3), w(8), w(9), w(10), w(11), g])
}

// Buffers and bind groups of one scene.
// The grid, cell, density, Jacobian, and slot buffers are kept for the next scene when they are large enough for it, since every chunk writes the part of them it reads (see set_scene).
struct SceneState {
    lens: Vec<Table>,
    paths: Table,
    meshes: Table,
    emitters: Table,
    kernels: Table,
    grid: wgpu::Buffer,
    cells: wgpu::Buffer,
    density: wgpu::Buffer,
    jacobian: wgpu::Buffer,
    chunk_uniforms: wgpu::Buffer,
    draw_args: wgpu::Buffer,
    plate: wgpu::Texture,
    slot_capacity: u32,
    primary: u32,
    order: MeshOrder,
    // extended_before[k] counts the meshes of extended emitters among the first k of the GPU mesh table.
    extended_before: Vec<u32>,
    chunk_capacity: u32,
    trace_group: wgpu::BindGroup,
    // The bytes of each emitter's record and footprint kernel record, the emitter part of its meshes' keys.
    emitter_keys: Vec<Vec<u8>>,
    // Whether the GPU mesh table holds MESH_SKIP bits that `meshes.bytes` does not.
    meshes_marked: bool,
}

// The second set of grid, density, and Jacobian buffers, which holds a copied chunk, and its size in grid vertices.
struct CopySet {
    grid: wgpu::Buffer,
    density: wgpu::Buffer,
    jacobian: wgpu::Buffer,
    vertices: u64,
}

pub struct Trace {
    // Bytes of the grid and Jacobian buffers of one chunk (budget::Cuts::grid_bytes); a smaller value draws in more chunks and the same picture.
    pub grid_bytes: u64,
    p: Pipelines,
    sampler: wgpu::Sampler,
    pub iris_texture: wgpu::Texture,
    iris_params: wgpu::Buffer,
    grid_params: wgpu::Buffer,
    scene: Option<SceneState>,
    // Scratch targets of the radiance cap, one per layer size.
    primary_scratch: Option<wgpu::Texture>,
    ghost_scratch: Option<wgpu::Texture>,
    resolve_primary: Option<wgpu::BindGroup>,
    resolve_ghost: Option<wgpu::BindGroup>,
    copy_set: Option<CopySet>,
    dead: DeadMeshes,
    // One word per GPU mesh written by listLiveMeshes and its copy for the CPU.
    live: Option<(wgpu::Buffer, wgpu::Buffer)>,
    // The chunks (base, count, grid size) of the last plan, which learn reads the words of.
    learnable: Vec<(u32, u32, u32)>,
    // Meshes of the last plan marked MESH_SKIP.
    pub skipped: u32,
}

impl Trace {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Trace {
        let grid_module = gpu.module("trace.wgsl + ghost_grid.wgsl", &format!("{}\n{}", k.get("trace.wgsl"), k.get("ghost_grid.wgsl")));
        let quad_module = gpu.module("ghost_quads.wgsl", k.get("ghost_quads.wgsl"));
        let iris_module = gpu.module("iris.wgsl", k.get("iris.wgsl"));
        let (c, v, f) = (S::COMPUTE, S::VERTEX, S::FRAGMENT);
        let ro = entry::ro;
        let uni = entry::uniform;
        let rw = |b, vis, dynamic| entry::storage(b, vis, false, dynamic);
        // The grid, density, and Jacobian buffers are bound at a dynamic offset, the part of a batch's layout that a dispatch or a draw reads.
        let rod = |b, vis| entry::storage(b, vis, true, true);
        let trace = gpu.layout("trace", &[ro(0, c), ro(1, c), ro(2, c), ro(3, c), uni(4, c, false)]);
        let grid = gpu.layout("grid", &[uni(0, c, false), uni(1, c, true), ro(2, c), ro(3, c), ro(4, c), rw(5, c, true)]);
        let mark = gpu.layout("markJacobian", &[uni(0, c, false), uni(1, c, true), rod(2, c), ro(3, c), ro(15, c), rw(16, c, true)]);
        let jacobian = gpu.layout("jacobian", &[uni(0, c, false), uni(1, c, true), ro(2, c), ro(3, c), ro(4, c), rw(6, c, true)]);
        let density = gpu.layout("density", &[uni(0, c, false), uni(1, c, true), rod(2, c), ro(3, c), rw(9, c, true), ro(15, c)]);
        let cull =
            gpu.layout("cull", &[uni(0, c, false), uni(1, c, true), rod(2, c), ro(3, c), rw(4, c, true), rw(5, c, true), rod(12, c), ro(13, c), ro(15, c)]);
        let draw = gpu.layout(
            "draw",
            &[
                uni(0, v | f, false),
                uni(1, v, true),
                rod(2, v),
                ro(3, v),
                rod(6, v),
                entry::texture(7, f, true, wgpu::TextureViewDimension::D2),
                entry::sampler(8, f),
                rod(10, v),
                rod(12, v),
                ro(13, v | f),
                entry::layer(14, f),
                ro(15, v),
            ],
        );
        let resolve = gpu.layout("resolveCap", &[entry::layer(11, f)]);
        let live = gpu.layout("listLiveMeshes", &[uni(1, c, true), rod(6, c), rod(19, c), rw(20, c, false)]);
        let iris_layout = gpu.layout("iris", &[uni(0, f, false)]);
        let iris_mip_layout = gpu.layout("irisMip", &[entry::texture(1, f, false, wgpu::TextureViewDimension::D2)]);
        let iris_mip_pl = gpu.pipeline_layout("irisMip", &[&iris_mip_layout]);
        let fmt = gpu.layer_format;
        let draw_pl = gpu.pipeline_layout("draw", &[&draw]);
        let resolve_pl = gpu.pipeline_layout("resolve", &[&resolve]);
        let iris_pl = gpu.pipeline_layout("iris", &[&iris_layout]);
        let p = Pipelines {
            grid_pipeline: gpu.compute("buildGrid", Some(&gpu.pipeline_layout("grid", &[&trace, &grid])), &grid_module, "buildGrid"),
            mark_pipeline: gpu.compute("markJacobian", Some(&gpu.pipeline_layout("markJacobian", &[&mark])), &quad_module, "markJacobian"),
            jacobian_pipeline: gpu.compute("buildJacobian", Some(&gpu.pipeline_layout("jacobian", &[&trace, &jacobian])), &grid_module, "buildJacobian"),
            density_pipeline: gpu.compute("vertexDensity", Some(&gpu.pipeline_layout("density", &[&density])), &quad_module, "vertexDensity"),
            cull_pipeline: gpu.compute("cullCells", Some(&gpu.pipeline_layout("cull", &[&cull])), &quad_module, "cullCells"),
            live_pipeline: gpu.compute("listLiveMeshes", Some(&gpu.pipeline_layout("listLiveMeshes", &[&live])), &quad_module, "listLiveMeshes"),
            quad_pipeline: gpu.render(RenderDesc::new("ghostQuads", &draw_pl, &quad_module, "vsQuad", "fsQuad", fmt).blend(capped()).strip()),
            quad_extended_pipeline: gpu
                .render(RenderDesc::new("quadsExtended", &draw_pl, &quad_module, "vsQuadExtended", "fsQuadExtended", fmt).blend(capped()).strip()),
            resolve_pipeline: gpu.render(
                RenderDesc::new("resolveCap", &resolve_pl, &quad_module, "vsResolve", "fsResolve", fmt)
                    .blend(crate::gpu::additive())
                    .constants(&[("capRadiance", 1.0)]),
            ),
            resolve_uncapped_pipeline: gpu.render(
                RenderDesc::new("resolveUncapped", &resolve_pl, &quad_module, "vsResolve", "fsResolve", fmt)
                    .blend(crate::gpu::additive())
                    .constants(&[("capRadiance", 0.0)]),
            ),
            iris_pipeline: gpu.render(RenderDesc::new("iris", &iris_pl, &iris_module, "vsIris", "fsIris", IRIS_FORMAT)),
            iris_mip_pipeline: gpu.render(RenderDesc::new("irisMip", &iris_mip_pl, &iris_module, "vsIris", "fsIrisMip", IRIS_FORMAT)),
            trace,
            grid,
            mark,
            jacobian,
            density,
            cull,
            draw,
            resolve,
            live,
            iris_layout,
            iris_mip_layout,
        };
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        // The iris mask carries mip levels down to one texel, which a ghost samples at its edge blur (ghost_quads.wgsl irisLodOf).
        let iris_texture = gpu.create_texture(&wgpu::TextureDescriptor {
            label: Some("iris"),
            size: wgpu::Extent3d { width: IRIS_SIZE, height: IRIS_SIZE, depth_or_array_layers: 1 },
            mip_level_count: IRIS_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: IRIS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Trace {
            p,
            sampler,
            iris_texture,
            iris_params: gpu.uniform("irisParams", 32),
            grid_params: gpu.uniform("gridParams", GRID_PARAMS_BYTES),
            scene: None,
            primary_scratch: None,
            ghost_scratch: None,
            resolve_primary: None,
            resolve_ghost: None,
            copy_set: None,
            dead: DeadMeshes::default(),
            live: None,
            learnable: Vec::new(),
            skipped: 0,
            grid_bytes: crate::budget::TRACE_GRID_BYTES,
        }
    }

    // Uploads the scene's lens, path, emitter, kernel, and mesh tables, sizes the scratch targets, and builds the bind groups; `plate` is the plate texture the footprint kernels read.
    // The last scene's buffers are kept where they fit: no pass reads a part of the grid, cell, density, Jacobian, slot, or scratch resources that the same frame has not written first.
    // buildGrid and vertexDensity write every vertex of every mesh of a run not marked MESH_SKIP, and cullCells and the draws of a chunk read only vertices of the chunk's meshes, which its batch's runs traced at the chunk's part of the buffers (or copied from there); cullCells reads no vertex of a marked mesh.
    // buildJacobian runs on every run that holds an extended emitter's mesh and writes every vertex of those meshes, and only those meshes (kernel kind other than point) read it.
    // cullCells writes the cells it counts into the chunk's instance count, which prepare sets to 0 every frame, at the chunk's region of the cell buffer, and a draw reads only that many cells from there.
    // prepare writes the uniform and indirect slots of every chunk and run it returns, and the first chunk of every path clears the scratch target.
    pub fn set_scene(&mut self, gpu: &Gpu, s: &PackedScene, plate: &wgpu::Texture) {
        let storage = wgpu::BufferUsages::STORAGE;
        let t = &s.trace;
        let old = self.scene.take();
        let span = profile::span("upload.trace.tables");
        let (mut old_lens, old_paths, old_meshes, old_emitters, old_kernels, old_large) = match old {
            Some(o) => (
                o.lens.into_iter().map(Some).collect(),
                Some(o.paths),
                // A mesh table holding MESH_SKIP bits is not the bytes it records, so it is not kept.
                if o.meshes_marked {
                    gpu.release(&o.meshes.buffer);
                    None
                } else {
                    Some(o.meshes)
                },
                Some(o.emitters),
                Some(o.kernels),
                Some((o.grid, o.cells, o.density, o.jacobian, o.chunk_uniforms, o.draw_args, o.slot_capacity)),
            ),
            None => (vec![], None, None, None, None, None),
        };
        old_lens.resize_with(5, || None);
        let mut old_lens = old_lens.into_iter();
        let mut lens_table = |label: &str, bytes: &[u8], usage| Table::upload(gpu, old_lens.next().flatten(), label, bytes, usage);
        let buffers = vec![
            lens_table("surfaces", &t.surfaces, storage),
            lens_table("media", &t.media, storage),
            lens_table("encounters", &t.encounters, storage),
            lens_table("waves", &t.waves, storage),
            lens_table("lensInfo", &t.lens_info, wgpu::BufferUsages::UNIFORM),
        ];
        // markedJacobian (word 3) is 1: every batch runs markJacobian before buildJacobian.
        let grid_params = pack::patch(&pack::grid_params(s), &[(3, 1)]);
        gpu.write(&self.grid_params, 0, &grid_params);
        // The record of meshes that listed no cell holds for these tables only.
        let global: Vec<u8> = [&t.surfaces[..], &t.media[..], &t.encounters[..], &t.waves[..], &t.lens_info[..], &s.paths.table[..], &grid_params[..]].concat();
        if global != self.dead.global {
            self.dead = DeadMeshes { global, by_emitter: HashMap::new() };
        }
        self.learnable.clear();
        let (eb, kb) = (lensed_pack::meshes::EMITTER_BYTES, lensed_pack::meshes::KERNEL_BYTES);
        let ek = (s.emitters.count as usize).min(s.emitters.table.len() / eb).min(s.emitters.kernels.len() / kb);
        let emitter_keys: Vec<Vec<u8>> =
            (0..ek).map(|e| [&s.emitters.table[e * eb..(e + 1) * eb], &s.emitters.kernels[e * kb..(e + 1) * kb]].concat()).collect();
        gpu.write(&self.iris_params, 0, &pack::iris_params(s));
        let paths = Table::upload(gpu, old_paths, "paths", &s.paths.table, storage);
        let order = MeshOrder::of(s);
        let meshes = Table::upload(gpu, old_meshes, "meshes", &order.table(&pack::meshes(s, gpu.ghost_pre_scale)), storage);
        let emitters = Table::upload(gpu, old_emitters, "emitters", &s.emitters.table, storage);
        let kernels = Table::upload(gpu, old_kernels, "kernels", &s.emitters.kernels, storage);

        span.end();
        let span = profile::span("upload.trace.scan");
        // extended_before[k] counts the meshes of extended emitters among the first k of the GPU table, so a run or a chunk knows whether it needs the Jacobian pass.
        let mw = crate::gpu::words(&s.meshes.table);
        let ew = crate::gpu::words(&s.emitters.table);
        let mut extended = vec![false; s.meshes.count as usize];
        for &(b0, b1, to) in &order.blocks {
            for m in b0..b1 {
                let e = mw[m as usize * 12] as usize;
                extended[(to + m - b0) as usize] = ew.get(e * 12 + 7).copied().unwrap_or(0) == 1;
            }
        }
        let mut extended_before = vec![0u32; s.meshes.count as usize + 1];
        for (m, &x) in extended.iter().enumerate() {
            extended_before[m + 1] = extended_before[m] + x as u32;
        }

        span.end();
        let span = profile::span("upload.trace.buffers");
        // Grid and cell buffers hold one chunk, at the largest grid any span takes (twice the rig's for a wavy wall path).
        let g = s.meshes.ranges.iter().flat_map(|r| r.spans.iter().map(|q| q[2])).fold(s.grid.grid_size, u32::max) as u64;
        let g2 = g * g;
        // A scene still waiting for field probes names the meshes it may come to hold.
        let (cap, sizes) = crate::budget::trace_buffers(g, s.meshes.count.max(s.meshes.expected) as u64, self.grid_bytes, &trace_limits(gpu));
        // A kept buffer at least as large as the scene needs is bound whole; the kernels index it by chunk and never read its length.
        let mut old_large = old_large;
        let (old_grid, old_cells, old_density, old_jacobian) = match old_large.as_mut() {
            Some((grid, cells, density, jacobian, ..)) => (Some(grid.clone()), Some(cells.clone()), Some(density.clone()), Some(jacobian.clone())),
            None => (None, None, None, None),
        };
        // The grid, density, and Jacobian buffers are a copy source for chunks drawn from the second set.
        // A kept buffer more than SHRINK_FACTOR times the size needed and above SHRINK_BYTES is made again at the size needed, so one scene with many meshes does not hold its buffers for every later scene of the engine.
        // A kept buffer larger than the largest this chunk budget makes (a smaller budget::Cuts::grid_bytes) is made again too.
        let most = crate::budget::trace_buffers(g, u64::MAX, self.grid_bytes, &trace_limits(gpu)).1;
        let large = |old: Option<wgpu::Buffer>, label: &str, size: u64, usage: wgpu::BufferUsages| match old {
            Some(b)
                if b.size() >= size.max(16)
                    && b.size() <= most[["grid", "cells", "density", "jacobian"].iter().position(|l| *l == label).unwrap_or(0)].max(size)
                    && !(cfg!(not(target_family = "wasm")) && b.size() > SHRINK_BYTES && b.size() > size.max(16) * SHRINK_FACTOR) =>
            {
                b
            }
            old => {
                gpu.release(&old);
                gpu.buffer(label, size, usage)
            }
        };
        let copied = storage | wgpu::BufferUsages::COPY_SRC;
        let grid = large(old_grid, "grid", sizes[0], copied);
        let cells = large(old_cells, "cells", sizes[1], storage);
        let density = large(old_density, "density", sizes[2], copied);
        let jacobian = large(old_jacobian, "jacobian", sizes[3], copied);
        let (chunk_uniforms, draw_args, slot_capacity) = match old_large.as_ref() {
            Some((.., u, a, n)) => (u.clone(), a.clone(), *n),
            None => {
                let (u, a) = slot_buffers(gpu, 16);
                (u, a, 16)
            }
        };

        // Scratch targets at the layer sizes, kept while the sizes match.
        let scratch = |label: &str, old: Option<wgpu::Texture>, size: [u32; 2]| match old {
            Some(t) if t.width() == size[0].max(1) && t.height() == size[1].max(1) => (t, false),
            old => {
                gpu.release(&old);
                (gpu.texture(label, size, gpu.layer_format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING), true)
            }
        };
        let (ps, new_ps) = scratch("primaryScratch", self.primary_scratch.take(), s.layer_size());
        // The ghosts resolve into the layer they are drawn into, at its drawn size (render.flareOutput).
        let (gs, new_gs) = scratch("ghostScratch", self.ghost_scratch.take(), s.ghost_drawn_size());
        if new_ps || self.resolve_primary.is_none() {
            self.resolve_primary = Some(gpu.bind_group("resolvePrimary", &self.p.resolve, &[bind::view(11, &view(&ps))]));
        }
        if new_gs || self.resolve_ghost.is_none() {
            self.resolve_ghost = Some(gpu.bind_group("resolveGhost", &self.p.resolve, &[bind::view(11, &view(&gs))]));
        }
        self.primary_scratch = Some(ps);
        self.ghost_scratch = Some(gs);

        let b = bind::buffer;
        let trace_group = gpu.bind_group(
            "trace",
            &self.p.trace,
            &[b(0, &buffers[0].buffer), b(1, &buffers[1].buffer), b(2, &buffers[2].buffer), b(3, &buffers[3].buffer), b(4, &buffers[4].buffer)],
        );
        let st = SceneState {
            lens: buffers,
            paths,
            meshes,
            emitters,
            kernels,
            grid,
            cells,
            density,
            jacobian,
            chunk_uniforms,
            draw_args,
            plate: plate.clone(),
            slot_capacity,
            primary: s.meshes.primary,
            order,
            extended_before,
            chunk_capacity: cap as u32,
            trace_group,
            emitter_keys,
            meshes_marked: false,
        };
        span.end();
        profile::record("count.traceChunkCapacity", cap as f64);
        profile::record("count.traceBufferMB", (cap * g2 * (VERTEX_BYTES + JACOBIAN_BYTES + 4) + cap * (g - 1) * (g - 1) * 4) as f64 / 1e6);
        // The last scene's buffers that were not kept are freed here.
        let _span = profile::span("upload.trace.release");
        drop(old_large);
        self.scene = Some(st);
    }

    // Bind groups of the grid passes over regions of up to `region` grid vertices and of the cull and the draw over chunks of up to `part` grid vertices of the buffers `grid`, `density`, and `jacobian` and `cells` entries of the cell buffer, each bound at a dynamic offset.
    #[allow(clippy::too_many_arguments)]
    fn bind_groups(
        &self,
        gpu: &Gpu,
        st: &SceneState,
        grid: &wgpu::Buffer,
        density: &wgpu::Buffer,
        jacobian: &wgpu::Buffer,
        region: u64,
        part: u64,
        cells: u64,
    ) -> [wgpu::BindGroup; 6] {
        let b = bind::buffer;
        let gp = &self.grid_params;
        let p = &self.p;
        let chunks = &st.chunk_uniforms;
        let (gr, dr, jr) = ((region * VERTEX_BYTES).max(16), (region * 4).max(16), (region * JACOBIAN_BYTES).max(16));
        let (gd, dd, jd) = ((part * VERTEX_BYTES).max(16), (part * 4).max(16), (part * JACOBIAN_BYTES).max(16));
        let sized = bind::sized;
        [
            gpu.bind_group(
                "grid",
                &p.grid,
                &[b(0, gp), sized(1, chunks, 16), b(2, &st.meshes.buffer), b(3, &st.emitters.buffer), b(4, &st.paths.buffer), sized(5, grid, gr)],
            ),
            gpu.bind_group(
                "markJacobian",
                &p.mark,
                &[b(0, gp), sized(1, chunks, 16), sized(2, grid, gr), b(3, &st.meshes.buffer), b(15, &st.paths.buffer), sized(16, jacobian, jr)],
            ),
            gpu.bind_group(
                "jacobian",
                &p.jacobian,
                &[b(0, gp), sized(1, chunks, 16), b(2, &st.meshes.buffer), b(3, &st.emitters.buffer), b(4, &st.paths.buffer), sized(6, jacobian, jr)],
            ),
            gpu.bind_group(
                "density",
                &p.density,
                &[b(0, gp), sized(1, chunks, 16), sized(2, grid, gr), b(3, &st.meshes.buffer), sized(9, density, dr), b(15, &st.paths.buffer)],
            ),
            gpu.bind_group(
                "cull",
                &p.cull,
                &[
                    b(0, gp),
                    sized(1, chunks, 16),
                    sized(2, grid, gd),
                    b(3, &st.meshes.buffer),
                    sized(4, &st.cells, (cells * 4).max(16)),
                    sized(5, &st.draw_args, 16),
                    sized(12, jacobian, jd),
                    b(13, &st.kernels.buffer),
                    b(15, &st.paths.buffer),
                ],
            ),
            gpu.bind_group(
                "draw",
                &p.draw,
                &[
                    b(0, gp),
                    sized(1, chunks, 16),
                    sized(2, grid, gd),
                    b(3, &st.meshes.buffer),
                    sized(6, &st.cells, (cells * 4).max(16)),
                    bind::view(7, &view(&self.iris_texture)),
                    bind::sampler(8, &self.sampler),
                    sized(10, density, dd),
                    sized(12, jacobian, jd),
                    b(13, &st.kernels.buffer),
                    bind::view(14, &view(&st.plate)),
                    b(15, &st.paths.buffer),
                ],
            ),
        ]
    }

    // Draws the iris mask (kernels/iris.wgsl) into the first level of its texture, cleared first.
    pub fn encode_iris(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        let group = gpu.bind_group("iris", &self.p.iris_layout, &[bind::buffer(0, &self.iris_params)]);
        let v = iris_level(&self.iris_texture, 0);
        let mut rp = pass(encoder, &v, Some([0.0; 4]));
        rp.set_pipeline(&self.p.iris_pipeline);
        rp.set_bind_group(0, &group, &[]);
        rp.draw(0..3, 0..1);
    }

    // Builds the mip levels of the iris mask, each the 2 by 2 box average of the one before (fsIrisMip), after the first level is complete.
    pub fn encode_iris_mips(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        for level in 1..IRIS_MIPS {
            let src = iris_level(&self.iris_texture, level - 1);
            let group = gpu.bind_group("irisMip", &self.p.iris_mip_layout, &[bind::view(1, &src)]);
            let v = iris_level(&self.iris_texture, level);
            let mut rp = pass(encoder, &v, Some([0.0; 4]));
            rp.set_pipeline(&self.p.iris_mip_pipeline);
            rp.set_bind_group(0, &group, &[]);
            rp.draw(0..3, 0..1);
        }
    }

    // Splits the ranges into chunks of at most the chunk capacity, groups consecutive chunks of a stage into batches, writes the uniform and indirect slots of the chunks and the runs, and builds each batch's bind groups.
    pub fn prepare(&mut self, gpu: &Gpu, ranges: &[Range]) -> Plan {
        let Some(mut st) = self.scene.take() else { return Plan::default() };
        let cap = st.chunk_capacity;
        let mut chunks = Vec::new();
        for (i, r) in ranges.iter().enumerate() {
            let mut s = r.start;
            while s < r.end {
                // A chunk is one piece in the GPU table, unless its meshes cross blocks of the mesh order.
                let pieces = st.order.pieces(s, cap.min(r.end - s));
                let n = pieces.len();
                for (k, (base, count)) in pieces.into_iter().enumerate() {
                    let extended = st.extended_before[(base + count) as usize] > st.extended_before[base as usize];
                    chunks.push(Chunk {
                        range: i,
                        first: r.clears && s == r.start && k == 0,
                        last: r.resolves && s + cap >= r.end && k + 1 == n,
                        base,
                        count,
                        grid_size: r.grid_size,
                        offset: 0,
                        extended,
                        source: 0,
                        vertex: 0,
                        copy: false,
                        cells: 0,
                    });
                }
                s += cap;
            }
        }

        // A mesh whose inputs equal those of a mesh that listed no cell in the last frame read back is marked MESH_SKIP in the GPU mesh table.
        let mesh_count = st.extended_before.len() - 1;
        let sets: Vec<Option<&HashSet<MeshKey, BuildHasherDefault<WordHasher>>>> = st.emitter_keys.iter().map(|k| self.dead.by_emitter.get(k)).collect();
        let mut marked: Option<Vec<u8>> = None;
        let (mut skipped, mut skipped_points) = (0u64, 0u64);
        if sets.iter().any(|x| x.is_some()) {
            for c in &chunks {
                for m in c.base..c.base + c.count {
                    let (e, key) = mesh_key(&st, m as usize, c.grid_size);
                    if sets.get(e).copied().flatten().is_some_and(|set| set.contains(&key)) {
                        let bytes = marked.get_or_insert_with(|| st.meshes.bytes.clone());
                        let at = m as usize * MESH_BYTES as usize + 8;
                        let wave = u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes")) | MESH_SKIP;
                        bytes[at..at + 4].copy_from_slice(&wave.to_le_bytes());
                        skipped += 1;
                        skipped_points += (c.grid_size * c.grid_size) as u64;
                    }
                }
            }
        }
        match marked {
            Some(bytes) => {
                gpu.write(&st.meshes.buffer, 0, &bytes);
                st.meshes_marked = true;
            }
            None if st.meshes_marked => {
                gpu.write(&st.meshes.buffer, 0, &st.meshes.bytes);
                st.meshes_marked = false;
            }
            None => {}
        }
        // listLiveMeshes writes one word per GPU mesh, cleared here.
        let live_bytes = (mesh_count as u64 * 4).max(16);
        if self.live.as_ref().is_none_or(|(b, _)| b.size() < live_bytes) {
            let size = live_bytes.next_power_of_two();
            if let Some((live, read)) = self.live.take() {
                gpu.retire(&[live, read][..]);
            }
            self.live = Some((
                gpu.buffer("liveMeshes", size, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
                gpu.buffer("liveMeshesRead", size, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            ));
        }
        let (live, _) = self.live.as_ref().expect("live buffers sized above");
        gpu.write(live, 0, &vec![0u8; live_bytes as usize]);
        self.learnable = chunks.iter().map(|c| (c.base, c.count, c.grid_size)).collect();

        // Batches of consecutive chunks of one stage; a chunk extends the run it follows in the GPU table when the run has its grid size.
        let align = (gpu.limits.min_storage_buffer_offset_alignment as u64 / 4).max(1);
        let capacity = (st.grid.size() / VERTEX_BYTES).min(st.density.size() / 4).min(st.jacobian.size() / JACOBIAN_BYTES);
        let cell_capacity = st.cells.size() / 4;
        let max_run = gpu.limits.max_compute_workgroups_per_dimension;
        let mut drafts: Vec<Draft> = Vec::new();
        for (ci, c) in chunks.iter().enumerate() {
            let stage = ranges[c.range].stage;
            if let Some(d) = drafts.last_mut().filter(|d| d.stage == stage) {
                let found = d.runs.iter().rposition(|r| r[2] == c.grid_size && r[0] + r[1] == c.base && r[1] + c.count <= max_run);
                let ri = match found {
                    Some(ri) => {
                        d.runs[ri][1] += c.count;
                        ri
                    }
                    None => {
                        d.runs.push([c.base, c.count, c.grid_size]);
                        d.runs.len() - 1
                    }
                };
                d.members.push(ri);
                if d.fits(&chunks, capacity, cell_capacity, align) {
                    continue;
                }
                d.members.pop();
                match found {
                    Some(ri) => d.runs[ri][1] -= c.count,
                    None => {
                        d.runs.pop();
                    }
                }
            }
            drafts.push(Draft { stage, runs: vec![[c.base, c.count, c.grid_size]], first: ci, members: vec![0] });
        }

        let run_count: usize = drafts.iter().map(|d| d.runs.len()).sum();
        let n = (chunks.len() + run_count).max(1) as u32;
        if n > st.slot_capacity {
            let slots = n.next_power_of_two().max(16);
            let (u, a) = slot_buffers(gpu, slots);
            gpu.retire(&[std::mem::replace(&mut st.chunk_uniforms, u), std::mem::replace(&mut st.draw_args, a)][..]);
            st.slot_capacity = slots;
        }

        // Layout of each batch: runs at aligned starts, chunks inside their runs.
        let stride = (SLOT_BYTES / 4) as usize;
        let mut slots = vec![0u32; n as usize * stride];
        let mut args = vec![0u32; n as usize * stride];
        let mut slot = 0usize;
        let mut write = |base: u32, count: u32, g: u32| -> u32 {
            slots[slot * stride] = base;
            slots[slot * stride + 1] = count;
            slots[slot * stride + 2] = g;
            slots[slot * stride + 3] = (g - 1) * (g - 1);
            // Four strip vertices per cell; cullCells counts the cells into the instance count.
            args[slot * stride] = 4;
            slot += 1;
            ((slot - 1) as u64 * SLOT_BYTES) as u32
        };
        for c in chunks.iter_mut() {
            c.offset = write(c.base, c.count, c.grid_size);
        }
        // Places in the buffers: chunks inside their runs, cell lists one after the other, and copied chunks one after the other in the second set, each at an aligned start.
        struct Layout {
            runs: Vec<Run>,
            region: u64,
            part: u64,
            cells: u64,
            copies: bool,
        }
        let mut layouts = Vec::new();
        let mut copy_part = 0u64;
        let mut copy_end = 0u64;
        for d in &drafts {
            let starts = d.starts(align);
            let cell_starts = d.cell_starts(&chunks, align);
            let runs: Vec<Run> = d
                .runs
                .iter()
                .zip(&starts)
                .map(|(r, &v)| Run {
                    base: r[0],
                    count: r[1],
                    grid_size: r[2],
                    vertex: v as u32,
                    offset: write(r[0], r[1], r[2]),
                    extended: st.extended_before[(r[0] + r[1]) as usize] > st.extended_before[r[0] as usize],
                })
                .collect();
            let (mut part, mut cells, mut copies, mut copy_at) = (0u64, 0u64, false, 0u64);
            for (k, &ri) in d.members.iter().enumerate() {
                let c = &mut chunks[d.first + k];
                let r = &runs[ri];
                let g2 = (c.grid_size * c.grid_size) as u64;
                let n = c.count as u64 * g2;
                let v = r.vertex as u64 + (c.base - r.base) as u64 * g2;
                c.source = v as u32;
                c.copy = !v.is_multiple_of(align);
                c.cells = cell_starts[k] as u32;
                cells = cells.max(c.count as u64 * ((c.grid_size - 1) * (c.grid_size - 1)) as u64);
                if c.copy {
                    let at = copy_at.div_ceil(align) * align;
                    c.vertex = at as u32;
                    copy_at = at + n;
                    copy_part = copy_part.max(n);
                    copy_end = copy_end.max(at);
                    copies = true;
                } else {
                    c.vertex = v as u32;
                    part = part.max(n);
                }
            }
            let region = runs.iter().map(|r| r.count as u64 * (r.grid_size * r.grid_size) as u64).max().unwrap_or(0);
            layouts.push(Layout { runs, region, part, cells, copies });
        }
        if slot > 0 {
            gpu.write(&st.chunk_uniforms, 0, bytemuck::cast_slice(&slots[..slot * stride]));
            gpu.write(&st.draw_args, 0, bytemuck::cast_slice(&args[..slot * stride]));
        }

        // The second set of buffers grows to hold every batch's copied chunks.
        let copy_vertices = if copy_part > 0 { copy_end + copy_part } else { 0 };
        if copy_vertices > 0 && self.copy_set.as_ref().is_none_or(|c| c.vertices < copy_vertices) {
            let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
            if let Some(old) = self.copy_set.take() {
                gpu.retire(&[old.grid, old.density, old.jacobian][..]);
            }
            self.copy_set = Some(CopySet {
                grid: gpu.buffer("copyGrid", copy_vertices * VERTEX_BYTES, usage),
                density: gpu.buffer("copyDensity", copy_vertices * 4, usage),
                jacobian: gpu.buffer("copyJacobian", copy_vertices * JACOBIAN_BYTES, usage),
                vertices: copy_vertices,
            });
        }
        let mut batches = Vec::new();
        for (d, l) in drafts.iter().zip(layouts) {
            let [grid, mark, jacobian, density, cull, draw] =
                self.bind_groups(gpu, &st, &st.grid, &st.density, &st.jacobian, l.region, l.part.max(1), l.cells.max(1));
            let (mut copy_cull, mut copy_draw) = (None, None);
            if l.copies {
                let cs = self.copy_set.as_ref().expect("copy set sized above");
                let [_, _, _, _, cull, draw] = self.bind_groups(gpu, &st, &cs.grid, &cs.density, &cs.jacobian, 1, copy_part, l.cells.max(1));
                copy_cull = Some(cull);
                copy_draw = Some(draw);
            }
            let live = gpu.bind_group(
                "listLiveMeshes",
                &self.p.live,
                &[
                    bind::sized(1, &st.chunk_uniforms, 16),
                    bind::sized(6, &st.cells, (l.cells * 4).max(16)),
                    bind::sized(19, &st.draw_args, 16),
                    bind::buffer(20, &self.live.as_ref().expect("live buffers sized above").0),
                ],
            );
            batches.push(Batch {
                stage: d.stage,
                runs: l.runs,
                first: d.first,
                count: d.members.len(),
                grid,
                mark,
                jacobian,
                density,
                cull,
                draw,
                copy_cull,
                copy_draw,
                live,
            });
        }
        if profile::enabled() {
            profile::record("count.traceChunks", chunks.len() as f64);
            profile::record("count.traceMeshes", chunks.iter().map(|c| c.count as f64).sum::<f64>());
            profile::record("count.traceGridPoints", chunks.iter().map(|c| c.count as f64 * (c.grid_size * c.grid_size) as f64).sum::<f64>());
            profile::record("count.traceBatches", batches.len() as f64);
            profile::record("count.traceRuns", run_count as f64);
            profile::record("count.traceCopies", chunks.iter().filter(|c| c.copy).count() as f64);
            profile::record("count.traceSkippedMeshes", skipped as f64);
            profile::record("count.traceSkippedPoints", skipped_points as f64);
        }
        self.skipped = skipped as u32;
        self.scene = Some(st);
        Plan { chunks, batches }
    }

    // Encodes the batches of one trace stage: the grid passes of each batch's runs, the culls of its chunks, then its chunks' draws, each path's last chunk followed by its radiance cap resolve into the range's target.
    // `timer` times the grid passes and culls, the quad draws, and the resolves of the stage apart.
    // The batch's compute passes and each chunk's draw are submitted as they are encoded (Gpu::part, which holds at most a few parts on the GPU), and `encoder` is left holding a fresh encoder for the rest of the frame.
    // `progress` counts each submission as one part of the stage (Plan::parts plans them), and a canceled frame (Progress::canceled) stops after the part it is in with the CANCELED error.
    // Each other argument is an input of the stage.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        ranges: &[Range],
        plan: &Plan,
        stage: TraceStage,
        radiance_cap: bool,
        timer: Option<&GpuTimer>,
        progress: &Progress,
    ) -> Result<(), crate::Error> {
        let Some(st) = self.scene.as_ref() else { return Ok(()) };
        let part = |encoder: &mut wgpu::CommandEncoder| -> Result<(), crate::Error> {
            gpu.part(encoder)?;
            progress.part();
            if progress.canceled() {
                return Err(crate::Error::new(lensed_core::progress::CANCELED));
            }
            Ok(())
        };
        let p = &self.p;
        let names = match stage {
            TraceStage::Primary => ["primaryGrid", "primaryQuads", "primaryResolve"],
            TraceStage::Ghosts => ["ghostsGrid", "ghostsQuads", "ghostsResolve"],
        };
        let scratch = match stage {
            TraceStage::Primary => self.primary_scratch.as_ref().unwrap(),
            TraceStage::Ghosts => self.ghost_scratch.as_ref().unwrap(),
        };
        let vertex_groups = |g: u32| (g * g).div_ceil(WORKGROUP);
        for b in plan.batches.iter().filter(|b| b.stage == stage) {
            {
                // Each run's grid, then the marks and the Jacobian of runs with an extended emitter's mesh, then the density, at the run's region of the buffers.
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("trace"), timestamp_writes: None });
                cp.set_pipeline(&p.grid_pipeline);
                cp.set_bind_group(0, &st.trace_group, &[]);
                for r in &b.runs {
                    cp.set_bind_group(1, &b.grid, &[r.offset, r.vertex * VERTEX_BYTES as u32]);
                    cp.dispatch_workgroups(vertex_groups(r.grid_size), r.count, 1);
                }
                if b.runs.iter().any(|r| r.extended) {
                    cp.set_pipeline(&p.mark_pipeline);
                    for r in b.runs.iter().filter(|r| r.extended) {
                        cp.set_bind_group(0, &b.mark, &[r.offset, r.vertex * VERTEX_BYTES as u32, r.vertex * JACOBIAN_BYTES as u32]);
                        cp.dispatch_workgroups(vertex_groups(r.grid_size), r.count, 1);
                    }
                    cp.set_pipeline(&p.jacobian_pipeline);
                    cp.set_bind_group(0, &st.trace_group, &[]);
                    for r in b.runs.iter().filter(|r| r.extended) {
                        cp.set_bind_group(1, &b.jacobian, &[r.offset, r.vertex * JACOBIAN_BYTES as u32]);
                        cp.dispatch_workgroups(vertex_groups(r.grid_size), r.count, 1);
                    }
                }
                cp.set_pipeline(&p.density_pipeline);
                for r in &b.runs {
                    cp.set_bind_group(0, &b.density, &[r.offset, r.vertex * VERTEX_BYTES as u32, r.vertex * 4]);
                    cp.dispatch_workgroups(vertex_groups(r.grid_size), r.count, 1);
                }
            }
            if let Some(t) = timer {
                t.mark_fine(encoder, names[0]);
            }
            let chunks = &plan.chunks[b.first..b.first + b.count];
            // A chunk at an offset the device cannot bind is copied to its place in the second set of buffers.
            if let Some(cs) = self.copy_set.as_ref() {
                for c in chunks.iter().filter(|c| c.copy) {
                    let n = c.count as u64 * (c.grid_size * c.grid_size) as u64;
                    let (from, to) = (c.source as u64, c.vertex as u64);
                    encoder.copy_buffer_to_buffer(&st.grid, from * VERTEX_BYTES, &cs.grid, to * VERTEX_BYTES, n * VERTEX_BYTES);
                    encoder.copy_buffer_to_buffer(&st.density, from * 4, &cs.density, to * 4, n * 4);
                    if c.extended {
                        encoder.copy_buffer_to_buffer(&st.jacobian, from * JACOBIAN_BYTES, &cs.jacobian, to * JACOBIAN_BYTES, n * JACOBIAN_BYTES);
                    }
                }
            }
            let groups = |c: &Chunk| match (c.copy, b.copy_cull.as_ref(), b.copy_draw.as_ref()) {
                (true, Some(cull), Some(draw)) => (cull, draw),
                _ => (&b.cull, &b.draw),
            };
            {
                // Every chunk's cells, each list at its own region of the cell buffer.
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("cull"), timestamp_writes: None });
                cp.set_pipeline(&p.cull_pipeline);
                for c in chunks {
                    let v = c.vertex;
                    cp.set_bind_group(0, groups(c).0, &[c.offset, v * VERTEX_BYTES as u32, c.cells * 4, c.offset, v * JACOBIAN_BYTES as u32]);
                    cp.dispatch_workgroups(((c.grid_size - 1) * (c.grid_size - 1)).div_ceil(WORKGROUP), c.count, 1);
                }
                // Then the meshes each chunk listed a cell of.
                cp.set_pipeline(&p.live_pipeline);
                for c in chunks {
                    cp.set_bind_group(0, &b.live, &[c.offset, c.cells * 4, c.offset]);
                    cp.dispatch_workgroups((c.count * (c.grid_size - 1) * (c.grid_size - 1)).div_ceil(WORKGROUP).clamp(1, LIVE_GROUPS), 1, 1);
                }
            }
            if let Some(t) = timer {
                t.mark_fine(encoder, names[0]);
            }
            part(encoder)?;
            let mut k = 0;
            while k < chunks.len() {
                // Each chunk draws in a render pass of its own, submitted on its own; the first chunk of a path clears the scratch target and the others add to it.
                let sv = view(scratch);
                let mut rp = pass(encoder, &sv, if chunks[k].first { Some([0.0; 4]) } else { None });
                loop {
                    let c = &chunks[k];
                    let v = c.vertex;
                    rp.set_pipeline(if c.extended { &p.quad_extended_pipeline } else { &p.quad_pipeline });
                    rp.set_bind_group(0, groups(c).1, &[c.offset, v * VERTEX_BYTES as u32, c.cells * 4, v * 4, v * JACOBIAN_BYTES as u32]);
                    rp.draw_indirect(&st.draw_args, c.offset as u64);
                    k += 1;
                    if c.last || k == chunks.len() || chunks[k].first || PART_PER_CHUNK {
                        break;
                    }
                }
                drop(rp);
                if let Some(t) = timer {
                    t.mark_fine(encoder, names[1]);
                }
                // After the last chunk of a path, its capped sum is added to the path's layer.
                let c = &chunks[k - 1];
                if c.last {
                    let tv = view(&ranges[c.range].target);
                    let mut rp = pass(encoder, &tv, None);
                    rp.set_pipeline(if radiance_cap { &p.resolve_pipeline } else { &p.resolve_uncapped_pipeline });
                    let group = match stage {
                        TraceStage::Primary => self.resolve_primary.as_ref().unwrap(),
                        TraceStage::Ghosts => self.resolve_ghost.as_ref().unwrap(),
                    };
                    rp.set_bind_group(0, group, &[]);
                    rp.draw(0..3, 0..1);
                    drop(rp);
                    if let Some(t) = timer {
                        t.mark_fine(encoder, names[2]);
                    }
                }
                part(encoder)?;
            }
        }
        // The words listLiveMeshes wrote so far are copied for learn.
        if let Some((live, read)) = self.live.as_ref() {
            encoder.copy_buffer_to_buffer(live, 0, read, 0, live.size());
        }
        Ok(())
    }

    // Records the meshes of the last plan that listed no cell, from the words listLiveMeshes wrote, in place of the last record; called once the frame's submission has finished.
    // A frame that is not read back leaves the record as it was, which still holds: a mesh is recorded with all of its inputs.
    pub async fn learn(&mut self, gpu: &Gpu) {
        let (Some(st), Some((_, read))) = (self.scene.as_ref(), self.live.as_ref()) else { return };
        if self.learnable.is_empty() {
            return;
        }
        let _span = profile::span("trace.learn");
        let size = ((st.extended_before.len() - 1) as u64 * 4).max(16);
        if gpu.map_wait(read, size).await.is_err() {
            read.unmap();
            self.learnable.clear();
            return;
        }
        let mut dead: Vec<HashSet<MeshKey, BuildHasherDefault<WordHasher>>> = (0..st.emitter_keys.len()).map(|_| HashSet::default()).collect();
        if let Ok(mapped) = read.get_mapped_range(0..size) {
            let words: &[u32] = bytemuck::cast_slice(&mapped);
            for &(base, count, g) in &self.learnable {
                for m in base..base + count {
                    if words[m as usize] == 0 {
                        let (e, key) = mesh_key(st, m as usize, g);
                        if let Some(set) = dead.get_mut(e) {
                            set.insert(key);
                        }
                    }
                }
            }
        }
        read.unmap();
        self.dead.by_emitter = st.emitter_keys.iter().cloned().zip(dead).filter(|(_, d)| !d.is_empty()).collect();
        self.learnable.clear();
    }

    // The bytes of the grid, density, and Jacobian buffers as the last frame left them, for the test that compares the trace between backends (tests/backends.rs).
    #[cfg(not(target_family = "wasm"))]
    pub fn read_grid(&self, gpu: &Gpu) -> Vec<Vec<u8>> {
        let Some(st) = self.scene.as_ref() else { return vec![] };
        let mut out = Vec::new();
        for b in [&st.grid, &st.density, &st.jacobian] {
            let read = gpu.buffer("gridRead", b.size(), wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gridRead") });
            encoder.copy_buffer_to_buffer(b, 0, &read, 0, b.size());
            gpu.submit([encoder.finish()]);
            read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gpu.wait_own();
            out.push(read.slice(..).get_mapped_range().expect("mapped").to_vec());
            read.unmap();
            gpu.release(&read);
        }
        out
    }

    // Releases the scene's tables, chunk buffers, second set of buffers, and scratch targets; the trace then draws nothing until set_scene is called again (stale).
    pub fn release_scene(&mut self, gpu: &Gpu) {
        if let Some(st) = self.scene.take() {
            gpu.release(&[st.grid, st.cells, st.density, st.jacobian, st.chunk_uniforms, st.draw_args][..]);
            let mut tables: Vec<wgpu::Buffer> = st.lens.into_iter().map(|t| t.buffer).collect();
            tables.extend([st.paths.buffer, st.meshes.buffer, st.emitters.buffer, st.kernels.buffer]);
            gpu.release(&tables);
        }
        if let Some(c) = self.copy_set.take() {
            gpu.release(&[c.grid, c.density, c.jacobian][..]);
        }
        if let Some((live, read)) = self.live.take() {
            gpu.release(&[live, read][..]);
        }
        gpu.release(&self.primary_scratch.take());
        gpu.release(&self.ghost_scratch.take());
        self.resolve_primary = None;
        self.resolve_ghost = None;
        self.learnable.clear();
    }

    // True when the trace holds no scene (before the first set_scene and after release_scene).
    pub fn stale(&self) -> bool {
        self.scene.is_none()
    }

    // Meshes of the direct path, the first of the mesh table.
    pub fn primary_meshes(&self) -> u32 {
        self.scene.as_ref().map_or(0, |s| s.primary)
    }

    pub fn chunk_capacity(&self) -> u32 {
        self.scene.as_ref().map_or(0, |s| s.chunk_capacity)
    }
}

// A batch while prepare builds it: its runs [base, count, grid size] in the GPU table, its first chunk, and the run of each of its chunks.
struct Draft {
    stage: TraceStage,
    runs: Vec<[u32; 3]>,
    first: usize,
    members: Vec<usize>,
}

impl Draft {
    // The first grid vertex of each run: one after the other, each at a multiple of `align`.
    fn starts(&self, align: u64) -> Vec<u64> {
        let mut at = 0u64;
        self.runs
            .iter()
            .map(|r| {
                let v = at.div_ceil(align) * align;
                at = v + r[1] as u64 * (r[2] as u64 * r[2] as u64);
                v
            })
            .collect()
    }

    // The first entry of each chunk's cell list: one after the other, each at a multiple of `align`, with room for every cell of the chunk.
    fn cell_starts(&self, chunks: &[Chunk], align: u64) -> Vec<u64> {
        let mut at = 0u64;
        (0..self.members.len())
            .map(|k| {
                let c = &chunks[self.first + k];
                let v = at.div_ceil(align) * align;
                at = v + c.count as u64 * ((c.grid_size - 1) * (c.grid_size - 1)) as u64;
                v
            })
            .collect()
    }

    // Whether every binding of the batch lies inside buffers of `capacity` grid vertices and a cell buffer of `cell_capacity` entries: each run's region from its start, each chunk that is not copied from its start, and each cell list from its start, at the largest such size.
    fn fits(&self, chunks: &[Chunk], capacity: u64, cell_capacity: u64, align: u64) -> bool {
        let cell_starts = self.cell_starts(chunks, align);
        let cells = (0..self.members.len())
            .map(|k| &chunks[self.first + k])
            .map(|c| c.count as u64 * ((c.grid_size - 1) * (c.grid_size - 1)) as u64)
            .max()
            .unwrap_or(0);
        if cell_starts.last().copied().unwrap_or(0) + cells > cell_capacity {
            return false;
        }
        let starts = self.starts(align);
        let region = self.runs.iter().map(|r| r[1] as u64 * (r[2] as u64 * r[2] as u64)).max().unwrap_or(0);
        if starts.last().copied().unwrap_or(0) + region > capacity {
            return false;
        }
        let (mut part, mut last) = (0u64, 0u64);
        for (k, &ri) in self.members.iter().enumerate() {
            let c = &chunks[self.first + k];
            let g2 = (c.grid_size * c.grid_size) as u64;
            let v = starts[ri] + (c.base - self.runs[ri][0]) as u64 * g2;
            if v.is_multiple_of(align) {
                part = part.max(c.count as u64 * g2);
                last = last.max(v);
            }
        }
        last + part <= capacity
    }
}

// The device limits the chunk buffers are cut to (budget::trace_buffers).
pub fn trace_limits(gpu: &Gpu) -> crate::budget::TraceLimits {
    crate::budget::TraceLimits {
        max_binding: gpu.limits.max_storage_buffer_binding_size,
        max_buffer: gpu.limits.max_buffer_size,
        max_groups: gpu.limits.max_compute_workgroups_per_dimension as u64,
    }
}

fn slot_buffers(gpu: &Gpu, slots: u32) -> (wgpu::Buffer, wgpu::Buffer) {
    let size = slots as u64 * SLOT_BYTES;
    (
        gpu.buffer("chunks", size, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST),
        gpu.buffer("drawArgs", size, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST),
    )
}

// The mesh record size of the packed table.
const _: () = assert!(MESH_BYTES == 48);

// A view of one mip level of the iris mask, for drawing into it or reading it alone.
pub fn iris_level(texture: &wgpu::Texture, level: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor { base_mip_level: level, mip_level_count: Some(1), ..Default::default() })
}

// Each chunk of a path draws in its own submission, so one submission's GPU time is bounded by one chunk's draw.
// Windows resets the display driver when one submission keeps the GPU busy for 2 seconds (Timeout Detection and Recovery); submissions run in queue order, so the frame draws the same image.
const PART_PER_CHUNK: bool = true;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_order_groups_blocks_by_grid_size_and_keeps_each_block_whole() {
        // Direct path 0..2 at 16, a path with spans 2..5 at 16 and 5..6 at 8, a path 6..8 at 16, and the coarse range 8..11 at 4.
        let o = MeshOrder::from_blocks(11, vec![(0, 2, 16), (2, 5, 16), (5, 6, 8), (6, 8, 16), (8, 11, 4)]);
        assert_eq!(o.blocks, vec![(0, 2, 4), (2, 5, 6), (5, 6, 3), (6, 8, 9), (8, 11, 0)]);
        assert_eq!(o.pieces(2, 3), vec![(6, 3)]);
        assert_eq!(o.pieces(9, 2), vec![(1, 2)]);
        // A run that crosses blocks comes back one piece per block.
        assert_eq!(o.pieces(4, 3), vec![(8, 1), (3, 1), (9, 1)]);
        let bytes: Vec<u8> = (0..11u8).flat_map(|m| [m; MESH_BYTES as usize]).collect();
        let table = o.table(&bytes);
        let firsts: Vec<u8> = table.chunks(MESH_BYTES as usize).map(|r| r[0]).collect();
        assert_eq!(firsts, vec![8, 9, 10, 5, 0, 1, 2, 3, 4, 6, 7]);
        // Blocks that leave a gap give the identity.
        let gap = MeshOrder::from_blocks(5, vec![(0, 2, 16), (3, 5, 8)]);
        assert_eq!(gap.blocks, vec![(0, 5, 0)]);
        assert_eq!(gap.pieces(1, 3), vec![(1, 3)]);
    }
}
