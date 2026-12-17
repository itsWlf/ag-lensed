// The SmartFX render: the layer is the plate, the engine draws the lens artifacts of its sources, and the chosen output is written over the layer.

use crate::params::{enable_key, gain_key};
use crate::*;

// The plate's region of the layer, in pixels of the downsampled layer, kept from the pre-render for the render.
#[derive(Clone, Copy, Default)]
pub struct Plate {
    pub left: i32,
    pub top: i32,
}

fn ratio(r: ae::RationalScale) -> f64 {
    let v: f64 = r.into();
    if v.is_finite() && v > 0.0 { v } else { 1.0 }
}

// Asks for the whole layer at the render time, and the whole depth layer when one is chosen: the engine draws the whole frame from every source on it.
pub fn pre_render(in_data: InData, mut extra: ae::PreRenderExtra, depth_index: Option<i32>) -> Result<(), Error> {
    let mut req = extra.output_request();
    let w = (in_data.width() as f64 * ratio(in_data.downsample_x())).ceil() as i32;
    let h = (in_data.height() as f64 * ratio(in_data.downsample_y())).ceil() as i32;
    req.rect.left = 0;
    req.rect.top = 0;
    req.rect.right = w;
    req.rect.bottom = h;
    req.preserve_rgb_of_zero_alpha = 1;
    let result = extra.callbacks().checkout_layer(0, 0, &req, in_data.current_time(), in_data.time_step(), in_data.time_scale())?;
    let rect: ae::Rect = result.result_rect.into();
    extra.set_result_rect(rect);
    extra.set_max_result_rect(result.max_result_rect.into());
    extra.set_returns_extra_pixels(true);
    extra.set_pre_render_data(Plate { left: rect.left, top: rect.top });
    // The depth layer at the render time, as After Effects maps it to the chosen layer's time, all of it that the request covers; no layer chosen checks out nothing.
    if let Some(index) = depth_index {
        let mut depth = extra.output_request();
        depth.rect.left = 0;
        depth.rect.top = 0;
        depth.rect.right = DEPTH_REQUEST_PX;
        depth.rect.bottom = DEPTH_REQUEST_PX;
        depth.preserve_rgb_of_zero_alpha = 1;
        let _ = extra.callbacks().checkout_layer(index, DEPTH_CHECKOUT, &depth, in_data.current_time(), in_data.time_step(), in_data.time_scale());
    }
    Ok(())
}

// The checkout id of the depth layer, the source layer's being 0.
const DEPTH_CHECKOUT: i32 = 1;
// The side in pixels of the area asked of the depth layer, which After Effects cuts to the layer.
const DEPTH_REQUEST_PX: i32 = 1 << 15;

// The depth plate of one layer from the source layer and a depth layer: the source's premultiplied RGBA decoded by its transfer, and the depth layer's channel decoded by depth_transfer and stretched to the source's size, in mm.
fn depth_plate(source: &Layer, depth: &Layer, channel: i32, transfer: Transfer, depth_transfer: Transfer, unit_mm: f64, inverse: bool) -> Option<(Vec<f32>, Vec<f32>)> {
    let (w, h) = (source.width(), source.height());
    let (dw, dh) = (depth.width(), depth.height());
    let (src, dsrc) = (Rows::of(source), Rows::of(depth));
    if w == 0 || h == 0 || dw == 0 || dh == 0 || !matches!(src.depth, 8 | 16 | 32) || !matches!(dsrc.depth, 8 | 16 | 32) {
        return None;
    }
    let mut rgba = vec![0.0f32; w * h * 4];
    let mut mm = vec![0.0f32; w * h];
    for y in 0..h {
        let dy = (((y as f64 + 0.5) * dh as f64 / h as f64) as usize).min(dh - 1);
        for x in 0..w {
            let p = argb(&src, x, y);
            let i = y * w + x;
            for c in 0..3 {
                rgba[i * 4 + c] = decode_transfer(finite(p[c + 1]), transfer);
            }
            rgba[i * 4 + 3] = finite(p[0]);
            let dx = (((x as f64 + 0.5) * dw as f64 / w as f64) as usize).min(dw - 1);
            let q = argb(&dsrc, dx, dy);
            mm[i] = depth_mm(q, channel, depth_transfer, unit_mm, inverse);
        }
    }
    Some((rgba, mm))
}

// The depth in mm of a depth layer's pixel (alpha, red, green, blue), its red, green, and blue decoded by the transfer: After Effects hands a depth layer over with the curve it puts on the footage's colors.
// A channel of 0 to 4 is red, green, blue, alpha, or the Rec. 709 luminance of the decoded red, green, and blue (ITU-R BT.709); inverse reads it as 1 / depth.
fn depth_mm(p: [f32; 4], channel: i32, transfer: Transfer, unit_mm: f64, inverse: bool) -> f32 {
    let a = p[0] as f64;
    let [r, g, b] = [p[1], p[2], p[3]].map(|c| decode_transfer(c, transfer) as f64);
    let v = match channel {
        1 => g,
        2 => b,
        3 => a,
        4 => 0.2126 * r + 0.7152 * g + 0.0722 * b,
        _ => r,
    };
    (if inverse { unit_mm / v } else { v * unit_mm }) as f32
}

// True when two float slices hold the same bits in every value, the comparison the session makes of a depth plate it holds (lensed-session same_depth_plate).
fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.to_bits() == q.to_bits())
}

// The values the rig file's text under the rig overrides holds at the rig paths of `paths` (one per line), as JSON text (lensed_rig_field_values); empty when they do not read.
fn rig_values(rig: &str, overrides: &str, paths: &str) -> Vec<String> {
    let (r, o, q) = (cstring(rig), cstring(overrides), cstring(paths));
    ffi_text(|dst, cap, len| unsafe { lf::lensed_rig_field_values(r.as_ptr(), o.as_ptr(), q.as_ptr(), dst, cap, len) })
        .map(|t| t.split('\n').map(|l| l.to_string()).collect())
        .unwrap_or_default()
}

