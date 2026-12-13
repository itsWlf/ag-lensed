// Fill of a one layer depth plate (docs/schema/depthoffield.md, Fill): a second layer that holds light behind the plate's foreground edges.
// Blur differences come from the inverse depth: a pixel at inverse depth q (1 / m) has the signed blur offset slope q in plate pixels, so the difference across an edge does not depend on the focus.
// An edge is a pair of 4 neighbors whose blur offsets differ by more than FILL_EDGE_PX; the ring is the pixels on both sides of every edge.
// Each ring pixel is split into a near part (its coverage alpha from projecting its color onto the line between the nearest clean near and far colors, in linear light) at the clean near pixel's depth and a far part at the clean far pixel's depth, which together give the plate's color.
// A ring pixel brighter than both colors goes to the fill whole, and one whose color projects well outside the line takes the side its own depth gives.
// The band is the near side of each edge out to the blur difference between a band pixel and the nearest clean pixel farther than it beyond an edge, its source.
// A band pixel's fill takes its source's color and depth, interpolated with those of the first clean farther pixel on the far side of it when that one lies within its blur difference too, with compact highlights replaced by their surround.
// Each band pixel's fill is then the mean of the band's fill at its depth along its row and its column, over a span that grows with its distance to its source.
// The result is two layers, nearest first: the plate with its ring pixels split, and the fill (the far parts of the ring and the band).

use crate::input::DepthPlateImage;

// The blur offset difference in plate pixels that makes a neighbor pair an edge, and the least blur difference between a fill pixel and the plate pixel in front of it.
pub const FILL_EDGE_PX: f32 = 1.0;
// A ring pixel's clean near color comes from a pixel whose blur offset is at least the local nearest minus this, in plate pixels.
pub const FILL_NEAR_SLACK_PX: f32 = 0.75;
// A ring pixel's clean far color comes from a pixel whose blur offset is at most the local farthest plus this, in plate pixels.
pub const FILL_FAR_SLACK_PX: f32 = 1.75;
// The radius in plate pixels searched for a ring pixel's clean near and far colors.
pub const FILL_SPLIT_REACH_PX: i32 = 6;
// A ring pixel whose clean near or far color lies farther than this, in plate pixels, takes the coverage its own depth gives (1 on the near side, 0 on the far side).
pub const FILL_LONELY_PX: f32 = 3.0;
// A ring pixel with a clean far color and no clean near color takes as its near color the lightest near side ring pixel within this many plate pixels when all are brighter than FILL_SPLIT_BRIGHT times their own far colors, else the darkest.
pub const FILL_THIN_REACH_PX: i32 = 2;
// The share of the ring's median squared color that steers the coverage projection toward the pixel's own side.
pub const FILL_SPLIT_TAU: f64 = 1e-3;
// A ring pixel brighter than this multiple of both its near and far colors goes to the fill whole.
pub const FILL_SPLIT_BRIGHT: f32 = 2.0;
// A ring pixel whose color projects farther than this share of the segment beyond its near or far color (a light beside the edge) takes the coverage its own depth gives.
pub const FILL_SPLIT_OUTSIDE: f64 = 0.25;
// A ring pixel's near part with a coverage at or under this is left out, and its whole color goes to the fill.
pub const FILL_MIN_ALPHA: f32 = 1e-3;
// A plate pixel with an alpha under this is not split and holds no fill behind it.
pub const FILL_OPAQUE_ALPHA: f32 = 0.999;
// A compact highlight is brighter than this multiple of the median of the 11 by 11 pixels around it.
pub const FILL_HIGHLIGHT_LOCAL: f32 = 4.0;
// A compact highlight is brighter than this multiple of the plate's median.
pub const FILL_HIGHLIGHT_GLOBAL: f32 = 4.0;
// Half the side of the window of a highlight's local median, in plate pixels: 5 gives 11 by 11.
pub const FILL_HIGHLIGHT_WINDOW_PX: i32 = 5;
// The pixels of a highlight's window.
const WINDOW_AREA: usize = ((2 * FILL_HIGHLIGHT_WINDOW_PX + 1) * (2 * FILL_HIGHLIGHT_WINDOW_PX + 1)) as usize;
// A compact highlight has at most this many 4 connected pixels.
pub const FILL_HIGHLIGHT_MAX_AREA: usize = 25;
// The radius in plate pixels searched for the surround of a compact highlight.
pub const FILL_SURROUND_REACH_PX: i32 = 8;

// The half width of the span along a row and a column that a band pixel's fill is averaged over, as a share of its distance to its source.
pub const FILL_SMOOTH: f32 = 0.5;

// The seeds each pixel carries in the search for the nearest seed farther than it: one per surface, nearest first, so a surface sees past this many surfaces in front of it.
pub const FILL_LAYER_SLOTS: usize = 3;

const NONE: u32 = u32::MAX;

// The values of f over 0..n in order, worked out on the available threads.
fn par_map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |t| t.get()).min(n.max(1));
    if threads <= 1 {
        return (0..n).map(f).collect();
    }
    let per = n.div_ceil(threads);
    let f = &f;
    std::thread::scope(|sc| {
        let parts: Vec<_> = (0..threads).map(|t| sc.spawn(move || (t * per..((t + 1) * per).min(n)).map(f).collect::<Vec<T>>())).collect();
        parts.into_iter().flat_map(|h| h.join().expect("fill thread")).collect()
    })
}

// The offsets within `r` pixels, nearest first, without (0, 0); ties in row then column order.
fn disc_offsets(r: i32) -> Vec<(i32, i32, f32)> {
    let mut v: Vec<(i32, i32, i32)> = vec![];
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = dx * dx + dy * dy;
            if d2 > 0 && d2 <= r * r {
                v.push((d2, dy, dx));
            }
        }
    }
    v.sort();
    v.into_iter().map(|(d2, dy, dx)| (dx, dy, (d2 as f32).sqrt())).collect()
}

