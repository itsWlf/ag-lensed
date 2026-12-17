//! Native GPU engine of lensed: the WGSL kernels of kernels/ run unchanged on wgpu, stage by stage.
//! The engine contract is docs/ENGINE.md: Engine::new, set_scene, render, readback, and read_layers.
//! A scene arrives as a PackedScene (lensed_pack::scene), the GPU tables of one frame, which lensed_pack::pack_scene builds from a scene.

pub mod budget;
pub mod display;
// The depth of field renderer waits on the GPU between its passes, which the browser build cannot do.
#[cfg(not(target_family = "wasm"))]
pub mod dof;
pub mod engine;
pub mod export;
pub mod gpu;
pub mod kernels;
pub mod pack;
pub mod playback;
pub mod pool;
pub mod registry;
pub mod scene;
pub mod stages;
pub mod timing;
pub mod trace;
pub mod wave;

pub use display::{DisplayFrame, HostLut};
pub use budget::{Budget, BudgetSetting, HostKind};
pub use engine::{ghost_layer_name, Engine, EngineOptions, Image, Layer, LayerGains, LayerRequest, LayerSet, MemoryReport, PerGhost, Stats, Trim, View};
pub use playback::{CacheSlot, CacheSlots, Captured, PresentFrame};
pub use scene::PackedScene;
pub use stages::Gains;

// An error of the engine, with a message for the user.
#[derive(Debug, Clone)]
pub struct Error(pub String);

impl Error {
    pub fn new(message: impl Into<String>) -> Error {
        Error(message.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<lensed_pack::Error> for Error {
    fn from(e: lensed_pack::Error) -> Self {
        Error(e.0)
    }
}
