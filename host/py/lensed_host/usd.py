"""Lights and camera from a USD stage through usd-core.

Matrices are 16 numbers, row major, column vector convention (translation in elements 3, 7, 11).
USD stores matrices in the row vector convention, so they are transposed on read.
Positions, radii, and sizes are in scene units.
Camera focal length and apertures are returned in millimeters: the authored value times `lensUnitMm`.
The pipeline exports them divided by 100 (focalLength 0.32 is a 32 mm lens) whatever the stage's metersPerUnit, so the factor is 100 (`lensUnitSource` `hundredths`).
When the authored horizontal aperture times 100 is outside 1 to 100 mm and the authored aperture is inside it, the camera is read as plain millimeters instead: factor 1 (`lensUnitSource` `millimeters`).
The first camera of the stage decides the factor unless a camera prim is named, and the factor applies to every camera.
`scene_unit_mm` is accepted by the functions below and does not change the result.
Light inputs are read from `inputs:<name>`, then from the bare `<name>` of the UsdLux schema before USD 21.02.
`lights_and_camera` evaluates everything at one time code: the stage start time when the stage authors a time range, otherwise the default time.
`stage_inventory` lists every camera and every light with a value per authored time code, for the sources pane's camera and light pickers.
`lights_and_camera` with `occlusion` also gives each light the share of its emitting area the camera sees past the stage's meshes (`visibleFraction`) and the centroid of that part (`visiblePosition`), by rays from sample points over the area to the camera (light_visibility).
Both take a path to a stage file or an open `Usd.Stage`, such as the one Nuke's `node.getStage()` returns.
"""

import collections
import fnmatch
import math
import os
import re
import threading
import weakref
from pathlib import Path

try:
    import numpy as _np
except ImportError:
    _np = None

from pxr import Gf, Sdf, Tf, Usd, UsdGeom, UsdLux


def _to_rig_matrix(matrix):
    """Return a Gf.Matrix4d (row vector convention) as 16 numbers in the column vector convention."""
    return [float(matrix[col][row]) for row in range(4) for col in range(4)]


def _get(prim, name, default=None, time=Usd.TimeCode.Default()):
    attribute = prim.GetAttribute(name)
    if not attribute or not attribute.IsValid():
        return default
    value = attribute.Get(time)
    return default if value is None else value


def _input(prim, name, default=None, time=Usd.TimeCode.Default()):
    """A light input: an authored `inputs:<name>`, else an authored bare `<name>` (UsdLux before USD 21.02), else the schema fallback of `inputs:<name>`."""
    for attribute_name in ("inputs:" + name, name):
        attribute = prim.GetAttribute(attribute_name)
        if attribute and attribute.IsValid() and attribute.HasAuthoredValue():
            value = attribute.Get(time)
            if value is not None:
                return value
    return _get(prim, "inputs:" + name, default, time)


def _uniform_scale(matrix):
    det = abs(matrix.ExtractRotationMatrix().GetDeterminant())
    return det ** (1.0 / 3.0) if det > 0.0 else 1.0


def _is_light(prim):
    return prim.HasAPI(UsdLux.LightAPI) or prim.IsA(UsdLux.BoundableLightBase) or prim.IsA(UsdLux.NonboundableLightBase)


def lens_unit_mm(stage=None, scene_unit_mm=None):
    """Millimeters per authored lens unit by the pipeline convention: 100, whatever the stage's metersPerUnit.

    `stage` and `scene_unit_mm` are accepted for compatibility and are not used.
    """
    return 100.0


def _plausible_aperture_mm(value):
    return 1.0 <= value <= 100.0


def lens_unit(stage, scene_unit_mm=None, prim=None, time=Usd.TimeCode.Default()):
    """Return `(factor, source)`, the millimeters per authored lens unit of a camera and how it was chosen.

    The factor is 100 (`hundredths`) when it turns the camera's horizontal aperture into 1 to 100 mm.
    Otherwise it is 1 (`millimeters`) when the authored aperture is already 1 to 100 mm.
    Otherwise it is 100.
    Without a camera prim the factor is 100.
    `scene_unit_mm` is not used.
    """
    convention = lens_unit_mm(stage, scene_unit_mm)
    if prim is None:
        return convention, "hundredths"
    raw = float(_get(prim, "horizontalAperture", 20.955, time))
    if _plausible_aperture_mm(raw * convention):
        return convention, "hundredths"
    if _plausible_aperture_mm(raw):
        return 1.0, "millimeters"
    return convention, "hundredths"


def _first_camera(stage):
    for prim in stage.Traverse(Usd.TraverseInstanceProxies()):
        if prim.IsA(UsdGeom.Camera):
            return prim
    return None


def _camera(prim, cache, time, lens_mm=1.0):
    """A camera at a time code; `lens_mm` converts its focal length and apertures to millimeters (lens_unit)."""
    world = cache.GetLocalToWorldTransform(prim)
    clipping = _get(prim, "clippingRange", Gf.Vec2f(1.0, 1000000.0), time)
    return {
        "path": str(prim.GetPath()),
        "cameraToWorld": _to_rig_matrix(world),
        "focalLengthMm": float(_get(prim, "focalLength", 50.0, time)) * lens_mm,
        "horizontalApertureMm": float(_get(prim, "horizontalAperture", 20.955, time)) * lens_mm,
        "verticalApertureMm": float(_get(prim, "verticalAperture", 15.2908, time)) * lens_mm,
        "fNumber": float(_get(prim, "fStop", 0.0, time)),
        "focusDistance": float(_get(prim, "focusDistance", 0.0, time)),
        "projection": str(_get(prim, "projection", "perspective", time)),
        "clippingRange": [float(clipping[0]), float(clipping[1])],
    }


def _light_link(prim, time):
    """Raw targets of the prim's lightLink collection, when one is authored. None when there is none."""
    collection = Usd.CollectionAPI.Get(prim, "lightLink")
    if not collection:
        return None
    includes = collection.GetIncludesRel()
    excludes = collection.GetExcludesRel()
    include_targets = includes.GetTargets() if includes else []
    exclude_targets = excludes.GetTargets() if excludes else []
    if not include_targets and not exclude_targets:
        return None
    include_root_attr = collection.GetIncludeRootAttr()
    include_root = bool(include_root_attr.Get(time)) if include_root_attr and include_root_attr.IsValid() else True
    return {
        "includes": [str(t) for t in include_targets],
        "excludes": [str(t) for t in exclude_targets],
        "includeRoot": include_root,
    }