// The nearest seed of every pixel among the seeds whose blur offset is under its own by more than FILL_EDGE_PX, by two raster passes of 8 neighbor vector propagation (Danielsson 1980, Computer Graphics and Image Processing 14, 227); NONE where no such seed reaches.
// Each pixel holds FILL_LAYER_SLOTS seeds: the nearest one farther than itself (else the nearest one), then in each next slot the nearest one farther than the seed of the slot before.
// So a pixel carries the seeds of the surfaces behind the surface it uses to the pixels in front of those, and a seed offers itself to its neighbors whatever it holds.
fn nearest_farther_seed(w: usize, h: usize, seed: &[bool], d: &[f32]) -> Vec<u32> {
    const K: usize = FILL_LAYER_SLOTS;
    let mut best: Vec<[u32; K]> = (0..w * h)
        .map(|i| {
            let mut b = [NONE; K];
            if seed[i] {
                b[0] = i as u32;
            }
            b
        })
        .collect();
    // Each pixel's column and row.
    let xy: Vec<(i32, i32)> = (0..w * h).map(|i| ((i % w) as i32, (i / w) as i32)).collect();
    let d2 = |i: usize, s: u32| -> i64 {
        let (x, y) = xy[i];
        let (sx, sy) = xy[s as usize];
        let (dx, dy) = ((x - sx) as i64, (y - sy) as i64);
        dx * dx + dy * dy
    };
    let relax = |best: &mut Vec<[u32; K]>, i: usize, j: usize| {
        let offered = best[j];
        if (offered[0] == NONE || offered == best[i]) && !seed[j] {
            return;
        }
        let mut cands = [NONE; 2 * K + 1];
        cands[..K].copy_from_slice(&best[i]);
        cands[K..2 * K].copy_from_slice(&offered);
        cands[2 * K] = if seed[j] { j as u32 } else { NONE };
        let mut slots = [NONE; K];
        // The first slot prefers a seed farther than the pixel, then the nearer seed.
        let mut best_key = (false, 0i64);
        for &c in cands.iter().filter(|&&c| c != NONE) {
            let key = (d[c as usize] >= d[i] - FILL_EDGE_PX, d2(i, c));
            if slots[0] == NONE || key < best_key {
                slots[0] = c;
                best_key = key;
            }
        }
        for k in 1..K {
            if slots[k - 1] == NONE {
                break;
            }
            let limit = d[slots[k - 1] as usize] - FILL_EDGE_PX;
            let mut best_d2 = 0i64;
            for &c in cands.iter().filter(|&&c| c != NONE && d[c as usize] < limit) {
                let r2 = d2(i, c);
                if slots[k] == NONE || r2 < best_d2 {
                    slots[k] = c;
                    best_d2 = r2;
                }
            }
        }
        best[i] = slots;
    };
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x > 0 {
                relax(&mut best, i, i - 1);
            }
            if y > 0 {
                relax(&mut best, i, i - w);
                if x > 0 {
                    relax(&mut best, i, i - w - 1);
                }
                if x + 1 < w {
                    relax(&mut best, i, i - w + 1);
                }
            }
        }
        for x in (0..w.saturating_sub(1)).rev() {
            relax(&mut best, y * w + x, y * w + x + 1);
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            if x + 1 < w {
                relax(&mut best, i, i + 1);
            }
            if y + 1 < h {
                relax(&mut best, i, i + w);
                if x + 1 < w {
                    relax(&mut best, i, i + w + 1);
                }
                if x > 0 {
                    relax(&mut best, i, i + w - 1);
                }
            }
        }
        for x in 1..w {
            relax(&mut best, y * w + x, y * w + x - 1);
        }
    }
    best.iter().enumerate().map(|(i, b)| if b[0] != NONE && d[b[0] as usize] < d[i] - FILL_EDGE_PX { b[0] } else { NONE }).collect()
}

// What the fill made of a plate: the layers, the pixel counts of the ring, the band, and the band pixels with an opposite source, and the number of far pixels whose compact highlight was replaced.
#[derive(Clone, Debug)]
pub struct DepthFill {
    pub plate: DepthPlateImage,
    pub ring: usize,
    pub band: usize,
    pub two_sided: usize,
    pub highlights: usize,
}

// The plate with its fill layer: two layers, nearest first, for a one layer plate with edges; the plate unchanged when it has more than one layer, no edges, or a slope that is not positive.
// `slope_px` is the thin lens blur radius in plate pixels per unit of inverse depth (1 / m), dof_fill_slope of crate::stages::depth_of_field.
pub fn depth_fill(p: &DepthPlateImage, slope_px: f64) -> DepthPlateImage {
    depth_fill_with_counts(p, slope_px).plate
}

