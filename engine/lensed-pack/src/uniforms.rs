// GridParams and IrisParams, which follow from the packed scene's paraxial numbers and settings.

use crate::bytes::Words;
use crate::scene::PackedScene;

// Iris mask texture size in texels per side.
pub const IRIS_SIZE: u32 = 512;

// Texels by which the iris mask reaches past its edge for antialiasing.
pub const IRIS_EDGE_TEXELS: f64 = 2.0;

// Mip levels of the iris mask, down to one texel.
pub const IRIS_MIPS: u32 = IRIS_SIZE.trailing_zeros() + 1;

// Byte size of GridParams in kernels/ghost_grid.wgsl.
pub const GRID_PARAMS_BYTES: usize = 48;

// Byte size of IrisParams in kernels/iris.wgsl.
pub const IRIS_PARAMS_BYTES: usize = 32;

// GridParams of kernels/ghost_grid.wgsl.
pub fn grid_params(s: &PackedScene) -> Vec<u8> {
    let g = s.grid.grid_size;
    let mut w = Words::zeros(GRID_PARAMS_BYTES / 4);
    w.u(0, g);
    w.u(1, (g - 1) * (g - 1));
    // The iris mask's size and its coarsest mip level, for the edge blur lookup of ghost_quads.wgsl.
    w.u(2, IRIS_SIZE);
    w.f(7, (IRIS_MIPS - 1) as f64);
    w.f(4, s.paraxial.entrance_pupil_z);
    w.f(5, s.paraxial.start_z);
    // The iris mask reaches one antialiasing texel past the edge.
    w.f(6, s.paraxial.iris_scale + IRIS_EDGE_TEXELS / IRIS_SIZE as f64);
    w.f(8, s.sensor.width_mm);
    w.f(9, s.sensor.height_mm);
    w.f(10, s.sensor.width_mm / s.sensor.cols as f64);
    w.f(11, s.sensor.height_mm / s.sensor.rows as f64);
    w.bytes()
}

// IrisParams of kernels/iris.wgsl.
pub fn iris_params(s: &PackedScene) -> Vec<u8> {
    let mut w = Words::zeros(IRIS_PARAMS_BYTES / 4);
    w.u(0, s.iris.blades);
    w.fs(1, &[s.iris.rotation, s.iris.roundness, s.paraxial.iris_scale, IRIS_SIZE as f64]);
    w.bytes()
}
