# Module APIs

## core/

All functions are pure. Vectors are `[x, y, z]` arrays or `Float64Array(3)`. A `lens` is the normalized `rig.lens` object with `vertexZ` filled in on every surface.

`rig.js`: holds the rig defaults, validation, and normalization.
- `RIG_VERSION` (1) and `COLORSPACES` (`["rec709", "acescg"]`, `render.colorspace`).
- `defaultRig()` returns a complete rig with a front stop and an N-BK7 biconvex singlet, at the current schema version.
- `normalizeRig(rig)` migrates the document to `RIG_VERSION` (`migrate.js`), fills defaults, lays out `vertexZ`, resolves `sensor.z` when `"auto"` and preset coatings to their stacks, and returns a new object. It throws on invalid input with a message naming the field.
- `validateRig(rig)` returns `{ok, errors: [string], warnings: [string]}`, checked against the current schema as given. A contamination or `sensor.dust` error names only the fields that fail. `warnings` lists the fields the build does not know (Schema version).
- `withWrittenBy(doc, host)` returns the rig or scene with `meta.writtenBy` set to `"<host> <version>"`.
- `ghostId(i, j)` returns `"i-j"`.
- The app's `app.edit` does not apply an edit that would take a valid document to one that fails `validateRig`. The control shows the document's value again and the status bar names the failing fields.

`animation.js`: evaluates and edits the `animation` section of a rig (`docs/schema/animation.md`).
- `rigAtFrame(rig, frame, inputs)` returns the document with each enabled channel's value at the frame written at its path, or the document itself when no channel has a value.
- `animatedValues(rig, frame, inputs)` returns `[path, value]` per enabled channel that has a value; `inputNames(rig)` lists the inputs the channels read.
- `setKey`, `removeKey`, `setInput`, `ensureChannel`, and `removeChannel` edit a document in place.
- `setAnimated(rig, path, frame, value)` sets a path's value as a control edits it: the key at the frame while the path reads keys, the document's value otherwise. Setting `sensor.focusDistanceMm` while `sensor.z` is a number also sets `sensor.z` to `"auto"`.
- The app derives its rig from `rigAtFrame(app.doc, app.frameNumber())` and derives it again on a frame change only when the animated values differ.
- `followCamera(rig, path)` makes the f-number, the focus distance, or the zoom position follow the host camera's input for it (`CAMERA_CHANNELS`).
- The rig panel's source menu beside the f-number, the focus distance, and the zoom position chooses fixed, keys, or camera; while a field has keys, an edit sets the key of the current frame.

`migrate.js`: upgrades older rig documents.
- `migrateRig(rig)` upgrades a document to `RIG_VERSION`, one step function per version, each recording what it changed in `meta.migrations`. It throws when the document's version is newer than the build's.

`version.js`: holds `LENSED_VERSION`, the version of the build.

`scene.js` (`docs/SCENE.md`): holds the scene defaults, validation, and normalization.
- `defaultScene()`, `validateScene(scene)`, and `normalizeScene(scene)` follow the conventions of `rig.js`.
- A scene's `rig` field is an inline rig, migrated and normalized the same way, or `{path}`, which a host resolves.
- `EMITTER_MODES` (`["manual", "extracted"]`) and `defaultManualEmitter()` (`{on: true, xDeg: 8, yDeg: 4, intensity: 20000, sizeDeg: 0.1}`).

`ghostpredict.js`: predicts where each ghost of one distant point source lands and how bright it is.
- `predictGhosts(rig, dir, options)` traces every ghost path (or `options.paths`) and returns `{source, irisScale, ghosts}`: per ghost its sensor center, position ratio `t` along the line from the axis to the source image, `offset` across it, hull `radius`, ellipse `axes`, and energy ratio to the direct image per wavelength, in RGB, and in luminance.
- Each path gets its own ray grid over the part of the entrance plane whose rays pass the iris, aligned with the meridional plane. Rays pass by `traceRay` clipping and the iris at the first stop crossing, as the GPU ghost grid does.
- `irisScale(rig)`, `hullArea(points)`, `levelRadius(hits, center, hullRadius, level)`, and `sourceSamples(dir, radius)`; options `energy: false` and `sourceRadiusDeg`.

`coatings.js`: holds the coating materials, presets, and checks.
- `MAX_COATING_LAYERS` (16), `MAX_TABLE_REFLECTANCE` (0.99), `MATERIALS`, `COATING_PRESETS`, and `COATING_PRESET_NAMES`.
- `materialIndex(name, lambdaNm)`, `layerIndex(layer, lambdaNm)`, and `quarterWaveNm(material or n, lambdaNm, qwot)`.
- `resolveCoating(coating)` turns `{type: "preset"}` into its stack. `coatingErrors(coating)` lists problems with a coating value.
- `tableLayer(coating, ns, lambdaNm)` returns the equivalent quarter wave layer `{n, thicknessNm}` of a `{type: "table"}` coating (`docs/schema/coatings.md`).
- `parseReflectanceCsv(text)` reads a CSV file of reflectance against wavelength into `{wavelengthsNm, reflectance}`, or throws an error naming the row.
- `ERA_PRESET` maps each `meta.tags.coatingEra` value to a preset name. `presetFor(rig, title)` returns the preset name for a rig, or undefined when its coating era is unknown.

`glass.js`: holds the glass catalog and the index of refraction.
- `CATALOG`: Sellmeier coefficients of Schott and Ohara glasses, from the manufacturers' catalogs as transcribed in the refractiveindex.info database.
- `indexAt(glass, lambdaNm)` returns n for any accepted `surface.glass` value. `{n, v}` uses a two term Cauchy fit anchored at n(587.6) = n and n(486.1) - n(656.3) = (n - 1) / v.

`spectra.js`: holds the emitter spectra (`spectrum` under Emitters).
- `SPECTRUM_PRESETS`, `SPECTRUM_DATA`, `spectrumBands(lambdas)`, `presetBandPower(name, lambdas)`, and `emitterSpectrumWeights(rgb, name, lambdas, space = "rec709")`.
- `spectrumUnitPower(name, lambdas, space)`, `emitterLayerScale(emitter, space)`, and `emitterLayerColor(emitter, lambdas, space)` give the spectrum of the layers built per emitter.

`color.js`: converts between spectra and RGB.
- `wavelengthSamples(count)` returns evenly spaced nm values over 400 to 700 inclusive.
- `cmf(lambdaNm)` returns `[x, y, z]` from the CIE 1931 2 degree table at 5 nm steps, linearly interpolated.
- `XYZ_TO_REC709`, `REC709_LUMA`, `XYZ_TO_ACESCG`, and `ACESCG_LUMA`: the XYZ to RGB matrix and luminance weights of each working space.
- `spectrumToRGB(lambdas, values, space = "rec709")` integrates to XYZ and returns linear RGB in `space`, normalized to give `[1, 1, 1]` for a flat spectrum of 1.0.
- `spectralRGBWeights(lambdas, space = "rec709")` and `luminance(rgb, space = "rec709")` take the same working space argument. The weights are cached per space.
- `rgbToSpectrumWeights(rgb, lambdas, space = "rec709")` returns the per sample weights an emitter of RGB radiance is traced with.

`prescription.js`: reads and writes lens prescriptions.
- `surfacesFromPbrt(text)` parses a pbrt lens file (one surface per line: curvature radius, thickness, index of refraction, aperture diameter; `#` comments; a radius of 0 is the stop) into rig surfaces. Index values become `{n, v}` with v 60 (`PBRT_DEFAULT_ABBE`).
- `surfacesToPbrt(surfaces)` writes rig surfaces as a pbrt lens file.
- `surfacesFromZemaxText(text)` parses the surface table of a Zemax OpticStudio `.zmx` file, decoded to a string, into rig surfaces.
  - It reads SURF blocks with TYPE (STANDARD or EVENASPH), CURV, DISZ, GLAS, DIAM (semi diameter), CONI, PARM, and STOP, in the units of the UNIT line converted to millimeters.
  - PARM n is the coefficient of r^(2n): PARM 2 to 8 are A4 to A16, the terms of OpticStudio's Even Asphere, and PARM 9 to 11 are read as A18 to A22.
  - The object and image surfaces are dropped. STANDARD surfaces with a nonzero conic and all EVENASPH surfaces become `asphere`.
  - Catalog glass names are kept. Other glasses become `{n, v}` from the nd and vd on the GLAS line.
  - A stop on a curved surface becomes a stop of thickness 0 followed by that surface.
  - Other surface types (including ODDASPH), an r^2 term, terms above r^22, and mirrors are rejected with the surface named.
- `surfacesFromAnamorphicTable(json)` maps an anamorphic patent table (`{meta, surfaces: [{rY, rX, thickness, nd, vd, glassName, semiDiameter, stop, kind, conic, coefficients, patentLabel}]}`) to rig surfaces and returns `{surfaces, warnings}`.
  - rY is the radius in the y z section and rX in the x z section, null for flat, rX `"same"` for rotationally symmetric.
  - The type follows the radii: both flat is `flat`, equal radii `sphere` (or `asphere` with a conic or coefficients), rY flat a `cylinder` with axis 0, rX flat a `cylinder` with axis pi / 2, two different radii a `biconic`.
  - `kind` is checked against the radii, with a warning when they disagree.
  - Each of these gives a warning: leading object rows and trailing image rows are dropped, a stop on a curved row becomes a stop of thickness 0 followed by the surface, a table without a stop gets one in front of the first surface, and a `kind` sphere row with one radius null is read as rotationally symmetric.
  - Glass is a catalog name when the name or the nd and vd match within 0.002 and 1.0 (`GLASS_ND_TOLERANCE`, `GLASS_VD_TOLERANCE`), else `{n, v}`.
  - Anamorphic aspheres are rejected.
- `layoutSurfaces(surfaces)` returns a copy with `vertexZ` on each surface.
- `stopIndex(surfaces)` returns the index of the stop or -1.

`trace.js`: traces rays through the lens on the CPU.
- `encounterSequence(lens, path)` returns the ordered list `[{surface, reflect}]` a ray visits. `path` is `null` for the direct path or `{reflectAt: [j, i]}` for a two reflection ghost. j may be the surface count, the sensor plane, when the lens has `lens.sensorPlane`. The direction of travel flips after each reflection.
- `encounterSurface(lens, k)` returns `lens.surfaces[k]`, or for k equal to the surface count the sensor plane as a surface of type `sensor`: flat at `lens.sensorPlane.z`, cut at `lens.sensorPlane.activeArea` when set, with reflectance `sensorReflectance(lens.sensorPlane, lambda)`.
- `traceRay(lens, origin, dir, lambdaNm, path)` traces one ray and returns `{alive, pos, dir, throughput, stopUV}`.
  - `throughput` is the mean over the s and p polarizations of the product of Fresnel transmittance or reflectance at every encounter (`fresnelSP` gives both; `fresnel` is their mean for one encounter). It is 0 when the ray is vignetted.
  - s and p are taken in each encounter's own plane of incidence. The rotation of that plane between non-coplanar encounters is not modeled.
  - `stopUV` is the ray's position on the stop plane normalized by the stop semi diameter, in [-1, 1].
  - A ray that leaves a semi diameter also returns `rim`, the index of that encounter, and `rimThroughput`, the throughput of the light arriving there. Every ray returns `stopThroughput`, the throughput arriving at its first stop crossing (Rim loss ledger).
  - Against a per encounter average of s and p, for one source at 12 degrees, the ghost layer energy of `lenses/dgauss.50mm.json` is 3.6 percent higher, that of the Master Prime 50 and a 2x anamorphic 50 mm lens outside the public library under 0.2 percent higher, and single rays of a ghost path differ by up to 46 percent (`tests/fixtures/dgauss_rays.json`).
