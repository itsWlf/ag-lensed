// Field dependent grid placement of each (emitter, path) mesh, on the field table of lensed-core::cutoff.
// The placer fits one rectangle per path per probed field angle, aligned with the field azimuth; between two probed angles it blends the unions of the fits around them, so it covers the region and is continuous across a probed angle.
// Its center lies on the radial axis because the region is symmetric about the meridional plane.

use std::rc::Rc;

use lensed_core::cutoff::{field_of_direction, field_reach, field_window, FieldContext, FieldFit, FieldOfDirection, FieldReach, FieldTable, ReachOptions};
use lensed_core::{GhostPath, Lens};

use crate::Error;

// A mesh's grid rectangle on the entrance plane: the grid point of grid coordinates (gu, gv) in [-1, 1] is center + axis * half_r * gu + [-axis[1], axis[0]] * half_t * gv.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub center: [f64; 2],
    pub axis: [f64; 2],
    pub half_r: f64,
    pub half_t: f64,
}

// The grid placer of a lens and its paths (None for the direct path), with its field table.
pub struct GridPlacer {
    pub table: FieldTable,
}

impl GridPlacer {
    // `ctx` holds the entrance pupil z, the start plane z, the sensor z, and the wavelength, as for the probes.
    pub fn new(lens: Lens, paths: Vec<Option<GhostPath>>, ctx: FieldContext) -> GridPlacer {
        GridPlacer { table: FieldTable::new(lens, paths, ctx) }
    }

    // The rectangle of path `path_index` for an emitter of unit direction `dir`, or None when the path is vignetted at that field.
    pub fn place(&mut self, path_index: usize, dir: &[f64; 3], iris_radius: f64) -> Result<Option<Placement>, Error> {
        let Some(f) = field_of_direction(dir) else { return Ok(None) };
        if f.k > self.table.last_bucket {
            return Ok(None);
        }
        let window = field_window(&mut self.table, &f, path_index, iris_radius)?;
        Ok(place_from(&f, &window))
    }

    // fieldReach of core/cutoff.js on the placer's table, so the skip test and the placement read the same probes.
    pub fn reach(&mut self, dir: &[f64; 3], options: &ReachOptions) -> Result<FieldReach, Error> {
        Ok(field_reach(&mut self.table, dir, options)?)
    }
}

// The rectangle of a path for an emitter at field `f` from the fits of its field window (cutoff::field_window), or None when every one is vignetted.
pub fn place_from(f: &FieldOfDirection, window: &[Option<Rc<FieldFit>>; 4]) -> Option<Placement> {
    let [below, a, b, above] = window;
    if below.is_none() && a.is_none() && b.is_none() && above.is_none() {
        return None;
    }
    // The union below (k - 1, k, k + 1) and above (k, k + 1, k + 2), blended by the position between k and k + 1; a path seen only on one side takes that side's union.
    let mut lo = union_of(&[below, a, b]);
    let mut hi = union_of(&[a, b, above]);
    if !(lo[1] >= lo[0]) {
        lo = hi;
    }
    if !(hi[1] >= hi[0]) {
        hi = lo;
    }
    let r_lo = lo[0] + (hi[0] - lo[0]) * f.w;
    let r_hi = lo[1] + (hi[1] - lo[1]) * f.w;
    let t_hi = lo[2] + (hi[2] - lo[2]) * f.w;
    let mid = 0.5 * (r_lo + r_hi);
    Some(Placement { center: [f.axis[0] * mid, f.axis[1] * mid], axis: f.axis, half_r: 0.5 * (r_hi - r_lo), half_t: t_hi })
}

// The bounds [r_lo, r_hi, t_hi] of the union of the fits that exist in a list.
fn union_of(fits: &[&Option<Rc<FieldFit>>]) -> [f64; 3] {
    let mut out = [f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for x in fits.iter().filter_map(|x| x.as_ref()) {
        out[0] = out[0].min(x.r_lo);
        out[1] = out[1].max(x.r_hi);
        out[2] = out[2].max(x.t_hi);
    }
    out
}