def _light(prim, cache, time):
    world = cache.GetLocalToWorldTransform(prim)
    scale = _uniform_scale(world)
    position = world.ExtractTranslation()
    travel = world.TransformDir(Gf.Vec3d(0.0, 0.0, -1.0)).GetNormalized()
    imageable = UsdGeom.Imageable(prim)
    is_boundable_or_nonboundable = prim.IsA(UsdLux.BoundableLightBase) or prim.IsA(UsdLux.NonboundableLightBase)
    light = {
        "path": str(prim.GetPath()),
        "type": str(prim.GetTypeName()),
        "isGeometryLight": bool(prim.HasAPI(UsdLux.LightAPI) and not is_boundable_or_nonboundable),
        "position": [float(v) for v in position],
        "direction": [float(v) for v in travel],
        "color": [float(v) for v in _input(prim, "color", Gf.Vec3f(1.0, 1.0, 1.0), time)],
        "intensity": float(_input(prim, "intensity", 1.0, time)),
        "exposure": float(_input(prim, "exposure", 0.0, time)),
        "visibility": str(imageable.ComputeVisibility(time)),
        "purpose": str(imageable.ComputePurpose()),
    }
    light_link = _light_link(prim, time)
    if light_link is not None:
        light["lightLink"] = light_link
    if _input(prim, "enableColorTemperature", False, time):
        light["colorTemperature"] = float(_input(prim, "colorTemperature", 6500.0, time))
    for key in ("radius", "width", "height", "length"):
        value = _input(prim, key, None, time)
        if value is not None:
            light[key] = float(value) * scale
    angle = _input(prim, "angle", None, time)
    if angle is not None:
        light["angleDeg"] = float(angle)
    if prim.IsA(UsdGeom.Mesh):
        light["subsets"] = _subset_names(prim)
    return light


def _subset_names(prim):
    """Names of a mesh's GeomSubsets, the face groups a source can be placed on (`subset` in `sources.usd.lights`)."""
    return [s.GetPrim().GetName() for s in UsdGeom.Subset.GetAllGeomSubsets(UsdGeom.Mesh(prim))]


# The `type` of a mesh or xform that is not a light, switched on as an emitter in `sources.usd.lights`.
PLAIN_SOURCE_TYPE = "GeometrySource"

# Most plain sources `stage_inventory` lists; a stage can hold far more meshes and xforms than anyone picks from.
MAX_LISTED_SOURCES = 2000


def _is_plain_source(prim):
    """Whether a prim is a mesh or an xform that is not a light or a camera."""
    return (prim.IsA(UsdGeom.Mesh) or prim.IsA(UsdGeom.Xform)) and not _is_light(prim) and not prim.IsA(UsdGeom.Camera)


def _plain_source(prim, cache, time):
    """A mesh or xform as a light: white, intensity 1, no exposure, its origin as position; the selection's color, intensity, and exposure replace these in the mapping."""
    world = cache.GetLocalToWorldTransform(prim)
    imageable = UsdGeom.Imageable(prim)
    light = {
        "path": str(prim.GetPath()),
        "type": PLAIN_SOURCE_TYPE,
        "primType": str(prim.GetTypeName()),
        "isGeometryLight": False,
        "position": [float(v) for v in world.ExtractTranslation()],
        "direction": [float(v) for v in world.TransformDir(Gf.Vec3d(0.0, 0.0, -1.0)).GetNormalized()],
        "color": [1.0, 1.0, 1.0],
        "intensity": 1.0,
        "exposure": 0.0,
        "visibility": str(imageable.ComputeVisibility(time)),
        "purpose": str(imageable.ComputePurpose()),
    }
    if prim.IsA(UsdGeom.Mesh):
        light["subsets"] = _subset_names(prim)
    return light


def _subset_points(mesh, points, subset, time):
    """The points of the faces a GeomSubset of the mesh names, or None when the mesh has no subset of that name."""
    found = next((s for s in UsdGeom.Subset.GetAllGeomSubsets(mesh) if s.GetPrim().GetName() == subset), None)
    if found is None:
        return None
    faces = found.GetIndicesAttr().Get(time) or []
    counts = mesh.GetFaceVertexCountsAttr().Get(time) or []
    indices = mesh.GetFaceVertexIndicesAttr().Get(time) or []
    try:
        import numpy as np
    except ImportError:
        np = None
    if np is not None:
        counts = np.asarray(counts, dtype=np.int64)
        faces = np.asarray(faces, dtype=np.int64)
        faces = faces[(faces >= 0) & (faces < len(counts))]
        starts = np.concatenate([[0], np.cumsum(counts)[:-1]])
        lengths = counts[faces]
        rows = np.repeat(starts[faces], lengths) + np.arange(int(lengths.sum())) - np.repeat(np.cumsum(lengths) - lengths, lengths)
        used = np.unique(np.asarray(indices, dtype=np.int64)[rows])
        return [points[int(i)] for i in used]
    starts, at = [], 0
    for count in counts:
        starts.append(at)
        at += count
    used = {indices[starts[f] + j] for f in faces if 0 <= f < len(counts) for j in range(counts[f])}
    return [points[i] for i in sorted(used)]


def _mesh_world_range(prim, cache, time, subset=None):
    """The world aligned box of a mesh's points, or of the points of the faces of its GeomSubset `subset`; None when the subset is missing or there are no points.

    The box is computed from the points (`UsdGeom.PointBased.ComputeExtent`), not read from the authored `extent`, which exporters can leave stale (a unit box on the Cadillac F1 asset's back_lights_geo).
    """
    mesh = UsdGeom.Mesh(prim)
    points = mesh.GetPointsAttr().Get(time)
    if not points:
        return None
    if subset:
        points = _subset_points(mesh, points, subset, time)
        if not points:
            return None
    extent = UsdGeom.PointBased.ComputeExtent(points)
    if extent is None or len(extent) != 2:
        return None
    local = Gf.Range3d(Gf.Vec3d(extent[0]), Gf.Vec3d(extent[1]))
    return Gf.BBox3d(local, cache.GetLocalToWorldTransform(prim)).ComputeAlignedRange()


def _box_candidate(box):
    """A placement from a world box: its center and the radius of a disk with the area of its two largest sides; None for a missing or empty box."""
    if box is None or box.IsEmpty():
        return None
    low, high = box.GetMin(), box.GetMax()
    sides = sorted(high[k] - low[k] for k in range(3))
    return {"center": [0.5 * (low[k] + high[k]) for k in range(3)], "radius": (sides[1] * sides[2] / math.pi) ** 0.5}


