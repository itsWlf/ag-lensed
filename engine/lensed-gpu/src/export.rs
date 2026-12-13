// Readback of layers as tightly packed RGB rows, top first, with kernels/export.wgsl packFloat and packHalf.
// Packed RGB is the pixel layout of an EXR layer, so the bytes go to a file unchanged.

use crate::gpu::{bind, entry, view, Gpu, SLOT_BYTES};
use crate::kernels::Kernels;
use crate::timing::GpuTimer;
use crate::Error;
use lensed_core::profile;
use wgpu::ShaderStages as S;

// Upper bound in bytes on one pack buffer; layers are split over several buffers above it (EXPORT_PACK_BYTES).
const EXPORT_PACK_BYTES: u64 = 1024 * 1024 * 1024;

// Compute workgroup size of the pack passes.
const WORKGROUP: u32 = 64;

// One layer to read back: its texture and the factor its values are multiplied by (the reciprocal of the layer pre-scale).
pub struct PackJob<'a> {
    pub texture: &'a wgpu::Texture,
    pub scale: f32,
}

// A read back layer: its packed RGB values as float32 (widened from float16 when half) and whether every packed bit is zero.
pub struct Packed {
    pub data: Vec<f32>,
    pub empty: bool,
}

// Values copied per block of unpack, so the zero test reads each block while it is still in cache.
const UNPACK_BLOCK: usize = 16384;

// Fewest values one thread of unpack_all copies.
const UNPACK_BAND_MIN: usize = 65536;

// Copies packed little endian values (float32, or float16 when half) into float32 `out` and returns whether any packed bit is set.
fn unpack(out: &mut [f32], src: &[u8], half: bool) -> bool {
    if half {
        let mut bits = 0u16;
        for (o, w) in out.iter_mut().zip(src.as_chunks::<2>().0) {
            let h = u16::from_le_bytes(*w);
            bits |= h;
            *o = half::f16::from_bits(h).to_f32();
        }
        return bits != 0;
    }
    let mut bits = 0u32;
    for (o, w) in out.chunks_mut(UNPACK_BLOCK).zip(src.as_chunks::<4>().0.chunks(UNPACK_BLOCK)) {
        if cfg!(target_endian = "little") {
            bytemuck::cast_slice_mut::<f32, [u8; 4]>(o).copy_from_slice(w);
        } else {
            for (v, b) in o.iter_mut().zip(w) {
                *v = f32::from_le_bytes(*b);
            }
        }
        bits |= o.iter().fold(0u32, |a, v| a | v.to_bits());
    }
    bits != 0
}

// Copies every layer of `regions` (byte offset and length in `mapped`) into float32 values, splitting each layer into contiguous bands over the available cores.
fn unpack_all(mapped: &[u8], regions: &[(usize, usize)], half: bool) -> Vec<Packed> {
    let size = if half { 2 } else { 4 };
    let mut data: Vec<Vec<f32>> = regions.iter().map(|&(_, bytes)| vec![0f32; bytes / size]).collect();
    let total: usize = data.iter().map(|d| d.len()).sum();
    let threads = lensed_core::bands::workers(total.div_ceil(UNPACK_BAND_MIN));
    // Each thread's work: (layer index, output band, packed bytes of the band).
    type Band<'a> = (usize, &'a mut [f32], &'a [u8]);
    let mut work: Vec<Vec<Band<'_>>> = (0..threads).map(|_| Vec::new()).collect();
    for (i, (d, &(offset, bytes))) in data.iter_mut().zip(regions).enumerate() {
        let band = d.len().div_ceil(threads).max(1);
        for (t, (o, s)) in d.chunks_mut(band).zip(mapped[offset..offset + bytes].chunks(band * size)).enumerate() {
            work[t].push((i, o, s));
        }
    }
    let mut set = vec![false; regions.len()];
    let found: Vec<Vec<(usize, bool)>> = if threads == 1 {
        work.into_iter().map(|w| w.into_iter().map(|(i, o, s)| (i, unpack(o, s, half))).collect()).collect()
    } else {
        std::thread::scope(|scope| {
            let handles: Vec<_> =
                work.into_iter().map(|w| scope.spawn(move || w.into_iter().map(|(i, o, s)| (i, unpack(o, s, half))).collect::<Vec<_>>())).collect();
            handles.into_iter().map(|h| h.join().expect("an unpack thread panicked")).collect()
        })
    };
    for (i, any) in found.into_iter().flatten() {
        set[i] |= any;
    }
    data.into_iter().zip(set).map(|(data, any)| Packed { data, empty: !any }).collect()
}

pub struct Packer {
    layout: wgpu::BindGroupLayout,
    pack_float: wgpu::ComputePipeline,
    pack_half: wgpu::ComputePipeline,
    // The pack and staging buffers of the last read with their size, one pair per pack buffer; a read uses a pair again when its pack buffer has the same size.
    kept: Vec<(u64, wgpu::Buffer, wgpu::Buffer)>,
}

