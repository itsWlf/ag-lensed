// Edge scatter stage tables: the splats and parameters of kernels/edgescatter.wgsl (core/edgescatter.js, lensed_core::edgescatter).

use lensed_core::edgescatter::{edge_scatter_active, edge_scatter_settings, edge_scatter_splats, splat_mass, Accounting, Splat, SPLAT_CUT_SIGMA};
use lensed_core::rig::Iris;
use lensed_core::{Emitter, Lens, WorkingSpace};

use crate::bytes::{f32_bytes, padded16};
use crate::incremental::Recent;
use crate::scene::{self, Blob};
use crate::stages::StageContext;
use crate::Error;

// Bytes of one Splat in kernels/edgescatter.wgsl.
pub const SPLAT_BYTES: usize = 32;

// The edge scatter section of the packed scene for an export frame, with pre-scale 1.
// The splat colors carry edgeScatter.gain, the gain of the edgeScatter layer.
// None when no rim or wall of the rig has a finish, or no splat lands in the frame (the browser then draws nothing, and the dump has no section).
pub fn pack(ctx: &StageContext) -> Result<Option<scene::EdgeScatter>, Error> {
    pack_cached(ctx, &mut SplatCache::default())
}

// Splat sets kept, for a draft and a full quality pack.
const SPLAT_SETS: usize = 2;

// Everything edge_scatter_splats reads: the lens, the iris, the sensor size, resolution, and plane, the wavelengths, the color space, the edgeScatter section without its gain, the emitters, and the pattern layer size the footprints are sized for.
#[derive(Clone, Debug, PartialEq)]
pub struct SplatKey {
    lens: Lens,
    iris: Iris,
    sensor: [f64; 3],
    resolution: [u32; 2],
    wavelengths: u32,
    colorspace: WorkingSpace,
    settings: Option<serde_json::Value>,
    emitters: Vec<Emitter>,
    layer: [u32; 2],
}

// The splats of the last packs with their accounting, by SplatKey.
pub type SplatCache = Recent<SplatKey, (Vec<Splat>, Accounting)>;

fn splat_key(ctx: &StageContext) -> SplatKey {
    let rig = ctx.rig;
    let mut settings = rig.extra.get("edgeScatter").cloned();
    if let Some(serde_json::Value::Object(m)) = settings.as_mut() {
        m.remove("gain");
    }
    SplatKey {
        lens: rig.lens.clone(),
        iris: rig.iris.clone(),
        sensor: [rig.sensor.width, rig.sensor.height, rig.sensor.z.mm()],
        resolution: [rig.sensor.cols, rig.sensor.rows],
        wavelengths: rig.render.wavelengths,
        colorspace: rig.working_space(),
        settings,
        emitters: ctx.emitters.to_vec(),
        layer: ctx.pattern_size,
    }
}

// As pack, taking the splats from `cache` when their inputs match a kept set.
pub fn pack_cached(ctx: &StageContext, cache: &mut SplatCache) -> Result<Option<scene::EdgeScatter>, Error> {
    let rig = ctx.rig;
    if !edge_scatter_active(rig) {
        return Ok(None);
    }
    // The footprints are sized for the pattern layer the splats are drawn into.
    let (splats, acc) = cache.entry_of(splat_key(ctx), SPLAT_SETS, || {
        edge_scatter_splats(rig, ctx.emitters, None, Some(ctx.pattern_size)).map_err(|e| Error::new(e.to_string()))
    })?;
    let acc = *acc;
    if splats.is_empty() {
        return Ok(None);
    }
    let gain = edge_scatter_settings(rig).gain;
    let stride = SPLAT_BYTES / 4;
    let mut data = vec![0.0f32; splats.len().max(1) * stride];
    for (k, s) in splats.iter().enumerate() {
        let o = k * stride;
        data[o] = s.x as f32;
        data[o + 1] = s.y as f32;
        data[o + 2] = s.sigma as f32;
        data[o + 4] = (s.rgb[0] * gain) as f32;
        data[o + 5] = (s.rgb[1] * gain) as f32;
        data[o + 6] = (s.rgb[2] * gain) as f32;
    }
    let params = [rig.sensor.width, rig.sensor.height, splat_mass(), SPLAT_CUT_SIGMA];
    let params: Vec<f32> = params.iter().map(|&v| v as f32).collect();
    let accounting = scene::EdgeScatterAccounting {
        ledger: acc.ledger,
        redistributed: acc.redistributed,
        sampled: acc.sampled,
        landed: acc.landed,
        in_frame: acc.in_frame,
        points: acc.points as u32,
        samples: acc.samples as u32,
    };
    Ok(Some(scene::EdgeScatter {
        params: Blob(f32_bytes(&params)),
        splats: Blob(padded16(f32_bytes(&data))),
        count: splats.len() as u32,
        accounting: Some(accounting),
    }))
}