def _place_geometry(prim, light, bbox, choice, cache=None, time=Usd.TimeCode.Default()):
    """Records where a mesh light or mesh source can sit, and sets its `position` and `radius` for the selection entry `choice`, without reading its faces one by one.

    The candidates (read by `sources._geometry_placement`, which picks one per selection entry): `origin`, the prim's transform origin;
    `bounds`, the center and size of the world box of a mesh's points (_mesh_world_range, not the authored `extent`) or of an xform's children (`bbox`);
    and for a mesh with GeomSubsets, `subsetBounds`, the same for the points of each subset's faces, by name, such as the emissive faces of a lamp mesh.
    A candidate's radius is that of a disk with the area of the box's two largest sides.
    `position` and `radius` follow the same rule as the mapping: `shape` `point` takes the origin, else the bounds of `subset`, else the whole bounds, else the origin; `radius` (scene units) replaces the candidate's.
    They place the source for the occlusion rays and for a mapping that reads no candidates.
    """
    cache = cache or UsdGeom.XformCache(time)
    light["origin"] = list(light["position"])
    subsets = {}
    if prim.IsA(UsdGeom.Mesh):
        whole = _box_candidate(_mesh_world_range(prim, cache, time))
        for name in _subset_names(prim):
            candidate = _box_candidate(_mesh_world_range(prim, cache, time, name))
            if candidate is not None:
                subsets[name] = candidate
        if subsets:
            light["subsetBounds"] = subsets
    else:
        whole = _box_candidate(bbox.ComputeWorldBound(prim).ComputeAlignedRange())
    if whole is not None:
        light["bounds"] = whole
    override = choice.get("radius")
    override = float(override) if isinstance(override, (int, float)) and override >= 0.0 else None
    placed = None
    if choice.get("shape") != "point":
        subset = choice.get("subset")
        placed = (subsets.get(subset) if isinstance(subset, str) else None) or whole
    if placed is None:
        light["radius"] = override if override is not None else 0.0
        return
    light["position"] = list(placed["center"])
    light["radius"] = override if override is not None else placed["radius"]


class StageError(ValueError):
    """A stage file that usd-core cannot read, with a message for the person who opened it."""


def _stage_error(path, error):
    """A StageError for a file usd-core refused, naming the file and the parser's first message about its content, without usd-core's internal function and source file names."""
    quoted = re.findall(r" : '(.*?)'\s*(?=\n\s*Error in|\Z)", str(error), flags=re.DOTALL)
    details = [" ".join(m.split()) for m in quoted if not m.startswith("Failed to open layer")]
    detail = details[0].replace(str(path), path.name) if details else ""
    return StageError(f"{path.name} could not be read as a USD stage" + (f" ({detail})" if detail else ""))


# Stages opened from files, by resolved path: (layer signature, stage), most recently used last, at most OPEN_STAGES_MAX of them.
_open_stages = {}
_open_stages_lock = threading.Lock()
OPEN_STAGES_MAX = 4


def _layer_signature_entry(real):
    """The path, modification time, and size of one layer file; None for both when it cannot be read."""
    try:
        info = os.stat(real)
    except OSError:
        return (real, None, None)
    return (real, info.st_mtime_ns, info.st_size)


def _layer_signature(stage):
    """The file path, modification time, and size of every layer file a stage uses, sorted; a change to any of them changes the signature."""
    return tuple(sorted((_layer_signature_entry(layer.realPath) for layer in stage.GetUsedLayers() if layer.realPath), key=lambda e: e[0]))


def _forget_stage(stage):
    """Drops the triangles read from a stage (_static_triangles)."""
    for key in [k for k in list(_static_triangles) if k[0] == id(stage)]:
        _static_triangles.pop(key, None)


def _open_stage(source):
    """Return an open stage and a name for error messages from a `Usd.Stage` or a path to a stage file.

    A path whose layer files are unchanged since it was last opened returns the same stage, so the triangles read from it for occlusion (_mesh_triangles) are read once.
    The check and the open hold _open_stages_lock, so two threads reading one file get one stage.
    A file usd-core cannot read raises StageError.
    """
    if isinstance(source, Usd.Stage):
        return source, source.GetRootLayer().identifier
    path = Path(source)
    if not path.is_file():
        raise FileNotFoundError(f"no such file: {path}")
    key = str(path.resolve())
    with _open_stages_lock:
        entry = _open_stages.pop(key, None)
        if entry is not None:
            signature, stage = entry
            if _layer_signature(stage) == signature:
                _open_stages[key] = entry
                return stage, path
            _forget_stage(stage)
        before = dict((e[0], e[1:]) for e in entry[0]) if entry is not None else {}
        entry = stage = None
        try:
            stage = Usd.Stage.Open(str(path))
            # Open does not read again a layer that is still loaded, so a layer whose file changed since the last read is reloaded by force.
            if before and stage is not None:
                for layer in stage.GetUsedLayers():
                    real = layer.realPath
                    if real in before and before[real] != _layer_signature_entry(real)[1:]:
                        layer.Reload(True)
        except Tf.ErrorException as error:
            raise _stage_error(path, error) from None
        if stage is None:
            raise StageError(f"{path.name} could not be read as a USD stage")
        _open_stages[key] = (_layer_signature(stage), stage)
        while len(_open_stages) > OPEN_STAGES_MAX:
            _forget_stage(_open_stages.pop(next(iter(_open_stages)))[1])
    return stage, path


def _stage_key(source, stage):
    """The identity of a stage opened from a file for the visibility cache: its resolved path and layer signature; None for a stage passed in open."""
    if isinstance(source, Usd.Stage):
        return None
    with _open_stages_lock:
        entry = _open_stages.get(str(Path(source).resolve()))
    return (str(Path(source).resolve()), entry[0]) if entry is not None and entry[1] is stage else None


# Visibility of lights already computed, by _visibility_key, most recently used last, at most VISIBILITY_CACHE_MAX lights (about 30 frames of a stage of 500 lights).
_visibility_cache = collections.OrderedDict()
VISIBILITY_CACHE_MAX = 16384

# Held while lights_and_camera computes occlusion, and around _visibility_cache and the triangle cache that computation fills.
_occlusion_lock = threading.Lock()


def _visibility_key(stage_key, time, ignore, camera, prim, light, cache):
    """Everything light_visibility reads for one light: the stage file and its layer signature, the time code, the ignore patterns, the camera position, the light's path, world matrix, and the fields that place and size its samples."""
    world = cache.GetLocalToWorldTransform(prim)
    fields = tuple((k, repr(light.get(k))) for k in ("type", "position", "direction", "radius", "width", "height", "length", "angleDeg"))
    matrix = tuple(float(world[i][j]) for i in range(4) for j in range(4))
    return (stage_key, None if time is None else float(time), ignore, tuple(float(v) for v in camera), str(prim.GetPath()), matrix, fields)


