//! WebAssembly module of the Lensed CPU core: lensed-core and lensed-pack for the browser app and the Node tests.
//! `api` holds the calls as plain Rust and `handle` a lens kept in the module, which the native tests run; `bindings` exports them through wasm-bindgen in a WebAssembly build.
//! tools/wasm.mjs builds the module into host/web/wasm/, and core/wasm.js hands it to the JavaScript side.
//! Units are millimeters and nanometers; frames and signs follow docs/ARCHITECTURE.md.
#![recursion_limit = "256"]

pub mod api;
pub mod handle;
pub mod surface;

#[cfg(target_family = "wasm")]
mod bindings;
