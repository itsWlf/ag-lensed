"""Builds the Lensed light test scene in Nuke's USD based 3D system and saves it: Nuke -ti build_light_scene.py <script.nk> <stage.usda>.

A night street: a ground card under a faint ambient level, three point lights, each with a small emissive bulb so it shows in the plate, an Axis4 beacon with its own bulb, and a 35 mm camera that pans over frames 1 to 48.
ScanlineRender2 renders the plate; the Lensed Group takes it, with the Street scene (lights and camera) on its Scene input; GeoExport writes the stage to USD.
"""
import os
import sys

import nuke

script, stage = sys.argv[1].replace("\\", "/"), sys.argv[2].replace("\\", "/")
for d in (os.path.dirname(script), os.path.dirname(stage)):
    if not os.path.isdir(d):
        os.makedirs(d)

nuke.scriptClear()
root = nuke.root()
root["first_frame"].setValue(1)
root["last_frame"].setValue(48)
root["fps"].setValue(24)
hd = nuke.addFormat("1920 1080 1 lensed_lights_HD")
root["format"].setValue(hd)


def node(cls, name, x, y, **knobs):
    n = nuke.createNode(cls, inpanel=False)
    n.setName(name)
    n.setXYpos(x, y)
    for k, v in knobs.items():
        n[k].setValue(v)
    for i in range(n.inputs()):
        n.setInput(i, None)
    return n


def animate(knob, keys):
    """keys: [(frame, value or list)]."""
    knob.setAnimated()
    for frame, value in keys:
        values = value if isinstance(value, (list, tuple)) else [value]
        for i, v in enumerate(values):
            knob.setValueAt(v, frame, i)


# Ground: a checker card, 30 units on a side, lit by the lights.
checker = node("CheckerBoard2", "GroundChecker", 0, -400)
checker["format"].setValue(hd)
ground = node("GeoCard", "Ground", 0, -300, orientation="ZX", uniform_scale=30.0)
ground["prim_path"].setValue("/Street/Ground")
ground.setInput(0, None)
ground_mat = node("PreviewSurface", "GroundSurface", 150, -400)
ground_mat["diffuseColor"].setValue([0.18, 0.18, 0.18])
bind_ground = node("GeoBindMaterial", "BindGround", 0, -230)
bind_ground.setInput(0, ground)
bind_ground.setInput(1, ground_mat)

# Lights: (name, position, color, intensity, radius, emissive value), and the headlight's motion.
# Intensity is the UsdLux radiance of the light's surface and equals its bulb's emissive value, so the plate and the stage agree on how bright each source is.
LIGHTS = [
    ("StreetLamp_L", (-3.0, 3.2, -6.0), (1.0, 0.72, 0.42), 400.0, 0.12, 400.0),
    ("StreetLamp_R", (3.5, 3.0, -10.0), (0.62, 0.78, 1.0), 300.0, 0.12, 300.0),
    ("Headlight", (-6.0, 0.6, -14.0), (1.0, 0.97, 0.9), 2000.0, 0.06, 2000.0),
]
scene_inputs = [bind_ground]
x = 300
for name, pos, color, intensity, radius, emit in LIGHTS:
    light = node("PointLight", name, x, -300)
    light["prim_path"].setValue("/Street/Lights/" + name)
    light["translate"].setValue(list(pos))
    light["color"].setValue(list(color))
    light["intensity"].setValue(intensity)
    light["radius"].setValue(radius)
    light["falloff_type"].setValue("Quadratic")
    bulb = node("GeoSphere", name + "_Bulb", x, -200, radius=radius)
    bulb["prim_path"].setValue("/Street/Bulbs/" + name)
    surface = node("PreviewSurface", name + "_Glow", x + 120, -260)
    surface["diffuseColor"].setValue([0.0, 0.0, 0.0])
    surface["emissiveColor"].setValue([emit * c for c in color])
    bind = node("GeoBindMaterial", name + "_BindGlow", x, -130)
    bind.setInput(0, bulb)
    bind.setInput(1, surface)
    if name == "Headlight":
        # The headlight crosses the frame from left to right over the shot.
        animate(light["translate"], [(1, [-6.0, 0.6, -14.0]), (48, [6.0, 0.6, -14.0])])
    bulb["translate"].setExpression("%s.translate.x" % name, 0)
    bulb["translate"].setExpression("%s.translate.y" % name, 1)
    bulb["translate"].setExpression("%s.translate.z" % name, 2)
    scene_inputs += [light, bind]
    x += 260