def lights_and_camera(path, camera_prim=None, time=None, scene_unit_mm=None, occlusion=False, occlusion_ignore=(), selection=None):
    """Return the visible lights and one camera of a USD stage at the default time.

    `path` is a path to a stage file or an open `Usd.Stage`.
    The camera is `camera_prim` when given, otherwise the first camera in traversal order, or None when the stage has none.
    Each light has `path`, `type`, `position`, `direction` (its -z axis in world space, the direction light travels), `color`, `intensity`, `exposure`, and its size inputs scaled by the light's world scale.
    `colorTemperature` is reported when enabled and is not applied to `color`.
    `metersPerUnit` and `upAxis` are the stage metadata.
    `metersPerUnitAuthored` is whether the stage authors metersPerUnit; when it does not, `metersPerUnit` is the USD fallback of 0.01.
    `scene_unit_mm` is accepted for compatibility and not used.
    `lensUnitMm` is the factor applied to the camera's focal length and apertures and `lensUnitSource` is `hundredths` (factor 100) or `millimeters` (factor 1, for a camera authored in plain millimeters, see lens_unit).
    The camera that is returned decides the factor; with no camera prim named, the first camera does.
    `time` is a time code; when None, the stage start time is used if the stage authors a time range, otherwise the default time.
    `timeCode` reports the time used, or None for the default time.
    Lights inside instances are included.
    With `occlusion` and a camera, each light also has `visibleFraction` and `visiblePosition` (light_visibility), with meshes whose path matches a pattern of `occlusion_ignore` not blocking.
    `selection` is the rig's `sources.usd.lights`, `{path: {enabled, gain, color, intensity, exposure, shape, radius, subset}}`.
    A mesh or xform that is not a light is read as a source (type `GeometrySource`) only when its entry has `enabled` true; the stage has too many of them to read every one.
    A mesh light and a mesh source are placed at the center of the world box of their points, or of the points of the GeomSubset an entry's `subset` names, and take `radius` from its two largest sides (_place_geometry).
    An entry's `radius` (scene units) replaces the computed one, and its `shape` `point` puts the source at the prim's origin.
    An xform with no geometry under it is a point at its origin, of radius `radius` (default 0).
    """
    source = path
    stage, path = _open_stage(path)
    if time is None and stage.HasAuthoredTimeCodeRange():
        time = stage.GetStartTimeCode()
    code = Usd.TimeCode.Default() if time is None else Usd.TimeCode(float(time))
    cache = UsdGeom.XformCache(code)
    lens_mm, lens_source = lens_unit(stage, scene_unit_mm, _first_camera(stage), code)

    camera = None
    if camera_prim:
        prim = stage.GetPrimAtPath(camera_prim)
        if not prim or not prim.IsA(UsdGeom.Camera):
            raise ValueError(f"{camera_prim} is not a camera prim in {path}")
        lens_mm, lens_source = lens_unit(stage, scene_unit_mm, prim, code)
        camera = _camera(prim, cache, code, lens_mm)

    lights = []
    light_prims = []
    for prim in stage.Traverse(Usd.TraverseInstanceProxies()):
        if camera is None and not camera_prim and prim.IsA(UsdGeom.Camera):
            camera = _camera(prim, cache, code, lens_mm)
        if not _is_light(prim):
            continue
        if UsdGeom.Imageable(prim).ComputeVisibility(code) == UsdGeom.Tokens.invisible:
            continue
        lights.append(_light(prim, cache, code))
        light_prims.append(prim)

    for path, choice in (selection or {}).items():
        prim = stage.GetPrimAtPath(path)
        if not isinstance(choice, dict) or choice.get("enabled") is not True or not prim or not _is_plain_source(prim):
            continue
        if UsdGeom.Imageable(prim).ComputeVisibility(code) == UsdGeom.Tokens.invisible:
            continue
        lights.append(_plain_source(prim, cache, code))
        light_prims.append(prim)

    bbox = UsdGeom.BBoxCache(code, [UsdGeom.Tokens.default_, UsdGeom.Tokens.render], useExtentsHint=True)
    for prim, light in zip(light_prims, lights):
        if light["type"] == PLAIN_SOURCE_TYPE or light["isGeometryLight"]:
            choice = (selection or {}).get(light["path"])
            _place_geometry(prim, light, bbox, choice if isinstance(choice, dict) else {}, cache, code)

    if occlusion and camera is not None:
        position = [camera["cameraToWorld"][3], camera["cameraToWorld"][7], camera["cameraToWorld"][11]]
        ignore = tuple(occlusion_ignore)
        stage_key = _stage_key(source, stage)
        # One occlusion computation runs at a time: it is Python bound, and threads that share the interpreter lock take longer together than one after another.
        with _occlusion_lock:
            meshes = None
            for prim, light in zip(light_prims, lights):
                if light.get("type") == "DomeLight":
                    continue
                key = None if stage_key is None else _visibility_key(stage_key, time, ignore, position, prim, light, cache)
                found = _visibility_cache.get(key) if key is not None else None
                if found is not None:
                    _visibility_cache.move_to_end(key)
                    fraction, visible = found[0], (list(found[1]) if found[1] is not None else None)
                else:
                    if meshes is None:
                        meshes = stage_meshes(stage, code, bbox, ignore)
                    fraction, visible = light_visibility(stage, prim, light, position, code, cache, bbox, ignore, meshes)
                    if key is not None:
                        _visibility_cache[key] = (fraction, tuple(visible) if visible is not None else None)
                        while len(_visibility_cache) > VISIBILITY_CACHE_MAX:
                            _visibility_cache.popitem(last=False)
                light["visibleFraction"] = fraction
                if visible is not None:
                    light["visiblePosition"] = visible

    return {
        "camera": camera,
        "lights": lights,
        "metersPerUnit": float(UsdGeom.GetStageMetersPerUnit(stage)),
        "metersPerUnitAuthored": bool(UsdGeom.StageHasAuthoredMetersPerUnit(stage)),
        "upAxis": str(UsdGeom.GetStageUpAxis(stage)),
        "lensUnitMm": lens_mm,
        "lensUnitSource": lens_source,
        "timeCode": None if time is None else float(time),
    }


def _authored_time_samples(prim):
    """Union of authored time codes across a prim's attributes, including its transform ops, sorted ascending. Empty when nothing on the prim is animated."""
    times = set()
    for attribute in prim.GetAttributes():
        if attribute.GetNumTimeSamples() > 0:
            times.update(attribute.GetTimeSamples())
    return sorted(times)


def _camera_entry(prim, cache, lens_mm=1.0):
    """A camera's inventory entry: `path`, `animated`, and `samples`, one per authored time code (`time: None` at the default time code when the camera is not animated)."""
    times = _authored_time_samples(prim)
    samples = []
    for t in times or [None]:
        code = Usd.TimeCode.Default() if t is None else Usd.TimeCode(float(t))
        cache.SetTime(code)
        samples.append({"time": t, **_camera(prim, cache, code, lens_mm)})
    return {"path": str(prim.GetPath()), "animated": bool(times), "samples": samples}


def _light_entry(prim, cache):
    """A light's inventory entry: `path`, `type`, `animated`, and `samples`, one per authored time code (`time: None` at the default time code when the light is not animated)."""
    times = _authored_time_samples(prim)
    samples = []
    for t in times or [None]:
        code = Usd.TimeCode.Default() if t is None else Usd.TimeCode(float(t))
        cache.SetTime(code)
        samples.append({"time": t, **_light(prim, cache, code)})
    return {"path": str(prim.GetPath()), "type": str(prim.GetTypeName()), "animated": bool(times), "samples": samples}


