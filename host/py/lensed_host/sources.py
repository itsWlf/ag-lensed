"""Emitter extraction from plates, world position passes, and USD lights.

Numpy implementations of `core/sources.js`, following the conventions in docs/ARCHITECTURE.md.
Images are numpy arrays of shape (height, width, channels) with row 0 at the top, or dicts `{width, height, data}` with interleaved data.
Matrices are 16 numbers, row major.
Translation in elements 3, 7, 11 means column vectors (p' = M p), and translation in elements 12, 13, 14 with none in 3, 7, 11 means row vectors (p' = p M, the USD layout).
A matrix with no translation is taken as column vector.
Emitters are dicts `{dir, distanceMm, radiance, angularRadius, pixel, pixelCount, inFrame, edge, hiddenFraction}` with `dir` a unit vector in the lens frame pointing toward the emitter, `pixel` the centroid [col, row], and `pixelCount` the component size.

Extraction rules shared by the luminance and position modes:

- A color value that is not finite is read before any primaries conversion: NaN and negative infinity as 0, positive infinity as `PLATE_POSITIVE_INFINITY` (`plate_values`, docs/INPUTS.md, Plate values).
- Luminance is Rec. 709 luminance, 0.2126 R + 0.7152 G + 0.0722 B (ITU-R BT.709-6).
- A pixel is lit when its luminance is greater than or equal to `sources.threshold`.
- Lit pixels are grouped into 4 connected components, and components smaller than `sources.minPixels` are dropped.
- The plate is assumed to cover the full sensor, and its own width and height set the pixel size.
- The centroid of a component is the unweighted mean of its pixel centers, at (col + 0.5, row + 0.5).
- A pixel maps through a pinhole of the image scale [across, down]: the sensor point (x, y) looks along (-x / across, -y / down, -1), as `Pinhole` in engine/lensed-core/src/sources.rs.
- A pixel subtends (pw / across) (ph / down) / (1 + u^2 + v^2)^(3/2) for pixel size pw by ph, u = x / across, and v = y / down, and a component's solid angle is the sum over its pixels.
- `radiance` is the sum of pixel value times pixel solid angle divided by the component's solid angle, times the bellows factor across down / (efl_x efl).
- `angularRadius` is the radius of a disk with the component's solid angle, sqrt(solid angle / pi).
- Components are ordered by luminance times solid angle, brightest first, and capped at `sources.maxEmitters`; `sources.gain` then scales their radiance.
- `efl` is the paraxial effective focal length of the rig's lens at 550 nm, or the value passed as `efl_mm`.
- `efl_x` is the focal length across, the x z section's for an anamorphic lens, passed as `efl_x_mm`; it defaults to `efl`, which holds for a lens without cylinders or biconics.
- The image scale is passed as `image_scale_mm` [across, down], the value of `imageScale(rig, rig.sources.assumedDistanceMm)` in core/sources.js (lensed_core::sensor::image_scale); it defaults to [efl_x, efl], the image scale of a source at infinity with the sensor on the back focal plane.
- Each emitter carries `inFrame` (its image at the image scale lies on the sensor), `edge` (its component touches the plate edge), and `hiddenFraction`.
- In luminance mode a component touching the plate edge follows the edge rule of docs/EDGE.md (Kasa 1976 circle fit, extrapolated center, ring weighted radiance).
"""

import math

import numpy as np
from scipy import ndimage

REC709_LUMA = np.array([0.2126, 0.7152, 0.0722])
# ACEScg (AP1 primaries, D60 white) luminance weights: the Y row of the AP1 to XYZ matrix, matching core/color.js ACESCG_LUMA and the ACES reference implementation's AP1_2_XYZ_MAT.
ACESCG_LUMA = np.array([0.2722287168, 0.6740817658, 0.0536895174])
# Luminance weights per working space (render.colorspace in the rig document).
LUMA_WEIGHTS = {"rec709": REC709_LUMA, "acescg": ACESCG_LUMA}
FOUR_CONNECTED = np.array([[0, 1, 0], [1, 1, 1], [0, 1, 0]])
PARAXIAL_WAVELENGTH_NM = 550.0
# Chromaticities (x, y) of the red, green, and blue primaries and of the white point.
# Rec. 709: ITU-R BT.709-6, D65 white.
# ACEScg: AP1 primaries, Academy S-2014-004.
# ACES2065-1: AP0 primaries, SMPTE ST 2065-1.
# Both ACES spaces use the ACES white point (x 0.32168, y 0.33767).
PRIMARIES = {
    "rec709": ((0.64, 0.33), (0.30, 0.60), (0.15, 0.06), (0.3127, 0.3290)),
    "acescg": ((0.713, 0.293), (0.165, 0.830), (0.128, 0.044), (0.32168, 0.33767)),
    "aces2065-1": ((0.7347, 0.2653), (0.0, 1.0), (0.0001, -0.0770), (0.32168, 0.33767)),
}
# Bradford cone response matrix (K. M. Lam, PhD thesis, University of Bradford, 1985).
BRADFORD = np.array([[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]])
RING_SAMPLES = 90
DISTANT_LIGHT_TYPES = ("DistantLight",)
GEOMETRY_SOURCE_TYPE = "GeometrySource"
SKIPPED_LIGHT_TYPES = ("DomeLight", "DomeLight_1", "GeometryLight", "PortalLight", "PluginLight")