// A pixel's alpha, red, green, and blue as floats, 8 bit values over 255 and 16 bit values over 32768.
fn argb(rows: &Rows, x: usize, y: usize) -> [f32; 4] {
    let row = rows.row(y);
    match rows.depth {
        32 => {
            let p = unsafe { std::slice::from_raw_parts(row.add(x * 16) as *const f32, 4) };
            [p[0], p[1], p[2], p[3]]
        }
        16 => {
            let p = unsafe { std::slice::from_raw_parts(row.add(x * 8) as *const u16, 4) };
            [p[0] as f32 / 32768.0, p[1] as f32 / 32768.0, p[2] as f32 / 32768.0, p[3] as f32 / 32768.0]
        }
        _ => {
            let p = unsafe { std::slice::from_raw_parts(row.add(x * 4), 4) };
            [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
        }
    }
}

// A value that is not finite as 0.
fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

// The depth in mm under a frame point (u, v from the top left, as shares of the frame) in a one layer depth plate of w by h pixels, or None where its alpha is 0.
// The point maps to the plate as the OpenFX plugin's sampleDepth maps it, with the plate overscan and plate focal length of the rig fields, and the depth is the median of the 3 by 3 covered pixels.
#[allow(clippy::too_many_arguments)]
fn sample_depth(rgba: &[f32], mm: &[f32], (w, h): (usize, usize), u: f64, v: f64, overscan: f64, plate_focal: f64, rig_text: &str) -> Option<f64> {
    let mut ratio = 1.0;
    if plate_focal > 0.0 {
        let (mut efl, mut focus, mut plate) = (0.0, 0.0, 0.0);
        let rig = cstring(rig_text);
        if unsafe { lf::lensed_frame_focal(rig.as_ptr(), &mut efl, &mut focus, &mut plate) } == lf::LENSED_OK && efl > 0.0 {
            ratio = plate_focal / efl;
        }
    }
    let scale = ratio / (1.0 + 2.0 * overscan.max(0.0));
    let ix = ((0.5 + (u - 0.5) * scale) * w as f64).floor();
    let iy = ((0.5 + (v - 0.5) * scale) * h as f64).floor();
    if ix < 0.0 || iy < 0.0 || ix >= w as f64 || iy >= h as f64 {
        return None;
    }
    let (ix, iy) = (ix as usize, iy as usize);
    let alpha = rgba[(iy * w + ix) * 4 + 3];
    if alpha.is_nan() || alpha <= 0.0 {
        return None;
    }
    let mut depths = Vec::new();
    for y in iy.saturating_sub(1)..=(iy + 1).min(h - 1) {
        for x in ix.saturating_sub(1)..=(ix + 1).min(w - 1) {
            let i = y * w + x;
            if rgba[i * 4 + 3] > 0.0 {
                let z = mm[i] as f64;
                depths.push(if z.is_finite() && z > 0.0 { z } else { f64::INFINITY });
            }
        }
    }
    depths.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Some(depths[(depths.len() - 1) / 2])
}

fn float_at(params: &ae::Parameters<Pk>, k: Pk) -> f64 {
    params.get(k).ok().and_then(|p| p.as_float_slider().ok().map(|f| f.value())).unwrap_or(0.0)
}

fn check_at(params: &ae::Parameters<Pk>, k: Pk) -> bool {
    params.get(k).ok().and_then(|p| p.as_checkbox().ok().map(|f| f.value())).unwrap_or(false)
}

fn popup_at(params: &ae::Parameters<Pk>, k: Pk) -> i32 {
    params.get(k).ok().and_then(|p| p.as_popup().ok().map(|f| f.value() - 1)).unwrap_or(0)
}

pub(crate) fn color_at(params: &ae::Parameters<Pk>, k: Pk) -> [f64; 3] {
    params
        .get(k)
        .ok()
        .and_then(|p| {
            p.as_color().ok().map(|c| match c.float_value() {
                Ok(v) => [v.red as f64, v.green as f64, v.blue as f64],
                Err(_) => {
                    let v = c.value();
                    [v.red as f64 / 255.0, v.green as f64 / 255.0, v.blue as f64 / 255.0]
                }
            })
        })
        .unwrap_or([1.0, 1.0, 1.0])
}

pub(crate) fn point_at(params: &ae::Parameters<Pk>, k: Pk) -> (f64, f64) {
    params
        .get(k)
        .ok()
        .and_then(|p| {
            p.as_point().ok().map(|pt| match pt.float_value() {
                Ok(v) => (v.x, v.y),
                Err(_) => {
                    let (x, y) = pt.value();
                    (x as f64, y as f64)
                }
            })
        })
        .unwrap_or((0.0, 0.0))
}

// Copies a world to rows top first and three floats per pixel, as the engine takes a plate, decoded to linear by its transfer.
// NaN and negative infinity become 0 and positive infinity the largest finite half float, as the OpenFX plugin reads a plate.
fn copy_plate(layer: &Layer, out: &mut Vec<f32>, transfer: Transfer) -> bool {
    let (w, h) = (layer.width(), layer.height());
    out.resize(w * h * 3, 0.0);
    let src = Rows::of(layer);
    if !matches!(src.depth, 8 | 16 | 32) {
        return false;
    }
    if w == 0 || h == 0 {
        return true;
    }
    let clean = |v: f32| {
        if v.is_nan() || v == f32::NEG_INFINITY {
            0.0
        } else if v == f32::INFINITY {
            65504.0
        } else {
            v
        }
    };
    let per = band_rows(h);
    std::thread::scope(|scope| {
        for (band, chunk) in out.chunks_mut(per * w * 3).enumerate() {
            scope.spawn(move || {
                for (i, dst) in chunk.chunks_mut(w * 3).enumerate() {
                    let row = src.row(band * per + i);
                    for x in 0..w {
                        // After Effects pixels are alpha, red, green, blue.
                        let rgb: [f32; 3] = match src.depth {
                            32 => {
                                let p = unsafe { std::slice::from_raw_parts(row.add(x * 16) as *const f32, 4) };
                                [p[1], p[2], p[3]]
                            }
                            16 => {
                                let p = unsafe { std::slice::from_raw_parts(row.add(x * 8) as *const u16, 4) };
                                [p[1] as f32 / 32768.0, p[2] as f32 / 32768.0, p[3] as f32 / 32768.0]
                            }
                            _ => {
                                let p = unsafe { std::slice::from_raw_parts(row.add(x * 4), 4) };
                                [p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0]
                            }
                        };
                        for c in 0..3 {
                            dst[x * 3 + c] = decode_transfer(clean(rgb[c]), transfer);
                        }
                    }
                }
            });
        }
    });
    true
}

// The pixel rows of a world, top row first: the address of the top row, the bytes from one row to the next, and the bit depth.
// The row bands of a copy share it across threads, each band reading or writing its own rows.
#[derive(Clone, Copy)]
struct Rows {
    top: *mut u8,
    stride: isize,
    depth: i16,
}

unsafe impl Send for Rows {}
unsafe impl Sync for Rows {}

impl Rows {
    // The rows of a world that is read.
    fn of(layer: &Layer) -> Rows {
        Rows::at(layer.buffer().as_ptr() as *mut u8, layer)
    }

    // The rows of a world that is written.
    fn of_mut(layer: &mut Layer) -> Rows {
        Rows::at(layer.buffer_mut().as_mut_ptr(), layer)
    }

    fn at(base: *mut u8, layer: &Layer) -> Rows {
        let stride = layer.row_bytes();
        let count = layer.height();
        let top = if stride < 0 { unsafe { base.offset(-stride * (count as isize - 1)) } } else { base };
        Rows { top, stride, depth: layer.bit_depth() }
    }

    fn row(&self, y: usize) -> *mut u8 {
        unsafe { self.top.offset(self.stride * y as isize) }
    }

    // The alpha of a pixel, from 0 to 1.
    fn alpha(&self, x: usize, y: usize) -> f32 {
        let row = self.row(y);
        match self.depth {
            32 => unsafe { *(row.add(x * 16) as *const f32) },
            16 => unsafe { *(row.add(x * 8) as *const u16) as f32 / 32768.0 },
            _ => unsafe { *row.add(x * 4) as f32 / 255.0 },
        }
    }
}

// The rows of one band when a copy of this many rows is split across the cores, with at least 16 rows to a band.
fn band_rows(rows: usize) -> usize {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    rows.div_ceil(threads).max(16)
}

// Writes three floats per pixel into a world, encoded by the transfer and converted to its depth, with the alpha of the same pixel of the alpha world, or 1 without one.
// The alpha world is at least w by h pixels.
fn write_output(out: &mut Layer, pixels: &[f32], w: usize, h: usize, transfer: Transfer, alpha: Option<&Layer>) {
    let (ow, oh) = (out.width().min(w), out.height().min(h));
    let dst = Rows::of_mut(out);
    let alpha = alpha.map(Rows::of);
    if ow == 0 || oh == 0 {
        return;
    }
    let per = band_rows(oh);
    std::thread::scope(|scope| {
        for first in (0..oh).step_by(per) {
            scope.spawn(move || {
                for y in first..(first + per).min(oh) {
                    let row = dst.row(y);
                    for x in 0..ow {
                        let p = &pixels[(y * w + x) * 3..(y * w + x) * 3 + 3];
                        let rgb = [encode_transfer(p[0], transfer), encode_transfer(p[1], transfer), encode_transfer(p[2], transfer)];
                        let a = match alpha {
                            Some(src) => src.alpha(x, y),
                            None => 1.0,
                        };
                        match dst.depth {
                            32 => {
                                let d = unsafe { std::slice::from_raw_parts_mut(row.add(x * 16) as *mut f32, 4) };
                                d[0] = a;
                                d[1] = rgb[0];
                                d[2] = rgb[1];
                                d[3] = rgb[2];
                            }
                            16 => {
                                let d = unsafe { std::slice::from_raw_parts_mut(row.add(x * 8) as *mut u16, 4) };
                                let q = |v: f32| (v.clamp(0.0, 1.0) * 32768.0 + 0.5) as u16;
                                d[0] = q(a);
                                d[1] = q(rgb[0]);
                                d[2] = q(rgb[1]);
                                d[3] = q(rgb[2]);
                            }
                            _ => {
                                let d = unsafe { std::slice::from_raw_parts_mut(row.add(x * 4), 4) };
                                let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                                d[0] = q(a);
                                d[1] = q(rgb[0]);
                                d[2] = q(rgb[1]);
                                d[3] = q(rgb[2]);
                            }
                        }
                    }
                }
            });
        }
    });
}

extern "C" fn abort_requested(user: *mut std::ffi::c_void) -> i32 {
    let in_data = InData::from_raw(user as *const ae::sys::PF_InData);
    if in_data.interact().abort().is_err() { 1 } else { 0 }
}

fn engine_error(step: &str) -> String {
    format!("{step}: {}", cstr_to_string(lf::lensed_last_error()))
}

// The failure of an engine call at a step, with the engine's message (Failure::engine).
fn engine_failure(step: &str) -> Failure {
    Failure::engine(step, &cstr_to_string(lf::lensed_last_error()))
}

// Copies the layer to the output unchanged, pixel for pixel, for a frame the effect does not draw.
fn pass_through(source: &Layer, out: &mut Layer) {
    let (w, h) = (out.width().min(source.width()), out.height().min(source.height()));
    let (src, dst) = (Rows::of(source), Rows::of_mut(out));
    let bytes = match src.depth {
        32 => 16,
        16 => 8,
        8 => 4,
        _ => return,
    };
    if dst.depth != src.depth {
        return;
    }
    for y in 0..h {
        unsafe { std::ptr::copy_nonoverlapping(src.row(y) as *const u8, dst.row(y), w * bytes) };
    }
}

// The frame number of a layer time: the time over the source frame duration, rounded; None without a frame duration.
fn frame_step(in_data: &InData) -> Option<i32> {
    let step = if in_data.time_step() != 0 { in_data.time_step() } else { in_data.local_time_step() };
    (step > 0).then_some(step)
}

// Renders a frame; a frame the user's settings or files keep from drawing (Failure::Skip) passes the layer through, and its message becomes the instance's only warning.
pub fn smart_render(id: u64, doc: &RigDoc, in_data: InData, params: &mut ae::Parameters<Pk>, extra: ae::SmartRenderExtra) -> Result<(), Failure> {
    let start = Instant::now();
    let plate_origin = extra.pre_render_data::<Plate>().copied().unwrap_or_default();
    let cb = extra.callbacks();
    let source = match cb.checkout_layer_pixels(0) {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(()),
        Err(Error::InterruptCancel) => return Err(Failure::Cancel),
        Err(e) => return Err(Failure::Error(format!("the layer could not be read ({e:?})"))),
    };
    let mut output = match cb.checkout_output() {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(()),
        Err(e) => return Err(Failure::Error(format!("the output could not be written ({e:?})"))),
    };
    // The depth layer is checked out before the engine is locked: while a checkout runs, After Effects may call the effect for another frame on another thread, and that frame waits for the engine.
    // A render stopped during the checkout is a canceled one; any other error is that of no layer chosen, which has nothing checked out.
    let depth_layer = match cb.checkout_layer_pixels(DEPTH_CHECKOUT as u32) {
        Ok(layer) => layer,
        Err(Error::InterruptCancel) => {
            let _ = cb.checkin_layer_pixels(0);
            return Err(Failure::Cancel);
        }
        Err(e) => {
            debug_log(|| format!("depth layer not read: {e:?}"));
            None
        }
    };
    let result = draw(id, doc, in_data, params, &source, depth_layer.as_ref(), Some(&mut output), plate_origin, start);
    if let Err(Failure::Skip(message)) = &result {
        pass_through(&source, &mut output);
        if let Ok(mut s) = slot(id).lock() {
            s.warnings = vec![message.clone()];
            s.skipped = true;
        }
    }
    let _ = cb.checkin_layer_pixels(0);
    if depth_layer.is_some() {
        let _ = cb.checkin_layer_pixels(DEPTH_CHECKOUT as u32);
    }
    result
}

// Reads the layer, the depth layer, and the parameters at the current time into the effect's slot as a render does, without drawing, for the app link (link.rs).
// The slot's last render can be of another frame, or gone: After Effects shows cached frames without calling the effect.
pub fn load_frame(id: u64, doc: &RigDoc, in_data: InData, params: &mut ae::Parameters<Pk>) -> Result<(), Failure> {
    let layer_at = |index: i32| ae::ParamDef::checkout(in_data, index, in_data.current_time(), in_data.time_step(), in_data.time_scale(), None);
    let unread = |e: Error| Failure::Error(format!("the layer could not be read ({e:?})"));
    let source_param = layer_at(0).map_err(unread)?;
    let source_def = source_param.as_layer().map_err(unread)?;
    let Some(source) = source_def.value() else { return Err(Failure::Skip("the layer has no picture at this time".to_string())) };
    let depth_param = match params.index(P_DEPTH_LAYER) {
        Some(i) => Some(layer_at(i as i32).map_err(|e| Failure::Error(format!("the depth layer could not be read ({e:?})")))?),
        None => None,
    };
    let depth_def = depth_param.as_ref().and_then(|p| p.as_layer().ok());
    let depth = depth_def.as_ref().and_then(|d| d.value());
    debug_log(|| {
        let size = |l: &Layer| format!("{} by {} at {} bpc", l.width(), l.height(), l.bit_depth());
        format!("load: time {} step {}, layer {}, depth layer {}", in_data.current_time(), in_data.time_step(), size(&source), depth.as_ref().map(size).unwrap_or("none".to_string()))
    });
    draw(id, doc, in_data, params, &source, depth.as_ref(), None, Plate::default(), Instant::now())
}

// Draws the frame into the output; without an output it stops once the slot holds the frame's inputs.
#[allow(clippy::too_many_arguments)]
fn draw(
    id: u64,
    doc: &RigDoc,
    in_data: InData,
    params: &mut ae::Parameters<Pk>,
    source: &Layer,
    depth_layer: Option<&Layer>,
    output: Option<&mut Layer>,
    plate_origin: Plate,
    start: Instant,
) -> Result<(), Failure> {
    let g = globals();
    let colorspace_choice = popup_at(params, P_COLORSPACE);
    // A display encoded plate is decoded to linear Rec. 709 for the engine, and the output encoded back with the same curve.
    let transfer = transfer_of(colorspace_choice);
    let colorspace =
        if transfer != Transfer::Linear || !(0..=2).contains(&colorspace_choice) { lf::LENSED_COLORSPACE_LINEAR_REC709 } else { colorspace_choice };
    let threshold = float_at(params, P_THRESHOLD);
    let track = check_at(params, P_TRACK);
    let exposure = float_at(params, P_EXPOSURE);
    let mut ghost_scale = float_at(params, P_GHOST_SCALE);
    let camera_aperture = float_at(params, P_CAMERA_APERTURE);
    let camera_focal = float_at(params, P_CAMERA_FOCAL);
    let plate_squeeze = popup_at(params, P_PLATE_SQUEEZE);
    let scene_unit = float_at(params, P_SCENE_UNIT);
    let camera_fit = popup_at(params, P_CAMERA_FIT).clamp(0, 1) as usize;
    let switch_sections = check_at(params, P_VIEW_ROWS);
    let output_mode = popup_at(params, P_OUTPUT).max(0) as usize;
    let sources = popup_at(params, P_SOURCES);
    let source_gain = float_at(params, P_SOURCE_GAIN);
    let flare_tint = check_at(params, P_FLARE_TINT);
    let tint = color_at(params, P_FLARE_TINT_COLOR);
    let ds = (ratio(in_data.downsample_x()), ratio(in_data.downsample_y()));
    let light = if check_at(params, P_LIGHT) {
        let (x, y) = point_at(params, P_LIGHT_POSITION);
        Some((x, y, float_at(params, P_LIGHT_BRIGHTNESS), float_at(params, P_LIGHT_SIZE)))
    } else {
        None
    };
    let scene_lights =
        if reads_scene(sources) && !doc.scene_lights.is_empty() { std::fs::read_to_string(&doc.scene_lights).unwrap_or_default() } else { String::new() };
    let layer_names: Vec<CString> = g.layers.iter().map(|n| cstring(n)).collect();
    let mut gains: Vec<lf::LensedLayerGain> = g
        .layers
        .iter()
        .zip(layer_names.iter())
        .map(|(n, c)| lf::LensedLayerGain { name: c.as_ptr(), gain: if check_at(params, enable_key(n)) { float_at(params, gain_key(n)) as f32 } else { 0.0 } })
        .collect();
    // Each view row's switch; a saved project whose rows are not converted yet renders them as the conversion would set them (params::converted_rows).
    let mut shown: Vec<bool> = g.view_rows.iter().map(|n| check_at(params, enable_key(n))).collect();
    if doc.rows < ROWS_VERSION
        && let Some(on) = rows_on(&doc.rig_text(), &doc.overrides)
    {
        shown = crate::params::converted_rows(&g.view_rows, &g.layers, &shown, switch_sections, &on);
    }
    let view_rows_shown: Vec<(String, bool)> = g.view_rows.iter().cloned().zip(shown).collect();
    let track_fields: Vec<String> = TRACK_PARAMS
        .iter()
        .map(|t| {
            let v = match t.kind {
                b'b' => {
                    if check_at(params, Pk(t.name)) {
                        "true".to_string()
                    } else {
                        "false".to_string()
                    }
                }
                b'i' => format!("{}", float_at(params, Pk(t.name)).round() as i64),
                _ => json_double(float_at(params, Pk(t.name))),
            };
            format!("\"{}\":{}", t.field, v)
        })
        .collect();
    let backward = check_at(params, Pk("trackBackward"));
    let mut flicker = String::new();
    let (mut mains, mut organic, mut twinkle) = (String::new(), String::new(), String::new());
    for f in FLICKER_PARAMS {
        let v = match f.kind {
            b'b' => {
                if check_at(params, Pk(f.name)) {
                    "true".to_string()
                } else {
                    "false".to_string()
                }
            }
            b'l' => {
                let i = popup_at(params, Pk(f.name));
                FLICKER_LINE_HZ.get(i as usize).unwrap_or(&FLICKER_LINE_HZ[f.def as usize]).to_string()
            }
            b'i' => format!("{}", float_at(params, Pk(f.name)).round() as i64),
            _ => json_double(float_at(params, Pk(f.name))),
        };
        let (into, k) = match f.field.split_once('.') {
            None => (&mut flicker, f.field),
            Some(("mains", k)) => (&mut mains, k),
            Some(("organic", k)) => (&mut organic, k),
            Some((_, k)) => (&mut twinkle, k),
        };
        if !into.is_empty() {
            into.push(',');
        }
        into.push_str(&format!("\"{k}\":{v}"));
    }
    flicker.push_str(&format!(",\"mains\":{{{mains}}},\"organic\":{{{organic}}},\"twinkle\":{{{twinkle}}}"));

    let w = source.width();
    let h = source.height();
    if w == 0 || h == 0 {
        return Ok(());
    }
    // The rig file is read on every render, so a file written again under the same path takes effect; a lens that is missing stops the frame before the engine starts.
    let rig_path = doc.resolved_rig_path().map_err(Failure::Skip)?;
    let rig_text = std::fs::read_to_string(&rig_path).map_err(|_| Failure::Skip(format!("cannot read the rig file {rig_path}")))?;
    let has_depth = depth_layer.is_some();
    let arc = slot(id);
    let mut guard = arc.lock().unwrap();
    let s = &mut *guard;
    let locked = Instant::now();
    if output.is_some() && in_data.interact().abort().is_err() {
        return Err(Failure::Cancel);
    }
    if s.engine.is_null() {
        let kernels = cstring(&format!("{}/kernels", g.resources));
        let options = lf::LensedEngineOptions { kernels_dir: if g.resources.is_empty() { std::ptr::null() } else { kernels.as_ptr() }, force_f16: 0 };
        s.engine = unsafe { lf::lensed_engine_create(&options) };
        if s.engine.is_null() {
            return Err(Failure::Error(engine_error("engine")));
        }
        debug_log(|| format!("engine created: {}", cstr_to_string(unsafe { lf::lensed_engine_info(s.engine) })));
    }
    let e = s.engine;
    // An engine that panicked refuses every further call, so it is destroyed and the next render makes a new one.
    macro_rules! check {
        ($call:expr, $step:expr) => {{
            #[allow(unused_unsafe)]
            let st = unsafe { $call };
            if st != lf::LENSED_OK {
                let failure = engine_failure($step);
                if st == lf::LENSED_PANIC {
                    s.forget();
                }
                return Err(failure);
            }
        }};
    }

    // The share of GPU memory takes effect at this render; the same share again changes nothing.
    check!(lf::lensed_engine_set_memory_share(e, float_at(params, P_MEMORY_SHARE).clamp(MEMORY_SHARE_MIN, MEMORY_SHARE_MAX)), "memory share");

    // The rig overrides, under the rig patch; the engine takes them before the rig file, so a new rig file reads with them.
    let overrides = if doc.overrides.is_empty() { "null".to_string() } else { doc.overrides.clone() };
    if overrides != s.overrides {
        let c = cstring(&overrides);
        check!(lf::lensed_scene_set_rig_overrides(e, c.as_ptr()), "rig overrides");
        s.overrides = overrides;
    }
    // The engine gets the rig file only when its path or text changed.
    if rig_path != s.rig_path || rig_text != s.rig_text {
        let c = cstring(&rig_text);
        check!(lf::lensed_scene_set_rig_json(e, c.as_ptr()), "rig");
        s.rig_path = rig_path;
        s.rig_text = rig_text;
        // The fields of the rig file this build does not know and the file's recorded writer (lensed_core document_warnings), in the debug log.
        crate::debug_log(|| {
            let warnings = serde_json::from_str::<serde_json::Value>(&s.rig_text).map(|v| lensed_core::document_warnings(&v)).unwrap_or_default();
            if warnings.is_empty() {
                format!("rig {}: no unknown fields", s.rig_path)
            } else {
                format!("rig {}: warnings: {}", s.rig_path, warnings.join("; "))
            }
        });
    }

    // The sensor size and the frame, before the focus is found from the rig at this frame.
    check!(lf::lensed_scene_set_sensor_size(e, w as u32, h as u32), "sensor size");
    let early_frame = frame_step(&in_data).map(|st| (in_data.current_time() as f64 / st as f64).round().max(0.0) as i64).unwrap_or(0);
    check!(lf::lensed_scene_set_frame(e, early_frame as u32), "frame");

    // The depth plate: this layer's pixels with the chosen channel of the depth layer as their depth; a plate the engine holds already is not set again.
    let mut warnings: Vec<String> = Vec::new();
    if let Some(dl) = depth_layer {
        let unit_mm = DEPTH_UNIT_MM[(popup_at(params, P_DEPTH_UNIT).max(0) as usize).min(DEPTH_UNIT_MM.len() - 1)];
        let depth_transfer = if check_at(params, P_DEPTH_RAW) { Transfer::Linear } else { transfer };
        let Some((rgba, mm)) = depth_plate(source, dl, popup_at(params, P_DEPTH_CHANNEL), transfer, depth_transfer, unit_mm, check_at(params, P_DEPTH_INVERSE)) else {
            return Err(Failure::Skip("the depth layer's pixel format is not 8, 16, or 32 bit".to_string()));
        };
        let same = s.depth_set && s.depth_size == (w, h) && s.depth_colorspace == colorspace && same_bits(&s.depth_rgba, &rgba) && same_bits(&s.depth_mm, &mm);
        if !same {
            check!(lf::lensed_scene_set_depth_plate(e, w as u32, h as u32, 1, rgba.as_ptr(), mm.as_ptr(), colorspace), "depth layer");
            s.depth_rgba = rgba;
            s.depth_mm = mm;
            s.depth_size = (w, h);
            s.depth_colorspace = colorspace;
            s.depth_set = true;
        }
        debug_log(|| {
            format!(
                "depth frame {early_frame}: depth layer {} by {} at {} bpc stretched to {w} by {h}, unit {unit_mm} mm, {}",
                dl.width(),
                dl.height(),
                dl.bit_depth(),
                if same { "held" } else { "set" }
            )
        });
    } else if s.depth_set {
        check!(lf::lensed_scene_set_depth_plate(e, 0, 0, 0, std::ptr::null(), std::ptr::null(), colorspace), "depth layer");
        s.depth_set = false;
        s.depth_rgba = Vec::new();
        s.depth_mm = Vec::new();
    }

    // The focus of this frame: the rig's, Focus (mm), the distance that focuses on Focus depth (mm), or on the depth under Focus point (lensed_scene_focus_for_depth).
    let mut focus_mm: Option<f64> = None;
    let focus_from = popup_at(params, P_FOCUS_FROM);
    let mut focus_depth: Option<f64> = None;
    if focus_from == FOCUS_DISTANCE {
        focus_mm = Some(float_at(params, P_FOCUS_DISTANCE).clamp(1e-6, FOCUS_INFINITY_MM));
    } else if focus_from == FOCUS_DEPTH {
        focus_depth = Some(float_at(params, P_FOCUS_DEPTH));
    } else if focus_from == FOCUS_POINT {
        if !s.depth_set {
            warnings.push("Focus point needs a depth layer; the rig's focus distance is used".to_string());
        } else {
            let (x, y) = point_at(params, P_FOCUS_POINT);
            let (u, v) = ((x - plate_origin.left as f64) / w as f64, (y - plate_origin.top as f64) / h as f64);
            let values = rig_values(&s.rig_text, &doc.overrides, "depthOfField.plateOverscan\ndepthOfField.plateFocalMm");
            let overscan = values.first().and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
            let plate_focal = values.get(1).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
            focus_depth = sample_depth(&s.depth_rgba, &s.depth_mm, s.depth_size, u, v, overscan, plate_focal, &s.rig_text);
            if focus_depth.is_none() {
                warnings.push("no depth layer covers Focus point; the rig's focus distance is used".to_string());
            }
        }
    }
    if let Some(depth) = focus_depth {
        let mut f = 0.0;
        check!(lf::lensed_scene_focus_for_depth(e, depth, &mut f), "focus depth");
        focus_mm = Some(f);
    }
    if let Some(f) = focus_mm {
        debug_log(|| {
            format!("focus frame {early_frame}: from {}, depth {:?} mm, focus {f} mm", FOCUS_FROM_LABELS[(focus_from.max(0) as usize).min(3)], focus_depth)
        });
    }

    // The rig patch: ghost scale, the flare tint, the sensor width from a 3D camera, the plate's squeeze, the source gain, tracking, the scene unit, and the flicker.
    let mut render = String::new();
    if ghost_scale > 0.0 {
        ghost_scale = ghost_scale.clamp(1.0 / 16.0, 1.0);
        render.push_str(&format!("\"ghostScale\":{},", json_double(ghost_scale)));
    }
    render.push_str(&format!(
        "\"flareTint\":{{\"enabled\":{},\"color\":[{},{},{}]}}",
        flare_tint,
        json_double(tint[0].max(0.0)),
        json_double(tint[1].max(0.0)),
        json_double(tint[2].max(0.0))
    ));
    let mut patch = format!("\"render\":{{{render}}}");
    let (mut aperture_mm, mut focal_mm) = (camera_aperture, camera_focal);
    if reads_scene(sources) && !scene_lights.is_empty() {
        let (mut a, mut f) = (0.0, 0.0);
        let c = cstring(&scene_lights);
        if unsafe { lf::lensed_scene_lights_camera(c.as_ptr(), &mut a, &mut f) } == lf::LENSED_OK {
            aperture_mm = a;
            focal_mm = f;
        }
    }
    if aperture_mm > 0.0 && s.lens_fit != camera_fit as i32 {
        let c = cstring(&format!("{{\"camera\":{{\"fit\":\"{}\"}}}}", CAMERA_FIT_VALUES[camera_fit]));
        check!(lf::lensed_scene_patch_rig(e, c.as_ptr()), "lens fit");
        s.patch.clear();
        s.lens_fit = camera_fit as i32;
    }
    // The sensor: the width from a 3D camera's aperture, and the focus of this frame with the sensor plane automatic, as setting the focus makes it.
    let mut sensor = Vec::new();
    if aperture_mm > 0.0 {
        let mut width = 0.0;
        check!(lf::lensed_scene_camera_sensor_width(e, aperture_mm, focal_mm, &mut width), "camera aperture");
        sensor.push(format!("\"width\":{}", json_double(width)));
    }
    if let Some(f) = focus_mm {
        sensor.push(format!("\"focusDistanceMm\":{},\"z\":\"auto\"", json_double(f)));
    }
    if !sensor.is_empty() {
        patch.push_str(&format!(",\"sensor\":{{{}}}", sensor.join(",")));
    }
    let squeezed = plate_squeeze == 2 || (plate_squeeze == 0 && ratio(in_data.pixel_aspect_ratio()) > 1.01);
    patch.push_str(&format!(
        ",\"sources\":{{\"plateSqueeze\":\"{}\",\"gain\":{},\"track\":{{{}}}}}",
        if squeezed { "squeezed" } else { "desqueezed" },
        json_double(source_gain.max(0.0)),
        track_fields.join(",")
    ));
    if scene_unit > 0.0 || aperture_mm > 0.0 {
        let mut camera = Vec::new();
        if aperture_mm > 0.0 {
            camera.push(format!("\"fit\":\"{}\"", CAMERA_FIT_VALUES[camera_fit]));
        }
        if scene_unit > 0.0 {
            camera.push(format!("\"sceneUnitToMm\":{}", json_double(scene_unit)));
        }
        patch.push_str(&format!(",\"camera\":{{{}}}", camera.join(",")));
    }
    patch.push_str(&format!(",\"flicker\":{{{flicker}}}"));
    let patch = format!("{{{patch}}}");
    if s.patch != patch {
        let c = cstring(&patch);
        check!(lf::lensed_scene_patch_rig(e, c.as_ptr()), "rig patch");
        s.patch = patch;
    }
    // The view rows: {key: shown} from each row's switch, the switch of its effect, folded into the rig by the engine.
    let view_rows = format!("{{{}}}", view_rows_shown.iter().map(|(n, on)| format!("\"{n}\":{on}")).collect::<Vec<_>>().join(","));
    if s.view_rows != view_rows {
        let c = cstring(&view_rows);
        check!(lf::lensed_scene_set_view_rows(e, c.as_ptr()), "layer switches");
        s.view_rows = view_rows;
    }
    // The warnings of this render: the depth of field on with Use depth and no depth layer, and the rig warnings of the engine (unknown fields, a focus clamped to the closest focus).
    let dof = rig_values(&s.rig_text, &doc.overrides, "depthOfField.enabled\ndepthOfField.useDepth");
    if dof.len() == 2 && dof[0] == "true" && dof[1] != "false" && !has_depth {
        warnings.push("depth of field is on with Use depth and no depth layer is chosen, so it is not drawn".to_string());
    }
    match ffi_text(|dst, cap, len| unsafe { lf::lensed_scene_rig_warnings(e, dst, cap, len) }) {
        Some(text) => warnings.extend(text.lines().filter(|l| !l.is_empty()).map(|l| format!("rig: {l}"))),
        None => return Err(engine_failure("rig warnings")),
    }
    for line in &warnings {
        debug_log(|| format!("warning frame {early_frame}: {line}"));
    }
    s.warnings = warnings;
    s.skipped = false;

    // The plate: the layer at the render time.
    let copy_start = Instant::now();
    let mut plate = std::mem::take(&mut s.plate);
    if !copy_plate(source, &mut plate, transfer) {
        s.plate = plate;
        return Err(Failure::Skip("the layer's pixel format is not 8, 16, or 32 bit".to_string()));
    }
    s.plate = plate;
    let copied = Instant::now();
    let mut logging = std::time::Duration::ZERO;
    check!(lf::lensed_scene_set_sensor_size(e, w as u32, h as u32), "sensor size");
    let step = frame_step(&in_data);
    let frame = step.map(|st| (in_data.current_time() as f64 / st as f64).round().max(0.0) as i64).unwrap_or(0);
    s.plate_size = (w, h);
    s.plate_frame = frame;
    s.plate_scale = ds;
    s.plate_colorspace = colorspace;
    let Some(output) = output else { return Ok(()) };
    check!(lf::lensed_scene_set_frame(e, frame as u32), "frame");

    if sources == SOURCES_MANUAL {
        check!(lf::lensed_scene_set_emitters(e, std::ptr::null(), 0), "manual source");
    }
    // The tracker keeps the state of every frame it tracked, so a frame tracks from the frame before it whatever order After Effects renders in.
    // The frames between the latest one it holds (or the first frame of the layer) and this one are read and tracked first, and with Backward the frames after it from the last frame down.
    let tracking = reads_plate(sources) && track && step.is_some();
    let mut read_frames = 0usize;
    if tracking {
        let st = step.unwrap();
        let total = unsafe { (*in_data.as_ptr()).total_time };
        let last_frame = ((total as f64 / st as f64).ceil() as i64 - 1).max(frame);
        let mut latest: i64 = -1;
        check!(lf::lensed_scene_track_latest_before(e, threshold, frame as u32, &mut latest), "tracking");
        let first = if latest >= 0 { latest + 1 } else { 0 };
        debug_log(|| format!("track frame {frame}: tracker holds up to {latest}, layer frames 0 to {last_frame}, reads {first} to {}", frame - 1));
        // Sets the layer at frame t as the plate and frame; false for a frame not delivered or of another size or format, which is not tracked.
        let mut set_frame = |t: i64, s: &mut Slot| -> Result<bool, Failure> {
            if in_data.interact().abort().is_err() {
                return Err(Failure::Cancel);
            }
            let other = ae::ParamDef::checkout(in_data, 0, (t * st as i64) as i32, st, in_data.time_scale(), None);
            let Ok(other) = other else { return Ok(false) };
            let Ok(layer) = other.as_layer() else { return Ok(false) };
            let Some(layer) = layer.value() else { return Ok(false) };
            if layer.width() != w || layer.height() != h {
                return Ok(false);
            }
            let mut earlier = std::mem::take(&mut s.earlier);
            let ok = copy_plate(&layer, &mut earlier, transfer);
            s.earlier = earlier;
            if !ok {
                return Ok(false);
            }
            read_frames += 1;
            let e = s.engine;
            if unsafe { lf::lensed_scene_set_plate(e, w as u32, h as u32, 3, s.earlier.as_ptr(), colorspace) } != lf::LENSED_OK {
                return Err(engine_failure("plate"));
            }
            if unsafe { lf::lensed_scene_set_frame(e, t as u32) } != lf::LENSED_OK {
                return Err(engine_failure("frame"));
            }
            Ok(true)
        };
        for t in first..frame {
            if set_frame(t, s)? {
                check!(lf::lensed_scene_extract_emitters(e, threshold, 1, std::ptr::null_mut(), 0, std::ptr::null_mut()), "source extraction");
            } else {
                debug_log(|| format!("track frame {frame}: earlier frame {t} was not read"));
            }
        }
        if backward {
            let mut earliest: i64 = -1;
            check!(lf::lensed_scene_track_backward_earliest_after(e, threshold, frame as u32, last_frame as u32, &mut earliest), "tracking");
            let top = if earliest >= 0 { earliest - 1 } else { last_frame };
            debug_log(|| format!("track frame {frame}: backward pass holds down to {earliest}, reads {top} down to {}", frame + 1));
            let mut t = top;
            while t > frame {
                if set_frame(t, s)? {
                    check!(lf::lensed_scene_track_backward(e, threshold, last_frame as u32), "backward tracking");
                } else {
                    debug_log(|| format!("track frame {frame}: later frame {t} was not read"));
                }
                t -= 1;
            }
            check!(lf::lensed_scene_set_plate(e, w as u32, h as u32, 3, s.plate.as_ptr(), colorspace), "plate");
            check!(lf::lensed_scene_set_frame(e, frame as u32), "frame");
            check!(lf::lensed_scene_track_backward(e, threshold, last_frame as u32), "backward tracking");
        }
        check!(lf::lensed_scene_set_frame(e, frame as u32), "frame");
    }
    check!(lf::lensed_scene_set_plate(e, w as u32, h as u32, 3, s.plate.as_ptr(), colorspace), "plate");
    if reads_plate(sources) {
        let mut count = 0usize;
        check!(lf::lensed_scene_extract_emitters(e, threshold, tracking as i32, std::ptr::null_mut(), 0, &mut count), "source extraction");
        if log_path().is_some() {
            let stat_start = Instant::now();
            let peak = s.plate.iter().fold(0.0f32, |m, v| m.max(*v));
            let sum: f64 = s.plate.iter().map(|v| *v as f64).sum();
            debug_log(|| format!("frame {frame}: plate sum {sum:.6e}, peak {peak}, {count} sources at threshold {threshold}"));
            logging += stat_start.elapsed();
        }
    }
    if sources == SOURCES_PLATE_3D && !scene_lights.is_empty() {
        let c = cstring(&scene_lights);
        let mut count = 0usize;
        check!(lf::lensed_scene_add_scene_lights(e, c.as_ptr(), &mut count), "3D scene");
    } else if sources == SOURCES_3D {
        if scene_lights.is_empty() {
            check!(lf::lensed_scene_set_emitters(e, std::ptr::null(), 0), "3D scene");
        } else {
            let c = cstring(&scene_lights);
            let mut count = 0usize;
            check!(lf::lensed_scene_set_scene_lights(e, c.as_ptr(), &mut count), "3D scene");
        }
    }
    // The manual source: a disk of its size around its position at its brightness, added after the tracked plate sources.
    // After Effects hands the position in pixels of the downsampled layer from the top left, and the size is scaled by the downsample factor.
    if let Some((x, y, brightness, size)) = light {
        let cx = x - plate_origin.left as f64;
        let cy = y - plate_origin.top as f64;
        let r = (size * ds.0).max(0.5);
        check!(lf::lensed_scene_add_manual_source(e, cx, cy, r, brightness, brightness, brightness, 0), "manual source");
    }
    if tracking && log_path().is_some() {
        let mut n = 0usize;
        unsafe { lf::lensed_scene_tracked_sources(e, std::mem::size_of::<lf::LensedTrackedSource>(), std::ptr::null_mut(), 0, &mut n) };
        let mut list = vec![lf::LensedTrackedSource::default(); n];
        if n > 0 {
            unsafe { lf::lensed_scene_tracked_sources(e, std::mem::size_of::<lf::LensedTrackedSource>(), list.as_mut_ptr(), n, &mut n) };
        }
        let carried = list.iter().filter(|t| t.carried != 0).count();
        let mut largest = list.clone();
        largest.sort_by(|a, b| b.radius.partial_cmp(&a.radius).unwrap_or(std::cmp::Ordering::Equal));
        for (k, t) in largest.iter().take(3).enumerate() {
            debug_log(|| {
                format!(
                    "  source {k}: x {:.1} y {:.1} radius {:.2} px, {}, carried {:.0} frames, fade {:.3}",
                    t.x,
                    t.y,
                    t.radius,
                    if t.carried != 0 { "carried" } else { "seen" },
                    t.carried_frames,
                    t.fade
                )
            });
        }
        debug_log(|| format!("frame {frame}: tracked sources {}, carried {carried}, frames read {read_frames}", list.len()));
    }

    // Only the output layer is read back from the GPU; beauty, the plate, and a light layer alone are the engine's composite with the other gains at zero.
    // Response, noise, and grain come from the sum the composite adds them to, plate included, so each is read as it is with the composite's gains and takes its own gain here.
    let mut layer = "composite".to_string();
    let mut layer_gain = 1.0f32;
    if output_mode == 1 {
        for (i, gain) in gains.iter_mut().enumerate() {
            if g.layer_mix[i] == "plate" {
                gain.gain = 0.0;
            }
        }
    } else if output_mode >= 2 && output_mode - 2 < g.layers.len() {
        let k = output_mode - 2;
        let mix = g.layer_mix[k].as_str();
        if mix == "difference" {
            layer_gain = float_at(params, gain_key(&g.layers[k])) as f32;
            layer = g.layers[k].clone();
        } else if mix == "light" || mix == "plate" {
            let gain = float_at(params, gain_key(&g.layers[k])) as f32;
            for (i, gn) in gains.iter_mut().enumerate() {
                gn.gain = if i == k { gain } else { 0.0 };
            }
        } else {
            layer = g.layers[k].clone();
        }
    }
    let layer_c = cstring(&layer);
    let layers = [layer_c.as_ptr()];
    let view = lf::LensedView {
        exposure,
        use_rig_exposure: 0,
        per_ghost: 0,
        gains: gains.as_ptr(),
        gain_count: gains.len(),
        cancel: Some(abort_requested),
        cancel_user: in_data.as_ptr() as *mut std::ffi::c_void,
        layers: layers.as_ptr(),
        layer_count: 1,
    };
    let status = unsafe { lf::lensed_render(e, &view) };
    if status == lf::LENSED_CANCELLED {
        return Err(Failure::Cancel);
    }
    check!(status, "render");
    let (mut lw, mut lh, mut lc) = (0u32, 0u32, 0u32);
    let st = unsafe { lf::lensed_layer_get(e, layer_c.as_ptr(), &mut lw, &mut lh, &mut lc, std::ptr::null_mut(), 0) };
    let mut pixels = std::mem::take(&mut s.pixels);
    if st == lf::LENSED_NOT_FOUND && output_mode >= 2 {
        // A layer whose section the rig has off is not drawn; its output is what the composite takes from it: nothing, or for a mask (the dust map) no change.
        let mask = g.layer_mix[output_mode - 2] == "mask";
        pixels.clear();
        pixels.resize(w * h * 3, if mask { 1.0 } else { 0.0 });
        lw = w as u32;
        lh = h as u32;
    } else {
        if st != lf::LENSED_OK {
            s.pixels = pixels;
            return Err(engine_failure(&layer));
        }
        pixels.resize(lw as usize * lh as usize * lc as usize, 0.0);
        let st = unsafe { lf::lensed_layer_get(e, layer_c.as_ptr(), &mut lw, &mut lh, &mut lc, pixels.as_mut_ptr(), pixels.len()) };
        if st != lf::LENSED_OK {
            s.pixels = pixels;
            return Err(engine_failure(&layer));
        }
        if layer_gain != 1.0 {
            pixels.iter_mut().for_each(|v| *v *= layer_gain);
        }
    }
    if lw as usize != w || lh as usize != h {
        s.pixels = pixels;
        return Err(Failure::Error("the layer size differs from the source".to_string()));
    }
    let drawn = Instant::now();
    // With LENSED_PROFILE set the engine keeps the time of each of its stages, and the log lists the longest.
    if log_path().is_some() && lensed_core::profile::enabled() {
        let mut stages: Vec<(String, f64)> = lensed_core::profile::take().into_iter().filter(|(name, _)| !name.starts_with("count.")).collect();
        stages.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        debug_log(|| format!("frame {frame} stages: {}", stages.iter().take(28).map(|(name, ms)| format!("{name} {ms:.1}")).collect::<Vec<_>>().join(", ")));
    }
    if log_path().is_some() {
        let sum: f64 = pixels.iter().map(|v| *v as f64).sum();
        debug_log(|| {
            format!(
                "render frame {frame}: {w} by {h}, {} bpc, colorspace {colorspace_choice}, threshold {threshold}, output {layer}, sum {sum:.9e}, {:.0} ms",
                source.bit_depth(),
                start.elapsed().as_secs_f64() * 1000.0
            )
        });
    }
    if in_data.interact().abort().is_err() {
        s.pixels = pixels;
        return Err(Failure::Cancel);
    }
    // The output's alpha is the layer's alpha in the composite and 1 for the other outputs.
    let composite = output_mode == 0;
    let write_start = Instant::now();
    write_output(output, &pixels, w, h, transfer, if composite { Some(source) } else { None });
    s.pixels = pixels;
    debug_log(|| {
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        format!(
            "frame {frame} times: waited for the engine {:.0} ms, parameters and rig {:.0} ms, plate copy {:.0} ms, engine {:.0} ms, output copy {:.0} ms",
            ms(locked - start),
            ms(copy_start - locked),
            ms(copied - copy_start),
            ms((drawn - copied).saturating_sub(logging)),
            ms(write_start.elapsed())
        )
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raw_depth_value_is_read_as_stored() {
        let p = [0.5, 5.0, 10.0, 20.0];
        assert_eq!([0, 1, 2, 3].map(|c| depth_mm(p, c, Transfer::Linear, 1000.0, false)), [5000.0, 10000.0, 20000.0, 500.0]);
        assert!((depth_mm(p, 4, Transfer::Linear, 1.0, false) - 9.659).abs() < 1e-5);
        assert_eq!(depth_mm([1.0, 0.2, 0.0, 0.0], 0, Transfer::Linear, 1000.0, true), 5000.0);
        assert_eq!(depth_mm([1.0, 0.0, 0.0, 0.0], 0, Transfer::Linear, 1000.0, true), f32::INFINITY);
    }

    #[test]
    fn a_depth_value_is_decoded_as_the_plate_is() {
        // A depth of 5 m as a project without a working space hands it over, and an alpha, which holds no curve.
        let stored = 5.0f32.powf(1.0 / 2.4);
        let p = [0.5, stored, 0.0, 0.0];
        assert!((depth_mm(p, 0, transfer_of(COLORSPACE_DEFAULT), 1000.0, false) - 5000.0).abs() < 0.01);
        assert_eq!(depth_mm(p, 3, transfer_of(COLORSPACE_DEFAULT), 1000.0, false), 500.0);
    }
}
