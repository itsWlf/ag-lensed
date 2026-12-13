"""Builds and renders the three Blender test shots as multilayer EXR sequences with a Position pass.

Run headless with Blender's own Python, from the repository root:

    blender -b -P tests/fixtures/sequences/blender_shots.py -- --shot dolly_lights --out out/blender/dolly_lights
    blender -b -P tests/fixtures/sequences/blender_shots.py -- --shot sun_corner --out out/blender/sun_corner
    blender -b -P tests/fixtures/sequences/blender_shots.py -- --shot night_street --out out/blender/night_street
    blender -b -P tests/fixtures/sequences/blender_shots.py -- --shot all --out out/blender

Each shot is a small procedural Cycles scene (no external assets): a resolution of 960x540, 32 samples, and
`--frames` frames (default 24), OptiX when available, falling back to CPU.

Blender writes some camera header attributes of its own (under names such as `BlenderObjectCameraLens`), but
not the ones `host/py/lensed_host/exr.py` looks for (`docs/MODULES.md`'s camera metadata keys:
`focalLength`, `cameraAperture`, `cameraToWorld`). `tests/fixtures/sequences/stamp_camera.py` adds those,
reading the camera's lens, sensor width, and each frame's world matrix from a JSON file this script also
writes next to the frames (`<shot>.cameras.json`), with OpenImageIO.
"""

import argparse
import json
import math
import os
import sys

import bpy


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def setup_render(scene, width, height, samples, frame_count, out_path, video=False):
    """video=True writes one Rec. 709 H.264 MP4 instead of an EXR sequence, for the video import comparison
    (docs/TESTING.md): Blender's "Standard" view transform is a straightforward Rec. 709 gamma encode, matching
    the Rec. 709 (BT.1886) colorspace the sidecar's video importer offers, unlike "Filmic", which would not.
    No Position pass: a video carries color only.
    """
    scene.render.engine = "CYCLES"
    scene.cycles.samples = samples
    scene.cycles.use_denoising = False
    scene.render.resolution_x = width
    scene.render.resolution_y = height
    scene.render.resolution_percentage = 100
    scene.frame_start = 1
    scene.frame_end = frame_count
    scene.render.filepath = out_path
    if video:
        scene.view_settings.view_transform = "Standard"
        scene.render.image_settings.file_format = "FFMPEG"
        scene.render.ffmpeg.format = "MPEG4"
        scene.render.ffmpeg.codec = "H264"
        scene.render.ffmpeg.constant_rate_factor = "HIGH"
        scene.render.ffmpeg.ffmpeg_preset = "GOOD"
        # 10 bit needs an x264 build with high10 support; stock Blender ffmpeg does not have it, so this falls back to 8 bit and main.py reports which one `color_depth` ended up as after the render call fails over.
        try:
            scene.render.image_settings.color_depth = "10"
        except TypeError:
            pass
        return
    scene.render.image_settings.file_format = "OPEN_EXR_MULTILAYER"
    scene.render.image_settings.color_depth = "32"
    scene.render.image_settings.exr_codec = "ZIP"
    scene.view_layers[0].use_pass_position = True
    prefs = bpy.context.preferences.addons["cycles"].preferences
    prefs.get_devices()
    has_optix = any(d.type == "OPTIX" for d in prefs.devices)
    if has_optix:
        prefs.compute_device_type = "OPTIX"
        for d in prefs.devices:
            d.use = d.type in ("OPTIX",)
        scene.cycles.device = "GPU"
    else:
        scene.cycles.device = "CPU"


def add_camera(location, rotation_euler, lens_mm=35.0, sensor_width_mm=36.0):
    cam_data = bpy.data.cameras.new("Camera")
    cam_data.lens = lens_mm
    cam_data.sensor_width = sensor_width_mm
    cam = bpy.data.objects.new("Camera", cam_data)
    bpy.context.collection.objects.link(cam)
    cam.location = location
    cam.rotation_euler = rotation_euler
    bpy.context.scene.camera = cam
    return cam


def emissive_sphere(name, location, radius, color, strength):
    bpy.ops.mesh.primitive_uv_sphere_add(radius=radius, location=location, segments=16, ring_count=8)
    obj = bpy.context.active_object
    obj.name = name
    mat = bpy.data.materials.new(name + "_mat")
    mat.use_nodes = True
    emission = mat.node_tree.nodes.new("ShaderNodeEmission")
    emission.inputs["Color"].default_value = (*color, 1.0)
    emission.inputs["Strength"].default_value = strength
    out = mat.node_tree.nodes["Material Output"]
    mat.node_tree.links.new(emission.outputs["Emission"], out.inputs["Surface"])
    obj.data.materials.append(mat)
    return obj


def ground_plane(size, roughness, color=(0.02, 0.02, 0.03)):
    bpy.ops.mesh.primitive_plane_add(size=size, location=(0, 0, 0))
    obj = bpy.context.active_object
    obj.name = "Ground"
    mat = bpy.data.materials.new("Ground_mat")
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes["Principled BSDF"]
    bsdf.inputs["Base Color"].default_value = (*color, 1.0)
    bsdf.inputs["Roughness"].default_value = roughness
    obj.data.materials.append(mat)
    return obj


def keyframe_location(obj, frames_locations):
    for frame, loc in frames_locations:
        obj.location = loc
        obj.keyframe_insert(data_path="location", frame=frame)
    for fcurve in obj.animation_data.action.fcurves:
        for kp in fcurve.keyframe_points:
            kp.interpolation = "LINEAR"


