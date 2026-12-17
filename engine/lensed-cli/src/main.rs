// Command line renderer on the session layer (engine/lensed-session): the scene is packed in Rust (engine/lensed-pack) and drawn on the native GPU engine (engine/lensed-gpu), with no JavaScript step.
// lensed render <scene.lensedscene.json> --out <dir> renders a scene document (docs/SCENE.md): its rig, its plate (EXR, PNG, or JPEG), and its emitters.
// The tool decodes no video: a scene whose input is a video file, and a --plate that names one, are refused with a message that says what to do instead.
// lensed render --rig <rig.json> --emitter "x,y,radiance,radius" --out <dir> renders a rig with test emitters, for quick checks without a scene file.
// lensed render --packed <packed-scene.json> --out <dir> renders a packed scene written by lensed pack.
// Each writes the layered EXR and the beauty EXR of host/web/export/jobs.js exportGhostLayers and exportBeauty, and with --stats the sum and peak of every layer.
// lensed pack writes the packed scene of a scene or rig as JSON; lensed bench prints frame times of a scene and of each variant a packed scene names.
// lensed pack install, list, remove, and verify handle lens packs, and lensed lenses lists every lens of the lens library (src/packs.rs, docs/PACKS.md).
// --rig and a scene's rig {path} also take a lens reference, pack:<id>/<file> or user:<file>, resolved by lensed-library; a pack that is not installed is refused, never replaced by another lens.
// lensed rimloss --rig <rig.json> prints the rim loss ledger of the field probes (lensed-core cutoff.rs rim_loss_at) per surface at a list of field angles; it needs no GPU.

mod packs;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use lensed_gpu::{LayerRequest, PackedScene, View};
use lensed_pack::document::{frame_path, manual_emitter};
use lensed_pack::plate::{depth_unit_mm, flatten_depth_plate, DepthLayerFile, DepthPlateOptions, PlateOptions};
use lensed_session::output::{layer_stats, slug, write_export_pair};
use lensed_session::{scene_light_emitters, DocumentOptions, Session};
use serde_json::{json, Value};

pub const USAGE: &str = "usage:
  lensed render <scene.lensedscene.json> --out <dir> [--frame n] [--layers a,b,...] [--half] [--stats <file.json>] [--kernels dir]
  lensed render --rig <rig.json> --emitter \"x,y,radiance,radius\" [--emitter ...] [--emitters <emitters.json>] [--scene-lights <lights.json>] [--plate <file>] [--plate-layer name] [--plate-colorspace id] [--depth-layer <file.exr> ...] [--depth-channel name] [--depth d] [--depth-unit mm|cm|m|in|ft] [--depth-inverse] --out <dir> [options]
  lensed render --packed <packed-scene.json> --out <dir> [options]
  lensed pack <scene.lensedscene.json> | --rig <rig.json> --emitter ... --out <packed-scene.json> [--frame n]
  lensed bench <scene.lensedscene.json> | --rig ... | --packed <packed-scene.json> [--frames n] [--kernels dir]
  lensed rimloss --rig <rig.json> [--fields 0,10,20,30] [--fnumber f] [--json]
  lensed pack install <pack.zip or pack folder> [--to <folder>] [--json]
  lensed pack list [--json]
  lensed pack remove <pack id> [--from <folder>] [--json]
  lensed pack verify <pack.zip, pack folder, or installed pack id>
  lensed lenses [--menu] [--json]
