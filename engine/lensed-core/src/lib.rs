//! Physics core of Lensed, ported from the JavaScript modules under `core/`, which are the executable specification.
//! Units are millimeters and nanometers; frames and signs follow docs/ARCHITECTURE.md.

// Negated comparisons keep the NaN behavior of the JavaScript tests they mirror.
#![allow(clippy::neg_cmp_op_on_partial_ord)]
// Index loops mirror the JavaScript loops they port, which index several arrays at once.
#![allow(clippy::needless_range_loop)]

pub mod animation;
pub mod bands;
pub mod barrels;
pub mod coatings;
pub mod color;
pub mod contamination_presets;
pub mod cutoff;
pub mod edgescatter;
pub mod energy;
pub mod flicker;
pub mod ghosts;
pub mod glass;
pub mod iris;
pub mod lens;
pub mod migrate;
pub mod prescription;
pub mod probebytes;
pub mod profile;
pub mod progress;
pub mod resample;
pub mod rig;
pub mod scene;
pub mod scene_lights;
pub mod sensor;
pub mod sources;
pub mod spectra;
pub mod trace;
pub mod track;
pub mod usdcamera;
pub mod util;
pub mod wave;
pub mod wallsurface;

pub use coatings::{Coating, CoatingLayer};
pub use color::WorkingSpace;
pub use cutoff::{field_reach, FieldContext, FieldReach, FieldTable, ReachOptions};
pub use ghosts::{enumerate_ghosts, ghost_path, Ghost};
pub use glass::{index_at, Glass};
pub use iris::{iris_area, iris_edge_radius, iris_scale, lens_iris_scale, open_f_number};
pub use lens::{IrCut, IrisFace, Lens, SensorPlane, Surface, SurfaceType, Wall};
pub use rig::{normalize_rig_value, validate_rig, with_written_by, Rig, RigError, SensorZ, Validation, LENSED_VERSION};
pub use scene::document_warnings;
pub use scene_lights::{emitters_from_scene_lights, SceneLights};
pub use sensor::{best_focus_z, focus_z, paraxial_trace, Paraxial};
pub use sources::{emitters_from_luminance, emitters_from_positions, Emitter, ImageView};
pub use trace::{encounter_sequence, medium_indices, propagate_to_z, trace_ray, Encounter, GhostPath, TraceOptions, TraceResult};
pub use track::{track_emitters, TrackError, TrackState, TrackedEmitter, Whole};
