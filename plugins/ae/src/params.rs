// The effect's parameters: their setup, arranged as the OpenFX plugin's groups, and the rig field view kept on the rig state when the user changes one.

use crate::*;
use ae::{ParamFlag, ParamUIFlags};

// A limit a field does not have, as an After Effects slider takes it.
const NO_LIMIT: f64 = 1e10;

// The name of a 3D double field's component parameter.
pub fn component_key(f: &RigField, k: usize) -> Pk {
    key(&format!("{}_{}", f.name, k))
}

// The label of a component parameter: the channel's name before the unit, as "Radius red (um)".
fn component_label(f: &RigField, k: usize) -> String {
    let channel = ["red", "green", "blue"][k];
    match f.label.find(" (") {
        Some(i) => format!("{} {}{}", &f.label[..i], channel, &f.label[i..]),
        None => format!("{} {}", f.label, channel),
    }
}

// The menu labels of the lens library: a label's category separator becomes a colon, since After Effects splits menu items at "|".
pub fn lens_options() -> Vec<String> {
    let mut out: Vec<String> = globals().library.iter().map(|e| e.label.replace("  |  ", ": ").replace('|', "/")).collect();
    out.push("Custom rig file...".to_string());
    out
}

fn precision_of(lo: f64, hi: f64) -> i16 {
    let span = (hi - lo).abs();
    if span <= 2.0 {
        3
    } else if span <= 20.0 {
        2
    } else if span <= 2000.0 {
        1
    } else {
        0
    }
}

fn limit(x: f64) -> f32 {
    x.clamp(-NO_LIMIT, NO_LIMIT) as f32
}

fn float_def(def: f64, lo: f64, hi: f64, display_lo: f64, display_hi: f64, precision: i16) -> ae::FloatSliderDef<'static> {
    ae::FloatSliderDef::setup(|f| {
        f.set_valid_min(limit(lo));
        f.set_valid_max(limit(hi));
        f.set_slider_min(limit(display_lo.max(lo)));
        f.set_slider_max(limit(display_hi.min(hi)));
        f.set_default(def);
        f.set_value(def);
        f.set_precision(precision);
    })
}

// Each argument is a field of the slider.
#[allow(clippy::too_many_arguments)]
fn add_float(params: &mut ae::Parameters<Pk>, k: Pk, label: &str, def: f64, lo: f64, hi: f64, display_lo: f64, display_hi: f64) -> Result<(), Error> {
    params.add(k, label, float_def(def, lo, hi, display_lo, display_hi, precision_of(display_lo, display_hi)))
}

fn add_check(params: &mut ae::Parameters<Pk>, k: Pk, label: &str, def: bool, flags: ParamFlag) -> Result<(), Error> {
    params.add_with_flags(
        k,
        label,
        ae::CheckBoxDef::setup(|f| {
            f.set_default(def);
            f.set_value(def);
        }),
        flags,
        ParamUIFlags::empty(),
    )
}

fn add_popup(params: &mut ae::Parameters<Pk>, k: Pk, label: &str, options: &[&str], def: usize, flags: ParamFlag) -> Result<(), Error> {
    params.add_with_flags(
        k,
        label,
        ae::PopupDef::setup(|f| {
            f.set_options(options);
            f.set_default(def as i32 + 1);
            f.set_value(def as i32 + 1);
        }),
        flags,
        ParamUIFlags::empty(),
    )
}

fn add_button(params: &mut ae::Parameters<Pk>, k: Pk, label: &str, text: &str) -> Result<(), Error> {
    params.add(
        k,
        label,
        ae::ButtonDef::setup(|f| {
            f.set_label(text);
        }),
    )
}

// Words of a layer or view row name, as the app's quick panel names its rows: camel case split into lower case words, and dust as sensor dust.
pub fn words_of(name: &str) -> String {
    if name == "dust" {
        return "sensor dust".to_string();
    }
    let mut s = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            s.push(' ');
            s.push(c.to_ascii_lowercase());
        } else {
            s.push(c);
        }
    }
    s
}

pub fn label_of(name: &str) -> String {
    let s = words_of(name);
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + c.as_str(),
        None => s,
    }
}

pub fn enable_key(name: &str) -> Pk {
    key(&format!("{name}Enable"))
}

pub fn gain_key(name: &str) -> Pk {
    key(&format!("{name}Gain"))
}

fn end_key(k: Pk) -> Pk {
    key(&format!("{}_end", k.0))
}

pub(crate) fn pixel8(rgb: [f64; 3]) -> ae::Pixel8 {
    let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    ae::Pixel8 { alpha: 255, red: c(rgb[0]), green: c(rgb[1]), blue: c(rgb[2]) }
}

// Defines the parameter of a rig field, its default the JSON value `def` in the rig's unit; fields do not animate, and the plugin supervises them.
fn add_field(params: &mut ae::Parameters<Pk>, f: &RigField, def: &str) -> Result<(), Error> {
    let flags = || ParamFlag::CANNOT_TIME_VARY | ParamFlag::SUPERVISE;
    let lo = if f.min[0] == FIELD_NO_MIN { -NO_LIMIT } else { f.min[0] };
    let hi = if f.max[0] == FIELD_NO_MAX { NO_LIMIT } else { f.max[0] };
    let k = key(f.name);
    match f.kind {
        b'f' | b'i' => {
            let v = json_number(def).map(|v| v * f.factor).unwrap_or(0.0);
            let v = if f.kind == b'i' { v.round() } else { v };
            let precision = if f.kind == b'i' { 0 } else { precision_of(f.display_min, f.display_max) };
            params.add_with_flags(k, f.label, float_def(v, lo, hi, f.display_min, f.display_max, precision), flags(), ParamUIFlags::empty())
        }
        b'b' => add_check(params, k, f.label, def == "true", flags()),
        b'c' => {
            let c = &RIG_FIELD_CHOICES[f.choices as usize];
            let index = c.values.iter().position(|v| json_equal(v, def)).unwrap_or(0);
            add_popup(params, k, f.label, c.labels, index, flags())
        }
        b'r' => {
            let xs = json_numbers(def).filter(|x| x.len() == 3).unwrap_or(vec![1.0, 1.0, 1.0]);
            params.add_with_flags(
                k,
                f.label,
                ae::ColorDef::setup(|c| {
                    let p = pixel8([xs[0] * f.factor, xs[1] * f.factor, xs[2] * f.factor]);
                    c.set_default(p);
                    c.set_value(p);
                }),
                flags(),
                ParamUIFlags::empty(),
            )
        }
        _ => {
            let xs = json_numbers(def).filter(|x| x.len() == 3).unwrap_or(vec![0.0, 0.0, 0.0]);
            // kk indexes the limits and the default of each component.
            #[allow(clippy::needless_range_loop)]
            for kk in 0..3 {
                let lo = if f.min[kk] == FIELD_NO_MIN { -NO_LIMIT } else { f.min[kk] };
                let hi = if f.max[kk] == FIELD_NO_MAX { NO_LIMIT } else { f.max[kk] };
                let label = component_label(f, kk);
                params.add_with_flags(
                    component_key(f, kk),
                    &label,
                    float_def(xs[kk] * f.factor, lo, hi, f.display_min.max(lo), f.display_max, precision_of(f.display_min, f.display_max)),
                    flags(),
                    ParamUIFlags::empty(),
                )?;
            }
            Ok(())
        }
    }
}