// depth_fill with the pixel counts of its ring, band, and compact highlights.
pub fn depth_fill_with_counts(p: &DepthPlateImage, slope_px: f64) -> DepthFill {
    let unchanged = || DepthFill { plate: p.clone(), ring: 0, band: 0, two_sided: 0, highlights: 0 };
    let (w, h) = (p.width as usize, p.height as usize);
    let n = w * h;
    if p.layers != 1 || slope_px.is_nan() || slope_px <= 0.0 || n == 0 || p.rgba.len() != 4 * n || p.depth_mm.len() != n {
        return unchanged();
    }
    let rgb = |i: usize| [p.rgba[4 * i], p.rgba[4 * i + 1], p.rgba[4 * i + 2]];
    let alpha = |i: usize| p.rgba[4 * i + 3];
    let valid: Vec<bool> = (0..n).map(|i| p.rgba[4 * i..4 * i + 4].iter().any(|&v| v > 0.0)).collect();
    let q: Vec<f32> = p.depth_mm.iter().map(|&z| if z.is_finite() && z > 0.0 { 1000.0 / z } else { 0.0 }).collect();
    let d: Vec<f32> = q.iter().map(|&v| (v as f64 * slope_px) as f32).collect();

    // Edges: a 4 neighbor pair of pixels with light or coverage whose blur offsets differ by more than FILL_EDGE_PX.
    let mut near_edge = vec![false; n];
    let mut far_edge = vec![false; n];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !valid[i] {
                continue;
            }
            for j in [if x + 1 < w { Some(i + 1) } else { None }, if y + 1 < h { Some(i + w) } else { None }].into_iter().flatten() {
                if !valid[j] {
                    continue;
                }
                let diff = d[i] - d[j];
                if diff > FILL_EDGE_PX {
                    near_edge[i] = true;
                    far_edge[j] = true;
                } else if diff < -FILL_EDGE_PX {
                    near_edge[j] = true;
                    far_edge[i] = true;
                }
            }
        }
    }
    let ring: Vec<bool> = (0..n).map(|i| near_edge[i] || far_edge[i]).collect();
    let ring_px: Vec<usize> = (0..n).filter(|&i| ring[i]).collect();
    if ring_px.is_empty() {
        return unchanged();
    }
    let clean = |j: usize| valid[j] && !ring[j];
    let at = |x: usize, y: usize, dx: i32, dy: i32| -> Option<usize> {
        let (xx, yy) = (x as i64 + dx as i64, y as i64 + dy as i64);
        (xx >= 0 && yy >= 0 && xx < w as i64 && yy < h as i64).then(|| yy as usize * w + xx as usize)
    };

    // The local nearest and farthest blur offsets of each ring pixel (its 3 by 3 pixels with light or coverage) and its own side.
    let mut dn = vec![0.0f32; n];
    let mut df = vec![0.0f32; n];
    let mut qn = vec![0.0f32; n];
    let mut prior = vec![false; n];
    for &i in &ring_px {
        let (x, y) = (i % w, i / w);
        let (mut hi, mut lo, mut qhi) = (d[i], d[i], q[i]);
        for dy in -1..=1 {
            for dx in -1..=1 {
                if let Some(j) = at(x, y, dx, dy).filter(|&j| valid[j]) {
                    if d[j] > hi {
                        hi = d[j];
                        qhi = q[j];
                    }
                    lo = lo.min(d[j]);
                }
            }
        }
        dn[i] = hi;
        df[i] = lo;
        qn[i] = qhi;
        prior[i] = d[i] >= 0.5 * (hi + lo);
    }

    // The nearest clean near and far pixels of each ring pixel.
    let offs = disc_offsets(FILL_SPLIT_REACH_PX);
    struct Split {
        i: usize,
        near: Option<(usize, f32)>,
        far: Option<(usize, f32)>,
        near_color: [f32; 3],
    }
    let mut splits: Vec<Split> = ring_px
        .iter()
        .map(|&i| {
            let (x, y) = (i % w, i / w);
            let find = |ok: &dyn Fn(usize) -> bool| offs.iter().find_map(|&(dx, dy, r)| at(x, y, dx, dy).filter(|&j| clean(j) && ok(j)).map(|j| (j, r)));
            let near = find(&|j| d[j] >= dn[i] - FILL_NEAR_SLACK_PX);
            let far = find(&|j| d[j] <= df[i] + FILL_FAR_SLACK_PX);
            let near_color = near.map_or(rgb(i), |(j, _)| rgb(j));
            Split { i, near, far, near_color }
        })
        .collect();

    // A ring pixel with a clean far color and no clean near color within FILL_LONELY_PX (a thin structure) takes as its near color the lightest near side ring pixel within FILL_THIN_REACH_PX when all of them are brighter than FILL_SPLIT_BRIGHT times their own far colors, else the darkest.
    let lum3 = |c: [f32; 3]| (c[0] + c[1] + c[2]) / 3.0;
    // The luminance of each ring pixel's clean far color, NaN without one.
    let mut far_lum = vec![f32::NAN; n];
    for s in &splits {
        if let Some((j, _)) = s.far {
            far_lum[s.i] = lum3(rgb(j));
        }
    }
    let mut thin = vec![false; splits.len()];
    for (k, s) in splits.iter_mut().enumerate() {
        let lonely_near = s.near.is_none_or(|(_, r)| r > FILL_LONELY_PX);
        let has_far = s.far.is_some_and(|(_, r)| r <= FILL_LONELY_PX);
        if !(lonely_near && has_far) {
            continue;
        }
        let (x, y) = (s.i % w, s.i / w);
        // The near side ring pixels in reach: their luminance, and its departure from that of their own far color (NaN without one).
        let mut cands: Vec<(f32, f32, usize)> = vec![];
        for dy in -FILL_THIN_REACH_PX..=FILL_THIN_REACH_PX {
            for dx in -FILL_THIN_REACH_PX..=FILL_THIN_REACH_PX {
                if let Some(j) = at(x, y, dx, dy).filter(|&j| ring[j] && prior[j]) {
                    let l = lum3(rgb(j));
                    cands.push((l, l - far_lum[j], j));
                }
            }
        }
        // The structure is lighter than what lies behind it when every one of those with a far color is brighter than FILL_SPLIT_BRIGHT times it, else darker, and its most covered pixel is the lightest or the darkest.
        let lighter = cands.iter().any(|c| c.1.is_finite()) && cands.iter().all(|c| !(c.0 <= FILL_SPLIT_BRIGHT * (c.0 - c.1)));
        let mut most: Option<(f32, usize)> = None;
        for &(l, _, j) in &cands {
            if most.is_none_or(|(b, _)| if lighter { l > b } else { l < b }) {
                most = Some((l, j));
            }
        }
        if let Some((_, j)) = most {
            s.near_color = rgb(j);
            thin[k] = true;
        }
    }

    // Compact highlights among the far colors of the ring and the sources of the band: a 4 connected group of at most FILL_HIGHLIGHT_MAX_AREA pixels over FILL_HIGHLIGHT_LOCAL times its local median and FILL_HIGHLIGHT_GLOBAL times the plate's median, replaced by the nearest pixel of its surround that is not nearer than it.
    let lum = |i: usize| {
        let c = rgb(i);
        (c[0] + c[1] + c[2]) / 3.0
    };
    let mut lums: Vec<f32> = (0..n).filter(|&i| valid[i]).map(lum).collect();
    let global = if lums.is_empty() {
        0.0
    } else {
        let m = lums.len() / 2;
        *lums.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1
    };
    let bright_of = |j: usize| -> bool {
        if !valid[j] || lum(j) <= FILL_HIGHLIGHT_GLOBAL * global {
            return false;
        }
        let (x, y) = (j % w, j / w);
        let mut win = [0.0f32; WINDOW_AREA];
        let mut count = 0;
        for dy in -FILL_HIGHLIGHT_WINDOW_PX..=FILL_HIGHLIGHT_WINDOW_PX {
            for dx in -FILL_HIGHLIGHT_WINDOW_PX..=FILL_HIGHLIGHT_WINDOW_PX {
                if let Some(k) = at(x, y, dx, dy).filter(|&k| valid[k]) {
                    win[count] = lum(k);
                    count += 1;
                }
            }
        }
        let m = count / 2;
        let local = *win[..count].select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1;
        lum(j) > FILL_HIGHLIGHT_LOCAL * local
    };
    // Whether each pixel is bright, worked out once: 0 not yet, 1 no, 2 yes.
    let mut bright = vec![0u8; n];
    let mut is_bright = |j: usize| -> bool {
        if bright[j] == 0 {
            bright[j] = if bright_of(j) { 2 } else { 1 };
        }
        bright[j] == 2
    };
    let surround_offs = disc_offsets(FILL_SURROUND_REACH_PX);
    // The color a far pixel sends behind the near side: its own, or its highlight's surround.
    let mut replaced: Vec<Option<[f32; 3]>> = vec![None; n];
    let mut highlight_px = 0usize;
    let mut color_of = |s: usize| -> [f32; 3] {
        if let Some(c) = replaced[s] {
            return c;
        }
        if !is_bright(s) {
            replaced[s] = Some(rgb(s));
            return rgb(s);
        }
        // The 4 connected group of bright pixels around the source, stopped once it grows past FILL_HIGHLIGHT_MAX_AREA.
        let mut group = vec![s];
        let mut k = 0;
        while k < group.len() && group.len() <= FILL_HIGHLIGHT_MAX_AREA {
            let (x, y) = (group[k] % w, group[k] / w);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if let Some(j) = at(x, y, dx, dy) {
                    if !group.contains(&j) && is_bright(j) {
                        group.push(j);
                    }
                }
            }
            k += 1;
        }
        let color = if group.len() > FILL_HIGHLIGHT_MAX_AREA {
            rgb(s)
        } else {
            highlight_px += 1;
            let near_group = |j: usize| group.iter().any(|&g| ((g % w) as i64 - (j % w) as i64).abs() <= 1 && ((g / w) as i64 - (j / w) as i64).abs() <= 1);
            let (x, y) = (s % w, s / w);
            surround_offs
                .iter()
                .find_map(|&(dx, dy, _)| at(x, y, dx, dy).filter(|&j| clean(j) && d[j] <= d[s] + FILL_EDGE_PX && !near_group(j)).map(rgb))
                .unwrap_or(rgb(s))
        };
        replaced[s] = Some(color);
        color
    };
    // The far color of each ring pixel without a compact highlight, so a light beside an edge is not copied behind it.
    let far_colors: Vec<[f32; 3]> = splits.iter().map(|s| s.far.map_or(rgb(s.i), |(j, _)| color_of(j))).collect();
    // The regularization of the coverage projection: FILL_SPLIT_TAU of the ring's median squared near and far color.
    let sq = |c: [f32; 3]| c.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>();
    let mut energy: Vec<f64> = splits.iter().zip(&far_colors).map(|(s, &f)| sq(s.near_color) + sq(f)).collect();
    let mid = energy.len() / 2;
    let tau = FILL_SPLIT_TAU * *energy.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1 + 1e-12;

    let mut l1 = p.rgba.clone();
    let mut l1_depth = p.depth_mm.clone();
    let mut fill = vec![0.0f32; 4 * n];
    let mut fill_depth = vec![0.0f32; n];
    let depth_of = |qv: f32| if qv > 0.0 { 1000.0 / qv } else { f32::INFINITY };
    let mut ring_count = 0usize;
    for (k, s) in splits.iter().enumerate() {
        let i = s.i;
        // A ring pixel without a clean far pixel meaningfully farther than its near depth, or one that is not opaque, keeps its plate value.
        let Some((fj, fr)) = s.far.filter(|&(j, _)| dn[i] - d[j] > FILL_EDGE_PX) else { continue };
        if alpha(i) < FILL_OPAQUE_ALPHA {
            continue;
        }
        let pc = rgb(i);
        let nc = s.near_color;
        let fh = far_colors[k];
        let lum3 = |c: [f32; 3]| (c[0] + c[1] + c[2]) / 3.0;
        // A pixel brighter than FILL_SPLIT_BRIGHT times both its near and far colors holds light neither explains, a light behind the edge, and goes to the fill whole.
        let unexplained = lum3(pc) > FILL_SPLIT_BRIGHT * lum3(nc).max(lum3(fh));
        let lonely = !thin[k] && (s.near.is_none_or(|(_, r)| r > FILL_LONELY_PX) || fr > FILL_LONELY_PX);
        let side = if prior[i] { 1.0 } else { 0.0 };
        let a = if unexplained {
            0.0
        } else if lonely {
            side
        } else {
            let (mut uv, mut vv) = (0.0f64, 0.0f64);
            for c in 0..3 {
                let v = nc[c].max(0.0) as f64 - fh[c].max(0.0) as f64;
                let u = pc[c].max(0.0) as f64 - fh[c].max(0.0) as f64;
                uv += u * v;
                vv += v * v;
            }
            let t = (uv + tau * side) / (vv + tau);
            if (-FILL_SPLIT_OUTSIDE..=1.0 + FILL_SPLIT_OUTSIDE).contains(&t) {
                t.clamp(0.0, 1.0)
            } else {
                side
            }
        } as f32;
        let mut near = [0.0f32; 3];
        let mut far = [0.0f32; 3];
        for c in 0..3 {
            let r = pc[c] - a * nc[c] - (1.0 - a) * fh[c];
            if a <= FILL_MIN_ALPHA {
                far[c] = pc[c];
            } else if lonely {
                near[c] = (pc[c] - (1.0 - a) * fh[c]).max(0.0);
                far[c] = fh[c];
            } else if thin[k] {
                // A thin structure's near color is a neighbor's, so the near part takes what the projection leaves out and the far part keeps its clean far color, except what a near part held at 0 cannot take.
                near[c] = (a * nc[c] + r).max(0.0);
                far[c] = if a < 0.999 { ((pc[c] - near[c]) / (1.0 - a)).max(0.0) } else { fh[c] };
            } else {
                near[c] = (a * (nc[c] + r)).max(0.0);
                far[c] = if a < 0.999 { (fh[c] + r).max(0.0) } else { fh[c] };
            }
        }
        if a <= FILL_MIN_ALPHA {
            l1[4 * i..4 * i + 4].copy_from_slice(&[0.0; 4]);
            l1_depth[i] = 0.0;
        } else {
            l1[4 * i..4 * i + 4].copy_from_slice(&[near[0], near[1], near[2], a]);
            // The near part takes the depth of the clean near pixel whose color it takes, or the local nearest depth for a lonely or thin ring pixel.
            let near_q = match s.near {
                Some((j, _)) if !lonely && !thin[k] => q[j],
                _ => qn[i],
            };
            l1_depth[i] = depth_of(near_q);
        }
        fill[4 * i..4 * i + 4].copy_from_slice(&[far[0], far[1], far[2], alpha(fj)]);
        fill_depth[i] = depth_of(q[fj]);
        ring_count += 1;
    }

    // The band: pixels on the near side of an edge whose distance to their nearest far edge pixel farther than them is within the blur difference to their source; each takes as its source the nearest clean pixel beside a far edge pixel, within FILL_EDGE_PX of its blur offset and farther than the band pixel.
    let seed: Vec<bool> = (0..n)
        .map(|i| {
            if !clean(i) {
                return false;
            }
            let (x, y) = (i % w, i / w);
            (-1..=1).any(|dy| (-1..=1).any(|dx| at(x, y, dx, dy).is_some_and(|j| far_edge[j] && (d[i] - d[j]).abs() <= FILL_EDGE_PX)))
        })
        .collect();
    // The two searches run side by side.
    let (edge_of, source_of) = std::thread::scope(|sc| {
        let edges = sc.spawn(|| nearest_farther_seed(w, h, &far_edge, &d));
        let sources = nearest_farther_seed(w, h, &seed, &d);
        (edges.join().expect("fill thread"), sources)
    });
    let dist = |i: usize, j: usize| ((((i % w) as f32 - (j % w) as f32).powi(2)) + (((i / w) as f32 - (j / w) as f32).powi(2))).sqrt();
    let mut band: Vec<(usize, usize)> = vec![];
    for i in 0..n {
        if !clean(i) || alpha(i) < FILL_OPAQUE_ALPHA || edge_of[i] == NONE || source_of[i] == NONE {
            continue;
        }
        let (e, s) = (edge_of[i] as usize, source_of[i] as usize);
        // The band's width is the blur difference between the pixel and its source, not its nearest far edge pixel, whose depth a filtered depth pass puts between the two surfaces.
        let diff = d[i] - d[s];
        if dist(i, e) > diff + 0.5 {
            continue;
        }
        band.push((i, s));
    }

    // The opposite source of a band pixel: the first clean opaque pixel farther than it on the line from its source through it, kept when the pixel lies within the blur difference to it.
    let opposite = |i: usize, s: usize| -> Option<usize> {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let (vx, vy) = (x - (s % w) as f32, y - (s / w) as f32);
        let len = (vx * vx + vy * vy).sqrt();
        let (ux, uy) = (vx / len, vy / len);
        let mut t = 1.0f32;
        while t <= d[i] + 0.5 {
            let (px, py) = ((x + ux * t).round(), (y + uy * t).round());
            if px < 0.0 || py < 0.0 || px >= w as f32 || py >= h as f32 {
                return None;
            }
            let j = py as usize * w + px as usize;
            if clean(j) && alpha(j) >= FILL_OPAQUE_ALPHA && d[j] < d[i] - FILL_EDGE_PX {
                return (dist(i, j) <= d[i] - d[j] + 0.5).then_some(j);
            }
            t += 1.0;
        }
        None
    };
    // Each band pixel takes its source's color and inverse depth, interpolated linearly in distance with those of its opposite source when it has one.
    let opposites = par_map(band.len(), |k| opposite(band[k].0, band[k].1));
    let mut two_sided = 0usize;
    for (&(i, s), &opp) in band.iter().zip(&opposites) {
        let c1 = color_of(s);
        let (c, a, qv) = match opp {
            Some(o) => {
                two_sided += 1;
                let c2 = color_of(o);
                let (r1, r2) = (dist(i, s), dist(i, o));
                let w2 = r1 / (r1 + r2);
                let mix = |u: f32, v: f32| u + w2 * (v - u);
                ([mix(c1[0], c2[0]), mix(c1[1], c2[1]), mix(c1[2], c2[2])], mix(alpha(s), alpha(o)), mix(q[s], q[o]))
            }
            None => (c1, alpha(s), q[s]),
        };
        fill[4 * i..4 * i + 4].copy_from_slice(&[c[0], c[1], c[2], a]);
        fill_depth[i] = depth_of(qv);
    }

    // Each band pixel then takes the mean of the band's fill along its row and its column out to FILL_SMOOTH times its distance to its source, over the band pixels whose fill lies within FILL_EDGE_PX of blur of its own.
    // The mean runs along the row and then along the column, each pass over the band pixels of the line within the half width.
    let mut in_band = vec![false; n];
    let mut radius = vec![0usize; n];
    for &(i, s) in &band {
        in_band[i] = true;
        radius[i] = (FILL_SMOOTH * dist(i, s)).floor() as usize;
    }
    let fq: Vec<f32> = fill_depth.iter().map(|&z| if z.is_finite() && z > 0.0 { 1000.0 / z } else { 0.0 }).collect();
    let fd: Vec<f32> = fq.iter().map(|&v| (v as f64 * slope_px) as f32).collect();
    // A band pixel's fill as color, alpha, and inverse depth.
    let mut v: Vec<[f32; 5]> = (0..n).map(|i| [fill[4 * i], fill[4 * i + 1], fill[4 * i + 2], fill[4 * i + 3], fq[i]]).collect();
    for (step, lines, len) in [(1usize, h, w), (w, w, h)] {
        let src = &v;
        // The means of one line's band pixels, by pixel; the lines run on the available threads.
        let line_means = |line: usize| -> Vec<(usize, [f32; 5])> {
            let mut out = vec![];
            let base = if step == 1 { line * w } else { line };
            let at_t = |t: usize| base + t * step;
            if !(0..len).any(|t| in_band[at_t(t)] && radius[at_t(t)] > 0) {
                return out;
            }
            // Prefix sums of the line's band fill and count, and sparse tables of the least and greatest blur offset of its band pixels.
            let mut prefix = vec![[0.0f64; 6]; len + 1];
            for t in 0..len {
                let j = at_t(t);
                prefix[t + 1] = prefix[t];
                if in_band[j] {
                    for c in 0..5 {
                        prefix[t + 1][c] += src[j][c] as f64;
                    }
                    prefix[t + 1][5] += 1.0;
                }
            }
            let mut lo_t: Vec<Vec<f32>> = vec![(0..len).map(|t| if in_band[at_t(t)] { fd[at_t(t)] } else { f32::INFINITY }).collect()];
            let mut hi_t: Vec<Vec<f32>> = vec![(0..len).map(|t| if in_band[at_t(t)] { fd[at_t(t)] } else { f32::NEG_INFINITY }).collect()];
            let mut span = 1;
            while 2 * span <= len {
                let (pl, ph) = (lo_t.last().unwrap(), hi_t.last().unwrap());
                let nl: Vec<f32> = (0..len + 1 - 2 * span).map(|t| pl[t].min(pl[t + span])).collect();
                let nh: Vec<f32> = (0..len + 1 - 2 * span).map(|t| ph[t].max(ph[t + span])).collect();
                lo_t.push(nl);
                hi_t.push(nh);
                span *= 2;
            }
            for t in 0..len {
                let i = at_t(t);
                let r = radius[i];
                if !in_band[i] || r == 0 {
                    continue;
                }
                let (lo, hi) = (t.saturating_sub(r), (t + r).min(len - 1));
                let k = (usize::BITS - 1 - (hi - lo + 1).leading_zeros()) as usize;
                let mn = lo_t[k][lo].min(lo_t[k][hi + 1 - (1 << k)]);
                let mx = hi_t[k][lo].max(hi_t[k][hi + 1 - (1 << k)]);
                let (mut sum, mut count) = ([0.0f64; 5], 0.0f64);
                if mn >= fd[i] - FILL_EDGE_PX && mx <= fd[i] + FILL_EDGE_PX {
                    for c in 0..5 {
                        sum[c] = prefix[hi + 1][c] - prefix[lo][c];
                    }
                    count = prefix[hi + 1][5] - prefix[lo][5];
                } else {
                    for u in lo..=hi {
                        let j = at_t(u);
                        if in_band[j] && (fd[j] - fd[i]).abs() <= FILL_EDGE_PX {
                            for c in 0..5 {
                                sum[c] += src[j][c] as f64;
                            }
                            count += 1.0;
                        }
                    }
                }
                out.push((i, sum.map(|x| (x / count) as f32)));
            }
            out
        };
        let means = par_map(lines, line_means);
        for (i, m) in means.into_iter().flatten() {
            v[i] = m;
        }
    }
    for &(i, _) in &band {
        fill[4 * i..4 * i + 4].copy_from_slice(&v[i][..4]);
        fill_depth[i] = depth_of(v[i][4]);
    }

    let mut rgba = l1;
    rgba.extend_from_slice(&fill);
    let mut depth_mm = l1_depth;
    depth_mm.extend_from_slice(&fill_depth);
    DepthFill {
        plate: DepthPlateImage { width: p.width, height: p.height, layers: 2, rgba, depth_mm },
        ring: ring_count,
        band: band.len(),
        two_sided,
        highlights: highlight_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A plate of `w` by `h` pixels: a far wall of stripes at `far_mm` with an opaque square of color `fg` at `near_mm` over columns [x0, x1) and rows [y0, y1).
    fn square(w: u32, h: u32, (x0, x1, y0, y1): (u32, u32, u32, u32), fg: [f32; 3], near_mm: f32, far_mm: f32) -> DepthPlateImage {
        let n = (w * h) as usize;
        let mut rgba = vec![0.0f32; 4 * n];
        let mut depth_mm = vec![0.0f32; n];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let inside = (x0..x1).contains(&x) && (y0..y1).contains(&y);
                let c = if inside {
                    fg
                } else if (x / 3) % 2 == 0 {
                    [0.2, 0.3, 0.4]
                } else {
                    [0.6, 0.5, 0.4]
                };
                rgba[4 * i..4 * i + 4].copy_from_slice(&[c[0], c[1], c[2], 1.0]);
                depth_mm[i] = if inside { near_mm } else { far_mm };
            }
        }
        DepthPlateImage { width: w, height: h, layers: 1, rgba, depth_mm }
    }

    #[test]
    fn a_plate_of_more_than_one_layer_or_without_edges_is_unchanged() {
        let mut p = square(20, 10, (5, 10, 2, 8), [1.0, 0.0, 0.0], 1000.0, 10000.0);
        p.layers = 2;
        p.rgba.extend(p.rgba.clone());
        p.depth_mm.extend(p.depth_mm.clone());
        assert_eq!(depth_fill(&p, 10.0), p);
        let flat = square(20, 10, (5, 10, 2, 8), [1.0, 0.0, 0.0], 5000.0, 5000.0);
        assert_eq!(depth_fill(&flat, 10.0), flat);
        let p1 = square(20, 10, (5, 10, 2, 8), [1.0, 0.0, 0.0], 1000.0, 10000.0);
        assert_eq!(depth_fill(&p1, 0.0), p1);
    }

    #[test]
    fn the_fill_lies_behind_the_near_side_out_to_the_blur_difference() {
        let (w, h) = (80u32, 40u32);
        // 1 m and 10 m with a slope of 10 plate pixels per 1 / m give a blur difference of 9 pixels.
        let p = square(w, h, (30, 60, 5, 35), [0.05, 0.05, 0.05], 1000.0, 10000.0);
        let out = depth_fill_with_counts(&p, 10.0);
        let f = &out.plate;
        assert_eq!(f.layers, 2);
        let n = (w * h) as usize;
        let row = 20usize;
        let filled: Vec<usize> = (0..w as usize).filter(|&x| f.rgba[4 * (n + row * w as usize + x) + 3] > 0.0).collect();
        // The ring is columns 29, 30 and 59, 60; the band runs 9 pixels from the far edge pixel into the square on each side.
        assert_eq!(filled, (29..39).chain(51..61).collect::<Vec<_>>());
        for &x in &filled {
            let i = n + row * w as usize + x;
            assert!(f.depth_mm[i] > 9000.0, "the fill at column {x} lies at the far depth, got {}", f.depth_mm[i]);
        }
        assert!(out.band > 0 && out.ring > 0);
    }

    #[test]
    fn the_layers_seen_straight_on_give_the_plate() {
        // An antialiased edge: the column between the square and the wall mixes their colors and carries the near depth.
        let (w, h) = (60u32, 30u32);
        let mut p = square(w, h, (21, 40, 5, 25), [0.9, 0.1, 0.05], 1500.0, 20000.0);
        for y in 5..25usize {
            let i = y * w as usize + 20;
            let wall = [p.rgba[4 * (i - 1)], p.rgba[4 * (i - 1) + 1], p.rgba[4 * (i - 1) + 2]];
            for c in 0..3 {
                p.rgba[4 * i + c] = 0.4 * [0.9, 0.1, 0.05][c] + 0.6 * wall[c];
            }
            p.depth_mm[i] = 1500.0;
        }
        let f = depth_fill(&p, 20.0);
        let n = (w * h) as usize;
        let mut worst = 0.0f32;
        for i in 0..n {
            let a = f.rgba[4 * i + 3];
            for c in 0..3 {
                let seen = f.rgba[4 * i + c] + (1.0 - a) * f.rgba[4 * (n + i) + c];
                worst = worst.max((seen - p.rgba[4 * i + c]).abs());
            }
        }
        assert!(worst < 1e-4, "front over fill differs from the plate by {worst}");
        // The mixed column is split near its true coverage of 0.4.
        let a = f.rgba[4 * (15 * w as usize + 20) + 3];
        assert!((a - 0.4).abs() < 0.1, "coverage {a}");
    }

    #[test]
    fn a_depth_pass_filtered_like_color_neither_shortens_the_band_nor_moves_the_near_part() {
        // A light square 1 m away over a uniform wall 10 m away, with columns 28 and 29 covered 0.15 and 0.85 and their depths the coverage weighted mean in mm.
        let (w, h) = (80u32, 40u32);
        let (fg, wall) = (0.9f32, 0.2f32);
        let n = (w * h) as usize;
        let mut rgba = vec![0.0f32; 4 * n];
        let mut depth_mm = vec![0.0f32; n];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let a = match x {
                    28 => 0.15,
                    29 => 0.85,
                    30..60 => 1.0,
                    _ => 0.0,
                };
                let c = a * fg + (1.0 - a) * wall;
                let i = y * w as usize + x;
                rgba[4 * i..4 * i + 4].copy_from_slice(&[c, c, c, 1.0]);
                depth_mm[i] = a * 1000.0 + (1.0 - a) * 10000.0;
            }
        }
        let p = DepthPlateImage { width: w, height: h, layers: 1, rgba, depth_mm };
        // A slope of 10 plate pixels per 1 / m gives a blur difference of 9 pixels between the square and the wall.
        let f = depth_fill(&p, 10.0);
        let row = 20 * w as usize;
        let filled: Vec<usize> = (20..45).filter(|&x| f.rgba[4 * (n + row + x) + 3] > 0.0).collect();
        // The ring is columns 28 to 30; the band runs from column 31 to 9 pixels from the far edge pixel in column 29.
        assert_eq!(filled, (28..39).collect::<Vec<_>>());
        for x in [28, 29] {
            let (a, z) = (f.rgba[4 * (row + x) + 3], f.depth_mm[row + x]);
            assert!(a > 0.0 && z == 1000.0, "the near part of column {x} lies at the square's depth: coverage {a}, depth {z}");
            assert!(f.depth_mm[n + row + x] == 10000.0, "the far part of column {x} lies at the wall's depth");
        }
    }

    #[test]
    fn a_compact_highlight_beside_an_edge_is_not_stretched_into_the_band() {
        let (w, h) = (60u32, 30u32);
        let mut p = square(w, h, (30, 60, 0, 30), [0.05, 0.05, 0.05], 1000.0, 10000.0);
        // A 2 by 2 light of 200 just left of the edge's far ring pixel.
        for y in 14..16usize {
            for x in 27..29usize {
                p.rgba[4 * (y * w as usize + x)..4 * (y * w as usize + x) + 3].copy_from_slice(&[200.0, 200.0, 200.0]);
            }
        }
        let out = depth_fill_with_counts(&p, 10.0);
        let n = (w * h) as usize;
        let i = n + 15 * w as usize + 35;
        assert!(out.plate.rgba[4 * i + 3] > 0.0, "the band reaches column 35");
        assert!(out.plate.rgba[4 * i] < 1.0, "the band holds the wall, not the light: {}", out.plate.rgba[4 * i]);
        assert!(out.highlights > 0);
    }

    // A plate of `w` by `h` pixels from a function of the column and row giving color and depth in mm, every pixel opaque.
    fn plate(w: u32, h: u32, f: impl Fn(u32, u32) -> ([f32; 3], f32)) -> DepthPlateImage {
        let n = (w * h) as usize;
        let mut rgba = vec![0.0f32; 4 * n];
        let mut depth_mm = vec![0.0f32; n];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let (c, z) = f(x, y);
                rgba[4 * i..4 * i + 4].copy_from_slice(&[c[0], c[1], c[2], 1.0]);
                depth_mm[i] = z;
            }
        }
        DepthPlateImage { width: w, height: h, layers: 1, rgba, depth_mm }
    }

    #[test]
    fn a_band_pixel_takes_its_source_past_a_nearer_object_beside_it() {
        // A wall 10 m away, a rod 2 m away over columns [20, 60), and a strip 1 m away over columns [60, 70) touching the rod's right side.
        // A slope of 40 plate pixels per 1 / m gives blur offsets of 4, 20, and 40, so the wall is 16 pixels of blur behind the rod.
        let (w, h) = (100u32, 20u32);
        let p = plate(w, h, |x, _| match x {
            20..60 => ([0.3, 0.3, 0.3], 2000.0),
            60..70 => ([0.9, 0.9, 0.9], 1000.0),
            _ => (if (x / 3) % 2 == 0 { [0.2, 0.3, 0.4] } else { [0.6, 0.5, 0.4] }, 10000.0),
        });
        let f = depth_fill(&p, 40.0);
        let n = (w * h) as usize;
        let row = 10 * w as usize;
        // The rod's pixels within 16 pixels of the wall's far edge pixel in column 70, past the strip, hold the wall.
        for x in 54..59 {
            let i = n + row + x;
            assert!(
                f.rgba[4 * i + 3] > 0.0 && f.depth_mm[i] > 9000.0,
                "column {x} holds the wall behind the rod: alpha {}, depth {}",
                f.rgba[4 * i + 3],
                f.depth_mm[i]
            );
        }
        // The rod's middle lies farther than 16 pixels from either far edge pixel of the wall and holds no fill.
        for x in 37..53 {
            assert_eq!(f.rgba[4 * (n + row + x) + 3], 0.0, "column {x} is never seen past the rod");
        }
    }

    #[test]
    fn the_band_reaches_the_whole_blur_difference() {
        // A square 1 m away over columns [50, 250) and every row, over a wall 10 m away; a slope of 100 gives a blur difference of 90 pixels.
        let (w, h) = (300u32, 12u32);
        let p = square(w, h, (50, 250, 0, h), [0.05, 0.05, 0.05], 1000.0, 10000.0);
        let f = depth_fill(&p, 100.0);
        let n = (w * h) as usize;
        let row = 6 * w as usize;
        let filled: Vec<usize> = (0..w as usize).filter(|&x| f.rgba[4 * (n + row + x) + 3] > 0.0).collect();
        // The ring is columns 49, 50 and 249, 250; the band runs 90 pixels from the far edge pixel into the square on each side.
        assert_eq!(filled, (49..140).chain(160..251).collect::<Vec<_>>());
    }

    #[test]
    fn a_thin_object_takes_its_fill_from_both_sides() {
        // A bar 1 m away over columns [28, 34) in front of a wall 10 m away whose left half is dark and right half light; the blur difference is 9 pixels.
        let (w, h) = (60u32, 20u32);
        let (a, b) = (0.1f32, 0.9f32);
        let p = plate(w, h, |x, _| match x {
            28..34 => ([0.5, 0.2, 0.2], 1000.0),
            _ if x < 31 => ([a, a, a], 10000.0),
            _ => ([b, b, b], 10000.0),
        });
        let f = depth_fill(&p, 10.0);
        let n = (w * h) as usize;
        let row = 10 * w as usize;
        let v: Vec<f32> = (29..33).map(|x| f.rgba[4 * (n + row + x)]).collect();
        // The fill rises from the left wall to the right wall across the bar, without a step from one to the other in its middle.
        assert!(v.windows(2).all(|p| p[1] >= p[0]) && v[3] > v[0], "the fill rises across the bar: {v:?}");
        for &c in &v[1..3] {
            assert!(c > a + 0.2 * (b - a) && c < b - 0.2 * (b - a), "the middle of the bar mixes both sides: {v:?}");
        }
    }

    #[test]
    fn the_fill_far_from_an_edge_averages_its_source_along_the_edge() {
        // A wall 10 m away of horizontal stripes 3 rows high, with a square 1 m away over columns [40, 140) and every row; a slope of 60 gives a blur difference of 54 pixels.
        let (w, h) = (140u32, 80u32);
        let p = plate(w, h, |x, y| {
            if x >= 40 {
                ([0.05, 0.05, 0.05], 1000.0)
            } else if (y / 3) % 2 == 0 {
                ([0.2, 0.2, 0.2], 10000.0)
            } else {
                ([0.8, 0.8, 0.8], 10000.0)
            }
        });
        let f = depth_fill(&p, 60.0);
        let n = (w * h) as usize;
        let spread = |x: usize| {
            let v: Vec<f32> = (20..60).map(|y| f.rgba[4 * (n + y * w as usize + x)]).collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            (v.iter().map(|c| (c - m) * (c - m)).sum::<f32>() / v.len() as f32).sqrt()
        };
        // The wall's stripes have a spread of 0.3 down a column.
        let (near, far) = (spread(41), spread(80));
        assert!(near > 0.15, "the fill beside the edge keeps the stripes: {near}");
        assert!(far < 0.03, "the fill 40 pixels from the edge is their mean, not a copy of one row: {far}");
    }

    #[test]
    fn a_thin_light_wire_is_split_and_its_light_stays_in_front() {
        // A light wire 1 m away covering columns 30, 31, and 32 by 0.3, 1, and 0.4, every row carrying the wire's depth, over dark stripes 10 m away.
        let (w, h) = (60u32, 20u32);
        let wire = 5.0f32;
        let wall = |x: u32| if (x / 3).is_multiple_of(2) { 0.1f32 } else { 0.2 };
        let cover = |x: u32| match x {
            30 => 0.3f32,
            31 => 1.0,
            32 => 0.4,
            _ => 0.0,
        };
        let p = plate(w, h, |x, _| {
            let c = cover(x) * wire + (1.0 - cover(x)) * wall(x);
            ([c, c, c], if cover(x) > 0.0 { 1000.0 } else { 10000.0 })
        });
        let f = depth_fill(&p, 10.0);
        let n = (w * h) as usize;
        let row = 10 * w as usize;
        for x in 30..33 {
            let i = row + x;
            let (a, fill) = (f.rgba[4 * i + 3], f.rgba[4 * (n + i)]);
            assert!(fill < 0.3, "the fill behind column {x} holds the wall, not the wire: {fill}");
            assert!(a > 0.2, "column {x} keeps its wire in front: coverage {a}");
        }
    }

    #[test]
    fn a_shaded_thin_wire_leaves_no_trace_in_the_fill() {
        // A round wire 1 m away, thinner than a pixel, covering columns 30 and 31 by 0.5 and 0.6, brown on its left and gray on its right, over a gray wall of 0.3 10 m away.
        // The wall behind the wire lies in focus at far focus, so the fill behind the wire's columns holds the wall alone in every channel.
        let (w, h) = (60u32, 20u32);
        let wall = 0.3f32;
        let p = plate(w, h, |x, _| {
            let (k, c) = match x {
                30 => (0.5f32, [0.08f32, 0.05, 0.04]),
                31 => (0.6, [0.04, 0.04, 0.04]),
                _ => (0.0, [0.0; 3]),
            };
            (c.map(|v| k * v + (1.0 - k) * wall), if k > 0.0 { 1000.0 } else { 10000.0 })
        });
        let f = depth_fill(&p, 10.0);
        let n = (w * h) as usize;
        let row = 10 * w as usize;
        for x in [30usize, 31] {
            let i = row + x;
            let fill = &f.rgba[4 * (n + i)..4 * (n + i) + 3];
            assert!(fill.iter().all(|v| (v - wall).abs() < 0.01 * wall), "the fill behind column {x} holds the wall: {fill:?}");
        }
    }
}
