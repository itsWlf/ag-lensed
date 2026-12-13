"""Color space conversion through OpenColorIO.

Converts an image in a named input color space to a rig's working space (render.colorspace in the rig document, docs/schema/render.md): scene linear Rec. 709, or scene linear ACEScg.
Uses the OpenColorIO built in studio config, `ocio://studio-config-latest`, falling back to `ocio://default` when the studio config does not load.
A processor is built once per (input space, working space) pair and cached.
Arrays are float32 of shape (..., 3), RGB.
"""

import numpy as np
import PyOpenColorIO as OCIO

# Scene linear Rec. 709: the default working space, and the only one before render.colorspace existed.
WORKING_SPACE = "Linear Rec.709 (sRGB)"

# OCIO color space name per working space id (render.colorspace in the rig document).
WORKING_SPACES = {"rec709": WORKING_SPACE, "acescg": "ACEScg"}

# Display label, OCIO color space name, for every input space the UI offers.
# A space is left out of input_spaces() when the loaded config has no color space of that name; see input_spaces().
_CANDIDATES = [
    ("srgb", "sRGB", "sRGB Encoded Rec.709 (sRGB)"),
    ("rec709_bt1886", "Rec. 709 (BT.1886)", "Rec.1886 Rec.709 - Display"),
    ("rec2020_pq", "Rec. 2020 PQ", "Rec.2100-PQ - Display"),
    ("rec2020_hlg", "Rec. 2020 HLG", "Rec.2100-HLG - Display"),
    ("logc3_awg3", "ARRI LogC3 Wide Gamut 3", "ARRI LogC3 (EI800)"),
    ("logc4_awg4", "ARRI LogC4", "ARRI LogC4"),
    ("slog3_sgamut3cine", "Sony S-Log3 S-Gamut3.Cine", "S-Log3 S-Gamut3.Cine"),
    ("redlog3g10_rwg", "RED Log3G10 Wide Gamut", "Log3G10 REDWideGamutRGB"),
    ("canonlog3_cinemagamut", "Canon Log 3 Cinema Gamut", "CanonLog3 CinemaGamut D55"),
    ("vlog_vgamut", "Panasonic V-Log V-Gamut", "V-Log V-Gamut"),
    ("acescct", "ACEScct", "ACEScct"),
    ("acescg", "ACEScg", "ACEScg"),
    ("aces2065_1", "ACES2065-1", "ACES2065-1"),
    ("linear_rec709", "Linear Rec. 709", WORKING_SPACE),
]
_BY_ID = {space_id: name for space_id, _, name in _CANDIDATES}
_LABEL_BY_ID = {space_id: label for space_id, label, _ in _CANDIDATES}

_config = None
_config_source = None
_config_error = None
_to_working = {}
_from_working = {}


def _load_config():
    """Load the built in OCIO config once, preferring the studio config, and remember which one loaded."""
    global _config, _config_source, _config_error
    if _config is not None or _config_error is not None:
        return
    try:
        _config = OCIO.Config.CreateFromBuiltinConfig("ocio://studio-config-latest")
        _config_source = "ocio://studio-config-latest"
    except Exception:
        try:
            _config = OCIO.Config.CreateFromBuiltinConfig("ocio://default")
            _config_source = "ocio://default"
        except Exception as error:
            _config_error = str(error)


def config_info():
    """Return `{source, error}`: the built in config URI that loaded, or None, and the error from the failed attempt, or None."""
    _load_config()
    return {"source": _config_source, "error": _config_error}


def input_spaces():
    """List the input color spaces for the UI and note the ones left out.

    Returns `(spaces, notes)`. `spaces` is `[{id, label}]`, in the order of `_CANDIDATES`, for every space present in the loaded config.
    `notes` lists one message per space missing from the config, or one message when the config itself failed to load.
    A space is dropped rather than approximated with a guessed transfer function when the config does not name it.
    """
    _load_config()
    if _config is None:
        return [], [f"no OpenColorIO config loaded: {_config_error}"]
    spaces = []
    notes = []
    for space_id, label, name in _CANDIDATES:
        if _config.getColorSpace(name) is not None:
            spaces.append({"id": space_id, "label": label})
        else:
            notes.append(f"{label} ({name!r}) is not in {_config_source} and is left out.")
    return spaces, notes