Packs install into the user lens folder unless --to names a studio folder; LENSED_LENS_PATH lists the studio folders, searched before the user folder.
--rig takes a rig file or a lens reference: pack:<pack id>/<file> or user:<file>.
Emitters: x and y are field angles in degrees, radiance is linear Rec. 709 gray, radius is the angular radius in degrees.
--emitters reads a JSON array of emitters as lensed-core reads them ({dir, distanceMm, radiance, angularRadius}, lens frame, docs/ARCHITECTURE.md), added after the --emitter ones.
--plate with no emitters extracts the plate's sources at the rig's threshold (sources.mode luminance).
Plates are EXR, PNG, or JPEG files; a video file, as --plate or as a scene's input, is refused, and its frames are rendered in the app or converted to an EXR sequence first.
--depth-layer names a layer of the depth of field plate (docs/schema/depthoffield.md), nearest first, up to three: an EXR with RGBA and a depth channel, its path taking --frame for a frame token; without --plate the layers composited front over back are the plate.
--depth gives every pixel of every layer that depth in place of a depth channel, so a layer needs none.
--depth-unit sets the unit of the depth channel and of --depth (m when left out), and --depth-inverse reads the channel as 1 / depth.
--scene-lights reads a scene lights document (the camera and lights of a 3D scene, docs/INPUTS.md) and maps it to emitters through the rig as the plugins do, the camera at the entrance pupil.
--layers takes ghost:<id> to break out one ghost; ghost alone breaks out every ghost.";

#[derive(Default)]
struct Args {
    command: String,
    scene: Option<PathBuf>,
    rig: Option<PathBuf>,
    packed: Option<PathBuf>,
    emitters: Vec<String>,
    emitters_file: Option<PathBuf>,
    scene_lights: Option<PathBuf>,
    plate: Option<PathBuf>,
    plate_layer: Option<String>,
    plate_colorspace: Option<String>,
    depth_layers: Vec<String>,
    depth_channel: Option<String>,
    depth_constant: Option<f64>,
    depth_unit: Option<String>,
    depth_inverse: bool,
    out: Option<PathBuf>,
    layers: Option<Vec<String>>,
    half: bool,
    frame: Option<u32>,
    frames: u32,
    stats: Option<PathBuf>,
    kernels: Option<PathBuf>,
    fields: Option<Vec<f64>>,
    f_number: Option<f64>,
    json: bool,
}

fn parse() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let command = it.next().ok_or(USAGE)?;
    let mut a = Args { command, frames: 50, ..Default::default() };
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--out" => a.out = Some(value("--out")?.into()),
            "--rig" => a.rig = Some(value("--rig")?.into()),
            "--packed" => a.packed = Some(value("--packed")?.into()),
            "--emitter" => a.emitters.push(value("--emitter")?),
            "--emitters" => a.emitters_file = Some(value("--emitters")?.into()),
            "--scene-lights" => a.scene_lights = Some(value("--scene-lights")?.into()),
            "--plate" => a.plate = Some(value("--plate")?.into()),
            "--plate-layer" => a.plate_layer = Some(value("--plate-layer")?),
            "--plate-colorspace" => a.plate_colorspace = Some(value("--plate-colorspace")?),
            "--depth-layer" => a.depth_layers.push(value("--depth-layer")?),
            "--depth-channel" => a.depth_channel = Some(value("--depth-channel")?),
            "--depth" => a.depth_constant = Some(value("--depth")?.parse().map_err(|_| "--depth takes a number")?),
            "--depth-unit" => a.depth_unit = Some(value("--depth-unit")?),
            "--depth-inverse" => a.depth_inverse = true,
            "--layers" => a.layers = Some(value("--layers")?.split(',').filter(|s| !s.is_empty()).map(String::from).collect()),
            "--half" => a.half = true,
            "--frame" => a.frame = Some(value("--frame")?.parse().map_err(|_| "--frame takes a number")?),
            "--frames" => a.frames = value("--frames")?.parse().map_err(|_| "--frames takes a number")?,
            "--stats" => a.stats = Some(value("--stats")?.into()),
            "--kernels" => a.kernels = Some(value("--kernels")?.into()),
            "--fields" => {
                let v = value("--fields")?;
                a.fields =
                    Some(v.split(',').map(|x| x.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| "--fields takes numbers separated by commas")?);
            }
            "--fnumber" => a.f_number = Some(value("--fnumber")?.parse().map_err(|_| "--fnumber takes a number")?),
            "--json" => a.json = true,
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{USAGE}")),
            s if a.scene.is_none() => a.scene = Some(PathBuf::from(s)),
            s => return Err(format!("unexpected argument {s}\n{USAGE}")),
        }
    }
    let sources = [a.scene.is_some(), a.rig.is_some(), a.packed.is_some()].iter().filter(|&&x| x).count();
    if sources != 1 {
        return Err(format!("give one of a scene file, --rig, or --packed\n{USAGE}"));
    }
    if (!a.emitters.is_empty() || a.emitters_file.is_some() || a.scene_lights.is_some() || a.plate.is_some() || !a.depth_layers.is_empty()) && a.rig.is_none() {
        return Err("--emitter, --plate, and --depth-layer go with --rig; a scene file carries its own".into());
    }
    Ok(a)
}

