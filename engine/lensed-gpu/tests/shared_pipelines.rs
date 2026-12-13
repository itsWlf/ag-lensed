// Engines on one device share their shader modules, layouts, and pipelines, and an engine on a device with other options makes its own.
// Opens GPU devices; the test runs alone in this binary, so no other engine adds pipelines while it counts them.

use lensed_gpu::gpu::DeviceOptions;
use lensed_gpu::{Engine, EngineOptions};

#[test]
fn a_second_engine_compiles_nothing() {
    let a = Engine::new(EngineOptions::default()).unwrap();
    let first = a.gpu().made_counts();
    eprintln!("made by the first engine: modules, bind group layouts, pipeline layouts, compute pipelines, render pipelines {first:?}");
    assert!(first[0] >= 10 && first[3] + first[4] >= 20, "the first engine made {first:?}");
    let t = std::time::Instant::now();
    let b = Engine::new(EngineOptions::default()).unwrap();
    eprintln!("a second engine on the device took {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    assert_eq!(b.gpu().made_counts(), first, "the second engine made objects of its own");
    assert!(a.gpu().same_device(b.gpu()), "the engines are on two devices");

    // Float16 layers are another device, with pipelines of their own for its target format.
    let c = Engine::new(EngineOptions { device: DeviceOptions { force_f16: true }, ..Default::default() }).unwrap();
    assert!(!c.gpu().same_device(a.gpu()), "the float16 engine shares the float32 device");
    assert_eq!(a.gpu().made_counts(), first, "the float16 engine added to the float32 device's set");
    drop((a, b, c));
}