def label(space_id):
    """Return the display label of an input space id, or the id itself when it is not known."""
    return _LABEL_BY_ID.get(space_id, space_id)


def _resolve(space_id):
    if space_id not in _BY_ID:
        raise ValueError(f"unknown input colorspace {space_id!r}, expected one of {sorted(_BY_ID)}")
    _load_config()
    if _config is None:
        raise ValueError(f"OpenColorIO config unavailable: {_config_error}")
    name = _BY_ID[space_id]
    if _config.getColorSpace(name) is None:
        raise ValueError(f"{label(space_id)} ({name!r}) is not in the loaded OCIO config ({_config_source})")
    return name


def _working_name(working):
    if working not in WORKING_SPACES:
        raise ValueError(f"working colorspace must be one of {sorted(WORKING_SPACES)}, got {working!r}")
    return WORKING_SPACES[working]


def _to_processor(space_id, working="rec709"):
    key = (space_id, working)
    if key not in _to_working:
        name = _resolve(space_id)
        _to_working[key] = _config.getProcessor(name, _working_name(working)).getDefaultCPUProcessor()
    return _to_working[key]


def _from_processor(space_id, working="rec709"):
    key = (space_id, working)
    if key not in _from_working:
        name = _resolve(space_id)
        _from_working[key] = _config.getProcessor(_working_name(working), name).getDefaultCPUProcessor()
    return _from_working[key]


def to_scene_linear(pixels, space_id, working="rec709"):
    """Convert a float32 array of shape (..., 3) from `space_id` to the given scene linear working space ("rec709", the default, or "acescg"), and return it.

    The conversion runs in place on a contiguous float32 copy of `pixels`, which is also what is returned.
    """
    processor = _to_processor(space_id, working)
    arr = np.ascontiguousarray(pixels, dtype=np.float32)
    processor.applyRGB(arr)
    return arr


def from_scene_linear(pixels, space_id, working="rec709"):
    """Convert a float32 array of shape (..., 3) from the given scene linear working space ("rec709", the default, or "acescg") to `space_id`, and return it.

    Used to build round trip tests; the video and EXR import paths only call `to_scene_linear`.
    """
    processor = _from_processor(space_id, working)
    arr = np.ascontiguousarray(pixels, dtype=np.float32)
    processor.applyRGB(arr)
    return arr


def display_view_lut(config_path, colorspace, display, view, size, min_stops, range_stops):
    """A 3D LUT of a host's viewer transform: the OCIO display view transform of `colorspace` to `display` and `view` in the config at `config_path` (a file or an ocio:// built in config).

    The LUT's inputs pass a log2 shaper: point (r, g, b), each in 0 to size - 1, is the linear color 2^(code * range_stops + min_stops) with code = index / (size - 1).
    An empty `display` takes the config's default display.
    Returns a float32 array of shape (size^3, 3), red fastest, display encoded.
    Configs are cached by path, so a second call with the same config only builds the processor.
    """
    config = _host_configs.get(config_path)
    if config is None:
        config = OCIO.Config.CreateFromFile(config_path)
        _host_configs[config_path] = config
    display = display or config.getDefaultDisplay()
    if view not in list(config.getViews(display)):
        raise ValueError(f"the config has no view {view!r} for display {display!r}")
    transform = OCIO.DisplayViewTransform(src=colorspace, display=display, view=view)
    processor = config.getProcessor(transform).getDefaultCPUProcessor()
    codes = np.arange(size, dtype=np.float64) / (size - 1)
    levels = np.exp2(codes * range_stops + min_stops).astype(np.float32)
    b, g, r = np.meshgrid(levels, levels, levels, indexing="ij")
    rgb = np.ascontiguousarray(np.stack([r, g, b], axis=-1).reshape(-1, 3), dtype=np.float32)
    processor.applyRGB(rgb)
    return rgb


_host_configs = {}