// A session whose GPU engine is made when a command first draws, so pack and a scene that fails to load need no GPU.
fn session(args: &Args) -> Session {
    let mut s = Session::deferred(args.kernels.clone(), false);
    s.set_budget(lensed_gpu::BudgetSetting { host: lensed_gpu::HostKind::Cli, ..Default::default() });
    s
}

// An emitter from "x,y,radiance,radius": field angles and angular radius in degrees, linear gray radiance.
fn parse_emitter(text: &str, distance_mm: f64) -> Result<lensed_core::Emitter, String> {
    let v: Vec<f64> =
        text.split(',').map(|s| s.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| format!("--emitter {text}: expected x,y,radiance,radius"))?;
    let [x, y, radiance, radius] = v[..] else { return Err(format!("--emitter {text}: expected four numbers x,y,radiance,radius")) };
    if radiance.is_nan() || radius.is_nan() || radiance < 0.0 || radius < 0.0 {
        return Err(format!("--emitter {text}: radiance and radius must be numbers >= 0"));
    }
    Ok(manual_emitter(x, y, radiance, radius, distance_mm))
}

// Prints to stderr one line per warning of a rig or scene file (lensed_core document_warnings): the fields this build does not know and the file's recorded writer.
// A scene that names its rig by path gets the rig file's warnings too; a file that cannot be read prints nothing, since opening it reports the error.
fn warn_unknown_fields(path: &Path) {
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else { return };
    for w in lensed_core::document_warnings(&doc) {
        eprintln!("lensed: warning: {}: {w}", path.display());
    }
    if let Some(rig) = doc.get("rig").and_then(|r| r.get("path")).and_then(Value::as_str) {
        if lensed_library::is_reference(rig) {
            if let Ok(r) = packs::library().resolve(rig) {
                warn_unknown_fields(&r.path);
            }
            return;
        }
        let rig = Path::new(rig);
        let rig = if rig.is_absolute() { rig.to_path_buf() } else { path.parent().unwrap_or(Path::new("")).join(rig) };
        warn_unknown_fields(&rig);
    }
}

// The file of a --rig argument and the name the output records for it: a lens reference resolves through the lens library and is recorded as the reference, a path is read as given.
fn rig_file(arg: &Path) -> Result<(PathBuf, String), String> {
    let text = arg.to_string_lossy();
    if lensed_library::is_reference(&text) {
        let r = packs::library().resolve(&text).map_err(|e| e.to_string())?;
        return Ok((r.path, r.reference));
    }
    Ok((arg.to_path_buf(), arg.display().to_string()))
}