- `intersectSurface(surface, origin, dir, forward)` returns `t` or `-1`. For a sphere it returns the root whose hit point lies on the correct hemisphere, `(zHit - centerZ) * radius < 0`. A cylinder uses the same rule in the plane of its power direction. An asphere and a biconic use the Newton iterations under `lens.surfaces`.
- `surfaceNormal(surface, point)`, `asphereSag(surface, rho)`, and `surfaceSagZ(surface, x, y)` (the surface z at a lens frame point, for drawing).
- `refract(dir, normal, n1, n2)` and `reflect(dir, normal)`.
- `fresnel(n1, n2, cosI, coating, lambdaNm, fromOuter)` returns `{R, T}` for unpolarized light, with R + T = 1: the exact Fresnel equations with no coating, the single thin layer model of Hullin 2011 with a quarter wave coating, and the characteristic matrix method with a stack, or with the equivalent layer of a table.
- `fromOuter` (default true) is false when the ray arrives from the substrate side, which reverses the layer order (`arrivesFromOuter(surface, forward)`). `stackReflectanceSP` returns Rs and Rp.

`ghosts.js`: enumerates ghost paths and their ids.
- `enumerateGhosts(lens, maxReflections)` returns all `{id, reflectAt: [j, i]}` with i < j over refractive surfaces, excluding the stop, in this order:
  - the N (N - 1) / 2 lens ghosts `"i-j"`, for N refractive surfaces;
  - the N sensor reflection ghosts `"s-i"`, when the lens has `lens.sensorPlane`;
  - the cavity ghosts `"i-jxn"`, for `maxReflections` above 2;
  - the iris face ghosts `"f-i"` with `reflectAt: [stop, i]`, when the lens has `lens.irisFace`;
  - one wall path `{id: "w-n", wallAt: n}` per wall of `lens.walls`.
- `ghostPathOf(g)` returns the path of an entry, `{reflectAt}` or `{wallAt}`.
- `ghostPath(id, lens)` parses an id. `"s-i"` needs the lens for the sensor plane index and `"f-i"` for the stop index. `"w-n"` gives `{wallAt: n}`.
- `remapGhostOverrides`, `ghostGroups`, `ghostIrisBlur`, `cullFade`, and `lodGridSize` (`ghosts` in the rig schema).

`psf.js` (rig `lensBlur`): builds and applies the lens blur atlas.
- `buildPsfAtlas(rig, {cols, rows, symmetry})` returns `{cols, rows, fieldCols, fieldRows, radius, size, kernels, tapCount, taps, weights, half, nodes, wavelengths, chiefLambdasNm, symmetry, diffraction, mix, tracedNodes, ms}`.
  - `kernels` holds per node (row major) and channel a `size` by `size` kernel, `size = 2 radius + 1`. Texel (dcol + radius, drow + radius) is the fraction of a source pixel's light that lands dcol columns and drow rows away.
  - `taps` lists the (dcol, drow) offsets with a nonzero weight at any node.
  - `half` holds their weights as float16 RGBA texels of a 3D texture of `fieldCols` by `fieldRows` by `tapCount`, and `weights` the same values as numbers. The largest tap of each node and channel absorbs the float16 rounding of its sum.
  - Each node carries `col`, `row`, `valid`, `mirrored`, `transmission` (the surviving fraction of the iris), and `rmsPx` per channel.
- `applyPsf(image, atlas, mix)` applies an atlas to an image of `atlas.cols` by `atlas.rows`. `psfFieldCell` is the field interpolation both implementations use.
- `psfSymmetry(rig)`, `kernelMoments`, `psfAtlasKey(rig, cols, rows)` (the cache key, without `enabled` and `mix`), `besselJ1`, `airy`, `toHalfBits`, and `fromHalfBits`.

`sensorstage.js`: computes bloom and halation on the CPU.
- `sensorStageSplats(rig, emitters, cols, rows)` returns `{halation, geometry}`: one halation splat `{kind, x, y, rho, scale, support, norm, color}` per emitter.
- `splatDensity(splat, r)` is the drawn kernel per mm^2.
- `bloomLayer(image, bloom)` returns the bloom layer of a sensor resolution image, from `bloomTiles`, `bloomPartLayer`, and `bloomUpsample`. `bloomDensity(r, a, bloom)` is the point spread function per pixel^2.
- `kernels/sensor.wgsl` implements the same functions.

`resample.js` (rig `render.flareOutput`, `plateEffectsOutput`, `outputFilter`): sizes the layers drawn at a reduced resolution and upsamples them on the CPU.
- `flareSize(rig)`, `ghostDrawnSize(rig)`, `patternDrawnSize(rig)`, `plateEffectsOn(rig)`, and `plateEffectsSize(rig)` return the sizes `engine/lensed-core/src/resample.rs` returns. `scaled(n, s)` is `round(n s)`, at least 1.
- `resample(image, channels, dw, dh, name)` is the CPU reference of `kernels/resample.wgsl`. `mitchellNetravali(x, b, c)`, `filterWeight(name, x)`, `sourceCoordinate`, `OUTPUT_FILTER_BC`, and `RESAMPLE_TAPS`.

`response.js` (rig `sensor.photosite`, `olpf`, `mosaic`, `noise`, `grain`, `highlights`): computes the sensor response on the CPU.
- `sensorResponse(image, rig, frame, table)` returns `{image, response, noise, grain}` (RGB per pixel) for a linear image at sensor resolution. `responseMosaic` and `demosaicAt` are its two passes.
- `responseParams(rig, frame, cols, rows)` returns the float32 parameters both implementations read. `grainTable(rig, cols, rows)` returns the grain table (cached by `grainTableKey`). `responseActive(rig)` returns whether any section is on.
- The random streams are `lowbias32`, `rngHash`, `hashUniform`, `boxMuller`, `rngNormal`, and `poissonSample`.
- `grainMoments`, `grainSigma`, `grainLookup`, `grainDensity`, `shoulder`, and `desaturateHighlights`.

`sensorpresets.js` (data in `sensorpresets.json`): sets and matches the sensor noise and film grain presets (docs/schema/sensor.md, sensor presets).
- `presetEntries(data, kind)` returns the menu entries `{key, label, note, fields}` of `'grain'` or `'noise'` from the parsed data file.
- `presetOf(rig, data, kind)` returns the key of the first entry the rig matches, or `'custom'`. `presetMatches(rig, entry)` tests one entry.
- `applyPreset(rig, data, kind, key)` writes an entry's fields into the rig document and switches the section on.
- `granularityOf(radiusUm)` returns the RMS density granularity at D = 1 over the 48 micrometer aperture, and `radiusForGranularity(sigma)` inverts it.

`sensor.js`: solves the paraxial quantities and maps the sensor to pixels.
- `paraxialTrace(lens, lambdaNm)` returns `{efl, eflX, eflY, bfl, entrancePupilZ, entrancePupilRadius, exitPupilZ, exitPupilRadius}` from the y, u paraxial recursion.
  - Everything except `eflX` is for the y z section, and `efl` equals `eflY`. `eflX` is the focal length in the x z section and differs only when the lens has cylinders or biconics. An anamorphic lens with squeeze factor m has `eflX = eflY / m`.
  - It also returns `bflX`, `backFocusZX`, `entrancePupilZX`, and `entrancePupilRadiusX`, the back focus, paraxial focus z, and entrance pupil of the x z section.
- `focusZ(lens, distanceMm, lambdaNm)` returns the sensor z that focuses an object at `distanceMm`, in the y z section.
- `bestFocusZ(lens, distanceMm, lambdaNm)` returns the sensor z of least RMS spot radius of an axial object at `distanceMm` with the stop wide open (`docs/schema/sensor.md`, Auto focus).
- `sensorToPixel(rig, x, y)` and `pixelToSensor(rig, col, row)`.
- `lensSqueeze(lens)`, `nominalSqueeze(lens)`, `cameraSensorWidth(apertureMm, lens, focalMm, fit)`, `plateSensorHeight(width, cols, rows, squeeze, desqueezedPlate)`, and `frameSensorHeight(rig, cols, rows, plate)` (`sensor` and `camera` in the rig schema).

`iris.js`: defines the iris opening and outline.
- `irisScale(paraxial, fNumber)` returns the iris radius in stop UV units: the wide open f-number `abs(efl) / (2 entrance pupil radius)` from `paraxialTrace` over `fNumber`, at most 1. The trace applies it where a ray first crosses the stop.
- `irisEdgeRadius(iris, scale, phi)` returns the iris edge radius at a polar angle, as `kernels/iris.wgsl` does. `irisArea(iris, scale)` returns the open area in stop UV units.

`track.js` (`docs/TRACKING.md`): tracks emitters from frame to frame.
- `trackEmitters(previous, current, rig, dt)` returns the tracked emitters of the current frame from those of the previous frame and the current frame's extracted emitters, `dt` frames apart.
- `matchDirections(predicted, detected, gate)` is the minimum total angle matching, and `assign(cost)` the Hungarian method under it.
- `drawnPathIndices(rig)` lists the paths the renderer draws, as indices into `rigPaths(rig).paths`.

`cutoff.js`: probes each path over the field and fits where its light lands.
- `probeFieldGeometry(lens, path, ctx, tan)` traces the field probe of one path at one field slope without Fresnel factors. `probeThroughput(lens, path, ctx, probe)` returns the throughput of its fine samples. `probeField` returns both. `traceRay` takes `{geometryOnly}` for this.
- `rimLoss(probe, irisRadius, throughput, block)`, `ledgerBlock(lens, ctx, tan)`, `ledgerThroughput(lens, path, ctx, probe, block)`, `ledgerEncounters(sequence, lens)`, `table.rimLoss(k, pathIndex, irisRadius)`, and `rimLossAt(table, dir, options)` compute the rim loss ledger.
- `createFieldTable(lens, paths, ctx, options)` holds the probes per 1 degree field bucket. By default it traces a missing probe on first use.
- With `options.sync(pathIndex)` false for a path, a missing probe is answered from the nearest probed bucket and the previous throughput state (`setThroughput(key, lens)`). `insert(k, pathIndex, probe, throughput, key)` supplies the probe, and `provisionalCount` counts such fits.

