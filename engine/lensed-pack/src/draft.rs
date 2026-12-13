// Draft quality for interactive previews (docs/RENDERING.md, Draft quality): a view setting of a viewport, never part of the rig.
// The settings are those of host/web/gpu/draft.js (draftSettings); the browser engine's packer and the native viewport's session both draft a rig here (drafted).

use lensed_core::Rig;
use serde_json::Value;

use crate::input::PackOptions;
use crate::Error;

pub const QUALITIES: [&str; 3] = ["fast", "normal", "real"];
pub const DRAFT_MODES: [&str; 3] = ["off", "interactive", "always"];

// Draft settings with every field valid (DRAFT_DEFAULTS of host/web/gpu/draft.js).
#[derive(Clone, Debug, PartialEq)]
pub struct DraftSettings {
    // "fast", "normal", or "real".
    pub quality: String,
    // "off", "interactive", or "always"; the viewport reads it, and a packer drafts whenever settings are set.
    pub mode: String,
    // Largest ghosts.gridSize in draft.
    pub grid_size: u32,
    // Largest ghosts.culledGridSize in draft.
    pub culled_grid_size: u32,
    // Largest render.wavelengths of the ghost and direct path trace in draft.
    pub wavelengths: u32,
    // Scale of sensor.cols and sensor.rows in draft, in (0, 1].
    pub resolution: f64,
    // Largest render.patternScale in draft.
    pub pattern_scale: f64,
    // Largest render.ghostScale in draft.
    pub ghost_scale: f64,
    // Time in milliseconds without a change after which the interactive mode draws full quality.
    pub idle_ms: f64,
    // Smallest render.wavelengths in the real quality.
    pub real_wavelengths: u32,
}

impl Default for DraftSettings {
    fn default() -> Self {
        DraftSettings {
            quality: "normal".into(),
            mode: "interactive".into(),
            grid_size: 16,
            culled_grid_size: 4,
            wavelengths: 3,
            resolution: 0.5,
            pattern_scale: 0.25,
            ghost_scale: 0.125,
            idle_ms: 300.0,
            real_wavelengths: 13,
        }
    }
}

// An integer JSON number, as Number.isInteger takes it.
fn integer(v: Option<&Value>) -> Option<i64> {
    let n = v?.as_f64()?;
    (n.fract() == 0.0 && n.abs() < 9e15).then_some(n as i64)
}

impl DraftSettings {
    // Settings from a JSON value, taking the default for a missing or invalid field (draftSettings).
    pub fn from_value(v: &Value) -> DraftSettings {
        let d = DraftSettings::default();
        let name =
            |key: &str, allowed: &[&str], fallback: &str| v.get(key).and_then(Value::as_str).filter(|s| allowed.contains(s)).unwrap_or(fallback).to_string();
        let int = |key: &str, lo: i64, fallback: u32| integer(v.get(key)).filter(|&n| n >= lo).map_or(fallback, |n| n as u32);
        let number = |key: &str, ok: &dyn Fn(f64) -> bool, fallback: f64| v.get(key).and_then(Value::as_f64).filter(|&n| ok(n)).unwrap_or(fallback);
        DraftSettings {
            quality: name("quality", &QUALITIES, &d.quality),
            mode: name("mode", &DRAFT_MODES, &d.mode),
            grid_size: int("gridSize", 2, d.grid_size),
            culled_grid_size: integer(v.get("culledGridSize")).filter(|&n| n == 0 || n >= 2).map_or(d.culled_grid_size, |n| n as u32),
            wavelengths: int("wavelengths", 1, d.wavelengths),
            resolution: number("resolution", &|n| n > 0.0 && n <= 1.0, d.resolution),
            pattern_scale: number("patternScale", &|n| (1.0 / 16.0..=1.0).contains(&n), d.pattern_scale),
            ghost_scale: number("ghostScale", &|n| (1.0 / 16.0..=1.0).contains(&n), d.ghost_scale),
            idle_ms: number("idleMs", &|n| n >= 0.0, d.idle_ms),
            real_wavelengths: int("realWavelengths", 1, d.real_wavelengths),
        }
    }

    // True for the real quality, which real_rig applies.
    pub fn is_real(&self) -> bool {
        self.quality == "real"
    }
}

// A normalized rig at the real quality: ghosts.minEnergy 0, render.wavelengths at least realWavelengths, and starburst.fieldDependent on (realRig).
pub fn real_rig(rig: &Rig, settings: &DraftSettings) -> Result<Rig, Error> {
    let mut r = rig.clone();
    r.ghosts.min_energy = 0.0;
    r.render.wavelengths = r.render.wavelengths.max(settings.real_wavelengths);
    r.starburst.field_dependent = true;
    Ok(r.normalize()?)
}

