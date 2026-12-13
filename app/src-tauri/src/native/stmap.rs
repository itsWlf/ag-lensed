// STMaps on the native engine's device: kernels/stmap.wgsl over the sensor's pixel grid, as host/web/gpu/stmap.js runs it for exportStmaps in host/web/export/jobs.js.
// The solver settings and the geometry come from lensed_pack::stmap (core/stmap.js), and the lens tables from lensed_pack::lens (host/web/gpu/lensBuffers.js).

use std::path::Path;

use lensed_core::Rig;
use lensed_gpu::export::map_read;
use lensed_gpu::gpu::{Gpu, bind, entry};
use lensed_pack::bytes::{Words, f64_as_f32_bytes, padded16, u32_bytes};
use lensed_pack::lens::{pack_lens_info, pack_media, pack_surfaces};
use lensed_pack::stmap::{INVALID_UV, SOLVER, stmap_setup};
use wgpu::ShaderStages as S;

// Workgroup size of stmapMain per axis (STMAP_WORKGROUP in host/web/gpu/constants.js).
const WORKGROUP: u32 = 8;

// Byte size of StmapParams in kernels/stmap.wgsl.
const PARAMS_BYTES: usize = 80;

// Bytes per output pixel: one vec4f.
const PIXEL_BYTES: u64 = 16;

// One map: u, v, 0 per pixel, rows top first, and the number of pixels whose chief ray was not found.
pub struct Map {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
    pub invalid: usize,
}

// The compiled stmapMain pipeline of one device, reused for every map of a run.
pub struct Generator {
    pipeline: wgpu::ComputePipeline,
    g0: wgpu::BindGroupLayout,
    g1: wgpu::BindGroupLayout,
}

impl Generator {
    // Compiles kernels/trace.wgsl and kernels/stmap.wgsl from the folder `kernels`.
    pub fn new(gpu: &Gpu, kernels: &Path) -> Result<Generator, String> {
        let read = |name: &str| std::fs::read_to_string(kernels.join(name)).map_err(|e| format!("{}: {e}", kernels.join(name).display()));
        let code = format!("{}\n{}", read("trace.wgsl")?, read("stmap.wgsl")?);
        let module = gpu.module("trace.wgsl + stmap.wgsl", &code);
        let c = S::COMPUTE;
        let g0 = gpu.layout("stmap trace", &[entry::ro(0, c), entry::ro(1, c), entry::ro(2, c), entry::ro(3, c), entry::uniform(4, c, false)]);
        let g1 = gpu.layout("stmap io", &[entry::uniform(0, c, false), entry::storage(1, c, false, false)]);
        let pipeline = gpu.compute("stmap", Some(&gpu.pipeline_layout("stmap", &[&g0, &g1])), &module, "stmapMain");
        Ok(Generator { pipeline, g0, g1 })
    }

    // Runs the distort or undistort map of a normalized rig at one wavelength over the sensor's columns and rows.
    pub fn run(&self, gpu: &Gpu, rig: &Rig, undistort: bool, lambda_nm: f64) -> Result<Map, String> {
        let (pipeline, g0, g1) = (&self.pipeline, &self.g0, &self.g1);
        let setup = stmap_setup(rig).map_err(|e| e.to_string())?;
        let lens = &rig.lens;
        let (cols, rows) = (rig.sensor.cols, rig.sensor.rows);

        let storage = wgpu::BufferUsages::STORAGE;
        let tables = [
            gpu.buffer_with("stmap surfaces", &padded16(pack_surfaces(lens)), storage),
            gpu.buffer_with("stmap media", &padded16(pack_media(lens, &[lambda_nm]).map_err(|e| e.to_string())?), storage),
            gpu.buffer_with("stmap encounters", &padded16(u32_bytes(&[0; 4])), storage),
            gpu.buffer_with("stmap waves", &padded16(f64_as_f32_bytes(&[lambda_nm])), storage),
            gpu.buffer_with("stmap lensInfo", &padded16(pack_lens_info(lens, 1, setup.sensor_z)), wgpu::BufferUsages::UNIFORM),
        ];
        let trace = gpu.bind_group(
            "stmap trace",
            g0,
            &[bind::buffer(0, &tables[0]), bind::buffer(1, &tables[1]), bind::buffer(2, &tables[2]), bind::buffer(3, &tables[3]), bind::buffer(4, &tables[4])],
        );

        // Rows per dispatch, bounded by the storage binding limit, as the JavaScript generator splits them.
        let limit = gpu.limits.max_storage_buffer_binding_size.min(gpu.limits.max_buffer_size);
        let block_rows = ((limit / (cols as u64 * PIXEL_BYTES)) as u32).clamp(1, rows.max(1));
        let block_bytes = block_rows as u64 * cols as u64 * PIXEL_BYTES;
        let out = gpu.buffer("stmap out", block_bytes, storage | wgpu::BufferUsages::COPY_SRC);
        let staging = gpu.buffer("stmap staging", block_bytes, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let params = gpu.uniform("stmap params", PARAMS_BYTES as u64);
        let io = gpu.bind_group("stmap io", g1, &[bind::buffer(0, &params), bind::buffer(1, &out)]);

        let n = cols as usize * rows as usize;
        let mut data = vec![0f32; n * 3];
        let mut invalid = 0;
        let mut row0 = 0;
        while row0 < rows {
            let count = block_rows.min(rows - row0);
            let mut p = Words::zeros(PARAMS_BYTES / 4);
            p.u(0, u32::from(undistort));
            p.u(1, 0);
            p.u(2, cols);
            p.u(3, rows);
            p.u(4, row0);
            p.u(5, count);
            p.u(6, setup.stop as u32);
            p.u(7, SOLVER.iterations);
            p.fs(8, &[setup.sensor_width, setup.sensor_height, setup.sensor_z, setup.efl, setup.exit_pupil_z, setup.entrance_pupil_z, setup.start_z]);
            p.fs(15, &[SOLVER.slope_step, SOLVER.offset_step, SOLVER.converged_mm, SOLVER.accept_mm, INVALID_UV]);
            gpu.write(&params, 0, &p.bytes());
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            {
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("stmap"), timestamp_writes: None });
                cp.set_pipeline(pipeline);
                cp.set_bind_group(0, &trace, &[]);
                cp.set_bind_group(1, &io, &[]);
                cp.dispatch_workgroups(cols.div_ceil(WORKGROUP), count.div_ceil(WORKGROUP), 1);
            }
            let bytes = count as u64 * cols as u64 * PIXEL_BYTES;
            encoder.copy_buffer_to_buffer(&out, 0, &staging, 0, bytes);
            gpu.queue.submit([encoder.finish()]);
            let raw = map_read(gpu, &staging, bytes).map_err(|e| e.to_string())?;
            let src: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            let base = row0 as usize * cols as usize;
            for i in 0..count as usize * cols as usize {
                let o = (base + i) * 3;
                data[o] = src[i * 4];
                data[o + 1] = src[i * 4 + 1];
                if src[i * 4 + 3] == 0.0 {
                    invalid += 1;
                }
            }
            row0 += count;
        }
        Ok(Map { width: cols as usize, height: rows as usize, data, invalid })
    }
}