def stage_inventory(path, scene_unit_mm=None):
    """List every camera and every light of a USD stage, with per sample attribute values.

    `path` is a path to a stage file or an open `Usd.Stage`.
    Every camera and visible or invisible light in the stage is listed, instanced and referenced ones included, regardless of visibility or purpose.
    Each entry reports `animated` (whether any of the prim's attributes, including its transform ops, carry authored time samples) and `samples`,
    a list of `{time, ...}` dicts, one per authored time code, or a single entry with `time: None` at the default time code when the prim is not animated.
    A camera sample carries the fields of `lights_and_camera`'s camera plus `clippingRange` ([near, far], scene units).
    A light sample carries the fields of `lights_and_camera`'s light plus `visibility` (`inherited` or `invisible`), `purpose` (`default`, `render`, `proxy`, or `guide`),
    `isGeometryLight` (the `LightAPI` schema applied to a boundable prim that is not one of the UsdLux light types, for example a mesh light),
    and `lightLink`, present only when a `lightLink` collection is authored on the prim, with its raw `includes` and `excludes` targets and `includeRoot`; the collection is not expanded against the stage.
    `scene_unit_mm` is accepted for compatibility and not used, as in `lights_and_camera`.
    `lensUnitMm` and `lensUnitSource` report the one factor applied to every camera, chosen from the first camera's horizontal aperture (lens_unit).
    `frameRange` is the stage's authored start and end time code and its time codes per second, or None when the stage authors no time code range.
    `sources` lists the meshes and xforms that are not lights, each `{path, type}` and for a mesh its GeomSubset names (`subsets`), up to `MAX_LISTED_SOURCES`, for switching on as emitters (`lights_and_camera`'s `selection`).
    """
    stage, path = _open_stage(path)

    frame_range = None
    if stage.HasAuthoredTimeCodeRange():
        frame_range = {
            "start": float(stage.GetStartTimeCode()),
            "end": float(stage.GetEndTimeCode()),
            "timeCodesPerSecond": float(stage.GetTimeCodesPerSecond()),
        }

    cache = UsdGeom.XformCache()
    lens_mm, lens_source = lens_unit(stage, scene_unit_mm, _first_camera(stage))
    cameras = []
    lights = []
    sources = []
    for prim in stage.Traverse(Usd.TraverseInstanceProxies()):
        if prim.IsA(UsdGeom.Camera):
            cameras.append(_camera_entry(prim, cache, lens_mm))
        if _is_light(prim):
            lights.append(_light_entry(prim, cache))
        elif _is_plain_source(prim) and len(sources) < MAX_LISTED_SOURCES and UsdGeom.Imageable(prim).ComputePurpose() != UsdGeom.Tokens.guide:
            entry = {"path": str(prim.GetPath()), "type": str(prim.GetTypeName())}
            if prim.IsA(UsdGeom.Mesh):
                entry["subsets"] = _subset_names(prim)
            sources.append(entry)

    return {
        "frameRange": frame_range,
        "metersPerUnit": float(UsdGeom.GetStageMetersPerUnit(stage)),
        "metersPerUnitAuthored": bool(UsdGeom.StageHasAuthoredMetersPerUnit(stage)),
        "upAxis": str(UsdGeom.GetStageUpAxis(stage)),
        "lensUnitMm": lens_mm,
        "lensUnitSource": lens_source,
        "cameras": cameras,
        "lights": lights,
        "sources": sources,
    }


# ---- Occlusion ----

# Sample points over a light's emitting area for the occlusion rays: a Vogel spiral of this many points on a disk, and the side of the grid on a rectangle.
OCCLUSION_SAMPLES = 96
OCCLUSION_GRID = 10

# A ray from a sample point ignores hits closer to it than this share of its length, so the light's own surface or bulb geometry at the point does not count.
OCCLUSION_NEAR = 1e-4

# Triangles of meshes whose points and transforms do not change over time, by stage id and prim path: a weak reference to the stage, and the triangles of _mesh_triangles.
# The weak reference tells a stage from a later one that took the same id.
_static_triangles = {}

# A mesh with at least this many triangles gets a uniform grid of this many cells per axis over its triangles' bounding spheres, so a ray bundle tests only the triangles in the cells its box covers.
GRID_MIN_TRIANGLES = 64
GRID_CELLS = 8


def _sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def _dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def _cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def _norm(a):
    n = _dot(a, a) ** 0.5
    return (a[0] / n, a[1] / n, a[2] / n) if n > 0 else (0.0, 0.0, 0.0)


def _axes(normal):
    """Two unit vectors perpendicular to a unit normal and to each other."""
    helper = (1.0, 0.0, 0.0) if abs(normal[0]) < 0.9 else (0.0, 1.0, 0.0)
    u = _norm(_cross(normal, helper))
    return u, _cross(normal, u)


def _vogel(count):
    """Points of a Vogel spiral on the unit disk, evenly spread, the same every call."""
    golden = 2.399963229728653
    return [(((i + 0.5) / count) ** 0.5 * math.cos(i * golden), ((i + 0.5) / count) ** 0.5 * math.sin(i * golden)) for i in range(count)]


def _light_samples(prim, light, cache, camera):
    """World points over a light's emitting area as the camera sees it: a disk light's disk, a sphere light's disk facing the camera, a rect light's rectangle, a cylinder light's length and diameter facing the camera, else its center."""
    world = cache.GetLocalToWorldTransform(prim)
    center = tuple(light["position"])
    kind = light.get("type", "")
    to_camera = _norm(_sub(camera, center))
    if kind == "DiskLight" or (kind == "SphereLight" and light.get("radius")):
        r = float(light.get("radius") or 0.0)
        if kind == "DiskLight":
            u = _norm(tuple(world.TransformDir(Gf.Vec3d(1.0, 0.0, 0.0))))
            v = _norm(tuple(world.TransformDir(Gf.Vec3d(0.0, 1.0, 0.0))))
        else:
            u, v = _axes(to_camera)
        return [tuple(center[k] + r * (x * u[k] + y * v[k]) for k in range(3)) for x, y in _vogel(OCCLUSION_SAMPLES)]
    if kind in ("RectLight", "CylinderLight"):
        if kind == "RectLight":
            hw, hh = 0.5 * float(light.get("width") or 0.0), 0.5 * float(light.get("height") or 0.0)
            u = _norm(tuple(world.TransformDir(Gf.Vec3d(1.0, 0.0, 0.0))))
            v = _norm(tuple(world.TransformDir(Gf.Vec3d(0.0, 1.0, 0.0))))
        else:
            hw, hh = 0.5 * float(light.get("length") or 0.0), float(light.get("radius") or 0.0)
            u = _norm(tuple(world.TransformDir(Gf.Vec3d(1.0, 0.0, 0.0))))
            v = _norm(_cross(to_camera, u))
        n = OCCLUSION_GRID
        steps = [((i + 0.5) / n) * 2.0 - 1.0 for i in range(n)]
        return [tuple(center[k] + a * hw * u[k] + b * hh * v[k] for k in range(3)) for a in steps for b in steps]
    return [center]