impl Packer {
    pub fn new(gpu: &Gpu, k: &Kernels) -> Packer {
        let module = gpu.module("export.wgsl", k.get("export.wgsl"));
        let c = S::COMPUTE;
        let layout = gpu.layout("exportPack", &[entry::layer(0, c), entry::uniform(1, c, true), entry::storage(2, c, false, false)]);
        let pl = gpu.pipeline_layout("exportPack", &[&layout]);
        Packer {
            pack_float: gpu.compute("exportPackFloat", Some(&pl), &module, "packFloat"),
            pack_half: gpu.compute("exportPackHalf", Some(&pl), &module, "packHalf"),
            layout,
            kept: Vec::new(),
        }
    }

    // Destroys the kept pack and staging buffers; the next read makes new ones.
    pub fn release(&mut self, gpu: &Gpu) {
        for (_, pack, staging) in std::mem::take(&mut self.kept) {
            gpu.release(&[pack, staging][..]);
        }
    }

    // The bytes of the kept pack and staging buffers.
    pub fn kept_bytes(&self) -> u64 {
        self.kept.iter().map(|(size, _, _)| size * 2).sum()
    }

    // Encodes the packing of `jobs` into `encoder`, submits it, and reads back every layer; `timer` times the packing and the copies.
    // The pack and staging buffers are kept for the next read; only the bytes of each layer's region are read back, so what an earlier read left in a kept buffer is never read.
    pub async fn read(
        &mut self,
        gpu: &Gpu,
        mut encoder: wgpu::CommandEncoder,
        jobs: &[PackJob<'_>],
        half: bool,
        timer: Option<&GpuTimer>,
    ) -> Result<Vec<Packed>, Error> {
        let span = profile::span("readback.prepare");
        let cap = EXPORT_PACK_BYTES.min(gpu.limits.max_storage_buffer_binding_size).min(gpu.limits.max_buffer_size);
        // Regions per buffer: (group, offset, bytes).
        let mut groups: Vec<u64> = Vec::new();
        let mut places = Vec::new();
        let mut used = 0u64;
        for j in jobs {
            let n = (j.texture.width() * j.texture.height()) as u64;
            let bytes = n * if half { 6 } else { 12 };
            let region = (if half { n.div_ceil(2) * 12 } else { n * 12 }).div_ceil(256) * 256;
            if region > cap {
                return Err(Error::new(format!(
                    "a {} by {} layer needs {region} bytes, above the {cap} byte buffer limit",
                    j.texture.width(),
                    j.texture.height()
                )));
            }
            if groups.is_empty() || used + region > cap {
                groups.push(0);
                used = 0;
            }
            places.push((groups.len() - 1, used, bytes));
            used += region;
            *groups.last_mut().unwrap() = used;
        }
        let params = gpu.uniform("exportPackParams", (jobs.len().max(1) as u64) * SLOT_BYTES);
        let mut words = vec![0u32; jobs.len().max(1) * (SLOT_BYTES / 4) as usize];
        for (i, j) in jobs.iter().enumerate() {
            let o = i * (SLOT_BYTES / 4) as usize;
            words[o] = j.texture.width();
            words[o + 1] = j.texture.height();
            words[o + 2] = (places[i].1 / 4) as u32;
            words[o + 4] = j.scale.to_bits();
        }
        gpu.write(&params, 0, bytemuck::cast_slice(&words));
        let mut kept = std::mem::take(&mut self.kept).into_iter();
        let (packs, stagings): (Vec<wgpu::Buffer>, Vec<wgpu::Buffer>) = groups
            .iter()
            .map(|&s| match kept.next() {
                Some((size, pack, staging)) if size == s.max(256) => (pack, staging),
                other => {
                    if let Some((_, pack, staging)) = other {
                        gpu.release(&[pack, staging][..]);
                    }
                    (
                        gpu.buffer("exportPack", s.max(256), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC),
                        gpu.buffer("exportStaging", s.max(256), wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
                    )
                }
            })
            .unzip();
        for (_, pack, staging) in kept {
            gpu.release(&[pack, staging][..]);
        }
        let bind_groups: Vec<wgpu::BindGroup> = jobs
            .iter()
            .enumerate()
            .map(|(i, j)| {
                gpu.bind_group(
                    "exportPack",
                    &self.layout,
                    &[bind::view(0, &view(j.texture)), bind::sized(1, &params, 32), bind::buffer(2, &packs[places[i].0])],
                )
            })
            .collect();
        {
            let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("exportPack"), timestamp_writes: None });
            cp.set_pipeline(if half { &self.pack_half } else { &self.pack_float });
            let max = gpu.limits.max_compute_workgroups_per_dimension;
            for (i, j) in jobs.iter().enumerate() {
                cp.set_bind_group(0, &bind_groups[i], &[(i as u64 * SLOT_BYTES) as u32]);
                let n = j.texture.width() * j.texture.height();
                let workgroups = (if half { n.div_ceil(2) } else { n }).div_ceil(WORKGROUP);
                let x = workgroups.min(max).max(1);
                cp.dispatch_workgroups(x, workgroups.div_ceil(x).max(1), 1);
            }
        }
        if let Some(t) = timer {
            t.mark(&mut encoder, "readbackPack");
        }
        for (g, size) in groups.iter().enumerate() {
            encoder.copy_buffer_to_buffer(&packs[g], 0, &stagings[g], 0, *size);
        }
        if let Some(t) = timer {
            t.mark(&mut encoder, "readbackCopy");
            t.resolve(&mut encoder);
        }
        span.end();
        let span = profile::span("readback.submit");
        gpu.submit([encoder.finish()]);
        gpu.release(&params);
        span.end();
        let mut out: Vec<Option<Packed>> = places.iter().map(|_| None).collect();
        for (g, (b, &size)) in stagings.iter().zip(&groups).enumerate() {
            let index: Vec<usize> = (0..places.len()).filter(|&i| places[i].0 == g).collect();
            let regions: Vec<(usize, usize)> = index.iter().map(|&i| (places[i].1 as usize, places[i].2 as usize)).collect();
            let packed = map_with(gpu, b, size, |mapped| unpack_all(mapped, &regions, half)).await?;
            for (i, p) in index.into_iter().zip(packed) {
                out[i] = Some(p);
            }
        }
        self.kept = groups.iter().map(|&s| s.max(256)).zip(packs.into_iter().zip(stagings)).map(|(s, (p, st))| (s, p, st)).collect();
        Ok(out.into_iter().map(|p| p.expect("every layer lies in one pack buffer")).collect())
    }
}

