// Field probes traced outside the pack, for a host without threads in the packer (the browser, where a pool of Workers traces them).
// With PackCache::defer_probes a pack traces only the direct path's probes itself and places every other path from the probes the field table holds, provisionally where one is missing (lensed_core::cutoff::FieldTable).
// The host then takes jobs from PackCache::next_probe_job, runs each on a ProbeTracer of the same rig on any thread, hands the bytes to PackCache::insert_probes, and packs again once a job the scene's emitters wait for has arrived.
// A job is PROBE_CHUNK_PATHS paths of one field bucket: the geometry and throughput of each, or the throughput alone when the table holds the geometry (a coating change).
// Jobs come for the buckets the emitters of the last pack read first, then for the buckets within PROBE_AHEAD of them, nearest first.
// Without defer_probes nothing here runs, and a pack traces every probe it reads across the cores of the machine.

use std::collections::{HashMap, HashSet};

use lensed_core::cutoff::{probe_field_geometry, probe_throughput, FieldContext, Missing, FIELD_STEP_DEG};
use lensed_core::probebytes::{write_probe, write_throughput, Reader};
use lensed_core::{GhostPath, Lens, Rig};

use crate::incremental::PackCache;
use crate::Error;

// Paths per job.
pub const PROBE_CHUNK_PATHS: usize = 24;

// Field buckets on each side of the buckets the emitters read that are traced ahead of a drag.
pub const PROBE_AHEAD: i64 = 4;

// One job: paths `from` to `to` - 1 of field bucket `k`, for throughput state `state` of the field table `field` (PackCache's number of the lens geometry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeJob {
    pub field: u64,
    pub state: u64,
    pub k: i64,
    pub from: usize,
    pub to: usize,
    // True when the job traces geometry and throughput; false when the table holds the geometry and the job traces the throughput alone.
    pub geometry: bool,
}

// The jobs of one field table: the buckets the last pack's emitters read, the jobs handed out, and the chunks known to be complete.
#[derive(Default)]
pub(crate) struct Schedule {
    pub(crate) wanted: Vec<i64>,
    inflight: HashSet<(u64, i64, usize)>,
    done: HashSet<(u64, i64, usize)>,
    // The first bucket at which every path is vignetted, when one was traced; buckets past it are traced only when an emitter reads them.
    limit: Option<i64>,
    empty: HashMap<i64, usize>,
}

impl PackCache {
    // Sets whether the packs that follow leave the probes of every path but the direct one to the host's jobs.
    // The patterns of the starburst are left to jobs as well (next_pattern_job): the iris pattern, the iris patterns of lamp spectra, and the field buckets of starburst.fieldDependent.
    // So are the glare kernel (next_kernel_job), the lens blur atlas (next_atlas_job), and the lens contamination model (next_model_job).
    pub fn defer_probes(&mut self, on: bool) {
        self.deferred = on;
        self.starburst.deferred = on;
        self.lens_blur.deferred = on;
        self.glare.deferred = on;
        self.contamination.deferred = on;
    }

    // The number of the job that builds the lens contamination model the last pack lacked, when none is out for it (crate::stages::contamination::model_job, on the rig of the last pack).
    pub fn next_model_job(&mut self) -> Option<u32> {
        self.contamination.next_job()
    }

    // Keeps the bytes model_job returned for job `id`, or forgets the job with None; true when the last pack waited for the model, so a pack now differs.
    // `images` are the texture images of the scene, from which the model's textures are taken.
    pub fn insert_model(&mut self, id: u32, bytes: Option<&[u8]>, images: &crate::TextureImages) -> Result<bool, Error> {
        self.contamination.insert(id, bytes, images)
    }

    // The job that builds the glare kernel the last pack lacked, when none is out for it: its number and the seven values of its geometry, for crate::stages::glare::kernel_job.
    pub fn next_kernel_job(&mut self) -> Option<(u32, [f64; 7])> {
        self.glare.next_job()
    }

    // Keeps the bytes kernel_job returned for job `id`, or forgets the job with None; true when the last pack waited for the kernel, so a pack now differs.
    pub fn insert_kernel(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        self.glare.insert(id, bytes)
    }