def _field(rig, *path):
    value = rig
    for key in path:
        if not isinstance(value, dict) or key not in value:
            raise ValueError(f"rig is missing {'.'.join(path)}")
        value = value[key]
    return value


def _as_image(image, channels=3):
    """Return a float64 array of shape (height, width, channels) from an array or a `{width, height, data}` dict."""
    if isinstance(image, dict):
        width, height = int(image["width"]), int(image["height"])
        data = np.asarray(image["data"], dtype=np.float64)
        image = data.reshape(height, width, data.size // (width * height))
    array = np.asarray(image, dtype=np.float64)
    if array.ndim == 2:
        array = array[:, :, None]
    if array.shape[2] < channels:
        raise ValueError(f"image needs {channels} channels, got {array.shape[2]}")
    return array[:, :, :channels]


# The value a plate's positive infinity reads as: 65504, the largest finite half float (IEEE 754 binary16), PLATE_POSITIVE_INFINITY of engine/lensed-core/src/sources.rs.
PLATE_POSITIVE_INFINITY = 65504.0


def plate_values(image):
    """A color image with NaN and negative infinity read as 0 and positive infinity as `PLATE_POSITIVE_INFINITY`, matching `plate_value` in engine/lensed-core/src/sources.rs."""
    return np.nan_to_num(image, nan=0.0, posinf=PLATE_POSITIVE_INFINITY, neginf=0.0)


def _matrix(values):
    """Return a 4x4 column vector matrix from 16 row major numbers in either layout."""
    m = np.asarray(values, dtype=np.float64).ravel()
    if m.size != 16:
        raise ValueError(f"a 4x4 matrix needs 16 numbers, got {m.size}")
    m = m.reshape(4, 4)
    column_translation = np.abs(m[:3, 3]).sum()
    row_translation = np.abs(m[3, :3]).sum()
    if row_translation > 0.0 and column_translation == 0.0:
        return m.T
    return m


def luminance(rgb, working="rec709"):
    """Luminance of an array whose last axis is RGB, in the given working space ("rec709", the default, or "acescg")."""
    if working not in LUMA_WEIGHTS:
        raise ValueError(f"working colorspace must be one of {sorted(LUMA_WEIGHTS)}, got {working!r}")
    return np.asarray(rgb, dtype=np.float64)[..., :3] @ LUMA_WEIGHTS[working]


def working_space(rig):
    """The rig's working space (render.colorspace), defaulting to "rec709" when the rig carries no render section or field."""
    return (rig.get("render") or {}).get("colorspace") or "rec709"


def _xyz(xy):
    x, y = xy
    return np.array([x / y, 1.0, (1.0 - x - y) / y])


def _rgb_to_xyz_matrix(name):
    """RGB to XYZ matrix from primaries and white point (SMPTE RP 177-1993)."""
    red, green, blue, white = PRIMARIES[name]
    columns = np.stack([_xyz(red), _xyz(green), _xyz(blue)], axis=1)
    scale = np.linalg.solve(columns, _xyz(white))
    return columns * scale


def conversion_matrix(source, target="rec709"):
    """3x3 matrix taking linear RGB in `source` primaries to `target` primaries, with a Bradford adaptation between white points."""
    for name in (source, target):
        if name not in PRIMARIES:
            raise ValueError(f"colorspace must be one of {sorted(PRIMARIES)}, got {name!r}")
    source_white = _xyz(PRIMARIES[source][3])
    target_white = _xyz(PRIMARIES[target][3])
    cone = np.diag((BRADFORD @ target_white) / (BRADFORD @ source_white))
    adapt = np.linalg.inv(BRADFORD) @ cone @ BRADFORD
    return np.linalg.inv(_rgb_to_xyz_matrix(target)) @ adapt @ _rgb_to_xyz_matrix(source)


def to_working(rgb, colorspace="rec709", working="rec709"):
    """Convert linear RGB with the named primaries to the rig's working space (render.colorspace).

    `colorspace` is `rec709`, `acescg` (AP1), or `aces2065-1` (AP0); `working` is `rec709` or `acescg`.
    Returned unchanged when `colorspace` already names the working space.
    """
    if colorspace in (None, working):
        return rgb
    return np.asarray(rgb, dtype=np.float64) @ conversion_matrix(colorspace, working).T


def to_rec709(rgb, colorspace="rec709"):
    """Convert linear RGB with the named primaries to linear Rec. 709.

    `colorspace` is `rec709` (returned unchanged), `acescg` (AP1), or `aces2065-1` (AP0).
    The ACEScg matrix rounds to [[1.70505, -0.62179, -0.08326], [-0.13026, 1.14080, -0.01055], [-0.02400, -0.12897, 1.15297]], the ACEScg to linear Rec. 709 matrix of the OpenColorIO ACES configurations.
    Kept as the Rec. 709 specific case of `to_working`, used directly by callers that always want Rec. 709 regardless of the rig's working space.
    """
    return to_working(rgb, colorspace, "rec709")


def glass_index(glass, lambda_nm):
    """Refractive index of a rig glass value at `lambda_nm`.

    Accepts `"air"`, `{"n", "v"}` (two term Cauchy anchored at 587.6 nm, F and C lines at 486.1 and 656.3 nm), and `{"sellmeier"}` with C in micrometers squared.
    Catalog names are resolved by `core/glass.js` only, so they raise ValueError here.
    """
    if glass is None or glass == "air":
        return 1.0
    if isinstance(glass, dict) and "sellmeier" in glass:
        b1, b2, b3, c1, c2, c3 = glass["sellmeier"]
        l2 = (lambda_nm / 1000.0) ** 2
        return math.sqrt(1.0 + b1 * l2 / (l2 - c1) + b2 * l2 / (l2 - c2) + b3 * l2 / (l2 - c3))
    if isinstance(glass, dict) and "n" in glass:
        n, v = float(glass["n"]), float(glass.get("v", 0.0))
        if v <= 0.0:
            return n
        b = ((n - 1.0) / v) / (1.0 / 486.1**2 - 1.0 / 656.3**2)
        a = n - b / 587.6**2
        return a + b / lambda_nm**2
    raise ValueError(f"glass {glass!r} is a catalog name, pass eflMm computed by core/sensor.js")


def paraxial_efl(lens, lambda_nm=PARAXIAL_WAVELENGTH_NM):
    """Effective focal length in mm of `lens` from a y, u paraxial trace of a ray parallel to the axis at height 1."""
    surfaces = _field({"lens": lens}, "lens", "surfaces")
    y, u, n = 1.0, 0.0, 1.0
    for surface in surfaces:
        n_after = glass_index(surface.get("glass", "air"), lambda_nm)
        radius = float(surface.get("radius", 0.0))
        curvature = 0.0 if surface.get("type") in ("flat", "stop") or radius == 0.0 else 1.0 / radius
        u = (n * u - y * (n_after - n) * curvature) / n_after
        n = n_after
        y = y + u * float(surface.get("thickness", 0.0))
    if u == 0.0:
        raise ValueError("lens has no optical power")
    return -1.0 / (n * u)


def _efl(rig, efl_mm, efl_x_mm=None):
    """Return (efl, efl_x): the focal lengths down and across, efl_x defaulting to efl."""
    if efl_mm is not None:
        efl = float(efl_mm)
    else:
        efl = paraxial_efl(_field(rig, "lens"))
    if not efl > 0.0:
        raise ValueError(f"efl must be positive, got {efl}")
    efl_x = efl if efl_x_mm is None else abs(float(efl_x_mm))
    if not efl_x > 0.0:
        raise ValueError(f"efl_x must be positive, got {efl_x}")
    return efl, efl_x


def _pinhole(rig, efl_mm, efl_x_mm=None, image_scale_mm=None):
    """Return (down, across, bellows): the image scale down and across, and the bellows factor across down / (efl_x efl), as `Pinhole::new` in engine/lensed-core/src/sources.rs.

    `image_scale_mm` is [across, down] in mm; without it the image scale is [efl_x, efl] and the bellows factor is 1.
    """
    efl, efl_x = _efl(rig, efl_mm, efl_x_mm)
    if image_scale_mm is None:
        return efl, efl_x, 1.0
    values = [float(v) for v in image_scale_mm]
    if len(values) != 2:
        raise ValueError(f"image_scale_mm needs two numbers [across, down], got {len(values)}")
    across, down = values
    if not (across != 0.0 and down != 0.0 and math.isfinite(across) and math.isfinite(down)):
        raise ValueError(f"image scale must be finite and not 0, got {values}")
    return down, across, abs((across * down) / (efl_x * efl))


def _components(lit, min_pixels):
    """Label lit pixels into 4 connected components in raster scan order and return (labels, kept labels, pixel counts)."""
    labels, count = ndimage.label(lit, structure=FOUR_CONNECTED)
    if count == 0:
        return labels, np.zeros(0, dtype=np.int64), np.zeros(1, dtype=np.int64)
    pixels = np.bincount(labels.ravel(), minlength=count + 1)
    keep = np.nonzero(pixels[1:] >= int(min_pixels))[0] + 1
    return labels, keep, pixels


def _sensor_points(cols, rows, width, height, sensor_width, sensor_height):
    """Sensor (x, y) in mm for continuous pixel positions, inverting the sensor to pixel convention."""
    return (0.5 - cols / width) * sensor_width, (rows / height - 0.5) * sensor_height


def _direction(x, y, efl, efl_x=None):
    """Direction from the lens toward the scene for a sensor point, undoing the inversion of the image: proportional to (-x / efl_x, -y / efl, -1) for the image scale efl down and efl_x across."""
    efl_x = efl if efl_x is None else efl_x
    u = np.asarray(x, dtype=np.float64) / efl_x
    v = np.asarray(y, dtype=np.float64) / efl
    d = np.stack([-u, -v, np.full(np.shape(u), -1.0)], axis=-1)
    return d / np.linalg.norm(d, axis=-1, keepdims=True)


def fit_circle(xs, ys):
    """Fit a circle to points by algebraic least squares (Kasa 1976) and return (cx, cy, r), or None.

    Minimizes the sum of (x^2 + y^2 + D x + E y + F)^2 with coordinates taken relative to their mean.
    Returns None for fewer than three points or collinear points.
    """
    xs = np.asarray(xs, dtype=np.float64)
    ys = np.asarray(ys, dtype=np.float64)
    n = xs.size
    if n < 3:
        return None
    mx, my = xs.mean(), ys.mean()
    x, y = xs - mx, ys - my
    z = x * x + y * y
    sxx, sxy, syy = (x * x).sum(), (x * y).sum(), (y * y).sum()
    sxz, syz, sz = (x * z).sum(), (y * z).sum(), z.sum()
    det = sxx * syy - sxy * sxy
    if not abs(det) > 1e-12 * (sxx + syy) * (sxx + syy):
        return None
    d = (-sxz * syy + syz * sxy) / det
    e = (-syz * sxx + sxz * sxy) / det
    f = -sz / n
    r2 = (d * d + e * e) / 4.0 - f
    if not r2 > 0.0:
        return None
    return mx - d / 2.0, my - e / 2.0, math.sqrt(r2)


def _outline(member, region, width, height):
    """Outline of one component inside its bounding box: member pixels with a 4 neighbor inside the plate that is not a member.

    `member` is the component's mask over `region`, the (row slice, column slice) bounding box; a neighbor beyond the box but inside the plate is not a member.
    """
    rows, cols = region
    p = np.pad(member, 1, constant_values=False)
    # Sides on the plate edge have no neighbor there, so their padding counts as a member and adds no outline.
    if rows.start == 0:
        p[0, :] = True
    if rows.stop == height:
        p[-1, :] = True
    if cols.start == 0:
        p[:, 0] = True
    if cols.stop == width:
        p[:, -1] = True
    open_side = ~p[:-2, 1:-1] | ~p[2:, 1:-1] | ~p[1:-1, :-2] | ~p[1:-1, 2:]
    return member & open_side


def _edge_estimate(member, region, width, height, col, row, pixel_count, overscan):
    """Edge rule of docs/EDGE.md for one component, or None when it touches no plate edge.

    `member` is the component's mask over `region`, the (row slice, column slice) bounding box of the component.
    Returns (col, row, area, hiddenFraction) with area in pixels, or "unmeasured" when no circle fits the outline (a sliver of a few pixels at the edge), as edgeEstimate in core/sources.js.
    """
    rows, cols = region
    left, right = cols.start == 0, cols.stop == width
    top, bottom = rows.start == 0, rows.stop == height
    if not (left or right or top or bottom):
        return None
    oy, ox = np.nonzero(_outline(member, region, width, height))
    xs = ox + cols.start + 0.5
    ys = oy + rows.start + 0.5
    fit = fit_circle(xs, ys)
    if fit is None:
        return "unmeasured"
    fx, fy, fr = fit
    c, r = col, row
    if left != right:
        c = max(-overscan * width, min(col, fx)) if left else min(width + overscan * width, max(col, fx))
    if top != bottom:
        r = max(-overscan * height, min(row, fy)) if top else min(height + overscan * height, max(row, fy))
    reach = float(np.sqrt((xs - c) ** 2 + (ys - r) ** 2).max()) if xs.size else 0.0
    radius = min(fr, reach) + 0.5
    area = max(float(pixel_count), math.pi * radius * radius)
    return c, r, area, 1.0 - pixel_count / area


def ring_inside(cx, cy, rho, width, height):
    """Fraction of the circle of radius `rho` around (cx, cy) inside the plate [0, width] x [0, height], at least one sample's worth."""
    angles = (np.arange(RING_SAMPLES) + 0.5) / RING_SAMPLES * 2.0 * math.pi
    x = cx + np.multiply.outer(np.asarray(rho, dtype=np.float64), np.cos(angles))
    y = cy + np.multiply.outer(np.asarray(rho, dtype=np.float64), np.sin(angles))
    inside = ((x >= 0.0) & (x <= width) & (y >= 0.0) & (y <= height)).sum(axis=-1)
    return np.maximum(1, inside) / RING_SAMPLES


def _cluster(color, lit, rig, efl, extrapolate, efl_x=None, working="rec709", bellows=1.0):
    """Threshold, label, and measure components shared by both modes.

    Returns kept labels in raster scan order with their pixel counts, centers, radiance, power, angular radius, and edge fields.
    `efl` and `efl_x` are the image scale down and across, and `bellows` multiplies every radiance.
    The power that ranks a component is the luminance of its summed value times solid angle, or for an extrapolated edge component its radiance luminance times its solid angle, as emitters_from_components in engine/lensed-core/src/sources.rs.
    With `extrapolate`, components touching the plate edge follow the edge rule of docs/EDGE.md.
    `color` is already in the rig's working space (`working`), which sets the luminance weights used for thresholding and ranking.
    """
    threshold = float(_field(rig, "sources", "threshold"))
    min_pixels = int(_field(rig, "sources", "minPixels"))
    sensor_width = float(_field(rig, "sensor", "width"))
    sensor_height = float(_field(rig, "sensor", "height"))
    overscan = float(_field(rig, "sources", "overscan")) if extrapolate else 0.0

    height, width = color.shape[:2]
    with np.errstate(invalid="ignore"):
        lit = lit & (luminance(color, working) >= threshold)
    labels, keep, pixels = _components(lit, min_pixels)
    bins = int(labels.max()) + 1
    # Only pixels inside a component are measured; sums run over them in raster order, as over the whole frame.
    index = np.flatnonzero(labels)
    label_of = labels.ravel()[index]
    prow, pcol = np.divmod(index, width)

    fx = efl if efl_x is None else efl_x

    def solid_angle_at(cols, rows):
        # (pw / efl_x) (ph / efl) / (1 + u^2 + v^2)^(3/2), pixel area times cos^3 over efl^2 when efl_x equals efl.
        x, y = _sensor_points(cols, rows, width, height, sensor_width, sensor_height)
        q = 1.0 + (x / fx) ** 2 + (y / efl) ** 2
        return (sensor_width / width) * (sensor_height / height) / (abs(fx * efl) * q**1.5)

    cols = pcol + 0.5
    rows = prow + 0.5
    pixel_solid_angle = solid_angle_at(cols, rows)
    rgb = color.reshape(-1, color.shape[2])[index, :3]

    def total(weights):
        return np.bincount(label_of, weights=weights, minlength=bins)[keep]

    count = pixels[keep].astype(np.float64)
    solid_angle = total(pixel_solid_angle)
    power = np.stack([total(rgb[:, k] * pixel_solid_angle) for k in range(3)], axis=1).reshape(-1, 3)
    stats = {
        "labels": labels,
        "index": index,
        "labelOf": label_of,
        "bins": bins,
        "keep": keep,
        "pixelCount": pixels[keep],
        "col": total(cols) / count if keep.size else np.zeros(0),
        "row": total(rows) / count if keep.size else np.zeros(0),
        "radiance": power / solid_angle[:, None] * bellows if keep.size else np.zeros((0, 3)),
        "power": luminance(power, working) if keep.size else np.zeros(0),
        "solidAngle": solid_angle.copy(),
        "edge": np.zeros(keep.size, dtype=bool),
        "hiddenFraction": np.zeros(keep.size),
        # An unmeasured edge component, dropped with extrapolation (core/sources.js emittersFromComponents).
        "drop": np.zeros(keep.size, dtype=bool),
    }
    if keep.size == 0:
        stats["angularRadius"] = np.zeros(0)
        return stats

    regions = ndimage.find_objects(labels)
    for k, label in enumerate(keep):
        region = regions[label - 1]
        member = labels[region] == label
        estimate = _edge_estimate(
            member, region, width, height,
            stats["col"][k], stats["row"][k], int(stats["pixelCount"][k]), overscan,
        )
        if estimate is None:
            continue
        stats["edge"][k] = True
        if not extrapolate:
            continue
        if estimate == "unmeasured":
            stats["drop"][k] = True
            continue
        c, r, area, hidden = estimate
        stats["col"][k], stats["row"][k] = c, r
        stats["hiddenFraction"][k] = hidden
        stats["solidAngle"][k] = solid_angle[k] * (area / stats["pixelCount"][k])
        # Ring weighting: each pixel stands for its whole ring around the estimated center.
        py, px = np.nonzero(member)
        pcol = px + region[1].start + 0.5
        prow_k = py + region[0].start + 0.5
        ring = np.floor(np.hypot(pcol - c, prow_k - r))
        unique, inverse = np.unique(ring, return_inverse=True)
        fraction = ring_inside(c, r, unique + 0.5, width, height)[inverse]
        weight = solid_angle_at(pcol, prow_k) / fraction
        member_rgb = color[region][member][:, :3]
        stats["radiance"][k] = (member_rgb * weight[:, None]).sum(axis=0) / weight.sum() * bellows
        stats["power"][k] = luminance(stats["radiance"][k], working) * stats["solidAngle"][k]
    stats["angularRadius"] = np.sqrt(stats["solidAngle"] / math.pi)
    return stats


def field_position(direction, rig, efl, efl_x=None):
    """Image of a lens frame direction through a pinhole of the image scale efl down and efl_x across, matching `fieldPosition` in core/sources.js.

    Returns `{sensor, deg, fieldDeg, inFrame, inOverscan}`.
    `sensor` is [efl_x dir[0] / dir[2], efl dir[1] / dir[2]] in mm, or None for a direction at or behind the lens plane; efl_x defaults to efl.
    `inFrame` is true when that point lies on the sensor, and `inOverscan` when it lies within `sources.overscan` times the sensor size beyond each edge.
    """
    dx, dy, dz = (float(v) for v in direction)
    deg = [math.degrees(math.atan2(dx, -dz)), math.degrees(math.atan2(dy, -dz))]
    field = math.degrees(math.acos(max(-1.0, min(1.0, -dz / math.hypot(dx, dy, dz)))))
    if not dz < 0.0:
        return {"sensor": None, "deg": deg, "fieldDeg": field, "inFrame": False, "inOverscan": False}
    x, y = (efl if efl_x is None else efl_x) * dx / dz, efl * dy / dz
    width, height = float(_field(rig, "sensor", "width")), float(_field(rig, "sensor", "height"))
    overscan = float(rig.get("sources", {}).get("overscan", 0.0))
    return {
        "sensor": [x, y],
        "deg": deg,
        "fieldDeg": field,
        "inFrame": abs(x) <= 0.5 * width and abs(y) <= 0.5 * height,
        "inOverscan": abs(x) <= (0.5 + overscan) * width and abs(y) <= (0.5 + overscan) * height,
    }


def _rank(stats, placed, rig, efl, efl_x=None):
    """Order placed components by luminance times solid angle, brightest first, and cap at `sources.maxEmitters`.

    `sources.gain` (1 when the rig has none) scales the radiance of every emitter; the order by power is the plate's own.
    """
    max_emitters = int(_field(rig, "sources", "maxEmitters"))
    gain = float(rig.get("sources", {}).get("gain", 1.0))
    entries = []
    for k, place in enumerate(placed):
        if place is None or ("drop" in stats and stats["drop"][k]):
            continue
        direction, distance = place
        entries.append((-float(stats["power"][k]), len(entries), {
            "dir": [float(v) for v in direction],
            "distanceMm": float(distance),
            "radiance": [float(v) * gain for v in stats["radiance"][k]],
            "angularRadius": float(stats["angularRadius"][k]),
            "pixel": [float(stats["col"][k]), float(stats["row"][k])],
            "pixelCount": int(stats["pixelCount"][k]),
            "inFrame": field_position(direction, rig, efl, efl_x)["inFrame"],
            "edge": bool(stats["edge"][k]),
            "hiddenFraction": float(stats["hiddenFraction"][k]),
        }))
    entries.sort(key=lambda entry: (entry[0], entry[1]))
    return [entry[2] for entry in entries[:max(0, max_emitters)]]


def pixel_direction(col, row, width, height, sensor_width, sensor_height, efl, efl_x=None):
    """Direction toward the scene for continuous pixel positions (pixel centers sit at integer plus 0.5) through a pinhole of the image scale efl down and efl_x across.

    The pixel maps to sensor (x, y) by inverting `col = (0.5 - x / sensor.width) * cols` and `row = (0.5 + y / sensor.height) * rows`.
    The ray toward the scene is (-x / efl_x, -y / efl, -1), normalized; efl_x defaults to efl, which makes it (-x, -y, -efl).
    """
    x, y = _sensor_points(np.asarray(col, dtype=np.float64), np.asarray(row, dtype=np.float64), width, height, sensor_width, sensor_height)
    return _direction(x, y, efl, efl_x)


def emitters_from_luminance(image, rig, efl_mm=None, colorspace="rec709", efl_x_mm=None, image_scale_mm=None):
    """Extract emitters from a linear RGB plate.

    `colorspace` names the plate's primaries and is converted to the rig's working space (render.colorspace, defaulting to rec709 when the rig carries no such field) first (see `to_working`).
    Directions come from each component's center through a pinhole of the image scale `image_scale_mm` (default [efl_x, efl]) using `rig.sensor`, and radiance carries the bellows factor (`_pinhole`).
    Components touching the plate edge follow the edge rule of docs/EDGE.md, bounded by `sources.overscan`.
    Every emitter sits at `sources.assumedDistanceMm`.
    """
    working = working_space(rig)
    color = to_working(plate_values(_as_image(image)), colorspace, working)
    efl, efl_x, bellows = _pinhole(rig, efl_mm, efl_x_mm, image_scale_mm)
    distance = float(_field(rig, "sources", "assumedDistanceMm"))
    stats = _cluster(color, np.ones(color.shape[:2], dtype=bool), rig, efl, extrapolate=True, efl_x=efl_x, working=working, bellows=bellows)
    height, width = color.shape[:2]
    dirs = pixel_direction(
        stats["col"], stats["row"], width, height,
        float(_field(rig, "sensor", "width")), float(_field(rig, "sensor", "height")), efl, efl_x,
    )
    return _rank(stats, [(dirs[k], distance) for k in range(stats["keep"].size)], rig, efl, efl_x)


def emitters_from_positions(positions, colors, camera_to_world, rig, efl_mm=None, colorspace="rec709", efl_x_mm=None, image_scale_mm=None):
    """Extract emitters from a world position pass and a linear RGB pass of the same size.

    `colorspace` names the color pass primaries and is converted to the rig's working space (render.colorspace, defaulting to rec709) first (see `to_working`).
    Pixels are thresholded and clustered on color luminance as in `emitters_from_luminance`, skipping pixels whose position is not finite.
    Positions are transformed to camera space with the inverse of `camera_to_world` and scaled by `camera.sceneUnitToMm`.
    Direction and `distanceMm` come from the mean camera space position of each component, and components at distance 0 are dropped.
    Radiance, angular radius, and `inFrame` follow `emitters_from_luminance`, with the image scale `image_scale_mm`.
    Components touching the plate edge are flagged with `edge` but not extrapolated, since their positions are measured, and `hiddenFraction` is 0.
    """
    working = working_space(rig)
    color = to_working(plate_values(_as_image(colors)), colorspace, working)
    world = _as_image(positions)
    if world.shape[:2] != color.shape[:2]:
        raise ValueError(f"position pass {world.shape[:2]} and color pass {color.shape[:2]} differ in size")
    efl, efl_x, bellows = _pinhole(rig, efl_mm, efl_x_mm, image_scale_mm)
    scale = float(_field(rig, "camera", "sceneUnitToMm"))
    world_to_camera = np.linalg.inv(_matrix(camera_to_world))

    finite = np.all(np.isfinite(world), axis=-1)
    stats = _cluster(color, finite, rig, efl, extrapolate=False, efl_x=efl_x, working=working, bellows=bellows)
    # Only pixels inside a component are transformed; every one of them has a finite position.
    camera = world.reshape(-1, world.shape[2])[stats["index"], :3] @ world_to_camera[:3, :3].T + world_to_camera[:3, 3]
    count = stats["pixelCount"].astype(np.float64)
    centers = np.stack([
        np.bincount(stats["labelOf"], weights=camera[:, axis], minlength=stats["bins"])[stats["keep"]] for axis in range(3)
    ], axis=1) / count[:, None] * scale if stats["keep"].size else np.zeros((0, 3))
    placed = []
    for center in centers:
        distance = float(np.linalg.norm(center))
        placed.append((center / distance, distance) if distance > 0.0 else None)
    return _rank(stats, placed, rig, efl, efl_x)


def _emitter(direction, distance_mm, radiance, angular_radius):
    return {
        "dir": [float(v) for v in direction],
        "distanceMm": float(distance_mm),
        "radiance": [float(v) for v in radiance],
        "angularRadius": float(angular_radius),
    }


def _radiance(light, choice):
    """A light's `color * intensity * 2 ** exposure`, each of the three replaced by the selection entry's own `color`, `intensity`, or `exposure` when it has one."""
    color = choice.get("color")
    if not (isinstance(color, (list, tuple)) and len(color) == 3):
        color = light.get("color", [1.0, 1.0, 1.0])
    intensity = choice.get("intensity")
    intensity = float(light.get("intensity", 1.0)) if not isinstance(intensity, (int, float)) else float(intensity)
    exposure = choice.get("exposure")
    exposure = float(light.get("exposure", 0.0)) if not isinstance(exposure, (int, float)) else float(exposure)
    return np.asarray(color, dtype=np.float64) * intensity * 2.0 ** exposure


def _geometry_placement(light, choice):
    """The world position and radius (scene units) of a mesh light or `GeometrySource` for its selection entry.

    usd.py records the candidates: `origin` (the prim's transform origin), `bounds` (the center and radius of the box of the whole mesh, or of an xform's children), and `subsetBounds` (the same for each GeomSubset of a mesh, by name).
    `shape` `point` takes `origin`; otherwise the bounds of the subset `subset` names, else the whole `bounds`, else `origin`.
    An entry's `radius` replaces the radius of the candidate, and `origin` without one has radius 0.
    A light from a reader that records no candidates keeps its `position` and `radius`.
    """
    radius = choice.get("radius")
    radius = float(radius) if isinstance(radius, (int, float)) and radius >= 0.0 else None
    if "origin" not in light:
        return light["position"], radius if radius is not None else float(light.get("radius") or 0.0)
    if choice.get("shape") != "point":
        subset = choice.get("subset")
        bounds = (light.get("subsetBounds") or {}).get(subset) if isinstance(subset, str) else None
        bounds = bounds or light.get("bounds")
        if bounds:
            return bounds["center"], radius if radius is not None else float(bounds["radius"])
    return light["origin"], radius if radius is not None else 0.0


def emitters_from_lights(lights, camera_to_world, rig, selection=None, include_dome=False):
    """Turn lights from `usd.lights_and_camera` or `usd.stage_inventory` into emitters.

    Radiance is `color * intensity * 2 ** exposure * gain`, with `gain` 1.0 unless `selection` overrides it.
    Positional lights are placed at their world position, transformed to camera space and scaled by `camera.sceneUnitToMm`.
    Their angular radius is asin(radius / distance) for sphere lights and atan(r / distance) for disk, rect, and cylinder lights, with r the radius of a disk of equal area.
    Distant lights point back along their direction of travel, sit at `sources.assumedDistanceMm`, and have an angular radius of half their `angle`.
    `selection` is an optional `{lightPath: {enabled, gain}}` map (the rig document's `sources.usd.lights`, see docs/INPUTS.md): a light whose `enabled` is explicitly False is skipped, and a light's radiance is scaled by its `gain` (default 1.0). A light missing from `selection` is enabled at gain 1.
    Dome lights are skipped unless `include_dome` is true, since they have no single direction; a dome's emitter, when included, uses its own `color`, `intensity`, and `exposure` only, pointed down the camera's -z axis, which is a placeholder, not a reconstruction of its image.
    A light may carry `visibleFraction` (0 to 1, default 1) and `visiblePosition` (world position, default `position`), the share of its emitting area the camera sees and the centroid of that part, from ray casting the scene geometry.
    A positional light is placed at `visiblePosition` instead of `position`, every light's angular radius is scaled by sqrt(visibleFraction) and its radiance is unchanged, and a light with a fraction of 0 is skipped.
    A selection entry may also carry `color` (three numbers), `intensity`, and `exposure`, which replace the light's own (`_radiance`); a mesh or xform that is not a light has white, 1, and 0 until it does.
    A mesh light or a `GeometrySource` is placed where its selection entry's `shape`, `subset`, and `radius` say among the candidates usd.py records (`_geometry_placement`) and has angular radius atan(radius / distance), as a disk light does; a mesh light without candidates or a `radius`, and a portal light, are skipped.
    A light at or behind the camera plane is skipped, since the emitter direction convention has no way to represent a source behind the lens.
    Each returned emitter carries `lightPath`, the source light's USD path, which other emitter producers do not set; renderers ignore it.
    Emitters are ranked by luminance times solid angle, then by luminance, and capped at `sources.maxEmitters`.
    """
    scale = float(_field(rig, "camera", "sceneUnitToMm"))
    assumed = float(_field(rig, "sources", "assumedDistanceMm"))
    max_emitters = int(_field(rig, "sources", "maxEmitters"))
    working = working_space(rig)
    world_to_camera = np.linalg.inv(_matrix(camera_to_world))
    rotation = world_to_camera[:3, :3]

    ranked = []
    for light in lights:
        path = light.get("path")
        choice = (selection or {}).get(path, {})
        if choice.get("enabled") is False:
            continue
        gain = float(choice.get("gain", 1.0))
        kind = light.get("type", "")
        if kind == "DomeLight":
            if not include_dome:
                continue
            radiance = _radiance(light, choice) * gain
            direction = np.array([0.0, 0.0, -1.0])
            distance = assumed
            angular_radius = math.pi
            lum = float(luminance(radiance, working))
            emitter = _emitter(direction, distance, radiance, angular_radius)
            emitter["lightPath"] = path
            ranked.append(((lum, lum), emitter))
            continue
        shaped = kind == GEOMETRY_SOURCE_TYPE or (light.get("isGeometryLight") and (light.get("radius") is not None or "origin" in light))
        if kind in SKIPPED_LIGHT_TYPES or (light.get("isGeometryLight") and not shaped):
            continue
        fraction = light.get("visibleFraction")
        fraction = 1.0 if fraction is None else min(1.0, max(0.0, float(fraction)))
        if fraction <= 0.0:
            continue
        radiance = _radiance(light, choice) * gain
        if kind in DISTANT_LIGHT_TYPES:
            toward = rotation @ -np.asarray(light["direction"], dtype=np.float64)
            norm = np.linalg.norm(toward)
            if norm == 0.0 or toward[2] >= 0.0:
                continue
            direction = toward / norm
            distance = assumed
            angular_radius = math.radians(float(light.get("angleDeg", 0.0))) / 2.0
        else:
            placed_at, shape_radius = _geometry_placement(light, choice) if shaped else (light["position"], None)
            placed_at = light.get("visiblePosition") or placed_at
            position = world_to_camera @ np.append(np.asarray(placed_at, dtype=np.float64), 1.0)
            center = position[:3] * scale
            distance = float(np.linalg.norm(center))
            if distance == 0.0 or center[2] >= 0.0:
                continue
            direction = center / distance
            if shaped:
                angular_radius = math.atan(shape_radius * scale / distance)
            elif kind == "SphereLight":
                radius = float(light.get("radius", 0.0)) * scale
                angular_radius = math.asin(min(1.0, radius / distance))
            elif kind in ("DiskLight", "RectLight", "CylinderLight"):
                if kind == "DiskLight":
                    radius = float(light.get("radius", 0.0))
                elif kind == "RectLight":
                    radius = math.sqrt(float(light.get("width", 0.0)) * float(light.get("height", 0.0)) / math.pi)
                else:
                    radius = math.sqrt(float(light.get("length", 0.0)) * 2.0 * float(light.get("radius", 0.0)) / math.pi)
                angular_radius = math.atan(radius * scale / distance)
            else:
                angular_radius = 0.0
        angular_radius *= math.sqrt(fraction)
        lum = float(luminance(radiance, working))
        solid_angle = math.pi * angular_radius**2
        emitter = _emitter(direction, distance, radiance, angular_radius)
        emitter["lightPath"] = path
        ranked.append(((lum * solid_angle, lum), emitter))
    ranked.sort(key=lambda item: item[0], reverse=True)
    return [emitter for _, emitter in ranked[:max(0, max_emitters)]]
