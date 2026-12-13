//! Session layer of the Lensed engine: one `Session` holds the GPU engine, the scene inputs a host set, and the layers of the last render.
//! The C interface (engine/lensed-ffi) and the command line (engine/lensed-cli) are callers of it.
//! `api` answers the desktop app's routes that need no Python library.

pub mod api;
pub mod color;
pub mod document;
pub mod exr_out;
pub mod output;
pub mod pool;
pub mod session;

pub use lensed_gpu::{BudgetSetting, HostKind, MemoryReport, Trim};
pub use color::Space;
pub use document::DocumentOptions;
pub use session::{
    layer_mix, merged_rig, registry_layers, scene_light_emitters, EngineHandle, LayerImage, LightsError, MemoryPolicy, RenderCounts, Result, Session,
    TrackedSource, ViewSettings, BEAUTY, COMPOSITE, VIEW_ROWS,
};
