// The WGSL kernels, read at run time from the repository's kernels/ folder so the browser and the native engine run one source.
// The folder is the one given in EngineOptions, else the LENSED_KERNELS environment variable, else a kernels/ folder holding trace.wgsl beside the running executable, else the first such folder found from the working directory upward, else the one next to this crate in the repository.

use crate::Error;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// Every kernel file the engine compiles.
pub const KERNEL_FILES: &[&str] = &[
    "trace.wgsl",
    "ghost_grid.wgsl",
    "ghost_quads.wgsl",
    "iris.wgsl",
    "composite.wgsl",
    "export.wgsl",
    "plate.wgsl",
    "stmap.wgsl",
    "psf.wgsl",
    "starburst.wgsl",
    "wave.wgsl",
    "wave_render.wgsl",
    "glare.wgsl",
    "contamination.wgsl",
    "edgescatter.wgsl",
    "sensor.wgsl",
    "sensordust.wgsl",
    "response.wgsl",
    "resample.wgsl",
];

// Kernel files a host extension draws with (the copy pass of the playback cache) and the depth of field stage; a kernels folder without one loads, and the extension or the stage reports it missing.
pub const OPTIONAL_KERNEL_FILES: &[&str] = &["playback.wgsl", "dof.wgsl", "dof_conv.wgsl", "dof_fft.wgsl"];

// Kernel sources by file name.
#[derive(Clone)]
pub struct Kernels {
    pub dir: PathBuf,
    sources: HashMap<String, String>,
}

impl Kernels {
    // Reads every kernel file from `dir`, or from the default folder when it is None.
    pub fn load(dir: Option<&Path>) -> Result<Kernels, Error> {
        let dir = match dir {
            Some(d) => d.to_path_buf(),
            None => default_dir().ok_or_else(|| Error::new("kernels/ not found: set EngineOptions::kernels or LENSED_KERNELS"))?,
        };
        let mut sources = HashMap::new();
        for name in KERNEL_FILES {
            let path = dir.join(name);
            let text = std::fs::read_to_string(&path).map_err(|e| Error::new(format!("{}: {e}", path.display())))?;
            sources.insert((*name).to_string(), text);
        }
        for name in OPTIONAL_KERNEL_FILES {
            if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
                sources.insert((*name).to_string(), text);
            }
        }
        Ok(Kernels { dir, sources })
    }

    // Kernel sources handed in by name, for a host that has no kernels folder to read (the browser build).
    pub fn from_sources(sources: HashMap<String, String>) -> Result<Kernels, Error> {
        if let Some(missing) = KERNEL_FILES.iter().find(|n| !sources.contains_key(**n)) {
            return Err(Error::new(format!("kernel source {missing} is missing")));
        }
        Ok(Kernels { dir: PathBuf::new(), sources })
    }

    pub fn get(&self, name: &str) -> &str {
        &self.sources[name]
    }

    // The source of an optional kernel file, or None when the host has none.
    pub fn find(&self, name: &str) -> Option<&str> {
        self.sources.get(name).map(String::as_str)
    }
}

// The default kernels folder (see the header).
pub fn default_dir() -> Option<PathBuf> {
    if let Ok(v) = std::env::var("LENSED_KERNELS") {
        return Some(PathBuf::from(v));
    }
    if let Some(k) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("kernels"))) {
        if k.join("trace.wgsl").is_file() {
            return Some(k);
        }
    }
    if let Ok(mut d) = std::env::current_dir() {
        loop {
            let k = d.join("kernels");
            if k.join("trace.wgsl").is_file() {
                return Some(k);
            }
            if !d.pop() {
                break;
            }
        }
    }
    let k = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("kernels");
    k.join("trace.wgsl").is_file().then_some(k)
}