def keyframe_rotation(obj, frames_rotations):
    for frame, rot in frames_rotations:
        obj.rotation_euler = rot
        obj.keyframe_insert(data_path="rotation_euler", frame=frame)
    for fcurve in obj.animation_data.action.fcurves:
        for kp in fcurve.keyframe_points:
            kp.interpolation = "LINEAR"


def build_dolly_lights(frame_count):
    """A dolly past a row of practical lights: six warm emissive spheres in a line, camera tracks sideways."""
    world = bpy.data.worlds.new("World")
    bpy.context.scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.01, 0.01, 0.015, 1.0)
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 1.0

    ground_plane(60, 0.6, color=(0.03, 0.03, 0.035))

    for i in range(6):
        x = (i - 2.5) * 2.2
        emissive_sphere(f"practical_{i}", (x, 6.0, 1.4), 0.18, (1.0, 0.82, 0.6), 400.0)

    cam = add_camera((-6.0, 0.0, 1.6), (math.radians(88), 0, 0), lens_mm=28.0)
    keyframe_location(cam, [(1, (-6.0, 0.0, 1.6)), (frame_count, (6.0, 0.0, 1.6))])
    keyframe_rotation(cam, [(1, (math.radians(88), 0, math.radians(2))), (frame_count, (math.radians(88), 0, math.radians(-2)))])
    return cam


def build_sun_corner(frame_count):
    """A bright sun disc enters frame from a corner while the camera pans."""
    world = bpy.data.worlds.new("World")
    bpy.context.scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.015, 0.02, 0.03, 1.0)
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 1.0

    ground_plane(80, 0.8, color=(0.02, 0.025, 0.02))
    emissive_sphere("sun_disc", (-80, 90, 45), 1.5, (1.0, 0.95, 0.85), 4000.0)

    cam = add_camera((0, 0, 1.7), (math.radians(90), 0, 0), lens_mm=24.0)
    keyframe_rotation(cam, [
        (1, (math.radians(90), 0, math.radians(-15))),
        (frame_count, (math.radians(90), 0, math.radians(55))),
    ])
    return cam


def build_night_street(frame_count):
    """A night street with speculars on wet ground and a car headlight crossing the frame edge."""
    world = bpy.data.worlds.new("World")
    bpy.context.scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.0, 0.0, 0.0, 1.0)
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.0

    ground_plane(50, 0.04, color=(0.015, 0.015, 0.02))

    bpy.ops.object.light_add(type="POINT", location=(-3, 8, 4.5))
    street_lamp = bpy.context.active_object
    street_lamp.data.energy = 1200.0
    street_lamp.data.color = (0.95, 0.9, 0.7)

    bpy.ops.object.light_add(type="POINT", location=(4, 14, 4.5))
    street_lamp2 = bpy.context.active_object
    street_lamp2.data.energy = 900.0
    street_lamp2.data.color = (0.9, 0.92, 1.0)

    headlight = emissive_sphere("headlight", (-5.0, 5.0, 0.6), 0.22, (0.85, 0.9, 1.0), 900.0)
    cam = add_camera((0, -2.0, 1.3), (math.radians(92), 0, 0), lens_mm=32.0)
    keyframe_location(headlight, [(1, (-8.0, 5.0, 0.6)), (frame_count, (8.0, 5.0, 0.6))])
    return cam


SHOTS = {
    "dolly_lights": build_dolly_lights,
    "sun_corner": build_sun_corner,
    "night_street": build_night_street,
}


def main():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    ap = argparse.ArgumentParser()
    ap.add_argument("--shot", required=True, choices=list(SHOTS) + ["all"])
    ap.add_argument("--out", required=True, help="output folder; frames are written as <shot>.####.exr inside it")
    ap.add_argument("--width", type=int, default=960)
    ap.add_argument("--height", type=int, default=540)
    ap.add_argument("--samples", type=int, default=32)
    ap.add_argument("--frames", type=int, default=24)
    ap.add_argument("--video", action="store_true", help="write one Rec. 709 H.264 MP4 instead of an EXR sequence, no Position pass")
    args = ap.parse_args(argv)

    shots = list(SHOTS) if args.shot == "all" else [args.shot]
    for name in shots:
        clear_scene()
        scene = bpy.context.scene
        out_root = args.out if args.shot != "all" else f"{args.out}/{name}"
        out_path = f"{out_root}/{name}.mp4" if args.video else f"{out_root}/{name}.####"
        setup_render(scene, args.width, args.height, args.samples, args.frames, out_path, video=args.video)
        cam = SHOTS[name](args.frames)

        if not args.video:
            # Camera matrix per frame, in the architecture doc's column vector convention (translation in elements 3, 7, 11):
            # Blender's camera already looks down -Z with +Y up in its own local frame, matching the rig's camera frame,
            # so camera.matrix_world needs no axis change, only this flattening.
            cameras = {}
            for f in range(1, args.frames + 1):
                scene.frame_set(f)
                bpy.context.view_layer.update()
                m = cam.matrix_world
                cameras[f] = {
                    "cameraToWorld": [v for row in m for v in row],
                    "focalLengthMm": cam.data.lens,
                    "sensorWidthMm": cam.data.sensor_width,
                }
            os.makedirs(out_root, exist_ok=True)
            with open(f"{out_root}/{name}.cameras.json", "w", encoding="utf-8") as fh:
                json.dump(cameras, fh, indent=2)

        bpy.ops.render.render(animation=True, write_still=False)
        depth = scene.render.image_settings.color_depth if args.video else "n/a"
        print(f"rendered {name}: {args.frames} frames at {args.width}x{args.height}, {args.samples} samples, video={args.video} depth={depth} -> {out_root}")


if __name__ == "__main__":
    main()