// Defines every parameter, arranged as the OpenFX plugin's panel: Lens, Reset to lens, Open in Lensed, then a group per tab of the Nuke node with a group per section.
pub fn setup(params: &mut ae::Parameters<Pk>, _in_data: InData) -> Result<(), Error> {
    let g = globals();
    let defaults = &g.defaults;
    let options = lens_options();
    let option_refs: Vec<&str> = options.iter().map(|s| s.as_str()).collect();
    let start = start_rig(&lenses_dir());
    let lens_default = g.library.iter().position(|e| e.rel == start).unwrap_or(g.library.len());
    let supervised = || ParamFlag::SUPERVISE | ParamFlag::CANNOT_TIME_VARY;

    add_popup(params, P_LENS, "Lens", &option_refs, lens_default, supervised())?;
    add_button(params, P_RESET, "Reset to lens", "Reset")?;
    add_button(params, P_OPEN_APP, "Open in Lensed", "Open...")?;
    // The warnings of the last render, one per row, in rows that cannot be edited (show_warnings).
    params.add_group(Pk("warningsGroup"), end_key(Pk("warningsGroup")), "Warnings", false, |params| {
        for (i, k) in P_WARNINGS.iter().enumerate() {
            params.add_with_flags(
                *k,
                if i == 0 { "None" } else { " " },
                ae::CheckBoxDef::setup(|f| {
                    f.set_default(false);
                    f.set_value(false);
                }),
                ParamFlag::CANNOT_TIME_VARY,
                ParamUIFlags::DISABLED,
            )?;
        }
        Ok(())
    })?;

    // A view row that is not a layer and not lens blur (hood, sensor response) is a section row under the lens.
    // Every row is supervised: a row the user switches writes its effect's switches into the rig state.
    let section_row = |params: &mut ae::Parameters<Pk>, name: &str| add_check(params, enable_key(name), &label_of(name), row_default(name), ParamFlag::SUPERVISE);

    params.add_group(Pk("tab_lensed"), end_key(Pk("tab_lensed")), "Lensed", false, |params| {
        params.add_group(Pk("section_lens"), end_key(Pk("section_lens")), "Lens", false, |params| {
            add_button(params, P_RIG_FILE, "Rig file", "Choose...")?;
            for name in &g.view_rows {
                if !g.layers.contains(name) && name != "lensBlur" {
                    section_row(params, name)?;
                }
            }
            // The rig fields of the Lensed tab (the f-number and the zoom) sit in its Lens group, under the section rows.
            for (i, f) in RIG_FIELDS.iter().enumerate() {
                if RIG_SECTIONS[f.section].tab == "Lensed" {
                    add_field(params, f, &defaults[g.field_query[i]])?;
                }
            }
            // The lens's nominal squeeze, read only under the rig fields: a property of the lens file, not a rig override, set on each sync.
            params.add_with_flags(P_LENS_SQUEEZE, LENS_SQUEEZE_LABEL, float_def(1.0, 0.0, 100.0, 1.0, 2.0, 3), ParamFlag::CANNOT_TIME_VARY, ParamUIFlags::DISABLED)?;
            Ok(())
        })?;
        // The focus: from the rig, from a distance or a depth that animate, or from the depth under a point of the comp.
        params.add_group(Pk("section_focus"), end_key(Pk("section_focus")), "Focus", false, |params| {
            add_popup(params, P_FOCUS_FROM, "Focus from", &FOCUS_FROM_LABELS, FOCUS_RIG as usize, ParamFlag::CANNOT_TIME_VARY)?;
            add_float(params, P_FOCUS_DISTANCE, "Focus (mm)", 3000.0, 1e-6, FOCUS_INFINITY_MM, 100.0, 100000.0)?;
            add_float(params, P_FOCUS_DEPTH, "Focus depth (mm)", 3000.0, 1e-6, FOCUS_INFINITY_MM, 100.0, 100000.0)?;
            params.add(
                P_FOCUS_POINT,
                "Focus point",
                ae::PointDef::setup(|p| {
                    p.set_default((50.0, 50.0));
                    p.set_restrict_bounds(false);
                }),
            )
        })?;
        params.add_group(Pk("section_look"), end_key(Pk("section_look")), "Look", false, |params| {
            add_float(params, P_EXPOSURE, "Exposure", 0.0, -20.0, 20.0, -5.0, 5.0)?;
            add_check(params, P_FLARE_TINT, "Flare tint", false, ParamFlag::empty())?;
            params.add(
                P_FLARE_TINT_COLOR,
                "Flare tint color",
                ae::ColorDef::setup(|c| {
                    c.set_default(pixel8([1.0, 1.0, 1.0]));
                    c.set_value(pixel8([1.0, 1.0, 1.0]));
                }),
            )?;
            let mut outputs = vec!["Composite".to_string(), "Beauty".to_string()];
            outputs.extend(g.layers.iter().cloned());
            let outputs: Vec<&str> = outputs.iter().map(|s| s.as_str()).collect();
            add_popup(params, P_OUTPUT, "Output", &outputs, 0, ParamFlag::CANNOT_TIME_VARY)?;
            add_float(params, P_GHOST_SCALE, "Ghost resolution", 0.0, 0.0, 1.0, 0.0, 1.0)
        })?;
        params.add_group(Pk("section_sources"), end_key(Pk("section_sources")), "Sources", false, |params| {
            // The first look's sources: the plate when it takes the plate's sources, else the manual source alone.
            let sources = if FIRST_LOOK_PLATE { SOURCES_PLATE } else { SOURCES_MANUAL };
            add_popup(params, P_SOURCES, "Sources", &SOURCES_LABELS, sources as usize, ParamFlag::CANNOT_TIME_VARY | ParamFlag::SUPERVISE)?;
            add_float(params, P_THRESHOLD, "Threshold", 1.0, 0.0, 1e9, 0.0, 20.0)?;
            add_float(params, P_SOURCE_GAIN, "Gain", 1.0, 0.0, 1e9, 0.0, 100.0)?;
            add_check(params, P_LIGHT, "Add manual source", FIRST_LOOK_MANUAL, ParamFlag::empty())?;
            add_check(params, P_TRACK, "Track sources", false, ParamFlag::CANNOT_TIME_VARY)?;
            // The manual source starts at the first look's place (a point default is in percent of the layer from its top left), the scene schema's manual intensity, and the first look's radius.
            let (x, y) = manual_position_default();
            params.add(
                P_LIGHT_POSITION,
                "Position",
                ae::PointDef::setup(|p| {
                    p.set_default((x, y));
                    p.set_restrict_bounds(false);
                }),
            )?;
            add_float(params, P_LIGHT_BRIGHTNESS, "Brightness", MANUAL_INTENSITY, 0.0, 1e9, 0.0, 10000f64.max(2.0 * MANUAL_INTENSITY))?;
            add_float(params, P_LIGHT_SIZE, "Size", FIRST_LOOK_MANUAL_SIZE_PX, 0.5, 1000.0, 0.5, 50.0)
        })?;
        // The Layers rows in the order of the Nuke node's Layers section: the plate, lens blur, then the registry layers; a layer the node has no row for comes last.
        params.add_group(Pk("layersGroup"), end_key(Pk("layersGroup")), "Layers", false, |params| {
            let mut rows: Vec<String> = vec!["plate".to_string(), "lensBlur".to_string()];
            rows.extend(g.layers.iter().filter(|n| *n != "plate" && *n != "response").cloned());
            for n in &g.layers {
                if !rows.contains(n) {
                    rows.push(n.clone());
                }
            }
            for name in &rows {
                if !g.layers.contains(name) {
                    if g.view_rows.contains(name) {
                        section_row(params, name)?;
                    }
                    continue;
                }
                add_check(params, enable_key(name), &label_of(name), row_default(name), ParamFlag::SUPERVISE)?;
                add_float(params, gain_key(name), &format!("{} gain", label_of(name)), 1.0, 0.0, 1e6, 0.0, 4.0)?;
            }
            // Switch sections is hidden: a saved project's value is read once by the conversion of its rows (convert_rows).
            params.add_with_flags(
                P_VIEW_ROWS,
                "Switch sections",
                ae::CheckBoxDef::setup(|f| {
                    f.set_default(false);
                    f.set_value(false);
                }),
                ParamFlag::CANNOT_TIME_VARY,
                ParamUIFlags::INVISIBLE,
            )
        })
    })?;

    // Defines the rig field parameters of the sections of a tab, each under its section's group.
    let rig_sections = |params: &mut ae::Parameters<Pk>, tab: &str| -> Result<(), Error> {
        for (s, section) in RIG_SECTIONS.iter().enumerate() {
            if section.tab != tab {
                continue;
            }
            params.add_group(key(section.name), end_key(key(section.name)), section.label, true, |params| {
                for (i, f) in RIG_FIELDS.iter().enumerate() {
                    if f.section == s {
                        add_field(params, f, &defaults[g.field_query[i]])?;
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    };

    params.add_group(Pk("tab_sources"), end_key(Pk("tab_sources")), "Sources", true, |params| {
        params.add_group(Pk("section_input"), end_key(Pk("section_input")), "Input", true, |params| {
            add_popup(params, P_PLATE_SQUEEZE, "Plate", &PLATE_SQUEEZE_LABELS, 0, ParamFlag::CANNOT_TIME_VARY)?;
            add_popup(params, P_COLORSPACE, "Colorspace", &COLORSPACE_LABELS, COLORSPACE_DEFAULT as usize, ParamFlag::CANNOT_TIME_VARY)
        })?;
        // The depth image of the depth of field: a channel of another layer of the comp, stretched to this layer, in the unit chosen.
        params.add_group(Pk("section_depth"), end_key(Pk("section_depth")), "Depth layers", true, |params| {
            params.add(P_DEPTH_LAYER, "Depth layer", ae::LayerDef::new())?;
            add_popup(params, P_DEPTH_CHANNEL, "Depth channel", &DEPTH_CHANNEL_LABELS, 0, ParamFlag::CANNOT_TIME_VARY)?;
            add_popup(params, P_DEPTH_UNIT, "Depth unit", &DEPTH_UNIT_LABELS, DEPTH_UNIT_DEFAULT, ParamFlag::CANNOT_TIME_VARY)?;
            add_check(params, P_DEPTH_INVERSE, "Inverse depth", false, ParamFlag::CANNOT_TIME_VARY)
        })?;
        params.add_group(Pk("section_3d_scene"), end_key(Pk("section_3d_scene")), "3D scene", true, |params| {
            add_button(params, P_SCENE_LIGHTS, "Scene lights", "Choose...")?;
            add_float(params, P_CAMERA_APERTURE, "Camera aperture", 0.0, 0.0, 1000.0, 0.0, 100.0)?;
            add_float(params, P_CAMERA_FOCAL, "Camera focal length", 0.0, 0.0, 100000.0, 0.0, 300.0)?;
            add_float(params, P_SCENE_UNIT, "Scene unit", 0.0, 0.0, 1e6, 0.0, 1000.0)?;
            add_popup(params, P_CAMERA_FIT, "Lens fit", &CAMERA_FIT_LABELS, 0, ParamFlag::CANNOT_TIME_VARY)
        })?;
        params.add_group(Pk("trackGroup"), end_key(Pk("trackGroup")), "Tracking", true, |params| {
            add_button(params, P_RETRACK, "Retrack", "Retrack")?;
            for t in TRACK_PARAMS {
                match t.kind {
                    b'b' => add_check(params, Pk(t.name), t.label, t.def != 0.0, ParamFlag::CANNOT_TIME_VARY)?,
                    b'i' => params.add_with_flags(
                        Pk(t.name),
                        t.label,
                        float_def(t.def, t.lo, t.hi, t.display_lo, t.display_hi, 0),
                        ParamFlag::CANNOT_TIME_VARY,
                        ParamUIFlags::empty(),
                    )?,
                    _ => params.add_with_flags(
                        Pk(t.name),
                        t.label,
                        float_def(t.def, t.lo, t.hi, t.display_lo, t.display_hi, precision_of(t.display_lo, t.display_hi)),
                        ParamFlag::CANNOT_TIME_VARY,
                        ParamUIFlags::empty(),
                    )?,
                }
            }
            Ok(())
        })?;
        rig_sections(params, "Sources")
    })?;

    params.add_group(Pk("tab_lens"), end_key(Pk("tab_lens")), "Lens", true, |params| {
        let mut labels: Vec<&str> = BARREL_PRESETS.iter().map(|p| p.label).collect();
        labels.push(CUSTOM_PRESET);
        add_popup(params, P_BARREL_PRESET, "Barrel preset", &labels, match_preset(BARREL_PRESETS, BARREL_PRESET_CONDITIONS, defaults), supervised())?;
        rig_sections(params, "Lens")
    })?;
    params.add_group(Pk("tab_flare"), end_key(Pk("tab_flare")), "Flare", true, |params| rig_sections(params, "Flare"))?;
    params.add_group(Pk("tab_contamination"), end_key(Pk("tab_contamination")), "Contamination", true, |params| {
        let mut labels: Vec<&str> = CONTAMINATION_PRESETS.iter().map(|p| p.label).collect();
        labels.push(CUSTOM_PRESET);
        add_popup(
            params,
            P_CONTAMINATION_PRESET,
            "Preset",
            &labels,
            match_preset(CONTAMINATION_PRESETS, CONTAMINATION_PRESET_CONDITIONS, defaults),
            supervised(),
        )?;
        rig_sections(params, "Contamination")
    })?;
    params.add_group(Pk("tab_sensor"), end_key(Pk("tab_sensor")), "Sensor", true, |params| rig_sections(params, "Sensor"))?;

    params.add_group(Pk("flickerGroup"), end_key(Pk("flickerGroup")), "Flicker", true, |params| {
        for f in FLICKER_PARAMS {
            match f.kind {
                b'b' => add_check(params, Pk(f.name), f.label, f.def != 0.0, ParamFlag::empty())?,
                b'i' => params.add(Pk(f.name), f.label, float_def(f.def, f.lo, f.hi, f.display_lo, f.display_hi, 0))?,
                b'l' => add_popup(params, Pk(f.name), f.label, FLICKER_LINE_LABELS, f.def as usize, ParamFlag::empty())?,
                _ => add_float(params, Pk(f.name), f.label, f.def, f.lo, f.hi, f.display_lo, f.display_hi)?,
            }
        }
        Ok(())
    })?;
    // After Effects finds the parameters of a saved project by their places, so a parameter added later goes after every other.
    let (lo, hi) = (MEMORY_SHARE_MIN, MEMORY_SHARE_MAX);
    params.add_with_flags(P_MEMORY_SHARE, "GPU memory share", float_def(MEMORY_SHARE_DEFAULT, lo, hi, lo, hi, precision_of(lo, hi)), ParamFlag::CANNOT_TIME_VARY, ParamUIFlags::empty())?;
    add_check(params, P_DEPTH_RAW, "Raw depth", false, ParamFlag::CANNOT_TIME_VARY)?;

    Ok(())
}

// The default of a row's switch: a view row starts as the default rig has its effect, or on when the first look switches it on; the plate and a layer with no view row start on.
pub fn row_default(name: &str) -> bool {
    let g = globals();
    if !g.view_rows.iter().any(|n| n == name) {
        return true;
    }
    FIRST_LOOK_ROWS_ON.contains(&name) || row_index(name).is_some_and(|k| g.default_rows[k])
}

// The default of the manual source's position in percent of the layer from its top left: the first look's fraction of the frame from its bottom left.
pub fn manual_position_default() -> (f32, f32) {
    ((FIRST_LOOK_MANUAL_FRAME[0] * 100.0) as f32, ((1.0 - FIRST_LOOK_MANUAL_FRAME[1]) * 100.0) as f32)
}

// ---- The effect switches ----

// The view rows the engine lets switch a rig section off but not on (VIEW_ROWS of lensed-session): a saved project with Switch sections on renders them as the row and the rig's own.
const ONLY_OFF_ROWS: [&str; 5] = ["contamination", "edgeScatter", "noise", "grain", "sensorResponse"];

// Each view row's switch as the one time conversion sets it, from the rows' switches (in the order of the view rows), Switch sections, and the rows the rig has on (rows_on).
// Switch sections off: a layer row gated the composite over the rig's section, and a row with no layer did nothing.
// Switch sections on: a row set its section, except a row that only switched off what the rig had on.
pub fn converted_rows(names: &[String], layers: &[String], enable: &[bool], switch_sections: bool, on: &[bool]) -> Vec<bool> {
    names
        .iter()
        .zip(enable.iter())
        .map(|(name, &shown)| {
            let rig = row_index(name).is_some_and(|k| on[k]);
            if !switch_sections {
                if layers.contains(name) { shown && rig } else { rig }
            } else if ONLY_OFF_ROWS.contains(&name.as_str()) {
                shown && rig
            } else {
                shown
            }
        })
        .collect()
}

// Merges a patch into a rig state's overrides; false when it does not merge.
fn merge(doc: &mut RigDoc, patch: &str) -> bool {
    match merge_overrides(&doc.rig_text(), &doc.overrides, patch) {
        Some(m) => {
            doc.overrides = m;
            true
        }
        None => false,
    }
}

// Writes a row's effect on or off as rig overrides of a rig state, as switchRow of core/switches.js writes it.
// On: the row's switches, its ROW_ON fields, the edge finish while the rig names none, and the wear level while no contamination component is on; a section the rig leaves out takes its defaults when the rig normalizes, and lensed_rig_overrides_merge gives a new depth of field section the quality it rendered with.
// Off: the row's switches that are on.
pub fn switch_row(doc: &mut RigDoc, key: &str, on: bool) {
    let Some(k) = row_index(key) else { return };
    let paths: Vec<&str> = ROW_SWITCHES[k].paths.split(' ').filter(|p| !p.is_empty()).collect();
    let rig = doc.rig_text();
    let query: Vec<&str> = paths.iter().copied().chain(CONTAMINATION_PATHS.iter().copied()).collect();
    let Some(values) = values_of(&rig, &doc.overrides, &query) else { return };
    if !on {
        for (p, v) in paths.iter().zip(values.iter()) {
            if v == "true" && !merge(doc, &patch_of(p, "false")) {
                return;
            }
        }
        return;
    }
    let finish = rows_on(&rig, &doc.overrides).is_some_and(|r| r[ROW_SWITCHES.len()]);
    let component = values[paths.len()..].iter().any(|v| v == "true");
    for p in &paths {
        if !merge(doc, &patch_of(p, "true")) {
            return;
        }
    }
    for f in ROW_ON_FIELDS.iter().filter(|f| f.key == key) {
        if !merge(doc, &patch_of(f.path, f.value)) {
            return;
        }
    }
    if key == "edgeScatter" && !finish {
        merge(doc, &patch_of("lens.edgeFinish", EDGE_SCATTER_FINISH));
    }
    if key == "contamination" && !component {
        merge(doc, CONTAMINATION_WEAR_PATCH);
    }
}

// The first look of a new instance: its rows are converted, and each first look row the rig has off writes its switches on (the rows' switches start on by their defaults, row_default).
pub fn first_look(doc: &mut RigDoc) {
    doc.rows = ROWS_VERSION;
    let Some(on) = rows_on(&doc.rig_text(), &doc.overrides) else { return };
    for key in FIRST_LOOK_ROWS_ON {
        if row_index(key).is_some_and(|k| !on[k]) {
            switch_row(doc, key, true);
        }
    }
}

// Converts the rows of a saved project once (RigDoc rows): each view row's switch as converted_rows sets it; a row whose switches are rig field parameters and that the conversion switches off writes them off; `keep` names a parameter the user just changed, which keeps its value.
pub fn convert_rows(doc: &mut RigDoc, params: &mut ae::Parameters<Pk>, keep: Option<Pk>) {
    if doc.rows >= ROWS_VERSION {
        return;
    }
    let g = globals();
    let Some(on) = rows_on(&doc.rig_text(), &doc.overrides) else { return };
    let switch_sections = check_value(params, P_VIEW_ROWS);
    let enable: Vec<bool> = g.view_rows.iter().map(|n| check_value(params, enable_key(n))).collect();
    let rows = converted_rows(&g.view_rows, &g.layers, &enable, switch_sections, &on);
    debug_log(|| format!("convert rows: switch sections {switch_sections}"));
    for (name, &shown) in g.view_rows.iter().zip(rows.iter()) {
        if keep == Some(enable_key(name)) {
            continue;
        }
        set_check(params, enable_key(name), shown);
        if !shown && (name == "sensorResponse" || name == "contamination") && row_index(name).is_some_and(|k| on[k]) {
            switch_row(doc, name, false);
        }
    }
    doc.rows = ROWS_VERSION;
}

// ---- The rig field view ----

pub(crate) fn float_value(params: &ae::Parameters<Pk>, k: Pk) -> f64 {
    params.get(k).ok().and_then(|p| p.as_float_slider().ok().map(|f| f.value())).unwrap_or(0.0)
}

pub(crate) fn check_value(params: &ae::Parameters<Pk>, k: Pk) -> bool {
    params.get(k).ok().and_then(|p| p.as_checkbox().ok().map(|f| f.value())).unwrap_or(false)
}

// A popup's choice, from 0.
pub(crate) fn popup_value(params: &ae::Parameters<Pk>, k: Pk) -> i32 {
    params.get(k).ok().and_then(|p| p.as_popup().ok().map(|f| f.value() - 1)).unwrap_or(0)
}

pub(crate) fn set_float(params: &mut ae::Parameters<Pk>, k: Pk, v: f64) {
    if let Ok(mut p) = params.get_mut(k)
        && let Ok(mut f) = p.as_float_slider_mut()
        && f.value() != v
    {
        f.set_value(v);
    }
}

pub(crate) fn set_check(params: &mut ae::Parameters<Pk>, k: Pk, v: bool) {
    if let Ok(mut p) = params.get_mut(k)
        && let Ok(mut f) = p.as_checkbox_mut()
        && f.value() != v
    {
        f.set_value(v);
    }
}

pub(crate) fn set_popup(params: &mut ae::Parameters<Pk>, k: Pk, choice: i32) {
    if let Ok(mut p) = params.get_mut(k)
        && let Ok(mut f) = p.as_popup_mut()
        && f.value() != choice + 1
    {
        f.set_value(choice + 1);
    }
}

// The value of a field's parameter as JSON in the rig's unit.
fn field_param_json(params: &ae::Parameters<Pk>, f: &RigField) -> String {
    let k = key(f.name);
    match f.kind {
        b'f' => json_double(float_value(params, k) / f.factor),
        b'i' => format!("{}", float_value(params, k).round() as i64),
        b'b' => if check_value(params, k) { "true" } else { "false" }.to_string(),
        b'c' => {
            let c = &RIG_FIELD_CHOICES[f.choices as usize];
            c.values[(popup_value(params, k).max(0) as usize).min(c.values.len() - 1)].to_string()
        }
        b'r' => {
            let rgb = params
                .get(k)
                .ok()
                .and_then(|p| p.as_color().ok().and_then(|c| c.float_value().ok().map(|v| [v.red as f64, v.green as f64, v.blue as f64])))
                .unwrap_or([1.0, 1.0, 1.0]);
            format!("[{},{},{}]", json_double(rgb[0] / f.factor), json_double(rgb[1] / f.factor), json_double(rgb[2] / f.factor))
        }
        _ => {
            let xs: Vec<String> = (0..3).map(|kk| json_double(float_value(params, component_key(f, kk)) / f.factor)).collect();
            format!("[{}]", xs.join(","))
        }
    }
}

// Whether a field's parameter shows the JSON value of the rig's unit.
fn field_param_shows(params: &ae::Parameters<Pk>, f: &RigField, value: &str) -> bool {
    let shown = field_param_json(params, f);
    match f.kind {
        b'f' | b'v' => {
            let (a, b) = if f.kind == b'f' {
                (json_number(&shown).map(|x| vec![x]), json_number(value).map(|x| vec![x]))
            } else {
                (json_numbers(&shown), json_numbers(value))
            };
            match (a, b) {
                (Some(a), Some(b)) if a.len() == b.len() => {
                    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() * f.factor <= 1e-9 * 1.0f64.max((y * f.factor).abs()))
                }
                _ => false,
            }
        }
        // A color parameter holds 8 bits per channel, so it shows a value within half a step.
        b'r' => match (json_numbers(&shown), json_numbers(value)) {
            (Some(a), Some(b)) if a.len() == b.len() => a.iter().zip(b.iter()).all(|(x, y)| ((x - y) * f.factor).abs() <= 0.5 / 255.0 + 1e-6),
            _ => false,
        },
        b'i' => matches!((json_number(&shown), json_number(value)), (Some(x), Some(y)) if x == (y + 0.5).floor()),
        _ => json_equal(&shown, value),
    }
}

// Sets a field's parameter to the JSON value of the rig's unit; a null or a value the parameter cannot hold leaves it.
fn set_field_param(params: &mut ae::Parameters<Pk>, f: &RigField, value: &str) {
    if value == "null" || field_param_shows(params, f, value) {
        return;
    }
    let k = key(f.name);
    match f.kind {
        b'f' => {
            if let Some(v) = json_number(value) {
                set_float(params, k, v * f.factor);
            }
        }
        b'i' => {
            if let Some(v) = json_number(value) {
                set_float(params, k, (v + 0.5).floor());
            }
        }
        b'b' => {
            if value == "true" || value == "false" {
                set_check(params, k, value == "true");
            }
        }
        b'c' => {
            let c = &RIG_FIELD_CHOICES[f.choices as usize];
            if let Some(i) = c.values.iter().position(|v| json_equal(v, value)) {
                set_popup(params, k, i as i32);
            }
        }
        b'r' => {
            if let Some(xs) = json_numbers(value).filter(|x| x.len() == 3)
                && let Ok(mut p) = params.get_mut(k)
                && let Ok(mut c) = p.as_color_mut()
            {
                c.set_value(pixel8([xs[0] * f.factor, xs[1] * f.factor, xs[2] * f.factor]));
            }
        }
        _ => {
            if let Some(xs) = json_numbers(value).filter(|x| x.len() == 3) {
                // kk indexes the limits and the default of each component.
                #[allow(clippy::needless_range_loop)]
                for kk in 0..3 {
                    set_float(params, component_key(f, kk), xs[kk] * f.factor);
                }
            }
        }
    }
}

// The rig path of the Zoom parameter, a field only a lens with lens.zoom has.
const ZOOM_PATH: &str = "lens.zoom.position";

// Sets every rig field parameter, the Lens choice, the two preset choices, and the read only Squeeze to the rig the instance renders with: the rig file under the rig overrides.
pub fn sync(params: &mut ae::Parameters<Pk>, doc: &RigDoc) {
    let g = globals();
    let text = doc.rig_text();
    let Some(values) = field_values(&text, &doc.overrides) else {
        debug_log(|| format!("sync: the rig {} or the overrides do not read", doc.rig_path()));
        return;
    };
    if let Some(squeeze) = lens_squeeze(&text) {
        set_float(params, P_LENS_SQUEEZE, squeeze);
    }
    for (i, f) in RIG_FIELDS.iter().enumerate() {
        set_field_param(params, f, &values[g.field_query[i]]);
    }
    set_popup(params, P_LENS, lens_choice(&g.library, doc) as i32);
    set_popup(params, P_BARREL_PRESET, match_preset(BARREL_PRESETS, BARREL_PRESET_CONDITIONS, &values) as i32);
    set_popup(params, P_CONTAMINATION_PRESET, match_preset(CONTAMINATION_PRESETS, CONTAMINATION_PRESET_CONDITIONS, &values) as i32);
    // The rows whose switches are rig field parameters (sensor response, and contamination with its components) show the rig, once the rows are converted.
    if doc.rows >= ROWS_VERSION
        && let Some(on) = rows_on(&text, &doc.overrides)
    {
        for key in ["sensorResponse", "contamination"] {
            if let Some(k) = row_index(key) {
                set_check(params, enable_key(key), on[k]);
            }
        }
    }
}

// The Lens choice of a rig state: the entry of the menu whose reference or file is RigDoc.rig, else Custom rig file... (the entry after the library's).
pub fn lens_choice(library: &[LensEntry], doc: &RigDoc) -> usize {
    let path = normalized(&doc.rig_path());
    library.iter().position(|e| e.rel == doc.rig || normalized(&e.path) == path).unwrap_or(library.len())
}

// The Warnings row of a Lens choice that is not the rig state's lens, as a project saved with another lens menu restores it: the lens the instance renders, or the lens the library lacks; None when the choice is the rig's.
// After Effects allows no parameter value to change outside a user's change (UPDATE_PARAMS_UI), so the choice is set again at the next change of a parameter (sync).
pub fn lens_note(library: &[LensEntry], doc: &RigDoc, shown: i32) -> Option<String> {
    let want = lens_choice(library, doc);
    if shown == want as i32 {
        return None;
    }
    let stem = crate::report::stem;
    let text = if want < library.len() {
        format!("Renders {}", stem(&library[want].rel))
    } else if doc.resolved_rig_path().ok().is_some_and(|p| std::path::Path::new(&p).is_file()) {
        format!("Renders {}", stem(&doc.rig))
    } else {
        format!("Missing lens: {}", stem(&doc.rig))
    };
    Some(short_warning(&text))
}

// A path as compared with another: forward slashes, and on Windows lower case.
fn normalized(p: &str) -> String {
    let p = p.replace('\\', "/");
    if cfg!(windows) { p.to_lowercase() } else { p }
}

// A rig field edited on its parameter becomes a rig override, unless it is the value the rig renders with; switching a contamination component on also switches the contamination section and its layer row on.
fn field_edited(params: &mut ae::Parameters<Pk>, doc: &mut RigDoc, i: usize) {
    let f = &RIG_FIELDS[i];
    let value = field_param_json(params, f);
    let rig = doc.rig_text();
    if let Some(values) = field_values(&rig, &doc.overrides) {
        let now = &values[globals().field_query[i]];
        // A lens without lens.zoom has no zoom position to override; the render ignores the parameter for it (merge_rig of lensed-session).
        if field_param_shows(params, f, now) || (f.path == ZOOM_PATH && values[globals().zoom_gaps_query] == "null") {
            return;
        }
    }
    let mut patch = patch_of(f.path, &value);
    let component = f.kind == b'b' && value == "true" && f.path.starts_with("contamination.");
    if component {
        patch = format!("{{\"contamination\":{{\"enabled\":true,{}", &patch["{\"contamination\":{".len()..]);
    }
    if let Some(merged) = merge_overrides(&rig, &doc.overrides, &patch) {
        doc.overrides = merged;
        if component {
            set_check(params, enable_key("contamination"), true);
        }
    }
    // A row switch that is a rig field (depthOfField.enabled) switched on also writes the row's ROW_ON fields.
    if value == "true" {
        for row in ROW_SWITCHES.iter().filter(|r| r.paths.split(' ').any(|p| p == f.path)) {
            for on in ROW_ON_FIELDS.iter().filter(|o| o.key == row.key) {
                merge(doc, &patch_of(on.path, on.value));
            }
        }
    }
}

// A preset chosen on a preset choice merges its patch into the rig overrides and sets its layer row; the barrel preset also sets lens.barrel.enabled, the switch of the Barrel row.
fn preset_chosen(params: &mut ae::Parameters<Pk>, doc: &mut RigDoc, barrel: bool) {
    let presets = if barrel { BARREL_PRESETS } else { CONTAMINATION_PRESETS };
    let i = popup_value(params, if barrel { P_BARREL_PRESET } else { P_CONTAMINATION_PRESET });
    if i < 0 || i as usize >= presets.len() {
        return;
    }
    let p = &presets[i as usize];
    let rig = doc.rig_text();
    if barrel {
        let enabled = format!("{{\"lens\":{{\"barrel\":{{\"enabled\":{}}}}}}}", p.enabled);
        match merge_overrides(&rig, &doc.overrides, &enabled) {
            Some(m) => doc.overrides = m,
            None => return,
        }
    }
    if let Some(m) = merge_overrides(&rig, &doc.overrides, p.patch) {
        doc.overrides = m;
        set_check(params, enable_key(if barrel { "barrel" } else { "contamination" }), p.enabled);
    }
}

// Asks for a JSON file with the system's open dialog; None when cancelled.
#[cfg(windows)]
fn choose_file(title: &str, start: &str) -> Option<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let filter: Vec<u16> = "JSON files (*.json)\0*.json\0All files\0*.*\0\0".encode_utf16().collect();
    let title_w = wide(title);
    let start_w = wide(&start.replace('/', "\\"));
    let mut file = vec![0u16; 4096];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrTitle = title_w.as_ptr();
    ofn.lpstrInitialDir = start_w.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let n = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    Some(String::from_utf16_lossy(&file[..n]).replace('\\', "/"))
}

#[cfg(not(windows))]
fn choose_file(_title: &str, _start: &str) -> Option<String> {
    None
}

// A user's change of a supervised parameter: the rig field view, the lens choice, the presets, and the buttons, kept on the instance's rig state.
pub fn changed(id: u64, doc: &mut RigDoc, params: &mut ae::Parameters<Pk>, k: Pk) -> Result<(), Error> {
    let g = globals();
    if k == P_RETRACK {
        // Retrack forgets the tracked frames and counts the press in the rig state.
        let s = slot(id);
        let s = s.lock().unwrap();
        if !s.engine.is_null() {
            unsafe { lf::lensed_scene_track_clear(s.engine) };
        }
        doc.epoch = doc.epoch.wrapping_add(1);
        return Ok(());
    }
    if k == P_SCENE_LIGHTS {
        if let Some(path) = choose_file("Scene lights", &lenses_dir()) {
            doc.scene_lights = path;
        }
        return Ok(());
    }
    if k == P_RIG_FILE {
        if let Some(path) = choose_file("Rig file", &lenses_dir()) {
            doc.rig = path;
        }
    } else if k == P_LENS {
        // A library lens chosen sets the rig file; Custom rig file... asks for a file, and the sync points the choice back at the rig's lens when it is the library's.
        let i = popup_value(params, P_LENS);
        if i >= 0 && (i as usize) < g.library.len() {
            doc.rig = g.library[i as usize].rel.clone();
        } else if let Some(path) = choose_file("Rig file", &lenses_dir()) {
            doc.rig = path;
        }
    } else if k == P_RESET {
        doc.overrides.clear();
    } else if let Some(key) = g.view_rows.iter().find(|n| enable_key(n) == k) {
        // A row's switch is its effect's switch in the rig: switched on over a rig that has the effect off, it writes what switching the effect on writes; switched off, it writes its switches off.
        let want = check_value(params, k);
        if let (Some(on), Some(i)) = (rows_on(&doc.rig_text(), &doc.overrides), row_index(key))
            && on[i] != want
        {
            switch_row(doc, key, want);
        }
    } else if k == P_SOURCES {
        // Sources set to Manual by the user switches the manual source on.
        if popup_value(params, P_SOURCES) == SOURCES_MANUAL {
            set_check(params, P_LIGHT, true);
        }
        return Ok(());
    } else if k == P_BARREL_PRESET || k == P_CONTAMINATION_PRESET {
        preset_chosen(params, doc, k == P_BARREL_PRESET);
    } else if let Some(i) = RIG_FIELDS.iter().position(|f| f.name == k.0 || (f.kind == b'v' && (0..3).any(|kk| component_key(f, kk) == k))) {
        field_edited(params, doc, i);
    } else {
        return Ok(());
    }
    sync(params, doc);
    Ok(())
}

// The longest name After Effects shows for a parameter, in bytes, less the terminating zero.
pub const NAME_MAX: usize = 31;

// A warning as a row of the Warnings group shows it, cut to the name length: the depth of field without a depth layer, the closest focus, an unknown field, or the start of any other.
pub fn short_warning(w: &str) -> String {
    let text = if w.starts_with("depth of field is on") {
        "No depth layer".to_string()
    } else if w.starts_with("Focus point needs") {
        "Focus point needs depth".to_string()
    } else if w.starts_with("no depth layer covers") {
        "No depth at Focus point".to_string()
    } else if let Some(at) = w.find("rendered at ") {
        format!("Focus clamped to {}", &w[at + "rendered at ".len()..])
    } else if let Some(field) = w.strip_prefix("rig: ").and_then(|r| r.strip_suffix(": unknown field")) {
        format!("Unknown: {}", field.rsplit('.').next().unwrap_or(field))
    } else {
        w.trim_start_matches("rig: ").to_string()
    };
    crate::report::row(&text)
}

// The names of the Warnings rows: a missing lens and its pack, else a Lens choice restored on another entry than the rig's lens, then the warnings of the last render or why it passed the layer through; "None" in the first row when there are none.
pub fn warning_rows(lens: Vec<String>, note: Option<String>, warnings: &[String], skipped: bool) -> Vec<String> {
    let mut rows = lens;
    if rows.is_empty() {
        rows.extend(note);
        rows.extend(warnings.iter().map(|w| if skipped { crate::report::skip_row(w) } else { short_warning(w) }));
    }
    let n = P_WARNINGS.len();
    if rows.len() > n {
        let more = rows.len() - (n - 1);
        rows.truncate(n - 1);
        rows.push(short_warning(&format!("{more} more warnings")));
    }
    if rows.is_empty() {
        rows.push("None".to_string());
    }
    while rows.len() < n {
        rows.push(" ".to_string());
    }
    rows
}

// Sets the names of the Warnings rows (warning_rows), on PF_Cmd_UPDATE_PARAMS_UI and after a user's change.
// Each row's name is set on a copy of its parameter, which PF_UpdateParamUI takes.
pub fn show_warnings(id: u64, params: &mut ae::Parameters<Pk>, doc: &RigDoc) {
    let (warnings, skipped) = slot(id).lock().map(|s| (s.warnings.clone(), s.skipped)).unwrap_or_default();
    let lens = crate::report::missing_lens_rows(&doc.rig, &doc.resolved_rig_path(), |p| std::path::Path::new(p).is_file());
    let note = lens_note(&globals().library, doc, popup_value(params, P_LENS));
    let rows = warning_rows(lens, note, &warnings, skipped);
    let mut results = Vec::new();
    for (k, name) in P_WARNINGS.iter().zip(rows.iter()) {
        let result = match params.get(*k) {
            Ok(p) => {
                let mut copy = ae::ParamDef::clone(&p);
                copy.set_name(name).and_then(|_| copy.update_param_ui())
            }
            Err(e) => Err(e),
        };
        results.push(format!("{name:?} {result:?}"));
    }
    debug_log(|| format!("warnings rows: {}", results.join(", ")));
}

#[cfg(test)]
mod tests {
    use super::*;

    // A rig state on the Double Gauss of the repository's lens library, named by its absolute path.
    fn dgauss() -> RigDoc {
        RigDoc { rig: format!("{}/../../lenses/dgauss.50mm.json", env!("CARGO_MANIFEST_DIR")).replace('\\', "/"), ..Default::default() }
    }

    fn row_on(doc: &RigDoc, key: &str) -> bool {
        rows_on(&doc.rig_text(), &doc.overrides).unwrap()[row_index(key).unwrap()]
    }

    #[test]
    fn a_saved_projects_rows_convert_by_its_switch_sections() {
        let doc = dgauss();
        let on = rows_on(&doc.rig_text(), &doc.overrides).unwrap();
        let names: Vec<String> = ["primary", "barrel", "noise", "sensorResponse", "hood"].iter().map(|s| s.to_string()).collect();
        let layers: Vec<String> = ["primary", "barrel", "noise"].iter().map(|s| s.to_string()).collect();
        let all = vec![true; names.len()];
        // Switch sections off: a layer row is its switch and the rig's own, a row with no layer the rig's own.
        assert_eq!(converted_rows(&names, &layers, &all, false, &on), vec![true, false, false, false, false]);
        // Switch sections on: a row keeps its switch, except a row that could only switch off what the rig has on.
        assert_eq!(converted_rows(&names, &layers, &all, true, &on), vec![true, true, false, false, true]);
        let none = vec![false; names.len()];
        assert_eq!(converted_rows(&names, &layers, &none, false, &on), vec![false, false, false, false, false]);
    }

    // A menu entry of a lens of the repository's lens library.
    fn entry(rel: &str) -> LensEntry {
        let path = format!("{}/../../lenses/{rel}", env!("CARGO_MANIFEST_DIR")).replace('\\', "/");
        LensEntry { rel: rel.to_string(), label: rel.to_string(), path }
    }

    #[test]
    fn the_lens_choice_follows_the_rig_state_when_the_library_changes_size() {
        let doc = RigDoc { rig: "summicron-1976.50mm.json".to_string(), ..Default::default() };
        let saved = vec![entry("dgauss.50mm.json"), entry("summicron-1976.50mm.json")];
        assert_eq!(lens_choice(&saved, &doc), 1);
        assert_eq!(lens_note(&saved, &doc, 1), None);
        // A later library lists a lens before it: the saved index 1 is now another lens, which the Warnings row names, and the choice is the rig's.
        let later = vec![entry("biogon-1951.21mm.json"), entry("dgauss.50mm.json"), entry("summicron-1976.50mm.json")];
        assert_eq!(lens_choice(&later, &doc), 2);
        assert_eq!(lens_note(&later, &doc, 1).as_deref(), Some("Renders summicron-1976.50mm"));
        // The render reads RigDoc.rig, never the choice.
        assert!(doc.resolved_rig_path().unwrap().ends_with("/summicron-1976.50mm.json"));
    }

    #[test]
    fn a_lens_the_library_lacks_shows_custom_and_is_named() {
        let library = vec![entry("dgauss.50mm.json")];
        let doc = RigDoc { rig: "pack:lensed-test.missing/tessar-1902.50mm.json".to_string(), ..Default::default() };
        assert_eq!(lens_choice(&library, &doc), library.len());
        assert_eq!(lens_note(&library, &doc, library.len() as i32), None);
        assert_eq!(lens_note(&library, &doc, 0).as_deref(), Some("Missing lens: tessar-1902.50mm"));
        let gone = RigDoc { rig: "removed/removed-lens.25mm.json".to_string(), ..Default::default() };
        assert_eq!(lens_choice(&library, &gone), library.len());
        assert_eq!(lens_note(&library, &gone, 0).as_deref(), Some("Missing lens: removed-lens.25mm"));
    }

    #[test]
    fn the_warnings_rows_name_a_missing_lens_first() {
        let strs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        // The saved project of a pack that is not installed: the Lens choice shows Custom rig file..., which lens_note does not name, and the rows name the pack and the lens.
        let library = vec![entry("dgauss.50mm.json")];
        let doc = RigDoc { rig: "pack:lensed-test.fixture/tessar-1902.50mm.json".to_string(), ..Default::default() };
        assert_eq!(lens_note(&library, &doc, library.len() as i32), None);
        let pack = "lens pack lensed-test.fixture is not installed (lens tessar-1902.50mm.json). Install it, or add its folder to LENSED_LENS_PATH.";
        let lens = crate::report::missing_lens_rows(&doc.rig, &Err(pack.to_string()), |_| false);
        let skipped = strs(&[pack]);
        assert_eq!(warning_rows(lens.clone(), None, &skipped, true), strs(&["No pack: lensed-test.fixture", "Missing lens: tessar-1902.50mm", " "]));
        // Without a missing lens, a skipped frame names why, and a drawn frame its warnings.
        assert_eq!(warning_rows(Vec::new(), None, &strs(&["cannot read the rig file D:/r/a.35mm.json"]), true), strs(&["Unreadable rig: a.35mm", " ", " "]));
        let four = strs(&["depth of field is on with Use depth and no depth layer is chosen, so it is not drawn", "rig: a.b: unknown field", "rig: c: unknown field", "rig: d: unknown field"]);
        assert_eq!(warning_rows(Vec::new(), None, &four, false), strs(&["No depth layer", "Unknown: b", "2 more warnings"]));
        assert_eq!(warning_rows(Vec::new(), Some("Renders x".to_string()), &[], false), strs(&["Renders x", " ", " "]));
        assert_eq!(warning_rows(Vec::new(), None, &[], false), strs(&["None", " ", " "]));
    }

    #[test]
    fn a_new_instance_opens_the_first_look_lens_or_the_default_rig() {
        let lenses = format!("{}/../../lenses", env!("CARGO_MANIFEST_DIR")).replace('\\', "/");
        assert_eq!(FIRST_LOOK_LENS, "patents/photo/US004364644_Example01P.json");
        assert_eq!(start_rig(&lenses), FIRST_LOOK_LENS);
        let empty = std::env::temp_dir().join(format!("lensed-ae-start-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(start_rig(&empty.to_string_lossy()), DEFAULT_RIG);
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn a_new_instance_gets_the_first_look() {
        let mut doc = dgauss();
        assert!(!row_on(&doc, "sensorResponse"));
        first_look(&mut doc);
        assert_eq!(doc.rows, ROWS_VERSION);
        assert_eq!(doc.overrides, r#"{"sensor":{"highlights":{"enabled":true},"mosaic":{"enabled":true},"olpf":{"enabled":true}}}"#);
        assert!(row_on(&doc, "sensorResponse"));
        assert_eq!(manual_position_default(), (68.0, 38.0));
        assert_eq!(MANUAL_INTENSITY, 200000.0);
        let manual: serde_json::Value = serde_json::from_str(MANUAL_EMITTER).unwrap();
        assert_eq!(manual["intensity"], 200000);
    }

    #[test]
    fn a_row_switched_on_writes_what_switch_row_writes() {
        let mut doc = dgauss();
        switch_row(&mut doc, "noise", true);
        assert!(doc.overrides.contains(r#""noise":{"enabled":true}"#), "{}", doc.overrides);
        switch_row(&mut doc, "edgeScatter", true);
        assert!(doc.overrides.contains(r#""edgeFinish":"inked""#) && row_on(&doc, "edgeScatter"), "{}", doc.overrides);
        switch_row(&mut doc, "contamination", true);
        assert!(row_on(&doc, "contamination"), "{}", doc.overrides);
        let values = values_of(&doc.rig_text(), &doc.overrides, &["contamination.front.dust.enabled", "contamination.front.dust.level"]).unwrap();
        assert_eq!(values, vec!["true", "600"]);
        switch_row(&mut doc, "contamination", false);
        assert!(doc.overrides.contains(r#""contamination":{"enabled":false"#) && !row_on(&doc, "contamination"), "{}", doc.overrides);
        switch_row(&mut doc, "depthOfField", true);
        let values = values_of(&doc.rig_text(), &doc.overrides, &["depthOfField.enabled", "depthOfField.fill", "depthOfField.compensateVignetting"]).unwrap();
        assert_eq!(values, vec!["true", "true", "true"]);
        switch_row(&mut doc, "noise", false);
        assert!(!row_on(&doc, "noise"));
    }
}