def _mesh_triangles(prim, cache, time):
    """A mesh's triangles in world space, fan triangulated, cached for a mesh whose points and transform do not change.

    With numpy the entry is [None, None, None, grid, arrays] (_mesh_triangles_np); without it, [corners, centroids, radii, grid, None] with the grid of _triangle_grid.
    """
    stage = prim.GetStage()
    key = (id(stage), str(prim.GetPath()))
    cached = _static_triangles.get(key)
    if cached is not None and cached[0]() is stage and (cached[1][4] is not None) == (_np is not None):
        return cached[1]
    points_attr = UsdGeom.Mesh(prim).GetPointsAttr()
    static = points_attr.GetNumTimeSamples() <= 1
    node = prim
    while static and node and node.GetPath() != Sdf.Path.absoluteRootPath:
        if node.IsA(UsdGeom.Xformable) and UsdGeom.Xformable(node).TransformMightBeTimeVarying():
            static = False
        node = node.GetParent()
    points = points_attr.Get(time) or []
    counts = UsdGeom.Mesh(prim).GetFaceVertexCountsAttr().Get(time) or []
    indices = UsdGeom.Mesh(prim).GetFaceVertexIndicesAttr().Get(time) or []
    m = cache.GetLocalToWorldTransform(prim)
    if _np is not None:
        result = _mesh_triangles_np(points, counts, indices, m)
    else:
        world = [tuple(m.Transform(Gf.Vec3d(p[0], p[1], p[2]))) for p in points]
        tris, centers, radii = [], [], []
        at = 0
        for count in counts:
            face = indices[at:at + count]
            at += count
            for j in range(1, count - 1):
                a, b, c = world[face[0]], world[face[j]], world[face[j + 1]]
                cen = ((a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0, (a[2] + b[2] + c[2]) / 3.0)
                rad = max(_dot(_sub(a, cen), _sub(a, cen)), _dot(_sub(b, cen), _sub(b, cen)), _dot(_sub(c, cen), _sub(c, cen))) ** 0.5
                tris.append((a, b, c))
                centers.append(cen)
                radii.append(rad)
        result = [tris, centers, radii, _triangle_grid(centers, radii), None]
    if static:
        _static_triangles[key] = (weakref.ref(stage), result)
    return result


def _world_points_np(points, m):
    """A mesh's points in world space, as `Gf.Matrix4d.Transform` gives them: the row vector times the matrix, summed in the same order, then divided by w (GfProject)."""
    p = _np.asarray(points, dtype=_np.float64).reshape(-1, 3)
    r = [[float(m[i][j]) for j in range(4)] for i in range(4)]
    x, y, z = p[:, 0], p[:, 1], p[:, 2]
    out = _np.empty_like(p)
    for j in range(3):
        out[:, j] = x * r[0][j] + y * r[1][j] + z * r[2][j] + 1.0 * r[3][j]
    w = x * r[0][3] + y * r[1][3] + z * r[2][3] + 1.0 * r[3][3]
    if not _np.all(w == 1.0):
        with _np.errstate(divide="ignore"):
            inv = _np.where(w != 0.0, 1.0 / w, 1.0)
        out = inv[:, None] * out
    return out


def _mesh_triangles_np(points, counts, indices, m):
    """The entry of _mesh_triangles with numpy: [None, None, None, grid, arrays], the same triangles, centroids, radii, and grid cells as the loop without numpy, by the same arithmetic.

    `arrays` holds `a` (first corners), `e1` and `e2` (edges from the first corner to the second and third), `centers`, `radii`, `count`, and for a grid the occupied cells (`cellCoords`, `cellCenters`, `cellLists`).
    """
    world = _world_points_np(points, m)
    counts = _np.asarray(counts, dtype=_np.int64).reshape(-1)
    indices = _np.asarray(indices, dtype=_np.int64).reshape(-1)
    per_face = _np.maximum(counts - 2, 0)
    total = int(per_face.sum())
    starts = _np.concatenate([[0], _np.cumsum(counts)[:-1]]).astype(_np.int64) if len(counts) else _np.zeros(0, dtype=_np.int64)
    face = _np.repeat(_np.arange(len(counts)), per_face)
    j = _np.arange(total) - _np.repeat(_np.cumsum(per_face) - per_face, per_face) + 1
    first = starts[face]
    a = world[indices[first]]
    b = world[indices[first + j]]
    c = world[indices[first + j + 1]]
    centers = (a + b + c) / 3.0
    da, db, dc = a - centers, b - centers, c - centers
    sa = da[:, 0] * da[:, 0] + da[:, 1] * da[:, 1] + da[:, 2] * da[:, 2]
    sb = db[:, 0] * db[:, 0] + db[:, 1] * db[:, 1] + db[:, 2] * db[:, 2]
    sc = dc[:, 0] * dc[:, 0] + dc[:, 1] * dc[:, 1] + dc[:, 2] * dc[:, 2]
    # Python's float power, as in the loop without numpy: numpy's power and sqrt can round the last bit differently.
    radii = _np.array([v ** 0.5 for v in _np.maximum(_np.maximum(sa, sb), sc).tolist()], dtype=_np.float64)
    arrays = {"a": a, "e1": b - a, "e2": c - a, "centers": centers, "radii": radii, "count": total}
    return [None, None, None, _triangle_grid_np(centers, radii, arrays), arrays]


def _triangle_grid_np(centers, radii, arrays):
    """The grid of _triangle_grid on numpy arrays, (origin, cell size, cells per axis, None), with its occupied cells written to `arrays`; None for fewer than GRID_MIN_TRIANGLES triangles."""
    n = len(radii)
    if n < GRID_MIN_TRIANGLES:
        return None
    low = centers - radii[:, None]
    high = centers + radii[:, None]
    lo = [float(low[:, k].min()) for k in range(3)]
    hi = [float(high[:, k].max()) for k in range(3)]
    dims = [GRID_CELLS if hi[k] > lo[k] else 1 for k in range(3)]
    size = [(hi[k] - lo[k]) / dims[k] if dims[k] > 1 else 1.0 for k in range(3)]
    first = _np.empty((n, 3), dtype=_np.int64)
    last = _np.empty((n, 3), dtype=_np.int64)
    for k in range(3):
        first[:, k] = _np.minimum(dims[k] - 1, _np.maximum(0, ((low[:, k] - lo[k]) / size[k]).astype(_np.int64)))
        last[:, k] = _np.minimum(dims[k] - 1, _np.maximum(0, ((high[:, k] - lo[k]) / size[k]).astype(_np.int64)))
    span = last - first + 1
    per = span[:, 0] * span[:, 1] * span[:, 2]
    tri = _np.repeat(_np.arange(n), per)
    local = _np.arange(int(per.sum())) - _np.repeat(_np.cumsum(per) - per, per)
    sy, sz = span[tri, 1], span[tri, 2]
    x = first[tri, 0] + local // (sy * sz)
    y = first[tri, 1] + (local // sz) % sy
    z = first[tri, 2] + local % sz
    cell = (x * dims[1] + y) * dims[2] + z
    order = _np.argsort(cell, kind="stable")
    cell, tri = cell[order], tri[order]
    ids, begin = _np.unique(cell, return_index=True)
    coords = _np.stack([ids // (dims[1] * dims[2]), (ids // dims[2]) % dims[1], ids % dims[2]], axis=1)
    cell_centers = _np.empty(coords.shape, dtype=_np.float64)
    for k in range(3):
        cell_centers[:, k] = lo[k] + (coords[:, k] + 0.5) * size[k]
    arrays["cellCoords"] = coords
    arrays["cellCenters"] = cell_centers
    arrays["cellLists"] = _np.split(tri, begin[1:])
    return lo, size, dims, None


def _triangle_grid(centers, radii):
    """A uniform grid over the triangles' bounding spheres: (origin, cell size, cells per axis, cell to triangle indices), each triangle in every cell its sphere's box meets; None for fewer than GRID_MIN_TRIANGLES triangles."""
    if len(centers) < GRID_MIN_TRIANGLES:
        return None
    lo = [min(c[k] - r for c, r in zip(centers, radii)) for k in range(3)]
    hi = [max(c[k] + r for c, r in zip(centers, radii)) for k in range(3)]
    dims = [GRID_CELLS if hi[k] > lo[k] else 1 for k in range(3)]
    size = [(hi[k] - lo[k]) / dims[k] if dims[k] > 1 else 1.0 for k in range(3)]
    cells = {}
    for i, (c, r) in enumerate(zip(centers, radii)):
        a = [min(dims[k] - 1, max(0, int((c[k] - r - lo[k]) / size[k]))) for k in range(3)]
        b = [min(dims[k] - 1, max(0, int((c[k] + r - lo[k]) / size[k]))) for k in range(3)]
        for x in range(a[0], b[0] + 1):
            for y in range(a[1], b[1] + 1):
                for z in range(a[2], b[2] + 1):
                    cells.setdefault((x, y, z), []).append(i)
    return lo, size, dims, cells


def _grid_candidates(grid, lo, hi, center, axis, length2, reach):
    """Indices of the triangles in the grid cells that a world box (lo, hi) covers and that the cone of rays reaches: from `center` with radius `reach`, narrowing along `axis` (of squared length `length2`) to its end."""
    origin, size, dims, cells = grid
    a = [min(dims[k] - 1, max(0, int((lo[k] - origin[k]) / size[k]))) for k in range(3)]
    b = [min(dims[k] - 1, max(0, int((hi[k] - origin[k]) / size[k]))) for k in range(3)]
    half = 0.5 * (size[0] * size[0] + size[1] * size[1] + size[2] * size[2]) ** 0.5
    found = set()
    for x in range(a[0], b[0] + 1):
        for y in range(a[1], b[1] + 1):
            for z in range(a[2], b[2] + 1):
                tris = cells.get((x, y, z))
                if not tris:
                    continue
                # The cell is kept when its bounding sphere reaches the cone, the test the triangles get with their own spheres.
                c = (origin[0] + (x + 0.5) * size[0], origin[1] + (y + 0.5) * size[1], origin[2] + (z + 0.5) * size[2])
                w = _sub(c, center)
                t = max(0.0, min(1.0, _dot(w, axis) / length2)) if length2 > 0 else 0.0
                off = _sub(w, (axis[0] * t, axis[1] * t, axis[2] * t))
                if _dot(off, off) ** 0.5 <= reach * (1.0 - t) + half + 1e-9:
                    found.update(tris)
    return found


def stage_meshes(stage, time, bbox=None, ignore=()):
    """The meshes of a stage that can block a light: (path, prim, world box) of each visible mesh of default or render purpose whose path matches no pattern of `ignore` (fnmatch) and whose bounds are not empty."""
    code = time if isinstance(time, Usd.TimeCode) else Usd.TimeCode(float(time))
    bbox = bbox or UsdGeom.BBoxCache(code, [UsdGeom.Tokens.default_, UsdGeom.Tokens.render], useExtentsHint=True)
    meshes = []
    for prim in stage.Traverse(Usd.TraverseInstanceProxies()):
        if not prim.IsA(UsdGeom.Mesh):
            continue
        path = str(prim.GetPath())
        if any(fnmatch.fnmatch(path, pat) for pat in ignore):
            continue
        imageable = UsdGeom.Imageable(prim)
        if imageable.ComputeVisibility(code) == UsdGeom.Tokens.invisible or imageable.ComputePurpose() in (UsdGeom.Tokens.guide, UsdGeom.Tokens.proxy):
            continue
        rng = bbox.ComputeWorldBound(prim).ComputeAlignedRange()
        if rng.IsEmpty():
            continue
        meshes.append((path, prim, (tuple(rng.GetMin()), tuple(rng.GetMax()))))
    return meshes


def _hits(origin, direction, limit, tri):
    """Whether the ray origin + t direction meets a triangle for t in (OCCLUSION_NEAR, limit) (Moller and Trumbore 1997)."""
    a, b, c = tri
    e1, e2 = _sub(b, a), _sub(c, a)
    p = _cross(direction, e2)
    det = _dot(e1, p)
    if -1e-14 < det < 1e-14:
        return False
    inv = 1.0 / det
    s = _sub(origin, a)
    u = _dot(s, p) * inv
    if u < 0.0 or u > 1.0:
        return False
    q = _cross(s, e1)
    v = _dot(direction, q) * inv
    if v < 0.0 or u + v > 1.0:
        return False
    t = _dot(e2, q) * inv
    return OCCLUSION_NEAR < t < limit


def _cone_reaches(points, extra, center, axis, length2, reach):
    """For each row of `points`, whether a sphere there of radius `extra` reaches the cone of rays, the test of light_visibility and _grid_candidates on numpy arrays with the same arithmetic."""
    w0, w1, w2 = points[:, 0] - center[0], points[:, 1] - center[1], points[:, 2] - center[2]
    if length2 > 0:
        t = _np.maximum(0.0, _np.minimum(1.0, (w0 * axis[0] + w1 * axis[1] + w2 * axis[2]) / length2))
    else:
        t = _np.zeros(len(points))
    o0, o1, o2 = w0 - axis[0] * t, w1 - axis[1] * t, w2 - axis[2] * t
    squared = o0 * o0 + o1 * o1 + o2 * o2
    limit = reach * (1.0 - t) + extra + 1e-9
    distance = _np.sqrt(squared)
    # Where the square root lands within a few units in the last place of the limit, Python's float power decides, as in the loop without numpy.
    close = _np.flatnonzero(_np.abs(distance - limit) <= 4.0 * _np.spacing(_np.maximum(_np.abs(distance), _np.abs(limit))))
    for i in close.tolist():
        distance[i] = float(squared[i]) ** 0.5
    return distance <= limit


def _near_arrays(arrays, grid, lo, hi, center, axis, length2, reach):
    """The triangles of one mesh that the cone of rays can meet, as (first corners, first edges, second edges) arrays: the triangles of the grid cells that pass (_grid_candidates), then those whose bounding spheres reach the cone."""
    if grid is None:
        index = None
    else:
        origin, size, dims, _cells = grid
        a = [min(dims[k] - 1, max(0, int((lo[k] - origin[k]) / size[k]))) for k in range(3)]
        b = [min(dims[k] - 1, max(0, int((hi[k] - origin[k]) / size[k]))) for k in range(3)]
        half = 0.5 * (size[0] * size[0] + size[1] * size[1] + size[2] * size[2]) ** 0.5
        coords, centers, lists = arrays["cellCoords"], arrays["cellCenters"], arrays["cellLists"]
        inside = _np.all((coords >= a) & (coords <= b), axis=1)
        chosen = _np.flatnonzero(inside)
        chosen = chosen[_cone_reaches(centers[chosen], half, center, axis, length2, reach)]
        if len(chosen) == 0:
            empty = _np.empty((0, 3))
            return empty, empty, empty
        index = _np.unique(_np.concatenate([lists[i] for i in chosen]))
    centers, radii = arrays["centers"], arrays["radii"]
    if index is None:
        keep = _np.flatnonzero(_cone_reaches(centers, radii, center, axis, length2, reach))
    else:
        keep = index[_cone_reaches(centers[index], radii[index], center, axis, length2, reach)]
    return arrays["a"][keep], arrays["e1"][keep], arrays["e2"][keep]


def _blocked_samples(samples, camera, near_arrays):
    """For each sample point, whether its ray to the camera meets one of the triangles (_hits on numpy arrays, with the same arithmetic and bounds)."""
    a = _np.concatenate([n[0] for n in near_arrays])
    e1 = _np.concatenate([n[1] for n in near_arrays])
    e2 = _np.concatenate([n[2] for n in near_arrays])
    blocked = [False] * len(samples)
    if len(a) == 0:
        return blocked
    ax, ay, az = a[:, 0], a[:, 1], a[:, 2]
    e1x, e1y, e1z = e1[:, 0], e1[:, 1], e1[:, 2]
    e2x, e2y, e2z = e2[:, 0], e2[:, 1], e2[:, 2]
    with _np.errstate(divide="ignore", invalid="ignore", over="ignore"):
        for k, s in enumerate(samples):
            d = _sub(camera, s)
            p0 = d[1] * e2z - d[2] * e2y
            p1 = d[2] * e2x - d[0] * e2z
            p2 = d[0] * e2y - d[1] * e2x
            det = e1x * p0 + e1y * p1 + e1z * p2
            inv = 1.0 / det
            sx, sy, sz = s[0] - ax, s[1] - ay, s[2] - az
            u = (sx * p0 + sy * p1 + sz * p2) * inv
            q0 = sy * e1z - sz * e1y
            q1 = sz * e1x - sx * e1z
            q2 = sx * e1y - sy * e1x
            v = (d[0] * q0 + d[1] * q1 + d[2] * q2) * inv
            t = (e2x * q0 + e2y * q1 + e2z * q2) * inv
            hit = ~((det > -1e-14) & (det < 1e-14)) & ~((u < 0.0) | (u > 1.0)) & ~((v < 0.0) | (u + v > 1.0)) & (t > OCCLUSION_NEAR) & (t < 1.0)
            blocked[k] = bool(hit.any())
    return blocked


def light_visibility(stage, light_prim, light, camera, time, cache=None, bbox=None, ignore=(), meshes=None):
    """The share of a light's emitting area the camera sees past the stage's meshes, and the centroid of the visible part: (fraction, [x, y, z]) in world space, or (fraction, None) when none of it shows.

    `camera` is the camera's world position, where every ray ends; rays start at sample points over the emitting area (_light_samples).
    A distant light is tested along its direction from the camera, over its angular diameter.
    Meshes that are invisible, of guide or proxy purpose, under the light prim, or whose path matches a pattern of `ignore` (fnmatch, such as `*glass*`) do not block.
    `meshes` is the list of stage_meshes, read here when not given; a caller testing many lights at one time code passes it once.
    Only meshes whose bounds meet the box around the rays are tested, of those only the triangles in the grid cells that box covers (_triangle_grid), and of those only the ones whose bounding spheres reach the cone of rays.
    """
    code = time if isinstance(time, Usd.TimeCode) else Usd.TimeCode(float(time))
    cache = cache or UsdGeom.XformCache(code)
    if meshes is None:
        meshes = stage_meshes(stage, code, bbox, ignore)
    camera = tuple(camera)
    distant = light.get("type") == "DistantLight"
    if distant:
        # Points far along the light's reversed direction, over its angular diameter, stand in for the sky it comes from.
        back = _norm(tuple(-v for v in light["direction"]))
        u, v = _axes(back)
        far = 1e6
        spread = math.tan(math.radians(0.5 * float(light.get("angleDeg") or 0.53)))
        samples = [tuple(camera[k] + far * (back[k] + spread * (x * u[k] + y * v[k])) for k in range(3)) for x, y in _vogel(OCCLUSION_SAMPLES)]
        center = tuple(camera[k] + far * back[k] for k in range(3))
    else:
        samples = _light_samples(light_prim, light, cache, camera)
        center = tuple(light["position"])
    reach = max(_dot(_sub(s, center), _sub(s, center)) for s in samples) ** 0.5
    # The box around the rays: every ray runs from a sample point to the camera, so a triangle outside it cannot be hit.
    lo = [min(min(s[k] for s in samples), camera[k]) for k in range(3)]
    hi = [max(max(s[k] for s in samples), camera[k]) for k in range(3)]
    light_path = str(light_prim.GetPath())
    # The cone of rays: from the emitting area, of radius reach around its center, narrowing to the camera.
    axis = _sub(camera, center)
    length2 = _dot(axis, axis)
    near = []
    near_arrays = []
    for path, prim, box in meshes:
        if path == light_path or path.startswith(light_path + "/"):
            continue
        if not all(box[0][k] <= hi[k] and box[1][k] >= lo[k] for k in range(3)):
            continue
        entry = _mesh_triangles(prim, cache, code)
        tris, centers, radii, grid = entry[0], entry[1], entry[2], entry[3]
        if entry[4] is not None:
            if entry[4]["count"]:
                near_arrays.append(_near_arrays(entry[4], grid, lo, hi, center, axis, length2, reach))
            continue
        for i in (range(len(tris)) if grid is None else _grid_candidates(grid, lo, hi, center, axis, length2, reach)):
            cen, rad = centers[i], radii[i]
            w = _sub(cen, center)
            t = max(0.0, min(1.0, _dot(w, axis) / length2)) if length2 > 0 else 0.0
            off = _sub(w, (axis[0] * t, axis[1] * t, axis[2] * t))
            if _dot(off, off) ** 0.5 <= reach * (1.0 - t) + rad + 1e-9:
                near.append(tris[i])
    blocked = _blocked_samples(samples, camera, near_arrays) if near_arrays else None
    visible = []
    for k, s in enumerate(samples):
        if blocked is not None and blocked[k]:
            continue
        d = _sub(camera, s)
        if not any(_hits(s, d, 1.0, tri) for tri in near):
            visible.append(s)
    fraction = len(visible) / float(len(samples))
    if not visible or distant:
        return fraction, None
    n = float(len(visible))
    return fraction, [sum(p[k] for p in visible) / n for k in range(3)]
