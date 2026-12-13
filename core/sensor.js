// @ts-check
// Paraxial optics of a lens, focus, and the sensor to pixel mapping.
// The functions call the Rust core (engine/lensed-core/src/sensor.rs) through the WebAssembly module of core/wasm.js; those that take a lens call its handle (core/handles.js).
// Pure module, no DOM, no fetch.

import { lensHandle, paraxialOf } from './handles.js';
import { wasm } from './wasm.js';

// The number each surface type crosses to the module as; any other type has no curvature.
const KINDS = { sphere: 0, flat: 1, stop: 2, asphere: 3, cylinder: 4, biconic: 5 };

// Vertex curvature of a surface in one section, 'x' (the x z plane) or 'y' (the y z plane).
// A sphere has curvature 1 / radius in every section.
// An asphere has curvature 1 / radius + 2 a2 in every section (1 / radius is 0 for radius 0); its conic, even terms from A4, and odd terms are of third or higher order in height and do not enter the paraxial recursion.
// A cylinder whose power direction is at angle `axis` from x has normal curvature cos^2(axis) / radius along x and sin^2(axis) / radius along y (Euler's theorem for normal curvature).
// A biconic with section curvatures cx = 1 / radiusX along u and cy = 1 / radiusY along v, its frame turned by `axis` from x, has normal curvature cx cos^2(axis) + cy sin^2(axis) along x and cx sin^2(axis) + cy cos^2(axis) along y, by the same theorem.
// The x and y sections are exact and independent when every cylinder axis and biconic frame is along x or y; for other angles they are these normal curvatures.
export function curvature(surface, section = 'y') {
  return wasm().sensor_curvature(KINDS[surface.type] ?? 1, surface.radius || 0, surface.radiusX || 0, surface.radiusY || 0, surface.axis || 0, surface.a2 || 0, section === 'x');
}

// Paraxial y, nu recursion (Smith, Modern Optical Engineering, chapter 3).
// Starts at the vertex of surface `from` with height y and reduced angle nu = n u in the medium in front of it.
// Refracts at surfaces from..to-1 with power phi = (n' - n) / R and transfers between them with reduced thickness t / n'.
// `section` is 'y' (the default) or 'x' and selects the surface curvatures (see curvature).
// Returns {y, nu} at the vertex of surface to-1, after its refraction.
export function paraxialSegment(surfaces, n, from, to, y, nu, section = 'y') {
  if (!(to > from)) return { y, nu };
  const packed = new Float64Array(to * 7);
  for (let k = from; k < to; k++) {
    const s = surfaces[k];
    packed[7 * k] = KINDS[s.type] ?? 1;
    packed[7 * k + 1] = s.radius || 0;
    packed[7 * k + 2] = s.radiusX || 0;
    packed[7 * k + 3] = s.radiusY || 0;
    packed[7 * k + 4] = s.axis || 0;
    packed[7 * k + 5] = s.a2 || 0;
    packed[7 * k + 6] = s.thickness;
  }
  const r = wasm().sensor_paraxial_segment(packed, n, from, to, y, nu, section === 'x');
  return { y: r[0], nu: r[1] };
}

// Returns {efl, eflX, eflY, bfl, entrancePupilZ, entrancePupilRadius, exitPupilZ, exitPupilRadius, backFocusZ, stopZ, bflX, backFocusZX, entrancePupilZX, entrancePupilRadiusX} at a wavelength, with z in the lens frame.
// Uses the paraxial y, nu recursion with surface powers and reduced thicknesses.
// Every value is for the y z section except eflX and the values whose names end in X, which are for the x z section; eflY equals efl, and the two sections differ only when the lens has cylinders or biconics.
// An anamorphic lens with squeeze factor m has eflX = eflY / m, which fits a horizontal field m times wider onto the sensor.
// efl = -y1 / (n' u') for a ray entering parallel to the axis at height y1.
// bfl is measured from the last surface vertex to the paraxial focus, and backFocusZ is the last vertex z plus bfl.
// The pupils are the paraxial images of the stop: the entrance pupil through the surfaces in front of it, the exit pupil through the surfaces behind it.
// Each pupil radius is the stop semi diameter times the paraxial magnification of that imaging.
export function paraxialTrace(lens, lambdaNm) {
  return paraxialOf(lens, lambdaNm);
}

// Returns the sensor z (lens frame) where the paraxial image of an axial object at `distanceMm` forms, at a wavelength.
// The distance is measured from the first surface vertex toward the scene, so the object sits at z = -distanceMm.
// Distances of 1e15 mm or more, and Infinity, are treated as an object at infinity.
// Uses the y z section, so a lens with cylinders focuses its vertical detail.
export function focusZ(lens, distanceMm, lambdaNm) {
  if (!(distanceMm > 0)) throw new Error('focusZ: distanceMm must be positive');
  return lensHandle(lens).focus_z(distanceMm, lambdaNm);
}

// Returns the sensor z (lens frame) of least RMS spot radius for an axial object at `distanceMm`, at a wavelength, with the stop wide open (engine/lensed-core/src/sensor.rs best_focus_z).
// The distance is measured from the first surface vertex; distances of 1e15 mm or more, and Infinity, are an object at infinity.
// sensor.z "auto" places the sensor here (docs/schema/sensor.md).
export function bestFocusZ(lens, distanceMm, lambdaNm) {
  if (!(distanceMm > 0)) throw new Error('bestFocusZ: distanceMm must be positive');
  return lensHandle(lens).best_focus_z(distanceMm, lambdaNm);
}

