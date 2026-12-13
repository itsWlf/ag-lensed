// Scene documents (docs/SCENE.md) loaded into a session: the rig, the plate, the emitters, and the frame that lensed_pack::document::scene_input reads from one.
// DocumentOptions holds the choices on which the hosts differ; its defaults are those of lensed render.

use std::path::{Path, PathBuf};

use lensed_core::scene::normalize_scene;
use lensed_pack::document::scene_input;
use serde_json::Value;

use crate::session::{Result, Session};

// How a scene document is loaded.
#[derive(Clone, Debug, Default)]
pub struct DocumentOptions {
    // The frame to load; None takes the scene's frame.
    pub frame: Option<i64>,
    // The folder that relative paths of the scene are taken from; None takes the scene file's folder.
    pub base: Option<PathBuf>,
    // The frame of a scene that has no frame and is given none; None reads the first frame of a sequence and packs frame 0.
    pub default_frame: Option<i64>,
    // Switches render.primary and render.ghosts on whatever the rig holds.
    pub force_primary_ghosts: bool,
    // Sets the sensor size from the plate's size (Session::set_sensor_size) and extracts the sources of an "extracted" scene on that sensor.
    pub sensor_from_plate: bool,
    // Runs the extraction of an "extracted" scene through the tracker, so its emitters carry track ids.
    pub track: bool,
}

impl Session {
    // Reads a scene document file and makes it the session's scene: its rig, plate, emitters, frame, and packed scene source.
    pub fn load_scene_document(&mut self, path: &Path, options: &DocumentOptions) -> Result<()> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let doc: Value = serde_json::from_str(&text).map_err(|e| format!("{}: invalid JSON: {e}", path.display()))?;
        let base = match &options.base {
            Some(b) => b.clone(),
            None => path.parent().map(Path::to_path_buf).unwrap_or_default(),
        };
        self.set_scene_document(&doc, &base, options).map_err(|e| format!("{}: {e}", path.display()))
    }

    // Makes a scene document value the session's scene; relative paths are taken from `base` whatever options.base holds.
    pub fn set_scene_document(&mut self, doc: &Value, base: &Path, options: &DocumentOptions) -> Result<()> {
        // The normalized scene is read here only for the options that need it; scene_input reports a document that does not normalize.
        let scene = if options.default_frame.is_some() || options.sensor_from_plate || options.track { normalize_scene(doc).ok() } else { None };
        let frame = options.frame.or_else(|| match &scene {
            Some(s) if s["frame"].as_f64().is_none() => options.default_frame,
            _ => None,
        });
        let mut input = scene_input(doc, base, frame).map_err(|e| e.to_string())?;
        if options.force_primary_ghosts {
            input.rig.render.primary = true;
            input.rig.render.ghosts = true;
        }
        let size = input.plate.as_ref().map(|p| (p.width, p.height));
        self.set_rig(input.rig);
        self.set_plate_image(input.plate);
        self.set_shared_depth_plate(input.depth_plate);
        self.set_emitters(input.emitters);
        // A rig set normalized has no document, so the frame animates nothing and cannot fail.
        let _ = self.set_frame(input.frame);
        self.set_source(input.source);
        match (options.sensor_from_plate, size) {
            (true, Some((cols, rows))) => self.set_sensor_size(cols, rows),
            _ => self.set_sensor_size(0, 0),
        }
        let extracted =
            scene.as_ref().is_some_and(|s| s["emitters"]["enabled"].as_bool() != Some(false) && s["emitters"]["mode"].as_str() == Some("extracted"));
        if extracted && (options.sensor_from_plate || options.track) {
            self.extract_emitters(-1.0, options.track)?;
        }
        Ok(())
    }
}