`tags.js`: derives the library tags.
- `deriveTags(rig, title)` returns `meta.tags` (Tag schema) computed from a rig's prescription and its title, which defaults to `rig.name`.
- `yearFromPatent(text)` returns the publication year read from a patent identifier.

`sources.js`: extracts emitters from images. The Python implementation in `host/py` follows the same choices, and a cross check test runs both on the same images.
- The threshold is inclusive and the centroid unweighted. Radiance is the sum of pixel radiance times pixel solid angle over the component, divided by the component's total solid angle. Emitters are ranked by luminance times solid angle. Each emitter also carries `pixel` (centroid) and `pixelCount`.
- `emittersFromLuminance(image, rig)` takes `image` as `{width, height, data: Float32Array}` RGB linear, thresholds on Rec. 709 luminance, finds 4 connected components, and returns one emitter per component, at most `maxEmitters`, brightest first.
  - The direction is from the component's centroid through a pinhole of the rig's image scale `[across, down]` for a source at `sources.assumedDistanceMm` (`imageScale`). A sensor point (x, y) looks along (-x / across, -y / down, -1).
  - Each pixel's solid angle is `(pw / across) (ph / down) / (1 + u^2 + v^2)^(3/2)` for u = x / across and v = y / down.
  - Radiance is the mean plate value over the solid angle times `across down / (eflX efl)`.
  - `angularRadius` is from the component's pixel area.
  - The sidecar's `/api/exr/emitters` takes the focal lengths as `eflMm` and `eflXMm` and the image scale as `imageScaleMm` [across, down], which the page computes with `imageScale` at `sources.assumedDistanceMm`. The Python implementation maps pixels and scales radiance as above; without `imageScaleMm` it takes [`eflXMm`, `eflMm`] as the image scale.
- `emittersFromPositions(positions, colors, cameraToWorld, rig)` takes `positions` as world space `{width, height, data}` and `cameraToWorld` as a 4x4 row major array. It transforms to camera space, scales by `sceneUnitToMm`, clusters as above, and returns direction and distance from the camera's center.
- A luminance component that touches the plate edge is replaced by a fitted disk whose center may lie outside the plate (`docs/EDGE.md`).
- `imageScale(rig, distanceMm)` returns the image scale `[across, down]` in mm: the height on the sensor, per unit slope of the direction from the first vertex, of the paraxial chief ray through the entrance pupil center from a source at `distanceMm`, at 550 nm (`lensed_core::sensor::image_scale`).
  - Each section's sensor plane lies the extension behind that section's back focal plane: `sensor.z` minus the y z section's back focal plane z, or minus `focusZ(sensor.focusDistanceMm)` when that distance is 1e8 mm or more.
  - A distance of 1e8 mm or more, or none, is a source at infinity, whose scale is `eflX + e u` across and `efl + e u` down for the extension e and the chief ray's image space slope -u per unit field slope.
  - With the sensor on the back focal plane and the source at infinity the scale is `[eflX, efl]`.
- `fieldPosition(dir, rig)` returns the image point `(across d.x / d.z, down d.y / d.z)` at the image scale for a source at `sources.assumedDistanceMm`, angles, `inFrame`, and `inOverscan` for a direction.
- `fromEntrancePupil(emitters, rig)` and `mergeSceneSources(plate, scene, radiusDeg)` (Emitters, `sources`).
- On the Cooke Anamorphic/i Special Flare 50mm lookalike, the chief ray of a plate light's extracted direction lands within 2 percent of its distance from the frame center of the light's own pixel (`tests/sources.test.js`). The pinhole model does not include distortion.
- The renderer moves a plate source and a USD light so the direct path image lands on its picture position while the plate keeps the frame's geometry (`placement.rs` in lensed-pack, `docs/schema/sources.md`, Placement on the plate). On the Canon EF 24mm f/1.4L II and the Cooke 50mm lookalike they land within 0.003 pixel (`engine/lensed-pack/tests/placement_lands.rs`).
- On the Thalia 70 mm lookalike focused at 330 mm and at infinity, the chief ray of `platePixelEmitter` at a pixel of a 2000 by 2000 frame lands within 2 pixels of it (`tests/sources.test.js`, `engine/lensed-pack/tests/manual_source_lands.rs`), and that of a host's manual source (`add_manual_source`, which takes `image_direction`) within 0.01 pixel (`engine/lensed-session/tests/manual_source.rs`).
- `image_direction` in lensed-pack matches `imageDirection` of `core/starburst.js` within 1e-9 on `engine/lensed-pack/tests/fixtures/image_direction.json` (`engine/lensed-pack/tests/image_direction.rs`, `tests/imagedirection.test.js`).