// Maps a sensor point (x, y) in millimeters to [col, row] in output pixels.
// The output is flipped back from the inverted physical image: col = (0.5 - x / width) * cols, row = (0.5 + y / height) * rows, row 0 at the top.
export function sensorToPixel(rig, x, y) {
  const s = rig.sensor;
  const w = wasm();
  return [w.sensor_point_to_col(s.width, s.cols, x), w.sensor_point_to_row(s.height, s.rows, y)];
}

// Inverse of sensorToPixel: maps [col, row] in pixels to [x, y] in millimeters on the sensor.
export function pixelToSensor(rig, col, row) {
  const s = rig.sensor;
  const w = wasm();
  return [w.sensor_col_to_point(s.width, s.cols, col), w.sensor_row_to_point(s.height, s.rows, row)];
}

// Wavelength of the d line, at which lensSqueeze measures the squeeze.
export const SQUEEZE_LAMBDA_NM = 587.56;

// Returns the anamorphic squeeze of a normalized lens, |eflY / eflX| at the d line, or 1 for a lens whose two sections agree within 1e-3 or whose trace fails.
export function lensSqueeze(lens) {
  try {
    return lensHandle(lens).squeeze();
  } catch {
    return 1;
  }
}

// Returns the sensor width in mm that sees what a spherical camera of horizontal aperture apertureMm and focal length focalMm sees through the lens: apertureMm times the lens's x z section efl (at AUTO_FOCUS_LAMBDA_NM of core/rig.js, the pinhole of core/sources.js) over focalMm.
// A CG or 3D camera renders a desqueezed image, whose width spans the anamorphic lens's wider horizontal field, and the across efl of an anamorphic lens is its efl over the squeeze, so a lens of the camera's focal length gets apertureMm / squeeze.
// Without a focal length (focalMm not above 0), when the trace fails, or with fit 'physical' (rig camera.fit), the lens is taken to match the camera: apertureMm / lensSqueeze(lens), the physical sensor, so a lens of another focal length frames differently.
export function cameraSensorWidth(apertureMm, lens, focalMm = 0, fit = 'camera') {
  try {
    return lensHandle(lens).camera_sensor_width(apertureMm, focalMm, fit === 'physical');
  } catch {
    return apertureMm;
  }
}

// Returns the sensor width in mm that sees what a spherical camera of horizontal aperture apertureMm and focal length focalMm sees through a normalized rig's lens: apertureMm times the rig's across image scale for a source at sources.assumedDistanceMm (sources_image_scale, imageScale in core/sources.js) over focalMm (rig_camera_sensor_width in lensed-core, which lensed_scene_camera_sensor_width of the plugins calls).
// The frame then maps the camera's field as fieldPosition in core/sources.js maps a direction, at the rig's focus.
// Without a focal length (focalMm not above 0), when the trace fails, or with the rig's camera.fit 'physical', apertureMm / nominalSqueeze(rig.lens).
export function rigCameraSensorWidth(rig, apertureMm, focalMm = 0) {
  if (focalMm > 0 && rig.camera?.fit !== 'physical') {
    try {
      const across = Math.abs(wasm().sources_image_scale(JSON.stringify(rig), rig.sources.assumedDistanceMm)[0]);
      if (Number.isFinite(across) && across > 0) return (apertureMm * across) / focalMm;
    } catch {
      // A lens that does not trace takes the physical width below.
    }
  }
  return apertureMm / nominalSqueeze(rig.lens);
}

// Returns the sensor height in mm for a frame of cols by rows pixels over a sensor `width` mm wide.
// Pixels are square on the sensor, height = width * rows / cols, unless the frame holds a desqueezed plate: its pixels cover 1 / squeeze as much sensor across as down, so height = width * rows / cols * squeeze.
// Rendering into that grid gives the desqueezed image directly, so the plate, the render, and the outputs share the plate's pixels.
export function plateSensorHeight(width, cols, rows, squeeze, desqueezedPlate) {
  return wasm().sensor_plate_height(width, cols, rows, squeeze, !!desqueezedPlate);
}

// Returns the nominal anamorphic squeeze of a normalized lens: lens.squeeze, the squeeze the lens is sold and desqueezed at, when the rig states it.
// Without it, the squeeze of its prescription at its zoom position without focus travel (lens.focus.squeeze), else lensSqueeze; 1 when the trace fails.
export function nominalSqueeze(lens) {
  try {
    return lensHandle(lens).nominal_squeeze();
  } catch {
    return 1;
  }
}

// Returns the sensor height in mm a frame of cols by rows pixels sets on a normalized rig, as a loaded plate or a host's frame does (frame_sensor_height in lensed-core).
// The plate is desqueezed when `plate` is true and sources.plateSqueeze is "desqueezed"; the squeeze is nominalSqueeze, so the height does not change with the focus.
export function frameSensorHeight(rig, cols, rows, plate) {
  const desqueezed = !!plate && (rig.sources?.plateSqueeze ?? 'desqueezed') === 'desqueezed';
  return plateSensorHeight(rig.sensor.width, cols, rows, desqueezed ? nominalSqueeze(rig.lens) : 1, desqueezed);
}