// Sets the scene of a rig file with the --emitter test emitters and an optional --plate.
// The rig renders as the file holds it, the test emitters carry no manual index, scene lights are appended without merging them with the others, and the plate's sources are not tracked.
// A --rig that is a lens reference (pack:<id>/<file> or user:<file>) is resolved through the lens library first.
fn rig_scene(args: &Args, rig_arg: &Path, session: &mut Session) -> Result<(), String> {
    let (rig_path, label) = rig_file(rig_arg)?;
    let rig_path = rig_path.as_path();
    warn_unknown_fields(rig_path);
    let text = std::fs::read_to_string(rig_path).map_err(|e| format!("{}: {e}", rig_path.display()))?;
    let rig = lensed_core::Rig::from_json(&text).map_err(|e| format!("{}: {e}", rig_path.display()))?;
    let mut emitters = args.emitters.iter().map(|e| parse_emitter(e, rig.sources.assumed_distance_mm)).collect::<Result<Vec<_>, _>>()?;
    if let Some(path) = &args.emitters_file {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let list: Vec<lensed_core::Emitter> = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        emitters.extend(list);
    }
    if let Some(path) = &args.scene_lights {
        // The scene lights document of a host (docs/INPUTS.md), mapped as lensed_scene_set_scene_lights of lensed-ffi does: the rig's light selection, then the camera center at the entrance pupil.
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let scene = lensed_core::scene_lights::SceneLights::from_json(&text).map_err(|e| format!("{}: {}", path.display(), e.0))?;
        emitters.extend(scene_light_emitters(&scene, &rig).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    // A plate with no emitters given is a luminance scene: its sources are extracted at the rig's threshold, as a scene document's emitters.mode "extracted".
    let extract = args.plate.is_some() && emitters.is_empty() && rig.sources.mode == "luminance";
    session.set_rig(rig);
    if let Some(p) = &args.plate {
        let options = PlateOptions { layer: args.plate_layer.clone(), colorspace: args.plate_colorspace.clone() };
        session.read_plate(p, &options)?;
    }
    if !args.depth_layers.is_empty() {
        let frame = i64::from(args.frame.unwrap_or(0));
        let files: Vec<DepthLayerFile> = args
            .depth_layers
            .iter()
            .map(|l| DepthLayerFile { path: frame_path(l, frame).into(), layer: None, depth_channel: args.depth_channel.clone(), depth: args.depth_constant })
            .collect();
        let unit = args.depth_unit.as_deref().unwrap_or("m");
        let unit_mm = depth_unit_mm(unit).ok_or_else(|| format!("--depth-unit {unit}: expected mm, cm, m, in, or ft"))?;
        let options = DepthPlateOptions { colorspace: args.plate_colorspace.clone(), unit_mm, inverse: args.depth_inverse, ..Default::default() };
        session.read_depth_plate(&files, &options)?;
        if args.plate.is_none() {
            let flat = session.depth_plate().map(flatten_depth_plate);
            session.set_plate_image(flat);
        }
    }
    let extract = extract || (args.plate.is_none() && !args.depth_layers.is_empty() && emitters.is_empty() && session.rig().is_some_and(|r| r.sources.mode == "luminance"));
    if extract {
        session.extract_emitters(-1.0, false)?;
    } else {
        session.set_emitters(emitters);
    }
    session.set_frame(args.frame.unwrap_or(0))?;
    session.set_source(json!({ "rig": label, "generator": "lensed" }));
    Ok(())
}

// The packed scene the arguments name: a scene document or a rig packed by the session, or a packed scene file.
// A scene document loads with the default DocumentOptions: paths relative to the scene file's folder, the first frame of a sequence and frame 0 for a scene without a frame, the rig's own render switches and sensor, and no tracking.
fn packed_scene(args: &Args, session: &mut Session) -> Result<(PackedScene, PathBuf), String> {
    if let Some(p) = &args.packed {
        return Ok((PackedScene::load(p).map_err(|e| e.to_string())?, p.clone()));
    }
    let path = match (&args.scene, &args.rig) {
        (Some(s), _) => {
            warn_unknown_fields(s);
            session.load_scene_document(s, &DocumentOptions { frame: args.frame.map(i64::from), ..Default::default() })?;
            s.clone()
        }
        (None, Some(r)) => {
            rig_scene(args, r, session)?;
            r.clone()
        }
        _ => return Err(USAGE.into()),
    };
    Ok((session.pack()?, path))
}

// File name stem from the rig name, as slug in host/web/export/jobs.js, or the input file's stem.
fn stem(scene: &PackedScene, path: &Path) -> String {
    let name =
        scene.source.get("rigName").and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| path.file_stem().unwrap().to_string_lossy().into_owned());
    slug(&name)
}

fn render(args: &Args) -> Result<(), String> {
    let out = args.out.clone().ok_or("render needs --out <dir>")?;
    let mut session = session(args);
    let t0 = Instant::now();
    let (scene, path) = packed_scene(args, &mut session)?;
    let pack_ms = t0.elapsed().as_secs_f64() * 1e3;
    let name = stem(&scene, &path);
    let emitters = scene.emitters.count;
    // Makes the GPU engine before the render is timed.
    session.engine_stats()?;
    let t1 = Instant::now();
    let frame = args.frame.unwrap_or(scene.frame);
    session.set_scene(scene)?;
    let mut request = match &args.layers {
        Some(list) => LayerRequest::only(list, args.half),
        None => LayerRequest { half: args.half, ..LayerRequest::all() },
    };
    request.beauty = true;
    request.frame = Some(frame);
    let set = session.read_layers(&request)?;
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let layered = out.join(format!("{name}_ghosts.exr"));
    let beauty = out.join(format!("{name}_beauty.exr"));
    let written = write_export_pair(&layered, &beauty, &set, emitters)?;
    if let Some(p) = &args.stats {
        let text = serde_json::to_string_pretty(&layer_stats(&set, Some(emitters))).unwrap();
        std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let s = session.engine_stats()?;
    println!(
        "{}: {} layers, {} by {}, {} emitters ({} {}), pack {:.1} ms, render {:.1} ms",
        layered.display(),
        written,
        set.width,
        set.height,
        emitters,
        s.adapter,
        s.backend,
        pack_ms,
        t1.elapsed().as_secs_f64() * 1e3
    );
    println!("{}", beauty.display());
    Ok(())
}

fn pack(args: &Args) -> Result<(), String> {
    let out = args.out.clone().ok_or("pack needs --out <packed-scene.json>")?;
    let (scene, _) = packed_scene(args, &mut session(args))?;
    let text = serde_json::to_string(&scene).map_err(|e| e.to_string())?;
    std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "{}: {} emitters, {} meshes ({} primary), {} ghost ranges",
        out.display(),
        scene.emitters.count,
        scene.meshes.count,
        scene.meshes.primary,
        scene.meshes.ranges.len()
    );
    Ok(())
}

// Times `frames` drawn frames of one scene after a warm up frame; returns (mean ms, min ms).
fn time_frames(session: &mut Session, frames: u32) -> Result<(f64, f64), String> {
    let view = View::default();
    session.draw(&view)?;
    session.wait()?;
    let mut total = 0.0;
    let mut best = f64::INFINITY;
    for _ in 0..frames.max(1) {
        let t = Instant::now();
        session.draw(&view)?;
        session.wait()?;
        let ms = t.elapsed().as_secs_f64() * 1e3;
        total += ms;
        best = best.min(ms);
    }
    Ok((total / frames.max(1) as f64, best))
}

fn bench(args: &Args) -> Result<(), String> {
    let mut session = session(args);
    let (scene, path) = packed_scene(args, &mut session)?;
    let variants: Vec<(String, String)> = scene.variants.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut list = vec![("scene".to_string(), path.clone(), scene)];
    let dir = path.parent().unwrap_or(Path::new("."));
    for (k, v) in variants {
        let p = dir.join(v);
        let s = PackedScene::load(&p).map_err(|e| e.to_string())?;
        list.push((k, p, s));
    }
    let s = session.engine_stats()?;
    println!("{} ({}), {} frames each", s.adapter, s.backend, args.frames);
    for (label, path, scene) in list {
        let (emitters, meshes) = (scene.emitters.count, scene.meshes.count);
        session.set_scene(scene)?;
        let (mean, best) = time_frames(&mut session, args.frames)?;
        let t = Instant::now();
        let set = session.read_layers(&LayerRequest::all())?;
        let export = t.elapsed().as_secs_f64() * 1e3;
        println!(
            "{label:<12} {:<40} {emitters:>5} emitters {meshes:>7} meshes  frame {mean:>8.2} ms (min {best:.2})  export {export:.0} ms ({} layers)",
            path.file_name().unwrap().to_string_lossy(),
            set.layers.len()
        );
    }
    Ok(())
}

// Prints the rim loss ledger of a rig at the --fields angles (degrees, along +x), at the rig's iris or --fnumber: per surface the direct path's and the summed ghosts' fractions of the on axis pupil flux, and the light the iris blocks.
fn rimloss(args: &Args) -> Result<(), String> {
    let (path, _) = rig_file(args.rig.as_ref().ok_or("rimloss needs --rig")?)?;
    let path = &path;
    warn_unknown_fields(path);
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut value: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(f) = args.f_number {
        value["iris"]["fNumber"] = json!(f);
    }
    let rig = lensed_core::Rig::from_value(&value).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut table = lensed_core::cutoff::FieldTable::for_rig(&rig).map_err(|e| e.to_string())?;
    let iris = table.ctx.iris_radius;
    let fields = args.fields.clone().unwrap_or_else(|| vec![0.0, 10.0, 20.0, 30.0]);
    let mut rows = vec![];
    for deg in fields {
        let a = deg.to_radians();
        let dir = [a.sin(), 0.0, -a.cos()];
        let r = lensed_core::cutoff::rim_loss_at(&mut table, &dir, iris, None).map_err(|e| e.to_string())?;
        rows.push((deg, r));
    }
    if args.json {
        let out: Vec<Value> = rows
            .iter()
            .map(|(deg, r)| match r {
                Some(r) => json!({ "fieldDeg": deg, "direct": r.direct, "ghosts": r.ghosts, "iris": r.iris }),
                None => json!({ "fieldDeg": deg, "direct": null }),
            })
            .collect();
        println!("{}", json!({ "rig": rig.name, "fNumber": rig.iris.f_number, "irisRadius": iris, "fields": out }));
        return Ok(());
    }
    println!("{}  f/{}  iris radius {iris:.4} (fractions of the on axis pupil flux, percent)", rig.name, rig.iris.f_number);
    let n = rig.lens.surfaces.len();
    print!("{:>8} {:>8}", "surface", "type");
    for (deg, _) in &rows {
        print!(" {:>10} {:>10}", format!("{deg} direct"), format!("{deg} ghosts"));
    }
    println!();
    for s in 0..n {
        let kind = format!("{:?}", rig.lens.surfaces[s].kind).to_lowercase();
        print!("{s:>8} {kind:>8}");
        for (_, r) in &rows {
            match r {
                Some(r) => print!(" {:>10.4} {:>10.5}", 100.0 * r.direct[s], 100.0 * r.ghosts[s]),
                None => print!(" {:>10} {:>10}", "", ""),
            }
        }
        println!();
    }
    print!("{:>8} {:>8}", "iris", "");
    for (_, r) in &rows {
        match r {
            Some(r) => print!(" {:>10.4} {:>10}", 100.0 * r.iris, ""),
            None => print!(" {:>10} {:>10}", "", ""),
        }
    }
    println!();
    Ok(())
}

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let library_command = match words.first().map(String::as_str) {
        Some("lenses") => Some(("lenses", &words[1..])),
        Some("pack") if matches!(words.get(1).map(String::as_str), Some("install" | "list" | "remove" | "verify")) => Some(("pack", &words[1..])),
        _ => None,
    };
    let result = match library_command {
        Some((command, rest)) => packs::run(command, rest),
        None => run(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lensed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    parse().and_then(|args| match args.command.as_str() {
        "render" => render(&args),
        "pack" => pack(&args),
        "bench" => bench(&args),
        "rimloss" => rimloss(&args),
        other => Err(format!("unknown command {other}\n{USAGE}")),
    })
}