// A normalized rig at the quality the settings ask for (draftRig): real_rig for the real quality, else ghosts.gridSize, ghosts.culledGridSize, render.patternScale, render.ghostScale, and render.wavelengths capped, sensor.cols and sensor.rows scaled by resolution, render.waveImage off, so a draft draws the direct path's meshes, and depthOfField.quality at its lowest rung.
// Bloom and halation radii are in sensor pixels, so they scale by the same factor, and halation keeps its 2 pixel minimum.
pub fn draft_rig(rig: &Rig, settings: &DraftSettings) -> Result<Rig, Error> {
    if settings.is_real() {
        return real_rig(rig, settings);
    }
    let s = settings;
    let mut r = rig.clone();
    r.ghosts.grid_size = r.ghosts.grid_size.min(s.grid_size);
    r.ghosts.culled_grid_size = r.ghosts.culled_grid_size.min(s.culled_grid_size).min(s.grid_size);
    r.render.pattern_scale = r.render.pattern_scale.min(s.pattern_scale);
    r.render.ghost_scale = r.render.ghost_scale.min(s.ghost_scale);
    r.render.wavelengths = r.render.wavelengths.min(s.wavelengths);
    r.render.wave_image = false;
    // Depth of field draws at the lowest rung of depthOfField.quality (DEPTH_OF_FIELD_DRAFT_QUALITY), whatever the rig's quality.
    r.depth_of_field.quality = lensed_core::rig::DEPTH_OF_FIELD_DRAFT_QUALITY.to_string();
    if s.resolution < 1.0 {
        let k = s.resolution;
        r.sensor.cols = ((r.sensor.cols as f64 * k).round() as u32).max(1);
        r.sensor.rows = ((r.sensor.rows as f64 * k).round() as u32).max(1);
        let rx = r.sensor.cols as f64 / rig.sensor.cols as f64;
        r.sensor.bloom.radius_px *= rx;
        r.sensor.halation.radius_px = (r.sensor.halation.radius_px * rx).max(2.0);
    }
    Ok(r.normalize()?)
}

// The rig a packer draws for `settings` and the pack options that go with it: the rig itself and `options` at full quality (None), else draft_rig.
// In draft the starburst keeps the full rig's wavelengths, so entering draft does not rebuild its texture; the real quality's wavelengths reach it.
pub fn drafted(rig: &Rig, settings: Option<&DraftSettings>, options: PackOptions) -> Result<(Rig, PackOptions), Error> {
    match settings {
        None => Ok((rig.clone(), PackOptions { starburst_wavelengths: None, ..options })),
        Some(s) => {
            let keep = if s.is_real() { None } else { Some(rig.render.wavelengths) };
            // A draft draws the direct path's meshes in place of wave images, as draft_rig turns render.waveImage off.
            let wave = options.wave && s.is_real();
            Ok((draft_rig(rig, s)?, PackOptions { starburst_wavelengths: keep, wave, ..options }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_take_defaults_for_missing_and_invalid_fields() {
        let d = DraftSettings::default();
        assert_eq!(DraftSettings::from_value(&json!(null)), d);
        assert_eq!(
            DraftSettings::from_value(&json!({ "quality": "best", "gridSize": 1, "culledGridSize": 1, "resolution": 0, "ghostScale": 0.01, "idleMs": -1 })),
            d
        );
        let s = DraftSettings::from_value(
            &json!({ "quality": "fast", "mode": "always", "gridSize": 8, "culledGridSize": 0, "wavelengths": 5, "resolution": 0.25, "patternScale": 0.5, "ghostScale": 0.0625, "idleMs": 0, "realWavelengths": 21 }),
        );
        assert_eq!((s.quality.as_str(), s.mode.as_str(), s.grid_size, s.culled_grid_size, s.wavelengths, s.real_wavelengths), ("fast", "always", 8, 0, 5, 21));
        assert_eq!((s.resolution, s.pattern_scale, s.ghost_scale, s.idle_ms), (0.25, 0.5, 0.0625, 0.0));
    }

    #[test]
    fn a_draft_rig_caps_the_settings_and_scales_the_sensor() {
        let rig = Rig::default_normalized();
        let s = DraftSettings::default();
        let r = draft_rig(&rig, &s).unwrap();
        assert_eq!(r.ghosts.grid_size, rig.ghosts.grid_size.min(16));
        assert_eq!(r.render.wavelengths, rig.render.wavelengths.min(3));
        assert_eq!((r.sensor.cols, r.sensor.rows), ((rig.sensor.cols as f64 * 0.5).round() as u32, (rig.sensor.rows as f64 * 0.5).round() as u32));
        assert_eq!(r.render.ghost_scale, rig.render.ghost_scale.min(0.125));
        assert_eq!(r.render.pattern_scale, rig.render.pattern_scale.min(0.25));
        assert!((r.sensor.bloom.radius_px - rig.sensor.bloom.radius_px * (r.sensor.cols as f64 / rig.sensor.cols as f64)).abs() < 1e-12);
        assert_eq!(r.sensor.width, rig.sensor.width);
        assert_eq!(r.lens.surfaces, rig.lens.surfaces);
        // Depth of field draws at the lowest rung, from any quality.
        let mut full = rig.clone();
        full.depth_of_field.quality = "full".into();
        let d = draft_rig(&full.normalize().unwrap(), &s).unwrap().depth_of_field;
        let preview = lensed_core::rig::depth_of_field_rung("preview").unwrap();
        assert_eq!((d.quality.as_str(), d.mode.as_str(), d.pupil_samples), ("preview", "draft", preview.pupil_samples));
        let (_, options) = drafted(&rig, Some(&s), PackOptions::default()).unwrap();
        assert_eq!(options.starburst_wavelengths, Some(rig.render.wavelengths));
    }

    #[test]
    fn the_real_quality_culls_nothing() {
        let rig = Rig::default_normalized();
        let s = DraftSettings { quality: "real".into(), ..Default::default() };
        let r = draft_rig(&rig, &s).unwrap();
        assert_eq!(r.ghosts.min_energy, 0.0);
        assert!(r.render.wavelengths >= 13);
        assert!(r.starburst.field_dependent);
        assert_eq!((r.sensor.cols, r.sensor.rows), (rig.sensor.cols, rig.sensor.rows));
        assert_eq!(drafted(&rig, Some(&s), PackOptions::default()).unwrap().1.starburst_wavelengths, None);
    }
}
