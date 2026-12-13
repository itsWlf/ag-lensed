//! Packs a Lensed scene into the GPU tables of one frame, the `PackedScene` the native engine (engine/lensed-gpu) draws.
//! The physics comes from lensed-core; this crate holds the host side of the engine: lens packing, grid placement, culling, source kernels, and the stage tables.

// Negated comparisons keep the NaN behavior of the JavaScript they mirror.
#![allow(clippy::neg_cmp_op_on_partial_ord)]
// Index loops mirror the JavaScript loops they port, which index several arrays at once.
#![allow(clippy::needless_range_loop)]

pub mod bounds;
pub mod bytes;
// Scene documents and plate files are read from disk, which a build without the `files` feature (the WebAssembly module) leaves out.
#[cfg(feature = "files")]
pub mod document;
pub mod draft;
pub mod gate;
pub mod incremental;
pub mod input;
pub mod lens;
pub mod meshes;
pub mod optics;
pub mod pack;
pub mod placement;
#[cfg(feature = "files")]
pub mod plate;
pub mod probes;
pub mod scene;
pub mod stages;
pub mod stmap;
pub mod textures;
pub mod uniforms;

pub use incremental::{pack_incremental, PackCache};
pub use input::{DepthPlateImage, PackOptions, PlateImage, SceneInput};
pub use pack::pack_scene;
pub use scene::PackedScene;
pub use textures::{GrayImage, TextureImages};

// An error of packing, with a message for the user.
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

macro_rules! from_error {
    ($($t:ty),*) => {
        $(impl From<$t> for Error {
            fn from(e: $t) -> Self {
                Error(e.to_string())
            }
        })*
    };
}

from_error!(
    lensed_core::RigError,
    lensed_core::trace::TraceError,
    lensed_core::sensor::ParaxialError,
    lensed_core::glass::GlassError,
    lensed_core::sources::SourceError
);
