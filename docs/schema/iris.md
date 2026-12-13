# iris

Describes the iris at the stop.

| Field | Default | Range or values | Does |
|---|---|---|---|
| `blades` | 8 | integer >= 0 | Sets the number of blades. Fewer than 3 gives a round iris. |
| `fNumber` | 2.8 | > 0 | Sets the iris opening relative to the stop. |
| `rotation` | 0 | finite, radians | Rotates the polygon. |
| `roundness` | 0.1 | [0, 1] | Blends the polygon toward a circle. |
| `faceReflectance` | 0 | [0, 1] | Sets the reflectance of the front face of the blades at every angle and wavelength. |
| `barrelRadius` | `"auto"` | `"auto"`, or mm at least the stop's semi diameter | Sets the outer radius of the blade face. `"auto"` is the stop's semi diameter. |
| `mechanism.enabled` | false | boolean | Sets the opening's scale, rotation, and roundness at each f-number from the blades' geometry. |
| `mechanism.pivotRadius` | 2.5 | > 0, stop semi diameters | Sets the distance from the axis to each blade's pivot pin. |
| `mechanism.armLength` | 1.5 | > 0, stop semi diameters | Sets the distance from a blade's pivot to the center of its working edge. |
| `mechanism.edgeRadius` | 2.0 | above \|pivotRadius - armLength\|, stop semi diameters | Sets the radius of each blade's circular working edge. |
| `mechanism.rotation` | 0 | finite, radians | Rotates the pivots about the axis. |

- `irisScale = min(1, (efl / (2 * fNumber)) / entrancePupilRadius)` with `efl` and `entrancePupilRadius` from `paraxialTrace` at 550 nm (`irisScale` in `core/iris.js`).
- A lens with `lens.focus` takes `efl / (2 * entrancePupilRadius)` from its prescription without focus travel (`lens.focus.openFNumber`, `docs/schema/motion.md`), so the stop keeps its opening while the lens focuses.
- With `faceReflectance` above 0, the front face of the blades is a flat specular mirror at the stop plane, between the iris edge (`irisEdgeRadius` of `core/iris.js` at the rig's iris scale) and the barrel radius.
- Light that lands on the face reflects back toward the front group. A reflection at a surface in front of the stop returns it through the opening to the sensor.
- These are the iris face ghosts `"f-i"`, one for each refractive surface i in front of the stop, enumerated after every other ghost and only when `faceReflectance` is above 0.
- Without the mechanism, blade curvature, the blade end faces, and scatter from the face are not modeled.

`mechanism` (`mechanism_shape` in `engine/lensed-core/src/iris.rs`):

- Each blade turns on a pin at `pivotRadius` from the axis and carries a working edge, a circular arc of radius `edgeRadius` whose center lies `armLength` from the pin. The pins lie at `mechanism.rotation + 2 pi k / blades`.
- The opening is the intersection of the blades' edge circles with the stop's circle. With the edge centers at distance d, its corners lie at `-d cos(pi / N) + sqrt(edgeRadius^2 - d^2 sin^2(pi / N))` from the axis.
- The actuator sets d so the opening has the area of the circle of radius `min(1, (efl / (2 * fNumber)) / entrancePupilRadius)`, as the f-number is the focal length over the diameter of the circle of the aperture's area. The arm angle a that gives d turns the edge centers by `atan2(armLength sin a, pivotRadius - armLength cos a)`, so the opening turns as it closes.
- Normalization writes the corner radius, at most 1, to `lens.irisScale`, which the iris rule takes in place of the f-number's, and sets `rotation` to the corners' angle and `roundness` to the value at which the polygon outline has the opening's area. The rig's own `rotation` and `roundness` are not read while the mechanism is on.
- With the defaults the edges clear the stop wide open, so the opening is round, and the arm stays on the side of its swing where the opening turns one way.
- Departure: the opening is drawn with the polygon outline of `roundness` (a blend of the straight sided polygon and its circle) in place of the edge circles' own arcs.

| Default mechanism, `lenses/dgauss.50mm.json`, 8 blades | f/2.02 (open) | f/2.8 | f/4 | f/8 | f/22 |
|---|---|---|---|---|---|
| Iris scale against the area circle's radius | 1.000 / 1.000 | 0.747 / 0.723 | 0.526 / 0.506 | 0.265 / 0.253 | 0.097 / 0.092 |
| Roundness | 1.000 | 0.366 | 0.258 | 0.130 | 0.048 |
| Turn of the edge centers from wide open, degrees | 0 | 28.6 | 33.6 | 36.2 | 36.8 |
| Largest gap between the polygon outline and the edge circles, over the scale | 0 | 0.04 percent | 0.03 percent | 0.02 percent | 0.01 percent |
- The Canon blade patent US 8,405,894 states that blade faces are coated against reflection. A value above 0 is an assumption of the rig.
- `normalizeRig` attaches `lens.irisFace = {reflectance, barrelRadius, blades, rotation, roundness, scale}` (barrel radius in mm, scale the iris radius in stop UV units), a non enumerable property, only when `faceReflectance` is above 0.
- In the trace (`traceRay` in `core/trace.js`, `kernels/trace.wgsl`, and lensed-core `trace.rs`) a reflection at the stop is the face. A ray inside the iris edge or past the barrel radius dies.
- The GPU grid trace records the two bounds in `relRadius` as the ratios `r / barrelRadius` and `irisEdge / r` and cuts the face per fragment.
- The stop UV of a face ghost is that of its crossing through the opening, after the two reflections. The iris mask and the iris edge blur (`ghosts.edgeDiffraction`) apply at that crossing. The face's own polygon edge at the reflection is cut sharp.
- The face's iris shape and barrel radius join the field probe geometry key of the browser engine.

Measured on `lenses/dgauss.50mm.json` with one source at 5.7 degrees and `faceReflectance` 0.05 (`predictGhosts`):

| f-number | Luminance of the five face ghosts over the direct image |
|---|---|
| f/2.8 | 9.2e-5 |
| f/5.6 | 1.3e-3 |
| f/11 | 4.4e-3 |
