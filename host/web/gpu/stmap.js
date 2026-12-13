// GPU STMap generator: runs kernels/stmap.wgsl over the pixel grid of a rig's sensor.
// The CPU reference is core/stmap.js; conventions and solver settings come from there.

import {
  STMAP_LAMBDA_NM, INVALID_UV, SOLVER, stmapSetup,
} from '../../../core/stmap.js';
import {
  packSurfaces, packMedia, packLensInfo, createBufferWith, loadKernel, compileModule,
} from './lensBuffers.js';
import { STMAP_WORKGROUP } from './constants.js';

// Byte size of StmapParams in kernels/stmap.wgsl.
const PARAMS_BYTES = 80;

// Workgroup size of stmapMain in kernels/stmap.wgsl, per axis (host/web/gpu/constants.js).
const WORKGROUP = STMAP_WORKGROUP;

// Bytes per output pixel: one vec4f.
const PIXEL_BYTES = 16;

const KIND = { distort: 0, undistort: 1 };

// Creates a generator bound to a device.
// Returns {run(rig, options)} where run resolves to {width, height, data: Float32Array (u, v, 0 per pixel, row 0 at the top), invalid}.
// Options are those of stmap in core/stmap.js: kind ("distort" or "undistort"), lambdaNm, cols, rows.
export function createStmapGenerator(device) {
  const STORAGE = GPUBufferUsage.STORAGE;
  const UNIFORM = GPUBufferUsage.UNIFORM;

  const pipelineReady = (async () => {
    const [trace, stmap] = await Promise.all([loadKernel('trace.wgsl'), loadKernel('stmap.wgsl')]);
    const module = await compileModule(device, `${trace}\n${stmap}`, 'trace.wgsl + stmap.wgsl');
    const ro = { type: 'read-only-storage' };
    const group0 = device.createBindGroupLayout({
      label: 'stmap trace',
      entries: [
        { binding: 0, visibility: GPUShaderStage.COMPUTE, buffer: ro },
        { binding: 1, visibility: GPUShaderStage.COMPUTE, buffer: ro },
        { binding: 2, visibility: GPUShaderStage.COMPUTE, buffer: ro },
        { binding: 3, visibility: GPUShaderStage.COMPUTE, buffer: ro },
        { binding: 4, visibility: GPUShaderStage.COMPUTE, buffer: { type: 'uniform' } },
      ],
    });
    const group1 = device.createBindGroupLayout({
      label: 'stmap io',
      entries: [
        { binding: 0, visibility: GPUShaderStage.COMPUTE, buffer: { type: 'uniform' } },
        { binding: 1, visibility: GPUShaderStage.COMPUTE, buffer: { type: 'storage' } },
      ],
    });
    const pipeline = await device.createComputePipelineAsync({
      label: 'stmap',
      layout: device.createPipelineLayout({ bindGroupLayouts: [group0, group1] }),
      compute: { module, entryPoint: 'stmapMain' },
    });
    return { pipeline, group0, group1 };
  })();

  async function run(rig, { kind = 'distort', lambdaNm = STMAP_LAMBDA_NM, cols = rig.sensor.cols, rows = rig.sensor.rows } = {}) {
    if (!(kind in KIND)) throw new Error(`stmap: unknown kind ${kind}`);
    const { pipeline, group0, group1 } = await pipelineReady;
    const lens = rig.lens;
    const setup = stmapSetup(rig);

    const buffers = [];
    const keep = (b) => { buffers.push(b); return b; };
    const traceGroup = device.createBindGroup({
      layout: group0,
      entries: [
        { binding: 0, resource: { buffer: keep(createBufferWith(device, packSurfaces(lens), STORAGE, 'stmap surfaces')) } },
        { binding: 1, resource: { buffer: keep(createBufferWith(device, packMedia(lens, [lambdaNm]), STORAGE, 'stmap media')) } },
        { binding: 2, resource: { buffer: keep(createBufferWith(device, new Uint32Array(4), STORAGE, 'stmap encounters')) } },
        { binding: 3, resource: { buffer: keep(createBufferWith(device, new Float32Array([lambdaNm]), STORAGE, 'stmap waves')) } },
        { binding: 4, resource: { buffer: keep(createBufferWith(device, packLensInfo(lens, 1, setup.sensorZ), UNIFORM, 'stmap lensInfo')) } },
      ],
    });

    // Rows per dispatch, bounded by the storage binding limit.
    const limit = Math.min(device.limits.maxStorageBufferBindingSize, device.limits.maxBufferSize);
    const blockRows = Math.max(1, Math.min(rows, Math.floor(limit / (cols * PIXEL_BYTES))));
    const blockBytes = blockRows * cols * PIXEL_BYTES;
    const out = keep(device.createBuffer({ size: blockBytes, usage: STORAGE | GPUBufferUsage.COPY_SRC, label: 'stmap out' }));
    const staging = keep(device.createBuffer({ size: blockBytes, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.COPY_DST, label: 'stmap staging' }));
    const paramsBuf = keep(device.createBuffer({ size: PARAMS_BYTES, usage: UNIFORM | GPUBufferUsage.COPY_DST, label: 'stmap params' }));
    const ioGroup = device.createBindGroup({
      layout: group1,
      entries: [
        { binding: 0, resource: { buffer: paramsBuf } },
        { binding: 1, resource: { buffer: out } },
      ],
    });

    const data = new Float32Array(cols * rows * 3);
    let invalid = 0;
    try {
      for (let row0 = 0; row0 < rows; row0 += blockRows) {
        const count = Math.min(blockRows, rows - row0);
        const pb = new ArrayBuffer(PARAMS_BYTES);
        const u = new Uint32Array(pb);
        const f = new Float32Array(pb);
        u[0] = KIND[kind];
        u[1] = 0;
        u[2] = cols;
        u[3] = rows;
        u[4] = row0;
        u[5] = count;
        u[6] = setup.stop;
        u[7] = SOLVER.iterations;
        f[8] = setup.sensorWidth;
        f[9] = setup.sensorHeight;
        f[10] = setup.sensorZ;
        f[11] = setup.efl;
        f[12] = setup.exitPupilZ;
        f[13] = setup.entrancePupilZ;
        f[14] = setup.startZ;
        f[15] = SOLVER.slopeStep;
        f[16] = SOLVER.offsetStep;
        f[17] = SOLVER.convergedMm;
        f[18] = SOLVER.acceptMm;
        f[19] = INVALID_UV;
        device.queue.writeBuffer(paramsBuf, 0, pb);
        const encoder = device.createCommandEncoder();
        const pass = encoder.beginComputePass();
        pass.setPipeline(pipeline);
        pass.setBindGroup(0, traceGroup);
        pass.setBindGroup(1, ioGroup);
        pass.dispatchWorkgroups(Math.ceil(cols / WORKGROUP), Math.ceil(count / WORKGROUP));
        pass.end();
        const bytes = count * cols * PIXEL_BYTES;
        encoder.copyBufferToBuffer(out, 0, staging, 0, bytes);
        device.queue.submit([encoder.finish()]);
        await staging.mapAsync(GPUMapMode.READ, 0, bytes);
        const src = new Float32Array(staging.getMappedRange(0, bytes));
        const base = row0 * cols;
        for (let i = 0; i < count * cols; i++) {
          const o = (base + i) * 3;
          data[o] = src[i * 4];
          data[o + 1] = src[i * 4 + 1];
          data[o + 2] = 0;
          if (src[i * 4 + 3] === 0) invalid++;
        }
        staging.unmap();
      }
    } finally {
      for (const b of buffers) b.destroy();
    }
    return { width: cols, height: rows, data, invalid };
  }

  return { run, ready: pipelineReady.then(() => true) };
}

// Maps compared against core/stmap.js by tests/stmap.test.js, on a PARITY_SIZE by PARITY_SIZE grid of the Double Gauss rig.
export const PARITY_SIZE = 64;
export const PARITY_MAPS = [
  { kind: 'distort', lambdaNm: 550 },
  { kind: 'undistort', lambdaNm: 550 },
  { kind: 'distort', lambdaNm: 450 },
  { kind: 'undistort', lambdaNm: 650 },
];

// Runs PARITY_MAPS on the GPU and returns them as one RGB image of PARITY_SIZE columns and PARITY_SIZE * PARITY_MAPS.length rows, maps stacked top to bottom.
// Written through /api/exr/write, this is the source of tests/fixtures/stmap_dgauss_gpu64.json.
export async function parityImage(device, rig) {
  const gen = createStmapGenerator(device);
  const size = PARITY_SIZE;
  const data = new Float32Array(size * size * 3 * PARITY_MAPS.length);
  for (const [k, m] of PARITY_MAPS.entries()) {
    const out = await gen.run(rig, { ...m, cols: size, rows: size });
    data.set(out.data, k * size * size * 3);
  }
  return { width: size, height: size * PARITY_MAPS.length, data, maps: PARITY_MAPS };
}