// Maps the first `size` bytes of a MAP_READ buffer, waits for the GPU, and calls `f` on the mapped bytes before unmapping.
async fn map_with<T>(gpu: &Gpu, buffer: &wgpu::Buffer, size: u64, f: impl FnOnce(&[u8]) -> T) -> Result<T, Error> {
    let span = profile::span("readback.wait");
    gpu.map_wait(buffer, size).await?;
    span.end();
    let _span = profile::span("readback.map");
    let out = f(&buffer.get_mapped_range(0..size).map_err(|e| Error::new(format!("map failed: {e:?}")))?);
    buffer.unmap();
    Ok(out)
}

// Maps the first `size` bytes of a MAP_READ buffer and copies them out.
pub async fn map_read_async(gpu: &Gpu, buffer: &wgpu::Buffer, size: u64) -> Result<Vec<u8>, Error> {
    map_with(gpu, buffer, size, |mapped| mapped.to_vec()).await
}

// As map_read_async, blocking; a browser build has no blocking read.
#[cfg(not(target_family = "wasm"))]
pub fn map_read(gpu: &Gpu, buffer: &wgpu::Buffer, size: u64) -> Result<Vec<u8>, Error> {
    pollster::block_on(map_read_async(gpu, buffer, size))
}

// Reads an rgba32float texture back as RGB floats, rows top first.
pub async fn read_rgba32(gpu: &Gpu, mut encoder: wgpu::CommandEncoder, texture: &wgpu::Texture) -> Result<Vec<f32>, Error> {
    let (w, h) = (texture.width(), texture.height());
    let bytes_per_row = (w * 16).div_ceil(256) * 256;
    let staging = gpu.buffer("readback", (bytes_per_row * h) as u64, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: Some(h) },
        },
        texture.size(),
    );
    gpu.submit([encoder.finish()]);
    let read = map_read_async(gpu, &staging, (bytes_per_row * h) as u64).await;
    gpu.release(&staging);
    let raw = read?;
    let mut out = vec![0f32; (w * h * 3) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            for c in 0..3 {
                let i = y * bytes_per_row as usize + x * 16 + c * 4;
                out[(y * w as usize + x) * 3 + c] = f32::from_le_bytes([raw[i], raw[i + 1], raw[i + 2], raw[i + 3]]);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpack_all_matches_a_value_by_value_conversion() {
        // Three layers past the band size, one all zero bits, one with only -0.0, and one empty region.
        let n = 3 * UNPACK_BAND_MIN + 7;
        let values: Vec<f32> = (0..n).map(|i| ((i as f32) * 0.013).sin() * 1e3).collect();
        for half in [false, true] {
            let mut mapped = Vec::new();
            let mut regions = Vec::new();
            for layer in [values.clone(), vec![0.0; n], vec![-0.0; n], Vec::new()] {
                let bytes: Vec<u8> = if half {
                    layer.iter().flat_map(|v| half::f16::from_f32(*v).to_le_bytes()).collect()
                } else {
                    layer.iter().flat_map(|v| v.to_le_bytes()).collect()
                };
                regions.push((mapped.len(), bytes.len()));
                mapped.extend(bytes);
                mapped.extend([7u8; 12]);
            }
            let packed = unpack_all(&mapped, &regions, half);
            for (p, &(offset, bytes)) in packed.iter().zip(&regions) {
                let src = &mapped[offset..offset + bytes];
                let want: Vec<f32> = if half {
                    src.as_chunks::<2>().0.iter().map(|c| half::f16::from_le_bytes(*c).to_f32()).collect()
                } else {
                    src.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
                };
                assert_eq!(p.data.len(), want.len());
                assert!(p.data.iter().zip(&want).all(|(a, b)| a.to_bits() == b.to_bits()), "half {half}");
                assert_eq!(p.empty, src.iter().all(|&b| b == 0), "half {half}");
            }
        }
    }
}