    // The number of the job that builds the lens blur atlas the last pack lacked, when none is out for it (crate::stages::lens_blur::atlas_job, on the rig of the last pack).
    pub fn next_atlas_job(&mut self) -> Option<u32> {
        self.lens_blur.next_job()
    }

    // Keeps the bytes atlas_job returned for job `id`, or forgets the job with None; true when the last pack waited for the atlas, so a pack now differs.
    pub fn insert_atlas(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        self.lens_blur.insert(id, bytes)
    }

    // The next job for a starburst pattern the last pack lacked and no job is out for: the iris pattern (crate::stages::starburst::texture_job, on a rig with the iris of the last pack's), or a field bucket (field_job, on the rig of the last pack).
    pub fn next_pattern_job(&mut self) -> Option<crate::stages::starburst::PatternJob> {
        self.starburst.next_job()
    }

    // Keeps the bytes texture_job or field_job returned for job `id`, or forgets the job with None; true when the last pack waited for the pattern, so a pack now differs.
    pub fn insert_pattern(&mut self, id: u32, bytes: Option<&[u8]>) -> Result<bool, Error> {
        self.starburst.insert(id, bytes)
    }

    // True when the last pack placed a path from a probe that has not arrived, drew the starburst, the glare, or the lens contamination without a table it waits for, or left out the lens blur whose atlas it waits for: a pack after the jobs have landed gives the settled scene.
    pub fn provisional(&self) -> bool {
        if self.starburst.waiting() || self.lens_blur.pending.is_some() || self.glare.pending.is_some() || self.contamination.pending.is_some() {
            return true;
        }
        self.probes_out()
    }

    // True when the field table of the last pack lacks a probe its emitters read.
    pub(crate) fn probes_out(&self) -> bool {
        let Some(f) = self.fields.first() else { return false };
        let table = &f.placer.table;
        table.deferred && f.schedule.wanted.iter().any(|&k| (0..table.paths.len()).any(|i| table.missing(k, i).is_some()))
    }

    // The next job for the field table of the last pack, or None when nothing is left to trace or every chunk left is with a worker.
    pub fn next_probe_job(&mut self) -> Option<ProbeJob> {
        let f = self.fields.first_mut()?;
        let table = &f.placer.table;
        if !table.deferred {
            return None;
        }
        let s = &mut f.schedule;
        let state = table.state();
        let last = s.limit.map_or(table.last_bucket, |l| l.min(table.last_bucket));
        let mut order = s.wanted.clone();
        for d in 1..=PROBE_AHEAD {
            for &w in &s.wanted {
                order.extend([w - d, w + d].into_iter().filter(|&k| k >= 0 && k <= last));
            }
        }
        let n = table.paths.len();
        for k in order {
            for c in 0..n.div_ceil(PROBE_CHUNK_PATHS) {
                let tag = (state, k, c);
                if s.done.contains(&tag) || s.inflight.contains(&tag) {
                    continue;
                }
                let (from, to) = (c * PROBE_CHUNK_PATHS, n.min((c + 1) * PROBE_CHUNK_PATHS));
                let missing: Vec<Missing> = (from..to).filter_map(|i| table.missing(k, i)).collect();
                if missing.is_empty() {
                    s.done.insert(tag);
                    continue;
                }
                s.inflight.insert(tag);
                return Some(ProbeJob { field: f.generation, state, k, from, to, geometry: missing.contains(&Missing::Geometry) });
            }
        }
        None
    }

    // The geometry probes a throughput job sends to its tracer, None for a job that traces the geometry itself.
    pub fn probe_job_input(&self, job: &ProbeJob) -> Option<Vec<u8>> {
        if job.geometry {
            return None;
        }
        let f = self.fields.iter().find(|f| f.generation == job.field)?;
        let mut out = Vec::new();
        for i in job.from..job.to {
            let probe = f.placer.table.geometry_probe(job.k, i);
            out.push(probe.is_some() as u8);
            if let Some(p) = probe {
                write_probe(&mut out, &p);
            }
        }
        Some(out)
    }