# Beacon: an Axis4 with a bulb and no light, so it is a source of the plate and not of the 3D scene.
beacon = node("Axis4", "Beacon", x, -300)
beacon["prim_path"].setValue("/Street/Beacon")
beacon["translate"].setValue([1.2, 2.2, -4.0])
beacon_bulb = node("GeoSphere", "Beacon_Bulb", x, -200, radius=0.04)
beacon_bulb["prim_path"].setValue("/Street/Bulbs/Beacon")
beacon_glow = node("PreviewSurface", "Beacon_Glow", x + 120, -260)
beacon_glow["diffuseColor"].setValue([0.0, 0.0, 0.0])
beacon_glow["emissiveColor"].setValue([600.0, 80.0, 60.0])
beacon_bind = node("GeoBindMaterial", "Beacon_BindGlow", x, -130)
beacon_bind.setInput(0, beacon_bulb)
beacon_bind.setInput(1, beacon_glow)
for axis in range(3):
    beacon_bulb["translate"].setExpression("Beacon.translate.%s" % "xyz"[axis], axis)
scene_inputs += [beacon, beacon_bind]

# Camera: 35 mm on a full frame 16:9 back, 1.6 units up, panning from left to right.
cam = node("Camera4", "ShotCam", x + 260, -300)
cam["prim_path"].setValue("/Street/ShotCam")
cam["focal"].setValue(35.0)
cam["haperture"].setValue(36.0)
cam["vaperture"].setValue(20.25)
cam["translate"].setValue([0.0, 1.6, 6.0])
animate(cam["rotate"], [(1, [-2.0, 6.0, 0.0]), (48, [-2.0, -6.0, 0.0])])
scene_inputs.append(cam)

scene = node("GeoScene", "Street", 300, 20)
for i, n in enumerate(scene_inputs):
    scene.setInput(i, n)

render = node("ScanlineRender2", "RenderPlate", 300, 140)
# A faint ambient level shows the street: the point lights do not light the ground in ScanlineRender2 as set up here.
render["ambient"].setValue(0.04)
render.setInput(1, scene)
render.setInput(2, cam)

export = node("GeoExport", "ExportStage", 600, 140)
export.setInput(0, scene)
export["file"].setValue(stage)
export["file_type"].setValue("usda")

import lensed_nuke as lnuke  # noqa: E402
import lensed_rig  # noqa: E402

for n in nuke.allNodes():
    n.setSelected(False)
render.setSelected(True)
group = lnuke.create()
# A new node starts with the first look (FIRST_LOOK): Sources on with the manual source, the rows the lens has on, and Sensor response on.
# This check renders flare from the plate's sources with Sensor response off, as its expectations were made.
group["sources"].setValue("Plate")
group["sensorResponse_on"].setValue(False)
group.setXYpos(300, 260)
group.setInput(1, scene)
# The street is built in meters and the stage does not author metersPerUnit.
group["scene_unit"].setValue("Meters")
group["threshold"].setValue(5.0)
group["ghosts_gain"].setValue(300.0)
group["starburst_gain"].setValue(10.0)

viewer = nuke.createNode("Viewer", inpanel=False)
viewer.setXYpos(300, 400)
viewer.setInput(0, group)
viewer.setInput(1, render)


def stats(n, frame):
    """Max luminance and mean of r + g + b of a node at frame."""
    t = nuke.nodes.CurveTool()
    t.setInput(0, n)
    t["ROI"].setValue([0, 0, 1920, 1080])
    t["operation"].setValue("Max Luma Pixel")
    nuke.execute(t, frame, frame)
    peak = t["maxlumapixvalue"].valueAt(frame, 0) if t.knob("maxlumapixvalue") else None
    t["operation"].setValue("Avg Intensities")
    nuke.execute(t, frame, frame)
    mean = sum(t["intensitydata"].valueAt(frame, i) for i in range(3))
    nuke.delete(t)
    return peak, mean


for f in (1, 24, 48):
    print("PLATE frame %d peak %s mean %.4g" % ((f,) + stats(render, f)))
print("GROUP frame 1 peak %s mean %.4g" % stats(group, 1))

nuke.execute(export, 1, 48)
print("STAGE", stage, os.path.isfile(stage), os.path.getsize(stage) if os.path.isfile(stage) else 0)
nuke.scriptSaveAs(script, overwrite=1)
print("SAVED", script)
