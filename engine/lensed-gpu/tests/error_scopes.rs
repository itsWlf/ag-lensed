// Gpu::catch_errors catches the errors of its closure on its thread instead of the panicking uncaptured error handler, and a lost device is not handed to a new engine.
// Opens GPU devices.

use lensed_gpu::{Engine, EngineOptions};

#[test]
fn a_validation_error_is_caught_not_raised() {
    let e = Engine::new(EngineOptions::default()).unwrap();
    let gpu = e.gpu_handle();
    // MAP_READ with STORAGE is not a valid buffer usage without MAPPABLE_PRIMARY_BUFFERS.
    let (_, caught) = gpu.catch_errors(|| gpu.buffer("invalid", 256, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::STORAGE));
    assert!(caught.validation.is_some(), "the scope caught nothing");
    assert!(caught.out_of_memory.is_none());
    // Work without errors catches nothing.
    let (_, clean) = gpu.catch_errors(|| gpu.buffer("valid", 256, wgpu::BufferUsages::UNIFORM));
    assert!(clean.validation.is_none() && clean.out_of_memory.is_none());
}

#[test]
fn a_lost_device_is_not_shared_again() {
    let a = Engine::new(EngineOptions::default()).unwrap();
    let b = Engine::new(EngineOptions::default()).unwrap();
    assert!(a.gpu().same_device(b.gpu()));
    a.gpu().mark_lost();
    assert!(b.gpu().is_lost(), "the lost flag is not shared by the engines of the device");
    let c = Engine::new(EngineOptions::default()).unwrap();
    assert!(!c.gpu().same_device(a.gpu()), "a new engine took the lost device");
    assert!(!c.gpu().is_lost());
}