    // Enters the bytes a tracer returned for `job` in its field table; `bytes` None gives the job back after a tracer failed.
    // Returns true when the scene of the last pack reads the job's bucket, so a pack now may differ.
    pub fn insert_probes(&mut self, job: &ProbeJob, bytes: Option<&[u8]>) -> Result<bool, Error> {
        let Some(at) = self.fields.iter().position(|f| f.generation == job.field) else { return Ok(false) };
        let f = &mut self.fields[at];
        f.schedule.inflight.remove(&(job.state, job.k, job.from / PROBE_CHUNK_PATHS));
        let Some(bytes) = bytes else { return Ok(false) };
        let table = &mut f.placer.table;
        let mut reader = Reader::new(bytes);
        let short = || Error::new("probe job: the bytes end early");
        for i in job.from..job.to {
            let flags = reader.u8().ok_or_else(short)?;
            let probe = if flags & 1 != 0 { Some(reader.probe().ok_or_else(short)?) } else { None };
            let throughput = if flags & 2 != 0 { Some(reader.throughput().ok_or_else(short)?) } else { None };
            if probe.as_ref().is_some_and(|p| p.empty) {
                let count = f.schedule.empty.entry(job.k).or_insert(0);
                *count += 1;
                if *count == table.paths.len() {
                    f.schedule.limit = Some(f.schedule.limit.map_or(job.k, |l| l.min(job.k)));
                }
            }
            table.insert(job.k, i, probe, throughput, job.state);
            // A path the tracer could not trace is traced here, so the pack reports its error.
            if job.state == table.state() {
                table.trace_now(job.k, i)?;
            }
        }
        Ok(at == 0 && job.state == table.state() && f.schedule.wanted.contains(&job.k))
    }

    // The number of jobs handed out for the field table of the last pack that have not come back.
    pub fn probe_jobs(&self) -> usize {
        self.fields.first().map_or(0, |f| f.schedule.inflight.len())
    }
}

impl Schedule {
    // Forgets the chunks known complete, when the throughput state they were complete for is no longer the table's.
    pub(crate) fn keep_state(&mut self, state: u64) {
        self.done.retain(|t| t.0 == state);
    }
}

// Traces the jobs of one rig: the lens, paths, and probe context of its field table, as the packer derives them (crate::pack::field_setup).
pub struct ProbeTracer {
    lens: Lens,
    paths: Vec<Option<GhostPath>>,
    ctx: FieldContext,
}

impl ProbeTracer {
    pub fn for_rig(rig: &Rig) -> Result<ProbeTracer, Error> {
        let (paths, ctx) = crate::pack::field_setup(rig)?;
        Ok(ProbeTracer { lens: rig.lens.clone(), paths, ctx })
    }

    // The bytes PackCache::insert_probes takes for paths `from` to `to` - 1 of bucket `k`: per path a flag byte (1 a geometry probe follows, 2 a throughput follows) and the two.
    // `input` is PackCache::probe_job_input of the job: with it only the throughput of the probes it carries is traced.
    // A path whose trace fails is written without a probe, and the pack's own trace of it reports the error.
    pub fn trace(&self, k: i64, from: usize, to: usize, input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
        let tan = (k as f64 * FIELD_STEP_DEG * std::f64::consts::PI / 180.0).tan();
        let mut reader = input.map(Reader::new);
        let mut out = Vec::new();
        let short = || Error::new("probe job: the bytes end early");
        for i in from..to.min(self.paths.len()) {
            let path = self.paths[i].as_ref();
            match reader.as_mut() {
                Some(r) => {
                    let held = if r.u8().ok_or_else(short)? != 0 { Some(r.probe().ok_or_else(short)?) } else { None };
                    match held.and_then(|p| probe_throughput(&self.lens, path, &self.ctx, &p).ok()) {
                        Some(t) => {
                            out.push(2);
                            write_throughput(&mut out, &t);
                        }
                        None => out.push(0),
                    }
                }
                None => match probe_field_geometry(&self.lens, path, &self.ctx, tan) {
                    Ok(probe) => {
                        let throughput = probe_throughput(&self.lens, path, &self.ctx, &probe).ok();
                        out.push(1 | if throughput.is_some() { 2 } else { 0 });
                        write_probe(&mut out, &probe);
                        if let Some(t) = throughput {
                            write_throughput(&mut out, &t);
                        }
                    }
                    Err(_) => out.push(0),
                },
            }
        }
        Ok(out)
    }
}