`focuspick.js` (`docs/schema/depthoffield.md`, Focus picker): maps a frame point to the plate and a plate depth to a focus distance.
- `plateCamera(doc)` returns the plate camera of `dof_shot`: `anchorMm`, `eflMm` (the x z section's), `plateFocalMm` (horizontal), and `scale`, the frame to plate scale across and down that `frameToPlate` takes.
- `focusDepth(doc, camera)` returns the depth of the plane in focus; `focusForDepth(doc, depthMm, camera)` is its inverse.
- `frameToPlate(col, row, cols, rows, {overscan, scale})`, `pickedFocus(doc, depthMm, camera)`, `FOCUS_INFINITY_MM`, `FOCUS_SOLVE_STEPS`, and `FOCUS_SOLVE_TOLERANCE`.

`wasm.js`: holds the WebAssembly module of the Rust core (`engine/lensed-wasm`) for the modules of `core/`.
- `installWasm(glue)` takes the module's JavaScript glue after a host has instantiated it, and returns its exports as `wasm()` gives them.
- `wasm()` returns the module's exports. In Node it first loads the module from disk synchronously when none is installed, through the package import `#lensed-wasm` of `package.json` at the repository root.
- Every call made through `wasm()` throws a panic of the module as an `Error` whose message is `lensed-wasm: ` and the panic's location and message.

`handles.js`: keeps one handle of the WebAssembly module per lens object and traces rays in batches.
- `lensHandle(lens)` returns the module's `LensHandle` of a lens, made on the first call from the lens's enumerable fields and its `sensorPlane`, `irisFace`, and `hoodAperture`.
- A lens object is treated as immutable once traced. The handle is made again when `surfaces`, `walls`, `sensorPlane`, `irisFace`, or `hoodAperture` is replaced by another object, and `forgetLens(lens)` drops it after an edit inside one of them.
- `paraxialOf(lens, lambdaNm)` returns the values of `paraxialTrace` (`sensor.js`).
- `traceRays(lens, rays, path, options)` traces `RAY_STRIDE` (7) numbers per ray (origin, direction, wavelength) along one path and returns `RESULT_STRIDE` (13) numbers per ray, laid out as `RESULT` names: the fields of `traceRay` (`trace.js`), with `stopUV` as NaN for a ray that never crossed the stop. `options` is that of `traceRay`.
- `encodePath(path)` and `encodeSequence(sequence)` return a path and a list of encounters as the `Int32Array` the module reads.

## kernels/

- `trace.wgsl`: traces rays on the GPU with the math of `trace.js`: the hemisphere root rule, the asphere and biconic Newton iterations, the cylinder intersection, and Fresnel.
  - Products and sums on the way to a traced value are written with `fma` (`docs/ARCHITECTURE.md`, Kernel arithmetic).
  - The `Surface` struct is 144 bytes, packed by `packSurfaces` in `host/web/gpu/lensBuffers.js` (table below).
  - The coatings table (`packCoatings`) follows the medium indices in the media buffer, at `waveCount * (surfaceCount + 1)`. Word c is the offset o of entry c. A stack's entry holds the layer count L, 1 when the substrate is the medium after the surface (else 0), the L thicknesses in nanometers, and the L layer indices at each spectral sample, evaluated on the CPU from `core/coatings.js`. A table's entry holds at o + w the offset of a one layer stack entry for spectral sample w (`tableLayer`), each with its index in all of its waveCount index words.
  - `COATING_MAX_LAYERS` in `trace.wgsl` equals `MAX_COATING_LAYERS`.
  - The `LensInfo` uniform is 96 bytes (table below). `sensorReflectanceAt` evaluates `sensorReflectance` of `trace.js` from it.
  - An encounter whose index equals the surface count is the sensor plane, as `encounterSurface` in `trace.js`.
- `ghost_grid.wgsl`: traces the ghost grids in a compute shader, one invocation per (emitter, ghost, grid vertex).
  - It places a grid of the chunk's grid size (`ChunkParams`: `ghosts.gridSize`, or `ghosts.culledGridSize` for the coarse range of culled meshes) over the entrance pupil, traces each vertex at each wavelength along the ghost path, and writes sensor position, stop UV, throughput per wavelength, and an alive flag.
  - Stop UV is stored as two float16 values rounded toward zero with integer operations (`halfBits`), and `ghost_quads.wgsl` decodes them with integer operations (`unpackStopUV`).
  - With `GridParams.markedJacobian` 1, `buildJacobian` traces only the vertices `markJacobian` (`ghost_quads.wgsl`) marks, the corners of cells that pass the tests of `cellLive` before the source Jacobian, and writes 0 at the others. The engine sets it.
  - A mesh with bit `MESH_SKIP` of `Mesh.wave` set is left out: `buildGrid` and `vertexDensity` write nothing for it, `markJacobian` marks none of its vertices, and `cullCells` lists none of its cells.
  - The engine sets the bit on a mesh whose inputs to these passes all equal those of a mesh that listed no cell in the last frame read back on the same engine: the lens, media, encounter, wavelength, lens info, path, and grid parameter tables, the chunk's grid size, the mesh record's path, wave, footprint, and grid words, and its emitter's record and footprint kernel record (`DeadMeshes` in `engine/lensed-gpu/src/trace.rs`). `listLiveMeshes` (`ghost_quads.wgsl`) writes, after each cull, which meshes listed a cell.
- `ghost_quads.wgsl`: draws the ghost meshes.
  - It builds two triangles per grid cell and discards cells with any dead vertex.
  - Intensity is emitter radiance times throughput times the ratio of pupil cell area to sensor cell area (Hullin 2011 section 5), masked by the iris texture sampled at the interpolated stop UV, converted to RGB with the CMF weights.
  - It blends additively into an `rgba32float` target when the device has `float32-blendable`, otherwise into `rgba16float` with a fixed pre-scale that the composite removes.
- `sensor.wgsl`: draws halation splats (one quad per emitter spanning the splat support, evaluating `splatDensity` of `core/sensorstage.js`) and bloom (a compute pass that lists the tiles of the primary layer with excess into an indirect draw, and one quad per tile for the core and for the tail), and adds a sensor stage layer to the primary layer.
- `response.wgsl`: computes the sensor response in three compute passes, as `sensorResponse`: `csSum` (plate, primary, bilinear ghost, and pattern layers into the source), `csMosaic` (low pass filter, photosites with and without noise, clip), and `csFinal` (demosaic, desaturation, grain, shoulder, and the four output layers). `fsDisplay` draws the image to a canvas.
- `psf.wgsl`: applies the lens blur in a full screen fragment pass that sums, per output pixel and tap, the source pixel times the tap weight sampled from the atlas 3D texture with linear filtering across the field and the tap index at a texel center, as `applyPsf`. Alpha is 0.
- `contamination.wgsl`: `fsIrisScreen` multiplies the iris mask by the lens contamination transmission (blend dst * src), `vsHalo` and `fsHalo` draw the dust diffraction kernel per emitter, and `vsScatter` and `fsScatter` draw the Gaussian smudge and haze scatter and the scratch streaks, summed over the wavelengths with their CIE weights. Each implements a function of `core/contamination.js`.
- `sensordust.wgsl`: draws one multiplied quad per sensor dust particle (`fsBlob`) and the texture shadow (`fsTexture`), and multiplies a layer by the gain map (`fsApply`) or writes the map (`fsMap`). Each implements a function of the CPU reference in `engine/lensed-pack/src/stages/sensor_dust.rs`.
- `plate.wgsl`: draws the plate as is, into its own layer, or warped through the chromatic distort maps (`render.primarySource` `relensed`).
- `resample.wgsl`: upsamples a layer drawn at a reduced size to its output size with the filter of `render.outputFilter`, as `resample` of `core/resample.js` (`render`, `flareOutput`). The tap offsets are integer ratios, and each piece of the cubic is evaluated in the distance to its outer knot.
- `iris.wgsl`: renders the iris mask texture from `rig.iris`: a regular polygon with `blades` sides and `rotation`, `roundness` blending toward a circle, scaled by `fNumber` relative to the stop semi diameter.
- `playback.wgsl`: copies a layer into a playback cache texture or back, scaled and clamped, for `renderer.capture` and `renderer.present` (Sequence playback).
- `composite.wgsl`: sums the plate, primary, ghost, and pattern layers with their view gains (the pattern layer with the ghost layer's) and writes the display transform. Two passes add and then remove the plate layer from the primary layer around the sensor stage.
- `starburst.wgsl`, `glare.wgsl`, `edgescatter.wgsl`, `stmap.wgsl`, and `export.wgsl` are described under `starburst`, `glare`, Edge finish and edgeScatter, STMaps, and Exports.

`Surface` words (4 bytes each):

| Word | Holds |
|---|---|
| 0 | kind: 0 sphere, 1 flat, 2 stop, 3 asphere, 4 cylinder, 5 biconic, 6 wall |
| 1 | radius (`radiusX` of a biconic) |
| 2 | vertexZ |
| 3 | thickness |
| 4 | semiDiameter |
| 5 | coating kind: 0 none, 1 quarter wave, 2 stack, 3 table |
| 6 | coating n |
| 7 | coating lambda |
| 8 | conic (`conicX` of a biconic) |
| 9, 10 | cos(axis), sin(axis) |
| 11 | asphere rhoScale, 1 / semiDiameter^2 |
| 12 to 21 | `terms0`, `terms1`, `terms2`: the normalized asphere terms B4 to B22, rounded to float32 from float64; `radiusY` and `conicY` of a biconic in words 12 and 13; the wall surface fields of a wall in words 12 to 15 |
| 22 | the stack's or table's entry in the coatings table; a wall's seed |
| 23 | zero; a wall's cell count N |
| 24 to 33 | `odd0`, `odd1`, `odd2`: the normalized odd asphere terms C3 to C21, rounded to float32 from float64 |
| 34 | `a2`: the normalized asphere term B2, rounded to float32 from float64 |
| 35 | zero |

`LensInfo` words:

| Word | Holds |
|---|---|
| 0 | surface count |
| 1 | stop index |
| 2 | wavelength count |
| 3 | iris blade count |
| 4 | sensor z |
| 5 | stop semi diameter |
| 6 | sensor reflectance |
| 7 | iris face reflectance, 0 without a face |
| 8 to 10 | IR cut filter: maximum reflectance (0 when off), edge, width |
| 11 | wall count of `lens.walls` |
| 12 to 15 | active area: half width, half height, center x and y; half width 0 for no edge |
| 16 to 19 | iris front face: barrel radius over the stop semi diameter, iris rotation, roundness, scale |
| 20, 21 | hood opening z and radius; radius 0 for no hood |
| 22, 23 | unused |

## host/web/

- `app.js`: wires the panes together and owns the current rig and emitters, the open scene file, and its unsaved changes (`docs/SCENE.md`, Scene files).
  - A session without a host link or a startup scene starts from the default rig with its own section switches and the first look's rows on (`firstLook` of `switches.js`, `FIRST_LOOK` of `core/switches.js`), and from `defaultScene()`. New gives the same rig and sources.
  - A lens from the library (the lens picker, the quick panel's previous and next lens buttons, and Use this lens of the live view), Open Lens, a lens preset, and a prescription keep every section switch of the current rig.
  - Open or a drop of a rig file without `meta.writtenBy` (a lens file) replaces the rig and keeps the current section switches. A rig with `meta.writtenBy`, a scene file, and a host link open as written.
- `switches.js`: lists the section switches of a rig (`SECTION_SWITCHES`) and sets them: `switchesOff(doc)`, `keepSwitches(doc, from)`, `firstLook(doc)`, and `rowSwitch(keys, {read, edit})`, the switch of a rig panel section header and a Mix row over rows of `core/switches.js`.
- `io/scenefile.js`: builds a scene file's file table, finds an opened scene's footage from the scene file's folder and then by absolute path, holds back the inputs whose files are missing, and makes and puts in lens presets (`docs/SCENE.md`, Scene files and Lens presets).
- `ui/status.js`: decides which message the status bar shows (Status line, below).
- `ui/frameProgress.js`: holds the viewport's frame progress and shows it in the frame text and the progress bar (Frame progress, below).
- `gpu/wasmEngine.js`: `createEngine(device, {context})` returns the engine of `docs/ENGINE.md` over the engine module of `engine/` (`docs/ENGINE.md`, Engine in the page): `setScene({rig, emitters, plate, frame})`, `render({exposure, layerGains, isolate})`, `readback(opts)`, `renderLayers(request)`, and `dispose()`, plus the browser host extensions listed there.
  - `gpu/wasmPackWorker.js` packs each scene in a Worker, and `gpu/wasmProbeWorker.js` traces field probes and builds stage tables in a pool of Workers.
- `gpu/artifacts/registry.js`: lists the stages in the order they are drawn (`STAGE_ORDER`: plate, lens blur, primary, ghosts, starburst, glare, lens contamination, edge scatter, sensor dust, sensor stage, sensor response) and each stage's layers (name, resolution, EXR role, request flag, playback cache stage, layer panel row), which `panes/layers.js`, `export/jobs.js`, `export/sequence.js`, `export/renderPanel.js`, `play/keys.js`, and `play/controller.js` read.
- `wasmLoader.js`: `loadWasm()` fetches and instantiates the module of `wasm/` once, installs it in `core/wasm.js`, and resolves to its exports.
- `wasm/`: holds the built WebAssembly module (WebAssembly module, below).
- `gpu/constants.js`: holds the tuned constants of the GPU host (Worker counts, the EXR bracket settings, the STMap workgroup size), one per line with a comment.
- `gpu/renderer.js`: `requestRendererDevice()` resolves to the device a renderer takes, and `createRenderer(device, context)` wraps `createEngine` of `gpu/wasmEngine.js` and returns `{setRig(rig), setEmitters(list), setPlate(image), setViewGains(patch), setDraft(settings), render(), readback(opts), settled(), destroy()}`.
  - `setDraft` sets draft quality or, with null, full quality (Draft quality).
  - `capture(slots, stages, frame)`, `present(slots, frame)`, `setCullHeadroom(stops)`, and `layerSizes(settings)` (the layer sizes the rig is drawn at with draft settings) serve the playback cache (Sequence playback).
  - `settled()` resolves when the scene is packed with every field probe and stage table it needs, and `applied()` when the engine holds every scene change made so far. `destroy()` stops the engine's Workers.
  - `setPlate` takes the linear plate `{width, height, data}` or null. `onChange`, when set, is called when asynchronous plate work (the relensing maps) finishes.
  - `setViewGains({primary, ghost, plate: {on, gain}})` sets the view multipliers the composite applies on top of `render.exposure` (`panes/layers.js`). Fields left out keep their value. The plate's gain never carries `render.exposure`.
  - `readback(opts)` returns `{width, height, data: Float32Array}` RGB linear: the plate, primary, ghost, and pattern layers summed at their current view gains, with `opts.exposure` in stops (default 0) applied to the primary, ghost, and pattern layers.
  - The beauty layer of `renderLayers` sums the primary, ghost, and pattern layers at full gain and leaves the plate out, whatever view gains are set.
  - The renderer owns `context.configure` and reconfigures when `setRig` changes the sensor size. The host sizes the canvas to `sensor.cols` by `sensor.rows` and passes the context unconfigured.
- `panes/lensView.js`: draws the lens in a 2D cross section on a canvas (z horizontal, y vertical) from `core/`.
- `panes/lensFan.js`: traces the lens view's ray fans, the direct path fan and a ghost path's fan, from a point at the focus distance.
  - It draws surfaces to their semi diameters from their sag at x = 0, the stop, the sensor, and ray fans for the direct path and the hovered or selected ghost.
  - A cylinder with its axis along y is a flat line, and one with its axis along x an arc. Both are labeled `cylinder`. A biconic is labeled `biconic`.
  - The readout shows `efl x` and the squeeze `efl / eflX` when they differ.
- `panes/viewport.js`: holds the WebGPU canvas with exposure control, the highlight rolloff toggle, the layer stack panel (`panes/layers.js`), and the Draft panel (Draft quality).
  - The rolloff toggle is a view setting saved to `localStorage` under `lensed.display`: `rolloff` by default, `clip` for a clip of each channel (Highlight rolloff).
  - The frame text reads frame time, emitter count, the quality, and `probing` while a ghost is placed from a probe that has not arrived, or the work in progress (Frame progress).
  - It passes the loaded plate to the renderer through `plateImage` of `gpu/plate.js`. Browser plates carry linear data. EXR plates are rebuilt from 8 bit sidecar previews at exposures 0, -4, -8, -12, and -16 stops, each pixel taken from the brightest preview in which it is below 0.9, which keeps values within about 3 percent up to 2^16 times 0.9.
- `panes/focusPick.js`: arms the focus picker from the buttons beside the focus distance fields and sets the focus from a click in the viewport (`docs/schema/depthoffield.md`, Focus picker).
  - `app.focusPicker` holds it; `button()` makes a button, and the viewport calls `pick(point, keep)` and `hover(point)` while it is `armed`.
  - `depthSourceOf` chooses the depth source, which `panes/sourcesDepth.js` publishes as `app.depthSource()`.
- `panes/transport.js`: draws the viewport's transport bar for a frame sequence, with the Playback panel. `play/` holds the playback controller, source cache, render cache, cache keys, and scheduling (Sequence playback).
- `panes/layers.js`: holds the state of the quick panel's Mix rows.
  - Rows: the plate, the lens blur, the depth of field, the primary layer, the ghosts (one row for every reflection ghost), the barrel, the starburst, the glare, the contamination, the edge scatter, the sensor dust, the bloom, the halation, the noise, the grain, and the sensor response.
  - An effect row's switch is its rig section switch (`ROW_SWITCHES` and `rowOn` of `core/switches.js`), set with `switchRow` through `app.edit`; the plate row's switch is view state.
  - Each row has a solo (any number of rows may be soloed at once) and a view gain in stops, in `localStorage` and in a scene's `view.layers`, never in the rig.
  - `applyToRig(rig)` returns a disposable clone with the solo and the gains folded in: a row hidden by a solo has its switches off, gains go to the artifacts' own `gain` and `rig.ghosts.overrides`.
  - `renderRig(rig)` and `renderDoc(doc)` fold only the gains, for Render to file (`export/jobs.js` `mixRig` and `mixDoc`).
  - The plate has no rig field. Its on, off, and gain go through the renderer's `setViewGains`.
  - Number keys 1 to 9 switch the first nine rows when the viewport or the quick panel has focus.
  - The sensor dust row, soloed alone, sets `sensor.dust.display` to `map`.
- `panes/rigPanel.js`: edits every rig field.
  - Surfaces are a table, with a coating selector per surface (none, quarter wave, a preset, or measured) and a coat air to glass action that gives every surface between air and glass, the stop excluded, the chosen coating. Choosing measured, or the import button of the surface detail, reads a reflectance CSV file into a `table` coating; the surface detail shows a preset's notes and layers and a table's point count and wavelength range.
  - The ghost list has enable, gain, and tint, in collapsed groups from `ghostGroups` in `core/ghosts.js` (one per front surface i of `"i-j"` and `"i-jxn"`, and one for sensor ghosts), each with a checkbox for every ghost in it. A ghost picked in the lens view opens its group.
  - A Sensor artifacts group holds `sensor.reflectance`, `sensor.irCut`, `sensor.bloom`, and `sensor.halation`.
- `panes/sourcesPane.js`: holds the left column's panel, with the Quick tab (the quick panel, `panes/quickbar.js`) and the Sources tab (the sources sections) over the full height of the panel (`ui/tabs.js`, the selected tab saved per viewer), the emission, and the source map (the plate with extracted emitters overlaid).
  - While the left column is collapsed the quick panel floats over the viewport with its own header; a jump to a section of the Sources tab selects that tab and expands the column.
  - `panes/sourcesInput.js` builds the Input section and opens plates, videos, and USD stages.
    - A plate, video, or stage that cannot be read leaves the open input as it was: its sources, its settings, and the path field. A stage is read in full, its inventory and the emitters of the frame it opens on, before it replaces the open one.
  - `panes/sourcesDetection.js` builds the Detection and Frame sections and extracts the sources of a plate.
  - `panes/sourcesSequence.js` builds the Sequence and tracking section, runs the Track button, and publishes `app.frameProvider`.
  - `panes/sourcesManual.js` builds the Manual source section, which edits the first entry of the scene's `emitters.manual`, emits every entry that is on, and publishes `app.sources`.
  - `panes/sourcesFlicker.js` builds the Flicker section, the fields of `rig.flicker`.
  - `panes/sourcesDepth.js` builds the Depth layers section, fills the FG layer from a plate with a depth channel (`docs/schema/depthoffield.md`, Plate with depth), and publishes `app.depthSource`.
  - `panes/sourcesHostBlock.js` builds the host block of a host window.
- Files come in by drag and drop or a file picker. PNG, JPG, and HDR decode in the browser. EXR, TIFF, DPX, WebP, BMP, Targa, GIF, USD, and video go through the sidecar.
  - A dropped or picked file is uploaded to the sidecar's plates folder (`/api/upload`). A path can be typed. Browse opens a file dialog on the server machine (`/api/browse`).
  - The sources pane's Input section has one `source` row for the path of an image, an image sequence, or a video. A path with a video extension (mp4, mov, mxf, mkv, webm) opens as a sequence of the file's frames and shows the video row. Any other path opens as a plate or sequence.
  - Several numbered browser images dropped together, or an EXR whose name carries a frame number, open as a frame sequence with frame controls in the sources pane (`docs/TRACKING.md`).

### Status line

`app.status(message, isError, step)` shows a message in the status bar.

| Message | Replaces |
|---|---|
| without a step, from a command such as opening a file | whatever is shown |
| with a step (`extract`, `plate`, `depth`, `focus`), from an automatic step of a load or an edit | a message, or an error of the same step |
| an error | whatever is shown |

- `extract`: the extraction of a plate, of a sequence frame, and of a host window's scene (`panes/sourcesDetection.js`, `panes/sourcesSequence.js`, `panes/sourcesHostBlock.js`).
- `plate` and `depth`: the viewport's reads of the primary layer's plate and of the depth layers (`panes/viewport.js`), and the fill of the FG layer from a plate (`panes/sourcesDepth.js`).
- `focus`: the focus picker (`panes/focusPick.js`).

### Frame progress

`createFrameProgress()` of `ui/frameProgress.js` holds the state of the viewport's frames, and `mountFrameProgress(label, bar, model)` shows it in the frame text and the bar along the top edge of the image.

- Each frame is a ticket: `request()` opens it, `report(ticket, report)` records the engine's report (`docs/ENGINE.md`, Progress), and `painted`, `failed`, `canceled`, or `dropped` closes it.
- `edit()` counts an input change: the rig, the emitters, the plate, the depth layers, the layer panel, the Draft panel, and the view transform.
- `loading(name)` and `loaded(name)` bracket the reads of the plate and the depth layers outside a frame.
- `setFill({ready, total})` gives the frames of the playback range the cache holds while the background fill runs.
- Work shows once it has run for `SHOW_DELAY_MS` (250 ms); until then the frame text keeps the last frame's text.

| State | Frame text | Bar |
|---|---|---|
| A frame done | its time, emitter count, and quality | hidden |
| Loading outside a frame | `loading plate`, `loading depth layers` | indeterminate |
| A frame in a phase without parts | `loading frame`, `loading depth layers`, `packing`, `uploading`, `finishing`, or `rendering` and the stage | indeterminate |
| A frame in a stage with parts | `rendering`, the stage, the step, and the percent of parts done | the fraction of parts done |
| A failed frame, until a frame is painted | `failed`; the message in the tooltip and the status bar | hidden |
| A canceled frame, until a frame is painted | `canceled` | hidden |
| The background fill of a sequence, until it holds every frame the cache budget allows | the last frame's text and `<ready>/<total> cached` | the fraction of the range cached, in the scrub bar's cached color |

| Image shown | Frame text | Tooltip |
|---|---|---|
| The final frame of the current settings | as above | says final |
| A draft that a full quality frame follows (the interactive mode of the normal quality) | dimmed; `draft` before the work in progress | says draft |
| A frame requested before the last edit | dimmed; `stale` before the work in progress, and before the frame text once no frame is on its way | says stale |

- The dimming and the bar carry nothing the text does not name.
- The bar has the progressbar role, with the frame text as its value text.
- A native frame's report comes from the frame server (`docs/APP.md`, Frame progress). A browser engine frame reports `packing` while the rig or emitters are set and `rendering` until the GPU is done, with no fraction. A sequence frame reports `loading frame` while its sources are read and `rendering` while its stages are captured.

## serve.py and host/py/

`serve.py` serves static files with caching disabled and exposes a JSON API on the same port. The desktop app answers the same API from its own server and starts `serve.py` for the routes that need a Python library (`docs/APP.md`, Routes). The page sends every request through `host/web/io/transport.js`. Package `host/py/lensed_host/`:

- `exr.py`: reads and writes EXR files with OpenImageIO: `info(path)` (parts, channels, layers, resolution, camera metadata), `read_channels(path, names)`, `write(path, channels: dict[str, ndarray], metadata)`, `layers(names)`. Channel names of the form `layer.R` are written into one part, which Nuke reads as layers.
- `usd.py`: reads USD stages with usd-core: `lights_and_camera(path, camera_prim=None)` returns light positions, colors, intensities, and the camera's world matrix, focal length, and aperture, and with `occlusion` the share of each light the camera sees past the stage's meshes. A stage file stays open between reads while its layer files are unchanged.
- `sources.py`: extracts emitters with numpy, matching `core/sources.js`: `emitters_from_positions(...)` and `emitters_from_luminance(...)`. `working_space(rig)` reads `render.colorspace`, and `to_working` and `luminance(rgb, working)` convert and threshold in it.
- `depth.py`: reads the depth under a plate point from depth layers, a plate's depth channel, or a position pass, as `sample_depth` of `engine/lensed-pack/src/plate.rs`.
- `channels.py`: guesses the position and color channels of an EXR from engine presets (V-Ray samplerInfo, Karma P and Cd, Arnold P, generic).

API:

| Route | Does |
|---|---|
| `GET /api/health` | Returns the Python and library versions, the `channelPresets`, and the `colorspaces`. |
| `GET /api/lenses` | Lists the files under `lenses/`, each with `name`, `path`, `kind`, `title`, `meta`, and `hash`, then the lenses of the installed lens packs and the user lens folder with `ref`, `root`, `rootPath`, and `pack` (`docs/PACKS.md`). |
| `GET /api/lenses/file?ref=` | Returns the lens file a lens reference names, read only from inside a lens folder. |
| `GET /api/packs` | Returns `{packs, roots, user}`: every installed lens pack, the lens folders searched, and the user folder. |
| `GET /api/packs/readme?id=&root=` | Returns `{id, name, version, file, text}`: the readme of an installed lens pack, of the copy in the folder `root` or the copy in use. |
| `POST /api/packs/install` | Installs the pack zip of the body into the user lens folder through `lensed pack install` and returns `{ok, id, name, version, lenses, dir, replaced, summary}`. |
| `POST /api/packs/remove {id}` | Removes a lens pack from the user lens folder through `lensed pack remove`. |
| `GET /api/lenses/thumb?hash=&v=` | Returns the library gallery's preview of a lens file. |
| `POST /api/lenses/thumb {hash, v, webp}` | Stores a preview, at most 1 MiB (`THUMB_MAX_BYTES`). |
| `GET /api/exr/info?path=&frame=` | Returns the parts, channels, resolution, metadata, and camera of an EXR. |
| `POST /api/exr/preview {path, frame, channels}` | Returns a PNG for display. |
| `POST /api/exr/emitters {path, frame, rig, channels, preset, cameraToWorld, colorspace}` | Returns emitters. `colorspace` is `rec709` (default), `acescg`, or `aces2065-1`. The response reports the colorspace used and any hint read from the file. |
| `POST /api/depth/sample {kind, u, v, frame, ...}` | Returns the depth under a plate point for the focus picker (`lensed_host/depth.py`, `docs/schema/depthoffield.md`, Focus picker). |
| `POST /api/depth/reading {depth, frame}` | Returns each depth layer's header attributes, depth channel, and value statistics for the Depth from readout (`lensed_host/depth.py`, `docs/SCENE.md`, Depth from). |
| `POST /api/usd/emitters {path, rig, cameraPrim, occlusion, occlusionIgnore}` | Returns emitters from the stage lights, with distances in the stage's authored `metersPerUnit` when it has one, and the lights the stage's meshes hide left out with `occlusion`. |
| `POST /api/usd/camera {path, cameraPrim}` | Returns the stage camera. |
| `POST /api/usd/inventory {path, sceneUnitToMm}` | Returns every camera and light of the stage. |
| `GET /api/sequence?path=` | Lists the frame sequence of a frame file (`name.1001.exr`, `name_1001.exr`) or a pattern (`name.%04d.exr`, `name.####.exr`): `{pattern, frames, first, last, missing, frame, padding}`. |
| `POST /api/files/exist {paths}` | Returns `{exists}`, one boolean per path: a file, or a frame pattern of which a frame exists (`docs/SCENE.md`, Scene files). |
| `POST /api/upload` | Streams a raw EXR, TIFF, DPX, WebP, BMP, Targa, GIF, USD, or video body to `<project>/plates/` and returns the stored path. |
| `POST /api/browse {kind}` | Opens a native file dialog on the server machine and returns the chosen path. |
| `POST /api/reveal {path}` | Opens a folder, or the folder of a file, in Explorer on the server machine (Windows only). |
| `GET /api/startup` | Returns the scene document `<project>/startup.lensedscene.json` (`docs/SCENE.md`, Startup scene), or 404 without the file. |
| `GET /api/link/read?path=`, `GET /api/link/view?path=`, `POST /api/link/write {path, scene}` | Read a host link file, its viewer transform, and write the scene back to the link's return file (`docs/SCENE.md`). |
| `GET /api/video/info?path=`, `GET /api/video/frame?path=&frame=&inputSpace=&maxSize=` | Probe a video, and return one of its frames as float32 RGB pixels (`docs/INPUTS.md`, Video). |
| `POST /api/video/import`, `GET /api/video/progress?job=` | Import a video to an EXR sequence under `<project>/plates/`, and poll the import job. |
| `POST /api/video/release {path}` | Closes the sidecar's open reader of a video file and drops its cached frames. |
| `POST /api/exr/write?path=` | Writes an EXR from a raw `Float32Array` body with `X-Width`, `X-Height`, and `X-Channels` headers. |

- `/api/lenses`: `kind` is `rig`, `pbrt`, or `other`, `title` is the rig's `name`, and `hash` is the first 16 hex digits of the SHA-1 of the file. `?thumbs=<v>` adds `thumb`, whether a preview is stored.
- `/api/lenses` leaves out a lens of `p2p/` or `anamorphic-patents/` when a file of the same name is in `patents/anamorphic/` or `patents/photo/` (`COLLECTION_FOLDERS` and `PUBLIC_PATENT_FOLDERS` in `serve.py`).
- `/api/lenses` leaves out a lens of a linked folder or of `p2p/` or `anamorphic-patents/` when a lens elsewhere has the same `meta.source` and `name`.
- A pbrt file has no `meta`. The server builds one from its header comments with `category` `reference` and `stub: true`.
- `/api/upload`: the file is named by the percent encoded `X-File-Name` header and is at most 4 GiB (`UPLOAD_MAX_BYTES`).
- `/api/upload`: a video that replaces a stored file the sidecar holds open is stored after the sidecar closes it (`video.replace_file`), and the next read opens the new file.
- `/api/browse`: `kind` is `exr`, `usd`, `video`, `source` (plate images and videos together), or `folder`, which opens a folder dialog.
- `/api/startup`: the app opens the scene over its defaults when it starts without a host link.
- `/api/exr/write`: an optional `X-Metadata` header holds a percent encoded JSON object of string or number header attributes.
- `/api/sequence` lists a frame file alone (`count` 1, `pattern` the file itself) when its size or channels differ from both its nearest listed frames (`sequence.apart_from_neighbors`); a frame that matches one of them keeps the sequence.
- With `frame`, the EXR routes read that frame of a pattern.
- `preset` is a channel guessing preset listed by `/api/health` as `channelPresets`.
- The project folder is `project/` beside `serve.py`, or the folder given with `--project`.
- A relative output path (`/api/exr/write`, a PNG preview, `/api/reveal`, a link file) resolves against the repository root, or the folder given with `--output-root`.
- The server listens with the largest backlog the system allows (`socket.SOMAXCONN`).
- `/api/browse` and `/api/reveal` work when the browser and the server run on the same machine.
- Paths are cleaned of surrounding quotes and a `file://` prefix. A relative input path resolves against the repository root, then the plates folder. One found in neither is a 404 that names both.
- Every request, static or API, must carry a `Host` of `127.0.0.1` or `localhost`; another is a 403.
- A static path through a folder or file whose name starts with a dot is a 404, except `lenses/.thumbs` (`STATIC_DOT_FOLDERS` in `serve.py`).

Gallery previews:

- A preview is stored at `lenses/.thumbs/<v>/<hash>.webp`, or at `<project>/lens-thumbs/<v>/<hash>.webp` for a lens in a linked folder (`_thumb_path` in `serve.py`).
- The folder is decided by the lens file that has the preview's hash. A preview stored for a hash no lens file under `lenses/` has goes to `<project>/lens-thumbs`.
- The packaged app stores every new preview in `<project>/lens-thumbs` and reads one from there when `lenses/.thumbs` lacks it (`docs/APP.md`, User folders).
- The library's Gallery button shows the entries as cards with these previews (`host/web/panes/lensPreview.js`).
- A preview is the file's lens, iris, and sensor width and z on the default rig, 384 by 256 pixels, with one source of radiance 20000 and radius 0.1 degrees whose image lands 80% across and 20% down the frame (`imageDirection`).
- It is the beauty frame drawn by the browser engine on a renderer of its own, 3 stops over `render.exposure`, mapped by 1 - exp(-x) and the sRGB curve, WebP at quality 0.85 (about 10 KB).
- A missing preview (a new or edited lens, or a new `PREVIEW_VERSION`) is rendered in the background while the gallery is open, the cards in view first, and stored.
- `node tools/thumbs.mjs [--port N]` renders and stores every missing preview in the headless browser of `tools/parity.mjs`.
- `python serve.py --write-lens-index <v>` writes `lenses/.thumbs/index.json`: the listing of `/api/lenses?thumbs=<v>` without the lenses of linked folders, with `thumbs`, the preview version of its flags.
- A page served without `serve.py` reads that listing in place of `/api/lenses` and the stored previews as files (`sidecar.staticLibrary` in `host/web/io/sidecar.js`), and stores no preview.
- `?library=<text>` in the app's address opens the library with the text in its filter box and the other filters cleared; `&view=gallery` or `&view=list` sets the view. The saved filters and view are unchanged.
- Clicking a card opens a live view of the lens (`host/web/panes/lensLive.js`): 960 by 640 pixels on the same device, the source dragged anywhere on the frame at the draft quality while it moves, an exposure slider for the view, and Use this lens, which loads it as the list does.

## WebAssembly module

`engine/lensed-wasm` exports calls of `lensed-core` and `lensed-pack` through wasm-bindgen. `tools/wasm.mjs build` compiles it and writes `host/web/wasm/`.

| File of `host/web/wasm/` | Holds |
|---|---|
| `lensed_wasm_bg.wasm` | The module. |
| `lensed_wasm.js` | The JavaScript glue of wasm-bindgen: `initSync`, the asynchronous default export, and one function per call. |
| `build.json` | A hash of the Rust sources, a hash of each built file, the module's size, and the versions of rustc and wasm-bindgen that built it. |

| Call | Returns |
|---|---|
| `lensed_version()` | The module's name and version and the packed scene version of its packer. |
| `normalize_rig(rigJson)` | The normalized rig as JSON text (`normalizeRig` in `core/rig.js`). |
| `paraxial(rigJson, lambdaNm)` | The paraxial values of the rig's lens as JSON text, with the keys of `paraxialTrace` in `core/sensor.js`. |
| `focal_length(rigJson, lambdaNm)` | The effective focal length of the rig's lens in millimeters. |
| `take_panic()` | The location and message of the last panic, once, or undefined. |
| `raise_panic(message)` | Nothing: it panics with the message, for the test of the panic hook. |
| `new LensHandle(json)` | A lens kept in the module, from `{lens, sensorPlane, irisFace, hoodAperture}` as JSON text. |
| `LensHandle.paraxial(lambdaNm)` | 14 numbers in the order of the keys of `paraxialTrace`. |
| `LensHandle.hood_aperture(sensorWidth, sensorHeight, hoodJson, fNumber)` | The z, radius, entrance pupil z, and entrance pupil radius of a hood's opening (`hoodAperture` in `core/rig.js`). |
| `LensHandle.hood_pass_fraction(dx, dy, dz)` | The share of an emitter's light the hood lets through (`hoodPassFraction` in `core/rig.js`). |
| `LensHandle.focus_z(distanceMm, lambdaNm)` | The sensor z of the paraxial image of an axial object (`focusZ` in `core/sensor.js`). |
| `LensHandle.best_focus_z(distanceMm, lambdaNm)` | The sensor z of least RMS spot radius of an axial object with the stop wide open (`bestFocusZ` in `core/sensor.js`). |
| `LensHandle.squeeze()` | The anamorphic squeeze (`lensSqueeze`). |
| `LensHandle.nominal_squeeze()` | `lens.squeeze`, else the squeeze of the prescription without focus travel (`nominalSqueeze`). |
| `LensHandle.camera_sensor_width(apertureMm, focalMm, physical)` | The sensor width of `cameraSensorWidth`. |
| `LensHandle.set_path(path)`, `set_sequence(sequence)`, `set_media(media)` | Nothing: they set the path or the sequence `trace_one` follows, and the media `trace_one`, `trace_forward`, and `trace_backward` use. |
| `LensHandle.trace_one(ox, oy, oz, dx, dy, dz, lambdaNm, flags, tiltAxial, tiltAround)` | Nothing: it writes the 13 numbers of one ray to the scratch block (`traceRay` in `core/trace.js`). |
| `LensHandle.trace_forward(px, py, pz, dx, dy, dz, from, to)`, `trace_backward(..., hi, lo)` | Whether the ray got through a run of surfaces with no clipping; its point and direction go to the scratch block (`traceForward` and `traceBackward` in `core/stmap.js`). |
| `new SurfaceHandle(json)`, `new CoatingHandle(json)` | A surface and a coating kept in the module, with the per surface and coating calls of `core/trace.js` as methods. |
| `scratch_ptr()`, `scratch_len()`, `wasm_memory()` | The address and length of the scratch block and the module's memory, which `scratch()` of `core/wasm.js` reads as a `Float64Array`. |
| `LensHandle.media(lambdaNm)` | The index of each medium (`mediumIndices` in `core/trace.js`). |
| `LensHandle.sequence(path)` | The encounters of a path, three integers each: surface index, 1 for a reflection plus 2 for an arrival toward +z, groove order. |
| `LensHandle.trace_rays(rays, path, sequence, media, flags, tiltAxial, tiltAround)` | 13 numbers per ray for 7 numbers per ray (`traceRays` in `core/handles.js`). |

- A document crosses the boundary as JSON text, and an error of the core is thrown as an `Error` with the core's message.
- These modules of `core/` export their functions as calls of the module: `color.js`, `glass.js`, `spectra.js`, `coatings.js`, `iris.js`, `energy.js`, `migrate.js`, `rig.js`, `scene.js`, `sensor.js`, `prescription.js`, `barrels.js`, `contaminationpresets.js`, `usdcamera.js`, `animation.js`, `trace.js`, `ghosts.js`, `wallsurface.js`, `sources.js`, `edgescatter.js`. Each calls `wasm()` inside its functions, and writes its exported constants out in JavaScript.
- A working space crosses as its index in `COLORSPACES` of `core/rig.js`.
- `luminance` and `spectrumToRGB` of `core/color.js` sum their products in JavaScript over the weights the module returns.
- A glass crosses as a kind and up to six numbers (air, Sellmeier coefficients, an index, or an index and an Abbe number); `core/glass.js` reads a catalog name into its coefficients from `CATALOG` first.
- `emitterLayerScale` of `core/spectra.js` takes the luminance from `luminance` of `core/color.js`.
- A layer material crosses as its place in `MATERIALS`. `COATING_PRESETS` of `core/coatings.js` holds each preset's text in JavaScript and reads its `layers` from the module on first use. `ERA_PRESET` and `presetFor` have no Rust counterpart and stay in JavaScript.
- An iris crosses as its blade count, rotation, and roundness.
- A rig document crosses as JSON text, so a member that is undefined is left out and a number that is not finite is not carried. `validateRig` and `validateScene` still report a member that holds undefined as an unknown field when the schema does not name it. `normalizeRig` of `core/rig.js` attaches `lens.sensorPlane`, `lens.hoodAperture`, `lens.irisFace`, and `lens.wallsFromBarrel` from what the module returns beside the normalized document.
- `hoodAperture` and `hoodPassFraction` of `core/rig.js` call the `LensHandle` of the lens. `ghostId`, `defaultPlate`, `barrelGain`, `activeArea`, `hoodScaledEmitters`, `wallsAreBarrels`, and `withWrittenBy` read or combine their JavaScript arguments in JavaScript.
- `attachLensParts(rig, parts)` of `core/rig.js` attaches the parts, and `normalizeScene` of `core/scene.js` uses it for an inline rig.
- `paraxialTrace`, `focusZ`, `bestFocusZ`, `lensSqueeze`, and `cameraSensorWidth` of `core/sensor.js` call the `LensHandle` of the lens. A surface crosses to `curvature` and `paraxialSegment` as its kind, radius, radiusX, radiusY, axis, a2, and thickness.
- `decodeZemaxBytes`, `surfacesFromAnamorphicTable`, `layoutSurfaces`, and `stopIndex` of `core/prescription.js` have no call in the module and compute in JavaScript.
- `traceRay` of `core/trace.js` calls `trace_one` of the lens's handle and sends a path, a sequence, or the media only when they are not the ones the handle holds. A call that returns several numbers writes them to the scratch block. A surface and a coating are kept as handles, one per object. `encounterSurface` and `arrivesFromOuter` read their JavaScript arguments in JavaScript.
- `traceForward` and `traceBackward` of `core/stmap.js` each call the module once per run of surfaces.
- `enumerateGhosts`, `ghostPath`, and `ghostIrisBlur` of `core/ghosts.js` call the `LensHandle` of the lens. Its id helpers, `remapGhostOverrides`, and `ghostGroups` compute in JavaScript, and so do `cullFade` and `lodGridSize`, which the renderer calls per emitter and ghost pair; `tests/shims.test.js` compares those two with the Rust core.
- `core/sources.js` sends a plate or a position pass as its size and a `Float32Array`, and gets emitters back as JSON text. `mergeSceneSources` and `fromEntrancePupil` send the emitters as flat numbers and keep each emitter object they return, so fields the module does not know stay on it. `fieldPosition` sends the direction, the two focal lengths, the sensor size, and `sources.overscan`. `imageScale` sends the rig as JSON text and the distance, NaN for infinity.
- `edgeScatterSplats` of `core/edgescatter.js` sends the rig and the emitters as JSON text; `sampleSigmas` and `kthNeighborDistances` send their points as flat numbers. `rimFinish`, `edgeScatterActive`, `patternLayerSize`, and `splatSigmaMm` read their arguments in JavaScript, and `splatDensity`, the CPU reference of `kernels/edgescatter.wgsl`, computes in JavaScript with `splatMass` of the module.
- `core/cutoff.js` sends a lens as its `LensHandle`, a path as JSON text, and a probe as its object of typed arrays; a field table is a `FieldTableHandle` of the module (`table.handle`), freed when the table object is collected, and `options.sync` is asked once per path when the table is made. A fit carries the probe object the table handed out for its bucket.
- `trackEmitters` of `core/track.js` sends the previous frame's tracked emitters, the current detections, and the rig as JSON text, with the table's handle while the field cutoff applies; it builds each returned emitter from the caller's emitter and the fields the module computed, so fields the module does not know stay on it. `trackSequence` runs `trackEmitters` per frame, reports progress through `options.onProgress`, and asks the module which backward carried emitters a frame adds. `applyCutoff` filters with `fieldReach`.
- A wall crosses to the calls of `core/wallsurface.js` as the fields each reads; `hasWallSurface`, `hasGrooves`, and `hasWaviness` read the wall in JavaScript.
- Every page awaits `loadWasm()` of `host/web/wasmLoader.js` before it calls `core/`: `index.html` loads `host/web/start.js`, which starts the warm up of the Rust engine (`warmUp` of `host/web/gpu/wasmEngine.js`), installs the module, and then imports `host/web/app.js`, showing an error in the status line when one of these fails (the line reads `Starting` until the app's start ends); `docs.html`, the track worker (`host/web/trackWorker.js`), the browser test pages, and the page of `tools/screenshots.mjs` await it after their imports.
- The module installs a panic hook when it is instantiated. A panic aborts the call with a `WebAssembly.RuntimeError`, the hook keeps the panic's location and message, and `core/wasm.js` throws them as an `Error`.
- The module is built from `lensed-pack` without its `files` feature, which holds scene document reading, packed scene file reading, and the EXR, PNG, and JPEG plate readers.
- `bands::workers` in `lensed-core` gives one worker in a WebAssembly build, so `bands::for_rows`, the field probes of `cutoff.rs`, and the starburst field patterns of `lensed-pack` run on the calling thread.
- `src/api.rs` holds the calls as plain Rust and `src/handle.rs` the lens of a `LensHandle`, which the crate's native tests run, and `src/bindings.rs` exports them in a WebAssembly build.
- `node tools/shimbench.mjs` prints the time per call of `paraxialTrace` and `traceRay` beside that of `paraxialOf` and `traceRays`.
- The module is built with the `wasm` profile of `engine/Cargo.toml`. Source paths in the module are written from the repository root and the cargo home, so one platform and toolchain give the same bytes in any checkout folder.
- The source hash covers `engine/Cargo.toml`, `engine/Cargo.lock`, and the `Cargo.toml` and `src/` of `lensed-core`, `lensed-pack`, and `lensed-wasm`, with line ends read as LF.
- The files of `host/web/wasm/` are generated and committed, and `.gitattributes` marks them binary. They are never edited or merged by hand: after a change to the Rust sources, and to resolve a merge conflict in the folder, run `node tools/wasm.mjs build` and commit the result.
- `node tools/wasm.mjs check` compares the folder with the sources without a Rust toolchain, and `node tools/wasm.mjs chrome` loads the module in a headless browser through `wasmLoader.js` and prints its version.

`engine/lensed-gpu-web` exports the GPU engine (`lensed-gpu` on wgpu's WebGPU backend) and the packer through wasm-bindgen. `tools/wasm.mjs build engine` compiles it and writes `host/web/engine/`, and `build core` writes `host/web/wasm/`; `build` and `check` take both when none is named.

| File of `host/web/engine/` | Holds |
|---|---|
| `lensed_gpu_web_bg.wasm` | The module, with the kernels of `kernels/` inside. |
| `lensed_gpu_web.js` | The JavaScript glue wasm-bindgen writes. |
| `build.json` | The hash of the sources, the hash of each built file, the sizes, and the toolchain. |

- `sharedDevice(float16)` resolves to the module's `GPUDevice`, and `buildPipelines(float16, begin, end)` builds and releases an engine without a canvas, calling `begin` and `end` around the build.
- `createEngine(canvas, float16)` resolves to a `WebEngine`, one engine of `docs/ENGINE.md` on the module's shared device; `ScenePacker` packs a scene into the bytes `WebEngine.setPacked` takes (`PackedScene::to_delta` in `lensed-pack`: each pack without the tables the one before carried).
- With `ScenePacker.deferProbes(true)` a pack leaves the field probes of the ghost paths, the starburst patterns, the glare kernel, the lens contamination model, and the lens blur atlas to jobs (`nextProbeJob`, `nextStageJob`), which `ProbeTracer` runs in other Workers (`trace`, `stage`); `insertProbes` and `insertStageJob` take the results, and `provisional()` is true while the last pack waits for one.
- Its source hash covers the workspace manifest and lock file, the `Cargo.toml` and `src/` of `lensed-core`, `lensed-pack`, `lensed-gpu`, and `lensed-gpu-web`, and `kernels/`.
- `host/web/gpu/wasmEngine.js` loads it (Rust engine in the page, `docs/ENGINE.md`).

## Tests

Node tests are under `tests/`, run with `node --test tests/`. Python tests are under `host/py/tests/`, run with `uv run pytest`. They include:

- `tests/handles.test.js` compares `paraxialOf` and `traceRays` of `core/handles.js` with `paraxialTrace` and `traceRay` ray by ray on the direct path and on ghost, sensor, cavity, iris face, and wall paths of three lenses, and checks that a handle is made again when a part of the lens is replaced.
- `tests/shims.test.js` compares the constants a module of `core/` writes out in JavaScript with those of the Rust core.
- `tests/cutoffshim.test.js` compares `core/cutoff.js` and `core/track.js` with the values the JavaScript modules gave (`tests/fixtures/cutoff_track_js.json`, frozen).
- `tests/wasm.test.js` fails with "run node tools/wasm.mjs build" when `host/web/wasm/` does not match the Rust sources or its recorded files, loads the module from disk, compares `normalize_rig`, `paraxial`, and `focal_length` with `core/rig.js` and `core/sensor.js` on `lenses/dgauss.50mm.json`, and checks that a panic is thrown with its message.
- Fresnel at normal incidence equals `((n1 - n2) / (n1 + n2))^2` and R + T = 1 everywhere.
- Refraction reproduces Snell at a sample of angles and returns `null` past the critical angle.
- Hemisphere root selection: a concave first surface hit from far away returns the surface near the vertex, not the far side of the sphere.
- Loading the synthetic triplet `tests/fixtures/pbrt/triplet.txt` and computing `efl` gives 60 mm within 2 percent.
- `enumerateGhosts` returns N (N - 1) / 2 lens ghosts and N sensor reflection ghosts for a lens with N refractive surfaces and excludes the stop.
- `tests/sensorstage.test.js`: every sensor reflection ghost of the double Gauss lands on the sensor, halation integrates over the sensor pixels to its documented energy within 1 percent, the bloom point spread function integrates to 1, and the bloom of a source integrates to gain times its excess within 1 percent and reaches further for a brighter source.
- `normalizeRig(defaultRig())` round trips through JSON unchanged.
- `tests/coatings.test.js`: a quarter wave stack at normal incidence gives `((n0 ns - n1^2) / (n0 ns + n1^2))^2`, a half wave layer is absent at its design wavelength, an empty stack equals bare Fresnel, the stack matches an independent complex implementation (which conserves R + T = 1) within 1e-12 including evanescent layers, Rp is 0 at Brewster incidence for bare glass and a substrate matched layer, R is the same from both sides, every preset meets its target, the two reflection ghost of the amber presets is amber and of the magenta presets magenta in CIE 1931 xy, `parseReflectanceCsv` reads comma, semicolon, tab, and percent files and names a bad row, a table coating validates and round trips through `normalizeRig`, and its equivalent layer gives its reflectance at normal incidence within 1e-12 from both sides.
- `engine/lensed-core/tests/coating_table.rs`: table interpolation and end hold, the validation messages, the equivalent layer's reflectance at normal incidence within 1e-12 from both sides, bare glass at every angle at the bare reflectance, continuity in R across the bare value between two glasses, R near 1 at grazing incidence, separate s and p off axis, reciprocity, a measured exact quarter wave of MgF2 giving its own layer within 1e-12 from 0 to 80 degrees, and the `single-mgf2` preset sampled every nanometer matching the preset within interpolation error over 400 to 700 nm and within its 0.01 nm thickness rounding from 0 to 80 degrees at 550 nm. `engine/lensed-pack/tests/table_coating.rs` and `tests/surfaces.test.js` check the table's words in the Surface array and the coatings table.
- `emittersFromLuminance` on a synthetic image with two bright blobs returns two emitters with the expected directions.
- `tests/switches.test.js`: every Mix row and rig panel header switches rows of `core/switches.js`, the start rig validates with the default rig's own effects and the sensor response on, the start scene has the Sources switch and the manual source on and the plate sources off, `switchRow` writes what `core/switches.js` lists, and a lens file loaded over a rig keeps that rig's switches and takes its lens from the file.
- `tests/mixswitch.test.js`: a Mix row and its rig panel section switch set the same rig switch, a scene's layer rows that disagree with the rig open with the rig's switches, and Render to file reads the Mix gains.
- `tests/probes.test.js`: `traceRay` with `geometryOnly` keeps every ray, a table filled by `insert` gives the same fits as one that traces on first use, a missing bucket is answered from the nearest probed one, and after a coating change the previous throughput is used while the new one has not arrived, which then matches a fresh table.

Parity (`tests/parity.html`): loads the same rig in the browser, traces a fixed set of rays on the CPU and in `trace.wgsl`, and reports the maximum position error. The threshold is 1e-3 mm.

| Rig | Includes |
|---|---|
| The double Gauss | a sensor reflection ghost |
| A copy with its first and last spheres made aspheric and a cylinder pair in front | a ghost that reflects at an asphere, one that reflects at a cylinder, and a sensor reflection ghost |
| A copy with its first and last spheres made aspheres with every term from A4 to A22 | a ghost that reflects at an asphere |
| A copy with its first and last spheres given every odd term from A3 to A21 and the first an A2 term, behind a plate whose front face is an asphere on a flat base with A2, A3, and A4 | a ghost that reflects at an asphere and a sensor reflection ghost |
| A copy whose air to glass surfaces carry the presets `multicoat-1970s`, `broadband-modern`, `vintage-amber-double`, `nanostructure-graded`, and `qhq-broadband` in turn | ray throughput within 1e-3 relative |
| A copy with its first and last spheres made biconics (radiusX 1.15 times the radius, conics, axis 0.25 rad) and a biconic pair in front | a ghost that reflects at a biconic and a sensor reflection ghost |
| A copy with a two plate `sensor.stack` and a `sensor.activeArea` of 0.4 times the sensor, off center | a ghost that reflects at a plate face and a sensor reflection ghost that the active area cuts |

| Parity page check | Limit |
|---|---|
| `fresnelR` in `trace.wgsl` for every stack surface of the coated rig at 0 to 80 degrees, five wavelengths, and both directions, against `core/trace.js` | R within 1e-5 |
| `asphereSag` in `trace.wgsl` for a 60 mm semi diameter paraboloid with every term from A4 to A22 at 601 heights out to the rim | within 1e-4 mm |
| `asphereSag` in `trace.wgsl` for the same paraboloid with every odd term from A3 to A21 and an A2 term added | within 1e-4 mm |
| The plate pass keeps the plate integral | within 1 percent |
| The plate effects drawn at 1/2 and 1/4 and upsampled by `kernels/resample.wgsl`, against `resample` of `core/resample.js`, with `cubic` and `hermite` | within 1e-5 of the value, or of 1 below 1 |
| The bloom layer of a synthetic plate and of one emitter sums to gain times the excess of the primary layer, read back on its own | within 1 percent |
| The halation of one emitter matches `core/sensorstage.js` | within 1 percent |
| The default singlet with an emitter of radiance 24 and angular radius 0.5 degrees at 15.7, 9.6 degrees: no primary or ghost pixel above 24 | within 1 percent |
| Primary energy with the radiance cap on and off: an on axis emitter of the double Gauss in focus, and that singlet emitter | within 1 percent |
| Primary energy of the double Gauss emitter against a point emitter of the same flux | within 1 percent |

On the biconic rig the largest error is 2.2e-5 mm at the last surface and 8.7e-5 mm at the sensor over 169 rays. The page prints the bloom profile around plate lights 1, 4, and 10 stops over the threshold.

Lens blur (`tests/psf.test.js`):

- A Cartesian ellipsoid (conic -1 / n^2 into dispersionless glass) gives a delta kernel on axis.
- A double Gauss at f/64 with one wavelength gives green kernels centered on the STMap chief ray within 0.1 px at every node.
- Every kernel sums to 1, the float16 taps within 1e-3, and `applyPsf` keeps the image sum within 1e-3 away from the frame edge.
- Mirrored nodes match traced nodes.
- The Master Prime 50 kernels shrink from f/1.3 to f/8 at the center and the corner, and with diffraction the f/22 kernel exceeds the f/8 kernel on axis.
- The edge kernel of the double Gauss at f/2 is symmetric across the meridional plane with coma and astigmatism along the radius. On a square sensor with a round iris the corner kernel is symmetric across the diagonal with its skewness along it.
- The 2x anamorphic center kernel has different variances in x and y, and the double Gauss center kernel is round.

Sensor response (`tests/response.test.js`):

- Poisson draws have mean and variance mu in both branches.
- The noise variance in electrons equals the signal plus the read noise squared from 0 to 5000 electrons within 4 percent.
- The noise gain, the shot switch, and the fixed pattern (the same in every frame, row spread within 20 percent, gain error within 5 percent) behave as set.
- The same seed and frame give the same image, and another frame or seed gives other noise.
- source + response + noise + grain = image.
- Demosaic of a flat colored field returns it exactly for every pattern and method, edges included.
- The low pass filter spreads a point into the [1 2 1] tent and removes a Nyquist stripe pattern.
- Clipping, desaturation, and the shoulder behave as set.
- Grain has zero mean and the standard deviation and adjacent correlation of its table at six exposures within 3 percent, grows with exposure, and halves on a format twice as large.
- The grain table matches a direct simulation of the Boolean model of disks (variance within 8 percent, adjacent correlation within 0.04).

Output scales (`tests/outputscale.test.js`, `engine/lensed-core/tests/resample.rs`, `engine/lensed-pack/tests/output_scale.rs`, `engine/lensed-gpu/tests/resample_parity.rs`, `engine/lensed-gpu/tests/playback.rs`): the schema's defaults and checks and older rigs, the cubic filter against the closed form B-spline, the hermite filter against its closed form and its interpolation, the family against the kernel of Keys (1981), `kernels/resample.wgsl` against `lensed_core::resample::resample` within 1e-5 of the value, a playback capture at output scale 1/4 against the frame drawn directly, the upsampling against its definition, the mean kept at integer factors, the drawn sizes, the packed scene at Full and below it, the ghost footprint, the lens blur atlas and relensing map sizes, the playback cache keys, and the plugin fields.

Playback (`tests/playback.test.js`): which stages each rig field and each piece of frame data invalidates, the quality, provisional, and cull exposure rules of a cached stage, the fill order and eviction order, frame bytes and the precision choice, frame rates from EXR headers, and the source cache's budget and signature handling.

Flicker (`engine/lensed-core/tests/flicker.rs`):

- Defaults are off, and a section with every amount 0 gives exactly 1.
- The mean gain over 24000 frames is 1 within 5e-3 for each kind and source key.
- The mains and noise closed forms match a midpoint integral over the shutter within 1e-6.
- A shutter of two 120 Hz pulses gives 1. 24 fps under 50 Hz repeats every 6 frames, and 60 Hz at 24 fps holds still.
- Gains are deterministic and change with the seed and the source key, and variation 0 makes every source the same.
- The playback keys follow the section while it is on (`tests/playback.test.js`).
- `engine/lensed-core/tests/js_parity.rs` compares the Rust gains, keys, and hashes with the frozen values of `engine/lensed-core/tests/fixtures/js_core.json`. `engine/lensed-ffi/tests/render.rs` checks that a flickering emitter's ghost, starburst, and glare layers are its steady layers times its gain.

Focus picker (`tests/focuspick.test.js`, `engine/lensed-pack/tests/depth_sample.rs`, `host/py/tests/test_depth_sample.py`): the frame to plate mapping under pan, zoom, and overscan, the focus distance whose plane in focus lies at a depth for a lens focused by its sensor and one focused by its groups, infinity, the depth source order, the armed and cancel states, the fill of the FG layer, the header focal length, and the depth sample of known pixels, units, inverse depth, coverage, and background depths.

Timing: `tests/perf.html` times interactive changes in the browser renderer (Render stages and caching).
