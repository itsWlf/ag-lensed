// GPU time of each stage of a frame, from timestamps written between passes while profiling is on (lensed_core::profile) and the device has timestamp queries (Gpu::timestamps).
// start writes the first timestamp, mark writes one after the work of a stage, resolve copies them into a buffer the frame's submission reads back, and finish records gpu.<stage> times once that submission is done.
// Timestamps sit between passes, so a stage's time also holds the gaps between its passes; work wgpu adds before a submission (zeroing new buffers and textures) falls outside every stage.

use crate::gpu::Gpu;
use crate::Error;
use std::cell::RefCell;

// Timestamps of one frame at most, the most a query set holds.
const CAPACITY: u32 = 4096;

// Timestamps kept for stage marks; marks within a stage (mark_fine) stop short of them.
const STAGE_RESERVE: u32 = 64;

pub struct GpuTimer {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    staging: wgpu::Buffer,
    period_ns: f64,
    // The stage each timestamp ends, after the first; empty when no frame is being timed.
    marks: RefCell<Vec<&'static str>>,
}

impl GpuTimer {
    // A timer when profiling is on and the device has timestamp queries, None otherwise.
    pub fn new(gpu: &Gpu) -> Option<GpuTimer> {
        if !gpu.timestamps || !lensed_core::profile::enabled() {
            return None;
        }
        let set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("stageTimes"), ty: wgpu::QueryType::Timestamp, count: CAPACITY });
        let bytes = CAPACITY as u64 * wgpu::QUERY_SIZE as u64;
        Some(GpuTimer {
            set,
            resolved: gpu.buffer("stageTimes", bytes, wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            staging: gpu.buffer("stageTimesRead", bytes, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            period_ns: gpu.queue.get_timestamp_period() as f64,
            marks: RefCell::new(Vec::new()),
        })
    }

    // Writes the first timestamp of a frame.
    pub fn start(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut m = self.marks.borrow_mut();
        m.clear();
        encoder.write_timestamp(&self.set, 0);
        m.push("start");
    }

    // Writes a timestamp ending stage `name`; nothing before start or past the capacity.
    pub fn mark(&self, encoder: &mut wgpu::CommandEncoder, name: &'static str) {
        let mut m = self.marks.borrow_mut();
        if m.is_empty() || m.len() as u32 >= CAPACITY {
            return;
        }
        encoder.write_timestamp(&self.set, m.len() as u32);
        m.push(name);
    }

    // Writes a timestamp ending a part of a stage, such as one chunk's grid passes, while the frame has room for it besides the stage marks.
    pub fn mark_fine(&self, encoder: &mut wgpu::CommandEncoder, name: &'static str) {
        if (self.marks.borrow().len() as u32) < CAPACITY - STAGE_RESERVE {
            self.mark(encoder, name);
        }
    }

    // Copies the frame's timestamps to the read back buffer, as the last commands of the frame's submission.
    pub fn resolve(&self, encoder: &mut wgpu::CommandEncoder) {
        let n = self.marks.borrow().len() as u32;
        if n < 2 {
            return;
        }
        encoder.resolve_query_set(&self.set, 0..n, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.staging, 0, n as u64 * wgpu::QUERY_SIZE as u64);
    }

    // Reads the frame's timestamps after its submission and records the time of each stage as gpu.<stage> in milliseconds, with gpu.frame their sum.
    pub async fn finish(&self, gpu: &Gpu) -> Result<(), Error> {
        let marks = std::mem::take(&mut *self.marks.borrow_mut());
        if marks.len() < 2 {
            return Ok(());
        }
        let size = marks.len() as u64 * wgpu::QUERY_SIZE as u64;
        gpu.map_wait(&self.staging, size).await?;
        let raw = self.staging.get_mapped_range(0..size).map_err(|e| Error::new(format!("map failed: {e:?}")))?.to_vec();
        self.staging.unmap();
        let ticks: Vec<u64> = raw.as_chunks::<8>().0.iter().map(|c| u64::from_le_bytes(*c)).collect();
        let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * self.period_ns / 1e6;
        for (i, name) in marks.iter().enumerate().skip(1) {
            lensed_core::profile::record(format!("gpu.{name}"), ms(ticks[i - 1], ticks[i]));
        }
        lensed_core::profile::record("gpu.frame", ms(ticks[0], ticks[marks.len() - 1]));
        Ok(())
    }
}
