/**
 * A coating kept in the module (core/trace.js makes one per coating object).
 */
export class CoatingHandle {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        CoatingHandleFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_coatinghandle_free(ptr, 0);
    }
    /**
     * Writes Rs and Rp of the coated interface.
     * @param {number} n1
     * @param {number} n2
     * @param {number} cos_i
     * @param {number} lambda_nm
     * @param {boolean} from_outer
     */
    fresnel_sp(n1, n2, cos_i, lambda_nm, from_outer) {
        wasm.coatinghandle_fresnel_sp(this.__wbg_ptr, n1, n2, cos_i, lambda_nm, from_outer);
    }
    /**
     * Builds the coating from a `surface.coating` value as JSON text.
     * @param {string} json
     */
    constructor(json) {
        const ptr0 = passStringToWasm0(json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.coatinghandle_new(ptr0, len0);
        this.__wbg_ptr = ret;
        CoatingHandleFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Writes Rs and Rp of the stack's characteristic matrix; a coating that is not a stack has no layers.
     * @param {number} n1
     * @param {number} n2
     * @param {number} ci
     * @param {number} ct
     * @param {number} sin2_i
     * @param {number} lambda_nm
     * @param {boolean} from_outer
     */
    stack_sp(n1, n2, ci, ct, sin2_i, lambda_nm, from_outer) {
        wasm.coatinghandle_stack_sp(this.__wbg_ptr, n1, n2, ci, ct, sin2_i, lambda_nm, from_outer);
    }
}
if (Symbol.dispose) CoatingHandle.prototype[Symbol.dispose] = CoatingHandle.prototype.free;

/**
 * A field table of a lens and its paths (`createFieldTable`), held in the module.
 */
export class FieldTableHandle {
    static __wrap(ptr) {
        const obj = Object.create(FieldTableHandle.prototype);
        obj.__wbg_ptr = ptr;
        FieldTableHandleFinalization.register(obj, obj.__wbg_ptr, obj);
        return obj;
    }
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        FieldTableHandleFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_fieldtablehandle_free(ptr, 0);
    }
    /**
     * The probe context of the table.
     * @returns {any}
     */
    ctx() {
        const ret = wasm.fieldtablehandle_ctx(this.__wbg_ptr);
        return ret;
    }
    /**
     * The index of the direct path, -1 without one.
     * @returns {number}
     */
    get directIndex() {
        const ret = wasm.fieldtablehandle_directIndex(this.__wbg_ptr);
        return ret;
    }
    /**
     * Whether an emitter at unit direction (x, y, z) reaches the sensor (`fieldReach`): {vignetted, onSensor, paths, pupilFraction}.
     * `sensor_width` and `sensor_height` NaN take the table context's sensor; `path_indices` undefined takes every path.
     * @param {number} x
     * @param {number} y
     * @param {number} z
     * @param {number} iris_radius
     * @param {number} sensor_width
     * @param {number} sensor_height
     * @param {number} margin_mm
     * @param {Uint32Array | null} [path_indices]
     * @returns {any}
     */
    fieldReach(x, y, z, iris_radius, sensor_width, sensor_height, margin_mm, path_indices) {
        var ptr0 = isLikeNone(path_indices) ? 0 : passArray32ToWasm0(path_indices, wasm.__wbindgen_malloc);
        var len0 = WASM_VECTOR_LEN;
        const ret = wasm.fieldtablehandle_fieldReach(this.__wbg_ptr, x, y, z, iris_radius, sensor_width, sensor_height, margin_mm, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * The fits of a path at the buckets k - 1 to k + 2 around field bucket `k` (`fieldWindow`), each as `fit` returns it or null.
     * @param {number} k
     * @param {number} index
     * @param {number} iris_radius
     * @returns {Array<any>}
     */
    fieldWindow(k, index, iris_radius) {
        const ret = wasm.fieldtablehandle_fieldWindow(this.__wbg_ptr, k, index, iris_radius);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * The fit of a path at bucket k and an iris radius, or null (`fit`): {rLo, rHi, tHi, area, flux, live, landMin, landMax, source, throughput}, with `source` the bucket whose probe it was fitted from and `throughput` the fine sample throughput it was fitted with, or null.
     * A path that is not traced on first use and has no probe in any bucket gives null and counts no provisional fit.
     * @param {number} k
     * @param {number} path_index
     * @param {number} iris_radius
     * @returns {any}
     */
    fit(k, path_index, iris_radius) {
        const ret = wasm.fieldtablehandle_fit(this.__wbg_ptr, k, path_index, iris_radius);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * The table of a rig with every path it renders (`createFieldTable(rig.lens, rigPaths(rig).paths, fieldContext(rig))`).
     * @param {string} rig_json
     * @returns {FieldTableHandle}
     */
    static forRig(rig_json) {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.fieldtablehandle_forRig(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return FieldTableHandle.__wrap(ret[0]);
    }
    /**
     * The geometry probe of a path at bucket k, or null (`geometryProbe`).
     * @param {number} k
     * @param {number} path_index
     * @returns {any}
     */
    geometryProbe(k, path_index) {
        const ret = wasm.fieldtablehandle_geometryProbe(this.__wbg_ptr, k, path_index);
        return ret;
    }
    /**
     * Adds a probe traced elsewhere, or null, with its throughput, or null, for the throughput state named `key` (`insert`).
     * @param {number} k
     * @param {number} path_index
     * @param {any} probe
     * @param {any} throughput
     * @param {string} key
     */
    insert(k, path_index, probe, throughput, key) {
        const ptr0 = passStringToWasm0(key, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.fieldtablehandle_insert(this.__wbg_ptr, k, path_index, probe, throughput, ptr0, len0);
    }
    /**
     * @returns {number}
     */
    get lastBucket() {
        const ret = wasm.fieldtablehandle_lastBucket(this.__wbg_ptr);
        return ret;
    }
    /**
     * "geometry", "throughput", or undefined (`missing`).
     * @param {number} k
     * @param {number} path_index
     * @returns {string | undefined}
     */
    missing(k, path_index) {
        const ret = wasm.fieldtablehandle_missing(this.__wbg_ptr, k, path_index);
        let v1;
        if (ret[0] !== 0) {
            v1 = getStringFromWasm0(ret[0], ret[1]);
            wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
        }
        return v1;
    }
    /**
     * Creates the table: `paths_json` the paths as JSON text, `ctx` the probe context, `sync` one byte per path (1 for a path traced on first use) or undefined for every path, `keep` the throughput states kept, and `key` the name of the first throughput state.
     * @param {LensHandle} lens
     * @param {string} paths_json
     * @param {any} ctx
     * @param {Uint8Array | null | undefined} sync
     * @param {number} keep
     * @param {string} key
     */
    constructor(lens, paths_json, ctx, sync, keep, key) {
        _assertClass(lens, LensHandle);
        const ptr0 = passStringToWasm0(paths_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        var ptr1 = isLikeNone(sync) ? 0 : passArray8ToWasm0(sync, wasm.__wbindgen_malloc);
        var len1 = WASM_VECTOR_LEN;
        const ptr2 = passStringToWasm0(key, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len2 = WASM_VECTOR_LEN;
        const ret = wasm.fieldtablehandle_new(lens.__wbg_ptr, ptr0, len0, ctx, ptr1, len1, keep, ptr2, len2);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        FieldTableHandleFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * @returns {number}
     */
    get provisionalCount() {
        const ret = wasm.fieldtablehandle_provisionalCount(this.__wbg_ptr);
        return ret;
    }
    /**
     * The rim loss ledger of an emitter direction (`rimLossAt`): {fieldDeg, direct, ghosts, iris, complete, paths}, or null; `path_indices` undefined takes every path.
     * @param {number} x
     * @param {number} y
     * @param {number} z
     * @param {number} iris_radius
     * @param {Uint32Array | null} [path_indices]
     * @returns {any}
     */
    rimLossAt(x, y, z, iris_radius, path_indices) {
        var ptr0 = isLikeNone(path_indices) ? 0 : passArray32ToWasm0(path_indices, wasm.__wbindgen_malloc);
        var len0 = WASM_VECTOR_LEN;
        const ret = wasm.fieldtablehandle_rimLossAt(this.__wbg_ptr, x, y, z, iris_radius, ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * The rim loss ledger of a path at bucket k, {surfaces, iris}, or null (`rimLoss`).
     * @param {number} k
     * @param {number} path_index
     * @param {number} iris_radius
     * @returns {any}
     */
    rimLoss(k, path_index, iris_radius) {
        const ret = wasm.fieldtablehandle_rimLoss(this.__wbg_ptr, k, path_index, iris_radius);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return takeFromExternrefTable0(ret[0]);
    }
    /**
     * Switches to the throughput state named `key`, traced with `lens` (`setThroughput`).
     * @param {string} key
     * @param {LensHandle} lens
     */
    setThroughput(key, lens) {
        const ptr0 = passStringToWasm0(key, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        _assertClass(lens, LensHandle);
        wasm.fieldtablehandle_setThroughput(this.__wbg_ptr, ptr0, len0, lens.__wbg_ptr);
    }
    /**
     * @param {number} n
     */
    set provisionalCount(n) {
        wasm.fieldtablehandle_set_provisionalCount(this.__wbg_ptr, n);
    }
    /**
     * The name of the current throughput state.
     * @returns {string}
     */
    throughputKey() {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.fieldtablehandle_throughputKey(this.__wbg_ptr);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
}
if (Symbol.dispose) FieldTableHandle.prototype[Symbol.dispose] = FieldTableHandle.prototype.free;

/**
 * A lens kept in the module (core/handles.js makes one per lens object).
 */
export class LensHandle {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        LensHandleFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_lenshandle_free(ptr, 0);
    }
    /**
     * The sensor z of least RMS spot radius for an axial object at a distance in millimeters, the stop wide open, at a wavelength in nanometers; the distance is above 0.
     * @param {number} distance_mm
     * @param {number} lambda_nm
     * @returns {number}
     */
    best_focus_z(distance_mm, lambda_nm) {
        const ret = wasm.lenshandle_best_focus_z(this.__wbg_ptr, distance_mm, lambda_nm);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * The sensor width in millimeters that sees what a spherical camera of a horizontal aperture and a focal length sees through the lens; `physical` is the fit "physical".
     * @param {number} aperture_mm
     * @param {number} focal_mm
     * @param {boolean} physical
     * @returns {number}
     */
    camera_sensor_width(aperture_mm, focal_mm, physical) {
        const ret = wasm.lenshandle_camera_sensor_width(this.__wbg_ptr, aperture_mm, focal_mm, physical);
        return ret;
    }
    /**
     * Every ghost of the lens as a JSON array of {id, reflectAt}, {id, wallAt}, or {id, wallAt, order} (enumerateGhosts in core/ghosts.js).
     * @param {number} max_reflections
     * @returns {string}
     */
    enumerate_ghosts(max_reflections) {
        let deferred1_0;
        let deferred1_1;
        try {
            const ret = wasm.lenshandle_enumerate_ghosts(this.__wbg_ptr, max_reflections);
            deferred1_0 = ret[0];
            deferred1_1 = ret[1];
            return getStringFromWasm0(ret[0], ret[1]);
        } finally {
            wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
        }
    }
    /**
     * The sensor z where the paraxial image of an axial object at a distance in millimeters forms, at a wavelength in nanometers; the distance is above 0.
     * @param {number} distance_mm
     * @param {number} lambda_nm
     * @returns {number}
     */
    focus_z(distance_mm, lambda_nm) {
        const ret = wasm.lenshandle_focus_z(this.__wbg_ptr, distance_mm, lambda_nm);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * The edge blur of a ghost's iris image in stop UV units (ghostIrisBlur in core/ghosts.js).
     * @param {Int32Array} path
     * @param {number} lambda_nm
     * @returns {number}
     */
    ghost_iris_blur(path, lambda_nm) {
        const ptr0 = passArray32ToWasm0(path, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.lenshandle_ghost_iris_blur(this.__wbg_ptr, ptr0, len0, lambda_nm);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0];
    }
    /**
     * The path of a ghost id, as JSON text (ghostPath in core/ghosts.js).
     * @param {string} id
     * @returns {string}
     */
    ghost_path(id) {
        let deferred3_0;
        let deferred3_1;
        try {
            const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
            const len0 = WASM_VECTOR_LEN;
            const ret = wasm.lenshandle_ghost_path(this.__wbg_ptr, ptr0, len0);
            var ptr2 = ret[0];
            var len2 = ret[1];
            if (ret[3]) {
                ptr2 = 0; len2 = 0;
                throw takeFromExternrefTable0(ret[2]);
            }
            deferred3_0 = ptr2;
            deferred3_1 = len2;
            return getStringFromWasm0(ptr2, len2);
        } finally {
            wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
        }
    }
    /**
     * The opening of a hood on this lens: z, radius, entrance pupil z, and entrance pupil radius at the f-number.
     * @param {number} sensor_width
     * @param {number} sensor_height
     * @param {string} hood_json
     * @param {number} f_number
     * @returns {Float64Array}
     */
    hood_aperture(sensor_width, sensor_height, hood_json, f_number) {
        const ptr0 = passStringToWasm0(hood_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.lenshandle_hood_aperture(this.__wbg_ptr, sensor_width, sensor_height, ptr0, len0, f_number);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v2;
    }
    /**
     * The share of an emitter's light the hood of this lens lets through, for the direction toward the source.
     * @param {number} dx
     * @param {number} dy
     * @param {number} dz
     * @returns {number}
     */
    hood_pass_fraction(dx, dy, dz) {
        const ret = wasm.lenshandle_hood_pass_fraction(this.__wbg_ptr, dx, dy, dz);
        return ret;
    }
    /**
     * The index of each medium at a wavelength in nanometers.
     * @param {number} lambda_nm
     * @returns {Float64Array}
     */
    media(lambda_nm) {
        const ret = wasm.lenshandle_media(this.__wbg_ptr, lambda_nm);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * Builds the lens from JSON text: {lens, sensorPlane, irisFace, hoodAperture}.
     * @param {string} json
     */
    constructor(json) {
        const ptr0 = passStringToWasm0(json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.lenshandle_new(ptr0, len0);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        this.__wbg_ptr = ret[0];
        LensHandleFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * The nominal anamorphic squeeze of the lens: lens.squeeze when the rig states it, else the squeeze of its prescription without focus travel (lens.focus.squeeze), 1 for a lens whose two sections agree.
     * @returns {number}
     */
    nominal_squeeze() {
        const ret = wasm.lenshandle_nominal_squeeze(this.__wbg_ptr);
        return ret;
    }
    /**
     * The paraxial values of the lens at a wavelength in nanometers, 14 numbers in the order of the keys of paraxialTrace in core/sensor.js.
     * @param {number} lambda_nm
     * @returns {Float64Array}
     */
    paraxial(lambda_nm) {
        const ret = wasm.lenshandle_paraxial(this.__wbg_ptr, lambda_nm);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * The encounters of a path, three numbers each: the surface index, 1 for a reflection plus 2 for an arrival toward +z, and the groove order.
     * @param {Int32Array} path
     * @returns {Int32Array}
     */
    sequence(path) {
        const ptr0 = passArray32ToWasm0(path, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.lenshandle_sequence(this.__wbg_ptr, ptr0, len0);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v2 = getArrayI32FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
        return v2;
    }
    /**
     * Sets the media trace_one uses in place of those of each ray's wavelength; an empty list goes back to the ray's own.
     * @param {Float64Array} media
     */
    set_media(media) {
        const ptr0 = passArrayF64ToWasm0(media, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.lenshandle_set_media(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * Sets the path trace_one follows.
     * @param {Int32Array} path
     */
    set_path(path) {
        const ptr0 = passArray32ToWasm0(path, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.lenshandle_set_path(this.__wbg_ptr, ptr0, len0);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Sets the sequence trace_one follows, three numbers per encounter.
     * @param {Int32Array} sequence
     */
    set_sequence(sequence) {
        const ptr0 = passArray32ToWasm0(sequence, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        wasm.lenshandle_set_sequence(this.__wbg_ptr, ptr0, len0);
    }
    /**
     * The anamorphic squeeze of the lens, 1 for a lens whose two sections agree.
     * @returns {number}
     */
    squeeze() {
        const ret = wasm.lenshandle_squeeze(this.__wbg_ptr);
        return ret;
    }
    /**
     * Traces a ray backward through surfaces hi down to lo with no clipping, with the media set by set_media; writes its point and direction and returns true, or returns false when it misses.
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} dx
     * @param {number} dy
     * @param {number} dz
     * @param {number} hi
     * @param {number} lo
     * @returns {boolean}
     */
    trace_backward(px, py, pz, dx, dy, dz, hi, lo) {
        const ret = wasm.lenshandle_trace_backward(this.__wbg_ptr, px, py, pz, dx, dy, dz, hi, lo);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] !== 0;
    }
    /**
     * Traces a ray through surfaces from..to-1 with no clipping, with the media set by set_media; writes its point and direction and returns true, or returns false when it misses.
     * @param {number} px
     * @param {number} py
     * @param {number} pz
     * @param {number} dx
     * @param {number} dy
     * @param {number} dz
     * @param {number} from
     * @param {number} to
     * @returns {boolean}
     */
    trace_forward(px, py, pz, dx, dy, dz, from, to) {
        const ret = wasm.lenshandle_trace_forward(this.__wbg_ptr, px, py, pz, dx, dy, dz, from, to);
        if (ret[2]) {
            throw takeFromExternrefTable0(ret[1]);
        }
        return ret[0] !== 0;
    }
    /**
     * Traces one ray along the current sequence and writes its 13 numbers to the scratch block.
     * @param {number} ox
     * @param {number} oy
     * @param {number} oz
     * @param {number} dx
     * @param {number} dy
     * @param {number} dz
     * @param {number} lambda_nm
     * @param {number} flags
     * @param {number} tilt_axial
     * @param {number} tilt_around
     */
    trace_one(ox, oy, oz, dx, dy, dz, lambda_nm, flags, tilt_axial, tilt_around) {
        const ret = wasm.lenshandle_trace_one(this.__wbg_ptr, ox, oy, oz, dx, dy, dz, lambda_nm, flags, tilt_axial, tilt_around);
        if (ret[1]) {
            throw takeFromExternrefTable0(ret[0]);
        }
    }
    /**
     * Traces rays along one path: 7 numbers per ray in, 13 numbers per ray out.
     * @param {Float64Array} rays
     * @param {Int32Array} path
     * @param {Int32Array} sequence
     * @param {Float64Array} media
     * @param {number} flags
     * @param {number} tilt_axial
     * @param {number} tilt_around
     * @returns {Float64Array}
     */
    trace_rays(rays, path, sequence, media, flags, tilt_axial, tilt_around) {
        const ptr0 = passArrayF64ToWasm0(rays, wasm.__wbindgen_malloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArray32ToWasm0(path, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passArray32ToWasm0(sequence, wasm.__wbindgen_malloc);
        const len2 = WASM_VECTOR_LEN;
        const ptr3 = passArrayF64ToWasm0(media, wasm.__wbindgen_malloc);
        const len3 = WASM_VECTOR_LEN;
        const ret = wasm.lenshandle_trace_rays(this.__wbg_ptr, ptr0, len0, ptr1, len1, ptr2, len2, ptr3, len3, flags, tilt_axial, tilt_around);
        if (ret[3]) {
            throw takeFromExternrefTable0(ret[2]);
        }
        var v5 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v5;
    }
}
if (Symbol.dispose) LensHandle.prototype[Symbol.dispose] = LensHandle.prototype.free;

/**
 * A surface kept in the module (core/trace.js makes one per surface object).
 */
export class SurfaceHandle {
    __destroy_into_raw() {
        const ptr = this.__wbg_ptr;
        this.__wbg_ptr = 0;
        SurfaceHandleFinalization.unregister(this);
        return ptr;
    }
    free() {
        const ptr = this.__destroy_into_raw();
        wasm.__wbg_surfacehandle_free(ptr, 0);
    }
    /**
     * The A2 coefficient in the scaled height.
     * @returns {number}
     */
    a2_term() {
        const ret = wasm.surfacehandle_a2_term(this.__wbg_ptr);
        return ret;
    }
    /**
     * Whether a ray traveling toward +z (forward) or -z arrives at the surface from its outer side.
     * @param {boolean} forward
     * @returns {boolean}
     */
    arrives_from_outer(forward) {
        const ret = wasm.surfacehandle_arrives_from_outer(this.__wbg_ptr, forward);
        return ret !== 0;
    }
    /**
     * Writes the sag and its slope in the squared height rho and returns true, or returns false outside the conic.
     * @param {number} rho
     * @returns {boolean}
     */
    asphere_sag(rho) {
        const ret = wasm.surfacehandle_asphere_sag(this.__wbg_ptr, rho);
        return ret !== 0;
    }
    /**
     * Writes cx, cy, kx, ky, cos(axis), sin(axis) of a biconic.
     */
    biconic_params() {
        wasm.surfacehandle_biconic_params(this.__wbg_ptr);
    }
    /**
     * Writes the sag of a biconic and its gradient at x, y and returns true, or returns false outside the surface.
     * @param {number} x
     * @param {number} y
     * @returns {boolean}
     */
    biconic_sag(x, y) {
        const ret = wasm.surfacehandle_biconic_sag(this.__wbg_ptr, x, y);
        return ret !== 0;
    }
    /**
     * The ray parameter at which a ray meets the surface, or -1.
     * @param {number} ox
     * @param {number} oy
     * @param {number} oz
     * @param {number} dx
     * @param {number} dy
     * @param {number} dz
     * @returns {number}
     */
    intersect(ox, oy, oz, dx, dy, dz) {
        const ret = wasm.surfacehandle_intersect(this.__wbg_ptr, ox, oy, oz, dx, dy, dz);
        return ret;
    }
    /**
     * Builds the surface from a JavaScript surface as JSON text.
     * @param {string} json
     */
    constructor(json) {
        const ptr0 = passStringToWasm0(json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.surfacehandle_new(ptr0, len0);
        this.__wbg_ptr = ret;
        SurfaceHandleFinalization.register(this, this.__wbg_ptr, this);
        return this;
    }
    /**
     * Writes the unit normal of the surface at a point on it.
     * @param {number} x
     * @param {number} y
     * @param {number} z
     */
    normal(x, y, z) {
        wasm.surfacehandle_normal(this.__wbg_ptr, x, y, z);
    }
    /**
     * The odd asphere coefficients in the scaled height.
     * @returns {Float64Array}
     */
    odd_terms() {
        const ret = wasm.surfacehandle_odd_terms(this.__wbg_ptr);
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
    /**
     * The scale of the squared height the asphere polynomial is evaluated in.
     * @returns {number}
     */
    rho_scale() {
        const ret = wasm.surfacehandle_rho_scale(this.__wbg_ptr);
        return ret;
    }
    /**
     * The z of the surface at x, y.
     * @param {number} x
     * @param {number} y
     * @returns {number}
     */
    sag_z(x, y) {
        const ret = wasm.surfacehandle_sag_z(this.__wbg_ptr, x, y);
        return ret;
    }
    /**
     * The even asphere coefficients in the scaled height.
     * @returns {Float64Array}
     */
    terms() {
        const ret = wasm.surfacehandle_terms(this.__wbg_ptr);
        var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
        return v1;
    }
}
if (Symbol.dispose) SurfaceHandle.prototype[Symbol.dispose] = SurfaceHandle.prototype.free;

/**
 * The rig document at a frame, as JSON text: the document with the value of every enabled channel written at its path.
 * @param {string} rig_json
 * @param {number} frame
 * @param {string} inputs_json
 * @returns {string}
 */
export function animation_document(rig_json, frame, inputs_json) {
    let deferred4_0;
    let deferred4_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(inputs_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.animation_document(ptr0, len0, frame, ptr1, len1);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * The names of the inputs the enabled channels of a rig document read, as a JSON array.
 * @param {string} rig_json
 * @returns {string}
 */
export function animation_inputs(rig_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.animation_inputs(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The animated values of a rig document at a frame, as JSON text: a list of [path, value], one per enabled channel that has a value.
 * @param {string} rig_json
 * @param {number} frame
 * @param {string} inputs_json
 * @returns {string}
 */
export function animation_values(rig_json, frame, inputs_json) {
    let deferred4_0;
    let deferred4_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(inputs_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.animation_values(ptr0, len0, frame, ptr1, len1);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * The constants core/barrels.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function barrels_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.barrels_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The name of the preset a barrel given as JSON text matches, "custom" when none does, or "off" for no barrel.
 * @param {string} barrel_json
 * @returns {string}
 */
export function barrels_preset_of(barrel_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(barrel_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.barrels_preset_of(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * The barrel given as JSON text with a preset's fields applied over it, as JSON text.
 * @param {string} barrel_json
 * @param {string} name
 * @returns {string}
 */
export function barrels_with_preset(barrel_json, name) {
    let deferred4_0;
    let deferred4_1;
    try {
        const ptr0 = passStringToWasm0(barrel_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.barrels_with_preset(ptr0, len0, ptr1, len1);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * The constants core/coatings.js exports, as JSON text, for the test that compares the two: the layer limit, the table reflectance limit, each material's formula in order, and the preset names with their layers.
 * @returns {string}
 */
export function coatings_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.coatings_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The problems of a `surface.coating` value given as JSON text, as a JSON array of strings; the text "undefined" stands for a missing value.
 * @param {string} coating_json
 * @returns {string}
 */
export function coatings_errors(coating_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(coating_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.coatings_errors(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * The index of the material at place `code` of MATERIALS at a wavelength in nanometers, NaN for a place past the end.
 * @param {number} code
 * @param {number} lambda_nm
 * @returns {number}
 */
export function coatings_material_index(code, lambda_nm) {
    const ret = wasm.coatings_material_index(code, lambda_nm);
    return ret;
}

/**
 * The layers of a coating preset as a JSON array, air side first.
 * @param {string} name
 * @returns {string}
 */
export function coatings_preset_layers(name) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.coatings_preset_layers(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The physical thickness in nanometers of `qwot` quarter waves of optical thickness at a wavelength in a layer of index n.
 * @param {number} n
 * @param {number} lambda_nm
 * @param {number} qwot
 * @returns {number}
 */
export function coatings_quarter_wave_nm(n, lambda_nm, qwot) {
    const ret = wasm.coatings_quarter_wave_nm(n, lambda_nm, qwot);
    return ret;
}

/**
 * The equivalent quarter wave layer of a `{type: "table"}` coating at a wavelength on a substrate of index ns, as [index, thickness in nanometers].
 * @param {Float64Array} wavelengths_nm
 * @param {Float64Array} reflectance
 * @param {number} ns
 * @param {number} lambda_nm
 * @returns {Float64Array}
 */
export function coatings_table_layer(wavelengths_nm, reflectance, ns, lambda_nm) {
    const ptr0 = passArrayF64ToWasm0(wavelengths_nm, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(reflectance, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.coatings_table_layer(ptr0, len0, ptr1, len1, ns, lambda_nm);
    var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v3;
}

/**
 * [x, y, z] of the CIE 1931 2 degree observer at a wavelength in nanometers.
 * @param {number} lambda_nm
 * @returns {Float64Array}
 */
export function color_cmf(lambda_nm) {
    const ret = wasm.color_cmf(lambda_nm);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * The constants core/color.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function color_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.color_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The row major 3 by 3 matrix from the primaries `from` to the primaries `to`.
 * @param {string} from
 * @param {string} to
 * @returns {Float64Array}
 */
export function color_conversion_matrix(from, to) {
    const ptr0 = passStringToWasm0(from, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passStringToWasm0(to, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.color_conversion_matrix(ptr0, len0, ptr1, len1);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v3;
}

/**
 * The luminance weights of a working space.
 * @param {number} space_code
 * @returns {Float64Array}
 */
export function color_luma(space_code) {
    const ret = wasm.color_luma(space_code);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * One weight per wavelength that reproduces r, g, b in the working space.
 * @param {number} r
 * @param {number} g
 * @param {number} b
 * @param {Float64Array} lambdas
 * @param {number} space_code
 * @returns {Float64Array}
 */
export function color_rgb_to_spectrum_weights(r, g, b, lambdas, space_code) {
    const ptr0 = passArrayF64ToWasm0(lambdas, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.color_rgb_to_spectrum_weights(r, g, b, ptr0, len0, space_code);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * The r, g, b weights of each wavelength, three numbers per wavelength; `lambdas` holds one wavelength or more.
 * @param {Float64Array} lambdas
 * @param {number} space_code
 * @returns {Float64Array}
 */
export function color_spectral_rgb_weights(lambdas, space_code) {
    const ptr0 = passArrayF64ToWasm0(lambdas, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.color_spectral_rgb_weights(ptr0, len0, space_code);
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * `count` wavelengths in nanometers over 400 to 700; count is 1 or more.
 * @param {number} count
 * @returns {Float64Array}
 */
export function color_wavelength_samples(count) {
    const ret = wasm.color_wavelength_samples(count);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * The constants core/contaminationpresets.js exports, as JSON text: the fields a preset sets and, per preset, its label, note, and values.
 * @returns {string}
 */
export function contaminationpresets_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.contaminationpresets_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The name of the preset a contamination section given as JSON text matches, "clean" when every component is off, or "custom".
 * @param {string} contamination_json
 * @returns {string}
 */
export function contaminationpresets_preset_of(contamination_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(contamination_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.contaminationpresets_preset_of(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * The contamination section given as JSON text with a preset's fields set on both elements, as JSON text.
 * @param {string} contamination_json
 * @param {string} name
 * @returns {string}
 */
export function contaminationpresets_with_preset(contamination_json, name) {
    let deferred4_0;
    let deferred4_1;
    try {
        const ptr0 = passStringToWasm0(contamination_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.contaminationpresets_with_preset(ptr0, len0, ptr1, len1);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * The cone of a wavy wall path as ten numbers, or undefined for any other path (`coneTilts`).
 * @param {LensHandle} lens
 * @param {string | null} [path_json]
 * @returns {Float64Array | undefined}
 */
export function cutoff_cone_tilts(lens, path_json) {
    _assertClass(lens, LensHandle);
    var ptr0 = isLikeNone(path_json) ? 0 : passStringToWasm0(path_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.cutoff_cone_tilts(lens.__wbg_ptr, ptr0, len0);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    let v2;
    if (ret[0] !== 0) {
        v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    }
    return v2;
}

/**
 * The constants of core/cutoff.js as JSON text.
 * @returns {string}
 */
export function cutoff_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.cutoff_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The probe context and iris opening of a rig (`fieldContext`).
 * @param {string} rig_json
 * @returns {any}
 */
export function cutoff_field_context(rig_json) {
    const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.cutoff_field_context(ptr0, len0);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return takeFromExternrefTable0(ret[0]);
}

/**
 * The field angle of a unit direction as [theta, tan, axis x, axis y, slope x, slope y, k, w], or undefined (`fieldOfDirection`).
 * @param {number} x
 * @param {number} y
 * @param {number} z
 * @returns {Float64Array | undefined}
 */
export function cutoff_field_of_direction(x, y, z) {
    const ret = wasm.cutoff_field_of_direction(x, y, z);
    let v1;
    if (ret[0] !== 0) {
        v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    }
    return v1;
}

/**
 * The fit of a probe at an iris radius, without its probe and throughput, or null (`fitField`); `throughput` null or undefined fits the geometry alone.
 * @param {any} probe
 * @param {number} iris_radius
 * @param {any} throughput
 * @returns {any}
 */
export function cutoff_fit_field(probe, iris_radius, throughput) {
    const ret = wasm.cutoff_fit_field(probe, iris_radius, throughput);
    return ret;
}

/**
 * The direct path's ledger block at a field slope (`ledgerBlock`).
 * @param {LensHandle} lens
 * @param {any} ctx
 * @param {number} tan
 * @returns {any}
 */
export function cutoff_ledger_block(lens, ctx, tan) {
    _assertClass(lens, LensHandle);
    const ret = wasm.cutoff_ledger_block(lens.__wbg_ptr, ctx, tan);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return takeFromExternrefTable0(ret[0]);
}

/**
 * The encounter indices the rim loss ledger counts from, for a sequence of encounters given as surface, flags (1 reflect, 2 forward), and order per encounter (`ledgerEncounters`).
 * @param {LensHandle} lens
 * @param {Int32Array} sequence
 * @returns {any}
 */
export function cutoff_ledger_encounters(lens, sequence) {
    _assertClass(lens, LensHandle);
    const ptr0 = passArray32ToWasm0(sequence, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.cutoff_ledger_encounters(lens.__wbg_ptr, ptr0, len0);
    return ret;
}

/**
 * The throughputs the rim loss ledger weights its samples by (`ledgerThroughput`).
 * @param {LensHandle} lens
 * @param {string | null | undefined} path_json
 * @param {any} ctx
 * @param {any} probe
 * @param {any} block
 * @returns {Float64Array}
 */
export function cutoff_ledger_throughput(lens, path_json, ctx, probe, block) {
    _assertClass(lens, LensHandle);
    var ptr0 = isLikeNone(path_json) ? 0 : passStringToWasm0(path_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.cutoff_ledger_throughput(lens.__wbg_ptr, ptr0, len0, ctx, probe, block);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * The geometry probe of a path at a field slope (`probeFieldGeometry`).
 * @param {LensHandle} lens
 * @param {string | null | undefined} path_json
 * @param {any} ctx
 * @param {number} tan
 * @returns {any}
 */
export function cutoff_probe_geometry(lens, path_json, ctx, tan) {
    _assertClass(lens, LensHandle);
    var ptr0 = isLikeNone(path_json) ? 0 : passStringToWasm0(path_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.cutoff_probe_geometry(lens.__wbg_ptr, ptr0, len0, ctx, tan);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return takeFromExternrefTable0(ret[0]);
}

/**
 * The throughput of a probe's fine samples (`probeThroughput`).
 * @param {LensHandle} lens
 * @param {string | null | undefined} path_json
 * @param {any} ctx
 * @param {any} probe
 * @returns {Float64Array}
 */
export function cutoff_probe_throughput(lens, path_json, ctx, probe) {
    _assertClass(lens, LensHandle);
    var ptr0 = isLikeNone(path_json) ? 0 : passStringToWasm0(path_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    var len0 = WASM_VECTOR_LEN;
    const ret = wasm.cutoff_probe_throughput(lens.__wbg_ptr, ptr0, len0, ctx, probe);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * The paths a rig renders and their ghost ids (`rigPaths`), as JSON text {paths, ids}; a wall path is {wallAt, order} without reflectAt, as ghostPathOf in core/ghosts.js writes it.
 * @param {string} rig_json
 * @returns {string}
 */
export function cutoff_rig_paths(rig_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.cutoff_rig_paths(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The rim loss ledger of a probe, {encounters, iris}, or null (`rimLoss`).
 * @param {any} probe
 * @param {number} iris_radius
 * @param {any} throughput
 * @param {any} block
 * @returns {any}
 */
export function cutoff_rim_loss(probe, iris_radius, throughput, block) {
    const ret = wasm.cutoff_rim_loss(probe, iris_radius, throughput, block);
    return ret;
}

/**
 * The constants core/edgescatter.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function edgescatter_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.edgescatter_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The error function of Abramowitz and Stegun 7.1.26 (`erf`).
 * @param {number} x
 * @returns {number}
 */
export function edgescatter_erf(x) {
    const ret = wasm.edgescatter_erf(x);
    return ret;
}

/**
 * The hemispherical reflectance of a finish for light in a medium of index n (`finishReflectance`).
 * @param {string} finish
 * @param {number} n
 * @returns {number}
 */
export function edgescatter_finish_reflectance(finish, n) {
    const ptr0 = passStringToWasm0(finish, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.edgescatter_finish_reflectance(ptr0, len0, n);
    return ret;
}

/**
 * The part of a cut Gaussian footprint inside the frame (`frameFraction`).
 * @param {number} x
 * @param {number} y
 * @param {number} sigma
 * @param {number} hw
 * @param {number} hh
 * @returns {number}
 */
export function edgescatter_frame_fraction(x, y, sigma, hw, hh) {
    const ret = wasm.edgescatter_frame_fraction(x, y, sigma, hw, hh);
    return ret;
}

/**
 * The diffuse internal reflectance of a smooth interface between a medium of index n and air (`groundReflectance`).
 * @param {number} n
 * @returns {number}
 */
export function edgescatter_ground_reflectance(n) {
    const ret = wasm.edgescatter_ground_reflectance(n);
    return ret;
}

/**
 * The distance from every point (two numbers each) to its k-th nearest other point (`kthNeighborDistances`).
 * @param {Float64Array} points
 * @param {number} k
 * @returns {Float64Array}
 */
export function edgescatter_kth_neighbor_distances(points, k) {
    const ptr0 = passArrayF64ToWasm0(points, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.edgescatter_kth_neighbor_distances(ptr0, len0, k);
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * The k-th of m cosine weighted directions about a unit normal, rotated by `turn` radians (`lambertDirection`).
 * @param {number} nx
 * @param {number} ny
 * @param {number} nz
 * @param {number} k
 * @param {number} m
 * @param {number} turn
 * @returns {Float64Array}
 */
export function edgescatter_lambert_direction(nx, ny, nz, k, m, turn) {
    const ret = wasm.edgescatter_lambert_direction(nx, ny, nz, k, m, turn);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * The footprint standard deviation of every landed sample (`sampleSigmas`), from five numbers per sample: x, y, wavelength index, variance (0 when unknown), and an unused slot.
 * @param {Float64Array} samples
 * @param {number} neighbors
 * @param {number} floor
 * @returns {Float64Array}
 */
export function edgescatter_sample_sigmas(samples, neighbors, floor) {
    const ptr0 = passArrayF64ToWasm0(samples, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.edgescatter_sample_sigmas(ptr0, len0, neighbors, floor);
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * The mass of the normalized Gaussian inside the cut square (`splatMass`).
 * @returns {number}
 */
export function edgescatter_splat_mass() {
    const ret = wasm.edgescatter_splat_mass();
    return ret;
}

/**
 * The edge scatter splats of a rig for a list of emitters (`edgeScatterSplats`), as JSON text: {splats: [{x, y, sigma, rgb}], accounting}.
 * `pixel_area` 0 takes the sensor pixel area, and `cols` and `rows` 0 the rig's pattern layer.
 * @param {string} rig_json
 * @param {string} emitters_json
 * @param {number} pixel_area
 * @param {number} cols
 * @param {number} rows
 * @returns {string}
 */
export function edgescatter_splats(rig_json, emitters_json, pixel_area, cols, rows) {
    let deferred4_0;
    let deferred4_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(emitters_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.edgescatter_splats(ptr0, len0, ptr1, len1, pixel_area, cols, rows);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * The gain of the direct path of drawn emitters, from whether the starburst and the glare are enabled and their gains, the glare's fraction, and its veil.
 * @param {boolean} starburst_enabled
 * @param {number} starburst_gain
 * @param {boolean} glare_enabled
 * @param {number} glare_gain
 * @param {number} glare_fraction
 * @param {number} glare_veil
 * @returns {number}
 */
export function energy_drawn_primary_gain(starburst_enabled, starburst_gain, glare_enabled, glare_gain, glare_fraction, glare_veil) {
    const ret = wasm.energy_drawn_primary_gain(starburst_enabled, starburst_gain, glare_enabled, glare_gain, glare_fraction, glare_veil);
    return ret;
}

/**
 * The effective focal length of a rig's lens at a wavelength in nanometers, in millimeters.
 * @param {string} rig_json
 * @param {number} lambda_nm
 * @returns {number}
 */
export function focal_length(rig_json, lambda_nm) {
    const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.focal_length(ptr0, len0, lambda_nm);
    if (ret[2]) {
        throw takeFromExternrefTable0(ret[1]);
    }
    return ret[0];
}

/**
 * The constants core/ghosts.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function ghosts_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.ghosts_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The weight of a ghost pair's meshes on its own grid at a rendered peak energy.
 * @param {number} rendered
 * @param {number} min_energy
 * @param {number} fade_stops
 * @returns {number}
 */
export function ghosts_cull_fade(rendered, min_energy, fade_stops) {
    const ret = wasm.ghosts_cull_fade(rendered, min_energy, fade_stops);
    return ret;
}

/**
 * The grid size a drawn pair is traced at, from its extent in ghost layer pixels.
 * @param {number} grid_size
 * @param {number} extent_pixels
 * @param {number} cell_pixels
 * @returns {number}
 */
export function ghosts_lod_grid_size(grid_size, extent_pixels, cell_pixels) {
    const ret = wasm.ghosts_lod_grid_size(grid_size, extent_pixels, cell_pixels);
    return ret >>> 0;
}

/**
 * The path of a ghost id that needs no lens, as JSON text.
 * @param {string} id
 * @returns {string}
 */
export function ghosts_path(id) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(id, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.ghosts_path(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The two Cauchy coefficients [A, B] for index n at 587.6 nm and Abbe number v.
 * @param {number} n
 * @param {number} v
 * @returns {Float64Array}
 */
export function glass_cauchy_coefficients(n, v) {
    const ret = wasm.glass_cauchy_coefficients(n, v);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * The constants core/glass.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function glass_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.glass_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The problems of a `surface.glass` value given as JSON text, as a JSON array of strings; the text "undefined" stands for a missing value.
 * @param {string} glass_json
 * @returns {string}
 */
export function glass_errors(glass_json) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(glass_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.glass_errors(ptr0, len0);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * The refractive index of a glass at a wavelength in nanometers.
 * @param {number} kind
 * @param {number} c0
 * @param {number} c1
 * @param {number} c2
 * @param {number} c3
 * @param {number} c4
 * @param {number} c5
 * @param {number} lambda_nm
 * @returns {number}
 */
export function glass_index_at(kind, c0, c1, c2, c3, c4, c5, lambda_nm) {
    const ret = wasm.glass_index_at(kind, c0, c1, c2, c3, c4, c5, lambda_nm);
    return ret;
}

/**
 * [nd, vd] of a glass at the catalog d, F, and C lines.
 * @param {number} kind
 * @param {number} c0
 * @param {number} c1
 * @param {number} c2
 * @param {number} c3
 * @param {number} c4
 * @param {number} c5
 * @returns {Float64Array}
 */
export function glass_nd_vd(kind, c0, c1, c2, c3, c4, c5) {
    const ret = wasm.glass_nd_vd(kind, c0, c1, c2, c3, c4, c5);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * The Sellmeier index for coefficients B1, B2, B3, C1, C2, C3 at a wavelength in nanometers.
 * @param {number} b1
 * @param {number} b2
 * @param {number} b3
 * @param {number} c1
 * @param {number} c2
 * @param {number} c3
 * @param {number} lambda_nm
 * @returns {number}
 */
export function glass_sellmeier_index(b1, b2, b3, c1, c2, c3, lambda_nm) {
    const ret = wasm.glass_sellmeier_index(b1, b2, b3, c1, c2, c3, lambda_nm);
    return ret;
}

/**
 * The area of the iris opening in stop UV units.
 * @param {number} blades
 * @param {number} rotation
 * @param {number} roundness
 * @param {number} scale
 * @returns {number}
 */
export function iris_area(blades, rotation, roundness, scale) {
    const ret = wasm.iris_area(blades, rotation, roundness, scale);
    return ret;
}

/**
 * The radius of the iris edge at polar angle phi in stop UV units.
 * @param {number} blades
 * @param {number} rotation
 * @param {number} roundness
 * @param {number} scale
 * @param {number} phi
 * @returns {number}
 */
export function iris_edge_radius(blades, rotation, roundness, scale, phi) {
    const ret = wasm.iris_edge_radius(blades, rotation, roundness, scale, phi);
    return ret;
}

/**
 * The iris radius in stop UV units for an f-number, from the focal length and the entrance pupil radius of the paraxial trace.
 * @param {number} efl
 * @param {number} entrance_pupil_radius
 * @param {number} f_number
 * @returns {number}
 */
export function iris_scale(efl, entrance_pupil_radius, f_number) {
    const ret = wasm.iris_scale(efl, entrance_pupil_radius, f_number);
    return ret;
}

/**
 * The module's name and version.
 * @returns {string}
 */
export function lensed_version() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.lensed_version();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * Upgrades a rig document given as JSON text to the current schema version and returns it as JSON text.
 * @param {string} rig_json
 * @returns {string}
 */
export function migrate_rig(rig_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.migrate_rig(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Normalizes a rig document given as JSON text and returns the normalized document as JSON text.
 * @param {string} rig_json
 * @returns {string}
 */
export function normalize_rig(rig_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.normalize_rig(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Traces the paraxial rays of a rig's lens at a wavelength in nanometers and returns the result as JSON text.
 * @param {string} rig_json
 * @param {number} lambda_nm
 * @returns {string}
 */
export function paraxial(rig_json, lambda_nm) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.paraxial(ptr0, len0, lambda_nm);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The constants core/prescription.js exports that the Rust core holds, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function prescription_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.prescription_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * Parses a pbrt lens file into rig surfaces, as a JSON array.
 * @param {string} text
 * @returns {string}
 */
export function prescription_from_pbrt(text) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.prescription_from_pbrt(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Parses the surface table of a Zemax .zmx file, decoded to a string, into rig surfaces, as a JSON array.
 * @param {string} text
 * @returns {string}
 */
export function prescription_from_zemax_text(text) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(text, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.prescription_from_zemax_text(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Writes rig surfaces given as a JSON array as a pbrt lens file.
 * @param {string} surfaces_json
 * @returns {string}
 */
export function prescription_to_pbrt(surfaces_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(surfaces_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.prescription_to_pbrt(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Panics with the message, for the test of the panic hook.
 * @param {string} message
 */
export function raise_panic(message) {
    const ptr0 = passStringToWasm0(message, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    wasm.raise_panic(ptr0, len0);
}

/**
 * The walls a barrel stands for, as a JSON array, on laid out surfaces given as a JSON array, for a sensor of a width, a height, and a plane z in millimeters.
 * @param {string} surfaces_json
 * @param {number} sensor_width
 * @param {number} sensor_height
 * @param {number} sensor_z
 * @param {string} barrel_json
 * @returns {string}
 */
export function rig_barrel_walls(surfaces_json, sensor_width, sensor_height, sensor_z, barrel_json) {
    let deferred4_0;
    let deferred4_1;
    try {
        const ptr0 = passStringToWasm0(surfaces_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(barrel_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.rig_barrel_walls(ptr0, len0, sensor_width, sensor_height, sensor_z, ptr1, len1);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * The constants core/rig.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function rig_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.rig_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The default rig document as JSON text.
 * @returns {string}
 */
export function rig_default() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.rig_default();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The default contamination of one element as JSON text; seeds start at `seed`.
 * @param {number} seed
 * @returns {string}
 */
export function rig_element_contamination(seed) {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.rig_element_contamination(seed);
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * Normalizes a rig document given as JSON text and returns JSON text: {rig, sensorPlane, hoodAperture, irisFace, wallsFromBarrel}.
 * @param {string} rig_json
 * @returns {string}
 */
export function rig_normalize(rig_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rig_normalize(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The surfaces of the plates of sensor.stack in front of a sensor at z `sensor_z`, as a JSON array, for the sensor section given as JSON text.
 * @param {string} sensor_json
 * @param {number} sensor_z
 * @returns {string}
 */
export function rig_stack_surfaces(sensor_json, sensor_z) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(sensor_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rig_stack_surfaces(ptr0, len0, sensor_z);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Validates a rig document given as JSON text and returns {ok, errors, warnings} as JSON text.
 * @param {string} rig_json
 * @returns {string}
 */
export function rig_validate(rig_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.rig_validate(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The air gap a wall that starts at `z_start_mm` lies in, for the vertex z of each surface: the index of the surface that begins the gap, or -1 before the first surface.
 * @param {Float64Array} vertex_z
 * @param {number} z_start_mm
 * @returns {number}
 */
export function rig_wall_gap(vertex_z, z_start_mm) {
    const ptr0 = passArrayF64ToWasm0(vertex_z, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.rig_wall_gap(ptr0, len0, z_start_mm);
    return ret;
}

/**
 * The constants core/scene.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function scene_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.scene_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The default scene document as JSON text.
 * @returns {string}
 */
export function scene_default() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.scene_default();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The default manual emitter as JSON text.
 * @returns {string}
 */
export function scene_default_manual_emitter() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.scene_default_manual_emitter();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * Normalizes a scene document given as JSON text and returns JSON text: {scene, parts}, with parts what normalizeRig attaches to the lens of an inline rig, or null.
 * @param {string} scene_json
 * @returns {string}
 */
export function scene_normalize(scene_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(scene_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.scene_normalize(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Validates a scene document given as JSON text and returns {ok, errors, warnings} as JSON text.
 * @param {string} scene_json
 * @returns {string}
 */
export function scene_validate(scene_json) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(scene_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.scene_validate(ptr0, len0);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * The count of numbers the scratch block holds.
 * @returns {number}
 */
export function scratch_len() {
    const ret = wasm.scratch_len();
    return ret >>> 0;
}

/**
 * The address of the scratch block in the module's memory.
 * @returns {number}
 */
export function scratch_ptr() {
    const ret = wasm.scratch_ptr();
    return ret >>> 0;
}

/**
 * The sensor x in millimeters of a column.
 * @param {number} width
 * @param {number} cols
 * @param {number} col
 * @returns {number}
 */
export function sensor_col_to_point(width, cols, col) {
    const ret = wasm.sensor_col_to_point(width, cols, col);
    return ret;
}

/**
 * The constants core/sensor.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function sensor_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.sensor_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The vertex curvature of a surface in the x z section or the y z section.
 * @param {number} kind
 * @param {number} radius
 * @param {number} radius_x
 * @param {number} radius_y
 * @param {number} axis
 * @param {number} a2
 * @param {boolean} x_section
 * @returns {number}
 */
export function sensor_curvature(kind, radius, radius_x, radius_y, axis, a2, x_section) {
    const ret = wasm.sensor_curvature(kind, radius, radius_x, radius_y, axis, a2, x_section);
    return ret;
}

/**
 * The paraxial ray [y, nu] after surfaces from..to-1, for surfaces given as seven numbers each and the index of each medium.
 * @param {Float64Array} surfaces
 * @param {Float64Array} n
 * @param {number} from
 * @param {number} to
 * @param {number} y
 * @param {number} nu
 * @param {boolean} x_section
 * @returns {Float64Array}
 */
export function sensor_paraxial_segment(surfaces, n, from, to, y, nu, x_section) {
    const ptr0 = passArrayF64ToWasm0(surfaces, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(n, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.sensor_paraxial_segment(ptr0, len0, ptr1, len1, from, to, y, nu, x_section);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v3;
}

/**
 * The sensor height in millimeters for a frame of cols by rows pixels over a sensor `width` millimeters wide.
 * @param {number} width
 * @param {number} cols
 * @param {number} rows
 * @param {number} squeeze
 * @param {boolean} desqueezed_plate
 * @returns {number}
 */
export function sensor_plate_height(width, cols, rows, squeeze, desqueezed_plate) {
    const ret = wasm.sensor_plate_height(width, cols, rows, squeeze, desqueezed_plate);
    return ret;
}

/**
 * The column of a sensor x in millimeters.
 * @param {number} width
 * @param {number} cols
 * @param {number} x
 * @returns {number}
 */
export function sensor_point_to_col(width, cols, x) {
    const ret = wasm.sensor_point_to_col(width, cols, x);
    return ret;
}

/**
 * The row of a sensor y in millimeters.
 * @param {number} height
 * @param {number} rows
 * @param {number} y
 * @returns {number}
 */
export function sensor_point_to_row(height, rows, y) {
    const ret = wasm.sensor_point_to_row(height, rows, y);
    return ret;
}

/**
 * The sensor y in millimeters of a row.
 * @param {number} height
 * @param {number} rows
 * @param {number} row
 * @returns {number}
 */
export function sensor_row_to_point(height, rows, row) {
    const ret = wasm.sensor_row_to_point(height, rows, row);
    return ret;
}

/**
 * Where a direction falls on the frame (`fieldPosition`), for the image scale efl (down) and eflX (across), a sensor of width by height mm, and sources.overscan: [has sensor point, x, y, horizontal degrees, vertical degrees, field degrees, in frame, in overscan].
 * @param {number} dx
 * @param {number} dy
 * @param {number} dz
 * @param {number} efl
 * @param {number} efl_x
 * @param {number} width
 * @param {number} height
 * @param {number} overscan
 * @returns {Float64Array}
 */
export function sources_field_position(dx, dy, dz, efl, efl_x, width, height, overscan) {
    const ret = wasm.sources_field_position(dx, dy, dz, efl, efl_x, width, height, overscan);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * The emitters of a 3D scene moved from the camera's center to the lens frame (`fromEntrancePupil`), as four numbers each (direction and distance, NaN for none) in and out; an empty result when the rig's entrance pupil offset leaves every emitter as it is.
 * @param {string} rig_json
 * @param {Float64Array} emitters
 * @returns {Float64Array}
 */
export function sources_from_entrance_pupil(rig_json, emitters) {
    const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(emitters, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.sources_from_entrance_pupil(ptr0, len0, ptr1, len1);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v3;
}

/**
 * Extracts emitters from a linear RGB plate of width by height pixels (`emittersFromLuminance`) and returns them as JSON text.
 * @param {string} rig_json
 * @param {number} width
 * @param {number} height
 * @param {Float32Array} data
 * @returns {string}
 */
export function sources_from_luminance(rig_json, width, height, data) {
    let deferred4_0;
    let deferred4_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF32ToWasm0(data, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ret = wasm.sources_from_luminance(ptr0, len0, width, height, ptr1, len1);
        var ptr3 = ret[0];
        var len3 = ret[1];
        if (ret[3]) {
            ptr3 = 0; len3 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred4_0 = ptr3;
        deferred4_1 = len3;
        return getStringFromWasm0(ptr3, len3);
    } finally {
        wasm.__wbindgen_free(deferred4_0, deferred4_1, 1);
    }
}

/**
 * Extracts emitters from a world position pass and a color pass of width by height pixels (`emittersFromPositions`) and returns them as JSON text; `camera_to_world` holds 16 numbers, row major.
 * @param {string} rig_json
 * @param {number} width
 * @param {number} height
 * @param {Float32Array} positions
 * @param {number} position_width
 * @param {number} position_height
 * @param {Float32Array} colors
 * @param {Float64Array} camera_to_world
 * @returns {string}
 */
export function sources_from_positions(rig_json, width, height, positions, position_width, position_height, colors, camera_to_world) {
    let deferred6_0;
    let deferred6_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passArrayF32ToWasm0(positions, wasm.__wbindgen_malloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passArrayF32ToWasm0(colors, wasm.__wbindgen_malloc);
        const len2 = WASM_VECTOR_LEN;
        const ptr3 = passArrayF64ToWasm0(camera_to_world, wasm.__wbindgen_malloc);
        const len3 = WASM_VECTOR_LEN;
        const ret = wasm.sources_from_positions(ptr0, len0, width, height, ptr1, len1, position_width, position_height, ptr2, len2, ptr3, len3);
        var ptr5 = ret[0];
        var len5 = ret[1];
        if (ret[3]) {
            ptr5 = 0; len5 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred6_0 = ptr5;
        deferred6_1 = len5;
        return getStringFromWasm0(ptr5, len5);
    } finally {
        wasm.__wbindgen_free(deferred6_0, deferred6_1, 1);
    }
}

/**
 * The image scale [across, down] in mm of a rig for a source at `distance_mm`, NaN for infinity (`imageScale` in core/sources.js, lensed_core::sensor::image_scale).
 * @param {string} rig_json
 * @param {number} distance_mm
 * @returns {Float64Array}
 */
export function sources_image_scale(rig_json, distance_mm) {
    const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.sources_image_scale(ptr0, len0, distance_mm);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * The emitter of a disk of `radius_px` pixels around continuous plate pixel (col, row) (`platePixelEmitter`), as JSON text.
 * @param {string} rig_json
 * @param {number} width
 * @param {number} height
 * @param {number} col
 * @param {number} row
 * @param {number} radius_px
 * @param {number} r
 * @param {number} g
 * @param {number} b
 * @returns {string}
 */
export function sources_plate_pixel_emitter(rig_json, width, height, col, row, radius_px, r, g, b) {
    let deferred3_0;
    let deferred3_1;
    try {
        const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.sources_plate_pixel_emitter(ptr0, len0, width, height, col, row, radius_px, r, g, b);
        var ptr2 = ret[0];
        var len2 = ret[1];
        if (ret[3]) {
            ptr2 = 0; len2 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred3_0 = ptr2;
        deferred3_1 = len2;
        return getStringFromWasm0(ptr2, len2);
    } finally {
        wasm.__wbindgen_free(deferred3_0, deferred3_1, 1);
    }
}

/**
 * Which plate emitters `mergeSceneSources` keeps: 1 or 0 per plate emitter, from their directions (three numbers each) and each scene emitter's direction and angular radius (four numbers each).
 * @param {Float64Array} plate_dirs
 * @param {Float64Array} scene
 * @param {number} radius_deg
 * @returns {Uint8Array}
 */
export function sources_scene_keeps(plate_dirs, scene, radius_deg) {
    const ptr0 = passArrayF64ToWasm0(plate_dirs, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(scene, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.sources_scene_keeps(ptr0, len0, ptr1, len1, radius_deg);
    var v3 = getArrayU8FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    return v3;
}

/**
 * The band of every sample in nanometers, two numbers per sample.
 * @param {Float64Array} lambdas
 * @returns {Float64Array}
 */
export function spectra_bands(lambdas) {
    const ptr0 = passArrayF64ToWasm0(lambdas, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.spectra_bands(ptr0, len0);
    var v2 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v2;
}

/**
 * The constants core/spectra.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function spectra_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.spectra_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The color of the one color layers of an emitter of radiance r, g, b with a preset spectrum, three numbers; `lambdas` holds one wavelength or more.
 * @param {number} r
 * @param {number} g
 * @param {number} b
 * @param {string} name
 * @param {Float64Array} lambdas
 * @param {number} space_code
 * @returns {Float64Array}
 */
export function spectra_emitter_layer_color(r, g, b, name, lambdas, space_code) {
    const ptr0 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(lambdas, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.spectra_emitter_layer_color(r, g, b, ptr0, len0, ptr1, len1, space_code);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v3;
}

/**
 * One weight per sample for an emitter of radiance r, g, b with a preset spectrum; `lambdas` holds one wavelength or more.
 * @param {number} r
 * @param {number} g
 * @param {number} b
 * @param {string} name
 * @param {Float64Array} lambdas
 * @param {number} space_code
 * @returns {Float64Array}
 */
export function spectra_emitter_spectrum_weights(r, g, b, name, lambdas, space_code) {
    const ptr0 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(lambdas, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.spectra_emitter_spectrum_weights(r, g, b, ptr0, len0, ptr1, len1, space_code);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v3;
}

/**
 * The mean relative power of a preset over each sample's band.
 * @param {string} name
 * @param {Float64Array} lambdas
 * @returns {Float64Array}
 */
export function spectra_preset_band_power(name, lambdas) {
    const ptr0 = passStringToWasm0(name, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(lambdas, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.spectra_preset_band_power(ptr0, len0, ptr1, len1);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v3 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v3;
}

/**
 * Runs when the module is instantiated: installs the panic hook.
 */
export function start() {
    wasm.start();
}

/**
 * Returns the text of the last panic and forgets it, or undefined when there was none.
 * @returns {string | undefined}
 */
export function take_panic() {
    const ret = wasm.take_panic();
    let v1;
    if (ret[0] !== 0) {
        v1 = getStringFromWasm0(ret[0], ret[1]);
        wasm.__wbindgen_free(ret[0], ret[1] * 1, 1);
    }
    return v1;
}

/**
 * The constants core/trace.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function trace_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.trace_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * Writes Rs and Rp of an uncoated interface.
 * @param {number} n1
 * @param {number} n2
 * @param {number} cos_i
 * @param {number} lambda_nm
 * @param {boolean} from_outer
 */
export function trace_fresnel_sp_bare(n1, n2, cos_i, lambda_nm, from_outer) {
    wasm.trace_fresnel_sp_bare(n1, n2, cos_i, lambda_nm, from_outer);
}

/**
 * The ray parameter at which a ray from inside a coaxial cylinder of radius r leaves it, or -1.
 * @param {number} r
 * @param {number} ox
 * @param {number} oy
 * @param {number} oz
 * @param {number} dx
 * @param {number} dy
 * @param {number} dz
 * @returns {number}
 */
export function trace_intersect_wall(r, ox, oy, oz, dx, dy, dz) {
    const ret = wasm.trace_intersect_wall(r, ox, oy, oz, dx, dy, dz);
    return ret;
}

/**
 * The reflectance of an enabled IR cut filter at a wavelength in nanometers.
 * @param {number} ir_reflectance
 * @param {number} edge_nm
 * @param {number} width_nm
 * @param {number} lambda_nm
 * @returns {number}
 */
export function trace_ir_cut_reflectance(ir_reflectance, edge_nm, width_nm, lambda_nm) {
    const ret = wasm.trace_ir_cut_reflectance(ir_reflectance, edge_nm, width_nm, lambda_nm);
    return ret;
}

/**
 * Writes the point where a ray crosses the plane z and returns true, or returns false when it never does.
 * @param {number} px
 * @param {number} py
 * @param {number} pz
 * @param {number} dx
 * @param {number} dy
 * @param {number} dz
 * @param {number} z
 * @returns {boolean}
 */
export function trace_propagate_to_z(px, py, pz, dx, dy, dz, z) {
    const ret = wasm.trace_propagate_to_z(px, py, pz, dx, dy, dz, z);
    return ret !== 0;
}

/**
 * Writes the reflected direction.
 * @param {number} dx
 * @param {number} dy
 * @param {number} dz
 * @param {number} nx
 * @param {number} ny
 * @param {number} nz
 */
export function trace_reflect(dx, dy, dz, nx, ny, nz) {
    wasm.trace_reflect(dx, dy, dz, nx, ny, nz);
}

/**
 * Writes the refracted direction and returns true, or returns false on total internal reflection.
 * @param {number} dx
 * @param {number} dy
 * @param {number} dz
 * @param {number} nx
 * @param {number} ny
 * @param {number} nz
 * @param {number} n1
 * @param {number} n2
 * @returns {boolean}
 */
export function trace_refract(dx, dy, dz, nx, ny, nz, n1, n2) {
    const ret = wasm.trace_refract(dx, dy, dz, nx, ny, nz, n1, n2);
    return ret !== 0;
}

/**
 * The reflectance of a sensor plane at a wavelength in nanometers, with its IR cut filter on or off.
 * @param {number} reflectance
 * @param {boolean} ir_enabled
 * @param {number} ir_reflectance
 * @param {number} edge_nm
 * @param {number} width_nm
 * @param {number} lambda_nm
 * @returns {number}
 */
export function trace_sensor_reflectance(reflectance, ir_enabled, ir_reflectance, edge_nm, width_nm, lambda_nm) {
    const ret = wasm.trace_sensor_reflectance(reflectance, ir_enabled, ir_reflectance, edge_nm, width_nm, lambda_nm);
    return ret;
}

/**
 * The largest radius over the wall radius on the leg from a to b inside the wall's z range, or 0.
 * @param {number} radius_mm
 * @param {number} z_start_mm
 * @param {number} z_end_mm
 * @param {number} ax
 * @param {number} ay
 * @param {number} az
 * @param {number} bx
 * @param {number} by
 * @param {number} bz
 * @param {boolean} skip_a
 * @param {boolean} skip_b
 * @returns {number}
 */
export function trace_wall_leg_ratio(radius_mm, z_start_mm, z_end_mm, ax, ay, az, bx, by, bz, skip_a, skip_b) {
    const ret = wasm.trace_wall_leg_ratio(radius_mm, z_start_mm, z_end_mm, ax, ay, az, bx, by, bz, skip_a, skip_b);
    return ret;
}

/**
 * Writes Rs and Rp of a wall of a normal incidence reflectance and an rms roughness at an incidence cosine and a wavelength.
 * @param {number} reflectance
 * @param {number} roughness_nm
 * @param {number} cos_i
 * @param {number} lambda_nm
 */
export function trace_wall_reflectance_sp(reflectance, roughness_nm, cos_i, lambda_nm) {
    wasm.trace_wall_reflectance_sp(reflectance, roughness_nm, cos_i, lambda_nm);
}

/**
 * The angle in radians between two unit vectors (`angleBetween`).
 * @param {number} ax
 * @param {number} ay
 * @param {number} az
 * @param {number} bx
 * @param {number} by
 * @param {number} bz
 * @returns {number}
 */
export function track_angle_between(ax, ay, az, bx, by, bz) {
    const ret = wasm.track_angle_between(ax, ay, az, bx, by, bz);
    return ret;
}

/**
 * The minimum cost assignment of an n by n cost matrix given row major (`assign`): per row, the assigned column.
 * @param {number} n
 * @param {Float64Array} cost
 * @returns {Int32Array}
 */
export function track_assign(n, cost) {
    const ptr0 = passArrayF64ToWasm0(cost, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.track_assign(n, ptr0, len0);
    var v2 = getArrayI32FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
    return v2;
}

/**
 * The indices of the backward pass's emitters (JSON text) that a frame of a sequence adds to its forward list, given as flat directions (`trackSequence`).
 * @param {Float64Array} forward_dirs
 * @param {string} backward_json
 * @param {string} rig_json
 * @returns {Uint32Array}
 */
export function track_backward_extras(forward_dirs, backward_json, rig_json) {
    const ptr0 = passArrayF64ToWasm0(forward_dirs, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passStringToWasm0(backward_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len1 = WASM_VECTOR_LEN;
    const ptr2 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len2 = WASM_VECTOR_LEN;
    const ret = wasm.track_backward_extras(ptr0, len0, ptr1, len1, ptr2, len2);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v4 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
    return v4;
}

/**
 * The gain of a carried source's radiance after `carried_frames` frames (`carryFade`).
 * @param {number} carried_frames
 * @param {number} fade_start_frames
 * @param {number} max_carry_frames
 * @returns {number}
 */
export function track_carry_fade(carried_frames, fade_start_frames, max_carry_frames) {
    const ret = wasm.track_carry_fade(carried_frames, fade_start_frames, max_carry_frames);
    return ret;
}

/**
 * The constants of core/track.js as JSON text.
 * @returns {string}
 */
export function track_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.track_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The paths the renderer draws for a rig, as indices into its paths (`drawnPathIndices`).
 * @param {string} rig_json
 * @returns {Uint32Array}
 */
export function track_drawn_path_indices(rig_json) {
    const ptr0 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
    const len0 = WASM_VECTOR_LEN;
    const ret = wasm.track_drawn_path_indices(ptr0, len0);
    if (ret[3]) {
        throw takeFromExternrefTable0(ret[2]);
    }
    var v2 = getArrayU32FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
    return v2;
}

/**
 * Matches predicted directions to detected directions, both flat (`matchDirections`): per prediction, the detection index or -1.
 * @param {Float64Array} predicted
 * @param {Float64Array} detected
 * @param {number} gate
 * @returns {Int32Array}
 */
export function track_match_directions(predicted, detected, gate) {
    const ptr0 = passArrayF64ToWasm0(predicted, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(detected, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ret = wasm.track_match_directions(ptr0, len0, ptr1, len1, gate);
    var v3 = getArrayI32FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 4, 4);
    return v3;
}

/**
 * The unit vector v rotated by the rotation vector w (`rotate`).
 * @param {number} vx
 * @param {number} vy
 * @param {number} vz
 * @param {number} wx
 * @param {number} wy
 * @param {number} wz
 * @returns {Float64Array}
 */
export function track_rotate(vx, vy, vz, wx, wy, wz) {
    const ret = wasm.track_rotate(vx, vy, vz, wx, wy, wz);
    var v1 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
    wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    return v1;
}

/**
 * The angular velocity most tracks share, or undefined (`sharedMotion`): the previous directions flat, the step velocities flat with NaN for a track without one, and the detections flat.
 * @param {Float64Array} previous_dirs
 * @param {Float64Array} step_velocity
 * @param {Float64Array} detected
 * @param {number} search
 * @param {number} gate
 * @param {number} dt
 * @returns {Float64Array | undefined}
 */
export function track_shared_motion(previous_dirs, step_velocity, detected, search, gate, dt) {
    const ptr0 = passArrayF64ToWasm0(previous_dirs, wasm.__wbindgen_malloc);
    const len0 = WASM_VECTOR_LEN;
    const ptr1 = passArrayF64ToWasm0(step_velocity, wasm.__wbindgen_malloc);
    const len1 = WASM_VECTOR_LEN;
    const ptr2 = passArrayF64ToWasm0(detected, wasm.__wbindgen_malloc);
    const len2 = WASM_VECTOR_LEN;
    const ret = wasm.track_shared_motion(ptr0, len0, ptr1, len1, ptr2, len2, search, gate, dt);
    let v4;
    if (ret[0] !== 0) {
        v4 = getArrayF64FromWasm0(ret[0], ret[1]).slice();
        wasm.__wbindgen_free(ret[0], ret[1] * 8, 8);
    }
    return v4;
}

/**
 * One tracking step with the field cutoff of `table` (`trackEmitters`): the previous frame's tracked emitters (JSON text) with the id the next new track gets, and the current detections (JSON text); returns the state {emitters, nextTrackId, sharedVelocity} as JSON text.
 * @param {string} previous_json
 * @param {number} next_track_id
 * @param {string} current_json
 * @param {string} rig_json
 * @param {number} dt
 * @param {FieldTableHandle} table
 * @returns {string}
 */
export function track_step(previous_json, next_track_id, current_json, rig_json, dt, table) {
    let deferred5_0;
    let deferred5_1;
    try {
        const ptr0 = passStringToWasm0(previous_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(current_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len2 = WASM_VECTOR_LEN;
        _assertClass(table, FieldTableHandle);
        const ret = wasm.track_step(ptr0, len0, next_track_id, ptr1, len1, ptr2, len2, dt, table.__wbg_ptr);
        var ptr4 = ret[0];
        var len4 = ret[1];
        if (ret[3]) {
            ptr4 = 0; len4 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred5_0 = ptr4;
        deferred5_1 = len4;
        return getStringFromWasm0(ptr4, len4);
    } finally {
        wasm.__wbindgen_free(deferred5_0, deferred5_1, 1);
    }
}

/**
 * One tracking step without the field cutoff (`trackEmitters` with options.cutoff false), as track_step returns it.
 * @param {string} previous_json
 * @param {number} next_track_id
 * @param {string} current_json
 * @param {string} rig_json
 * @param {number} dt
 * @returns {string}
 */
export function track_step_without_cutoff(previous_json, next_track_id, current_json, rig_json, dt) {
    let deferred5_0;
    let deferred5_1;
    try {
        const ptr0 = passStringToWasm0(previous_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ptr1 = passStringToWasm0(current_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len1 = WASM_VECTOR_LEN;
        const ptr2 = passStringToWasm0(rig_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len2 = WASM_VECTOR_LEN;
        const ret = wasm.track_step_without_cutoff(ptr0, len0, next_track_id, ptr1, len1, ptr2, len2, dt);
        var ptr4 = ret[0];
        var len4 = ret[1];
        if (ret[3]) {
            ptr4 = 0; len4 = 0;
            throw takeFromExternrefTable0(ret[2]);
        }
        deferred5_0 = ptr4;
        deferred5_1 = len4;
        return getStringFromWasm0(ptr4, len4);
    } finally {
        wasm.__wbindgen_free(deferred5_0, deferred5_1, 1);
    }
}

/**
 * The constants core/usdcamera.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function usdcamera_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.usdcamera_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * The report of a camera's samples given as a JSON array against a lens focal length in millimeters, as JSON text.
 * @param {string} samples_json
 * @param {number} lens_efl_mm
 * @param {number} scene_unit_to_mm
 * @returns {string}
 */
export function usdcamera_lens_report(samples_json, lens_efl_mm, scene_unit_to_mm) {
    let deferred2_0;
    let deferred2_1;
    try {
        const ptr0 = passStringToWasm0(samples_json, wasm.__wbindgen_malloc, wasm.__wbindgen_realloc);
        const len0 = WASM_VECTOR_LEN;
        const ret = wasm.usdcamera_lens_report(ptr0, len0, lens_efl_mm, scene_unit_to_mm);
        deferred2_0 = ret[0];
        deferred2_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred2_0, deferred2_1, 1);
    }
}

/**
 * The Bessel function of the first kind of integer order m at x.
 * @param {number} m
 * @param {number} x
 * @returns {number}
 */
export function wallsurface_bessel_j(m, x) {
    const ret = wasm.wallsurface_bessel_j(m, x);
    return ret;
}

/**
 * The number of noise lattice cells around the circumference of a wall.
 * @param {number} radius_mm
 * @param {number} waviness_mm
 * @returns {number}
 */
export function wallsurface_cells(radius_mm, waviness_mm) {
    const ret = wasm.wallsurface_cells(radius_mm, waviness_mm);
    return ret >>> 0;
}

/**
 * The constants core/wallsurface.js exports, as JSON text, for the test that compares the two.
 * @returns {string}
 */
export function wallsurface_constants() {
    let deferred1_0;
    let deferred1_1;
    try {
        const ret = wasm.wallsurface_constants();
        deferred1_0 = ret[0];
        deferred1_1 = ret[1];
        return getStringFromWasm0(ret[0], ret[1]);
    } finally {
        wasm.__wbindgen_free(deferred1_0, deferred1_1, 1);
    }
}

/**
 * Writes the direction and the weight of groove order m of a wall and returns true, or returns false when the order is evanescent.
 * @param {number} groove_mm
 * @param {number} groove_depth_um
 * @param {number} sx
 * @param {number} sy
 * @param {number} sz
 * @param {number} cos_i
 * @param {number} hx
 * @param {number} hy
 * @param {number} hz
 * @param {number} lambda_nm
 * @param {number} m
 * @returns {boolean}
 */
export function wallsurface_groove_order(groove_mm, groove_depth_um, sx, sy, sz, cos_i, hx, hy, hz, lambda_nm, m) {
    const ret = wasm.wallsurface_groove_order(groove_mm, groove_depth_um, sx, sy, sz, cos_i, hx, hy, hz, lambda_nm, m);
    return ret !== 0;
}

/**
 * The lattice value in [-0.5, 0.5) of an integer lattice point and a seed.
 * @param {number} i
 * @param {number} j
 * @param {number} seed
 * @returns {number}
 */
export function wallsurface_lattice_value(i, j, seed) {
    const ret = wasm.wallsurface_lattice_value(i, j, seed);
    return ret;
}

/**
 * Writes the unit value noise at (u, v), periodic in v over `cells`, and its two partial derivatives.
 * @param {number} u
 * @param {number} v
 * @param {number} cells
 * @param {number} seed
 */
export function wallsurface_noise(u, v, cells, seed) {
    wasm.wallsurface_noise(u, v, cells, seed);
}

/**
 * Writes the slopes of a wavy wall at a hit point, along the axis and around the circumference, in radians.
 * @param {number} radius_mm
 * @param {number} waviness_rad
 * @param {number} waviness_mm
 * @param {number} seed
 * @param {number} hx
 * @param {number} hy
 * @param {number} hz
 */
export function wallsurface_slopes(radius_mm, waviness_rad, waviness_mm, seed, hx, hy, hz) {
    wasm.wallsurface_slopes(radius_mm, waviness_rad, waviness_mm, seed, hx, hy, hz);
}

/**
 * Writes the inward normal of a wall at a hit point, tilted from the smooth normal by two slopes in radians.
 * @param {number} hx
 * @param {number} hy
 * @param {number} hz
 * @param {number} nx
 * @param {number} ny
 * @param {number} nz
 * @param {number} tz
 * @param {number} ts
 */
export function wallsurface_tilted_normal(hx, hy, hz, nx, ny, nz, tz, ts) {
    wasm.wallsurface_tilted_normal(hx, hy, hz, nx, ny, nz, tz, ts);
}

/**
 * The module's memory.
 * @returns {any}
 */
export function wasm_memory() {
    const ret = wasm.wasm_memory();
    return ret;
}
function __wbg_get_imports() {
    const import0 = {
        __proto__: null,
        __wbg_Error_30c8987f7c2ed4e2: function(arg0, arg1) {
            const ret = Error(getStringFromWasm0(arg0, arg1));
            return ret;
        },
        __wbg___wbindgen_boolean_get_5b446f51afd21013: function(arg0) {
            const v = arg0;
            const ret = typeof(v) === 'boolean' ? v : undefined;
            return isLikeNone(ret) ? 0xFFFFFF : ret ? 1 : 0;
        },
        __wbg___wbindgen_is_null_e343b7d08827ba72: function(arg0) {
            const ret = arg0 === null;
            return ret;
        },
        __wbg___wbindgen_is_undefined_8865fb403f8fe9d8: function(arg0) {
            const ret = arg0 === undefined;
            return ret;
        },
        __wbg___wbindgen_memory_caa4a6165639c8b5: function() {
            const ret = wasm.memory;
            return ret;
        },
        __wbg___wbindgen_number_get_2e0e7dee9f701a71: function(arg0, arg1) {
            const obj = arg1;
            const ret = typeof(obj) === 'number' ? obj : undefined;
            getDataViewMemory0().setFloat64(arg0 + 8 * 1, isLikeNone(ret) ? 0 : ret, true);
            getDataViewMemory0().setInt32(arg0 + 4 * 0, !isLikeNone(ret), true);
        },
        __wbg___wbindgen_throw_41e9ee4f547fc59a: function(arg0, arg1) {
            throw new Error(getStringFromWasm0(arg0, arg1));
        },
        __wbg_get_31af05bd4842a84f: function() { return handleError(function (arg0, arg1) {
            const ret = Reflect.get(arg0, arg1);
            return ret;
        }, arguments); },
        __wbg_length_7f3c00c40364105e: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_length_b5f0008bbf60cf59: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_length_e5fdd54468b9e6ed: function(arg0) {
            const ret = arg0.length;
            return ret;
        },
        __wbg_new_0207353e062d9613: function(arg0) {
            const ret = new Int16Array(arg0);
            return ret;
        },
        __wbg_new_1dbf7428bba60a42: function(arg0) {
            const ret = new Uint8Array(arg0);
            return ret;
        },
        __wbg_new_617a8cdb8bb1130e: function() {
            const ret = new Object();
            return ret;
        },
        __wbg_new_c0cfdc72bf7dee4d: function(arg0) {
            const ret = new Float64Array(arg0);
            return ret;
        },
        __wbg_new_ee2291f50781bf1d: function() {
            const ret = new Array();
            return ret;
        },
        __wbg_new_from_slice_2443ca2017fac0fd: function(arg0, arg1) {
            const ret = new Int16Array(getArrayI16FromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_new_from_slice_911f717853b222c7: function(arg0, arg1) {
            const ret = new Int32Array(getArrayI32FromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_new_from_slice_9a868026ffa4208a: function(arg0, arg1) {
            const ret = new Uint8Array(getArrayU8FromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_new_from_slice_f545fd22ddc142b8: function(arg0, arg1) {
            const ret = new Float64Array(getArrayF64FromWasm0(arg0, arg1));
            return ret;
        },
        __wbg_prototypesetcall_bc27214492979395: function(arg0, arg1, arg2) {
            Uint8Array.prototype.set.call(getArrayU8FromWasm0(arg0, arg1), arg2);
        },
        __wbg_prototypesetcall_d49a4fab5ca427bc: function(arg0, arg1, arg2) {
            Float64Array.prototype.set.call(getArrayF64FromWasm0(arg0, arg1), arg2);
        },
        __wbg_prototypesetcall_f8d32a400a944612: function(arg0, arg1, arg2) {
            Int16Array.prototype.set.call(getArrayI16FromWasm0(arg0, arg1), arg2);
        },
        __wbg_push_2baf45db356cf468: function(arg0, arg1) {
            const ret = arg0.push(arg1);
            return ret;
        },
        __wbg_set_145a351398b48c65: function() { return handleError(function (arg0, arg1, arg2) {
            const ret = Reflect.set(arg0, arg1, arg2);
            return ret;
        }, arguments); },
        __wbindgen_generic_0000000000000001: function(arg0) {
            // Cast intrinsic for `F64 -> Externref`.
            const ret = arg0;
            return ret;
        },
        __wbindgen_generic_0000000000000002: function(arg0, arg1) {
            // Cast intrinsic for `Ref(String) -> Externref`.
            const ret = getStringFromWasm0(arg0, arg1);
            return ret;
        },
        __wbindgen_init_externref_table: function() {
            const table = wasm.__wbindgen_externrefs;
            const offset = table.grow(4);
            table.set(0, undefined);
            table.set(offset + 0, undefined);
            table.set(offset + 1, null);
            table.set(offset + 2, true);
            table.set(offset + 3, false);
        },
    };
    return {
        __proto__: null,
        "./lensed_wasm_bg.js": import0,
    };
}

const CoatingHandleFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_coatinghandle_free(ptr, 1));
const FieldTableHandleFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_fieldtablehandle_free(ptr, 1));
const LensHandleFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_lenshandle_free(ptr, 1));
const SurfaceHandleFinalization = (typeof FinalizationRegistry === 'undefined')
    ? { register: () => {}, unregister: () => {} }
    : new FinalizationRegistry(ptr => wasm.__wbg_surfacehandle_free(ptr, 1));

function addToExternrefTable0(obj) {
    const idx = wasm.__externref_table_alloc();
    wasm.__wbindgen_externrefs.set(idx, obj);
    return idx;
}

function _assertClass(instance, klass) {
    if (!(instance instanceof klass)) {
        throw new Error(`expected instance of ${klass.name}`);
    }
}

function getArrayF64FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getFloat64ArrayMemory0().subarray(ptr / 8, ptr / 8 + len);
}

function getArrayI16FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getInt16ArrayMemory0().subarray(ptr / 2, ptr / 2 + len);
}

function getArrayI32FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getInt32ArrayMemory0().subarray(ptr / 4, ptr / 4 + len);
}

function getArrayU32FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint32ArrayMemory0().subarray(ptr / 4, ptr / 4 + len);
}

function getArrayU8FromWasm0(ptr, len) {
    ptr = ptr >>> 0;
    return getUint8ArrayMemory0().subarray(ptr / 1, ptr / 1 + len);
}

let cachedDataViewMemory0 = null;
function getDataViewMemory0() {
    if (cachedDataViewMemory0 === null || cachedDataViewMemory0.buffer.detached === true || (cachedDataViewMemory0.buffer.detached === undefined && cachedDataViewMemory0.buffer !== wasm.memory.buffer)) {
        cachedDataViewMemory0 = new DataView(wasm.memory.buffer);
    }
    return cachedDataViewMemory0;
}

let cachedFloat32ArrayMemory0 = null;
function getFloat32ArrayMemory0() {
    if (cachedFloat32ArrayMemory0 === null || cachedFloat32ArrayMemory0.byteLength === 0) {
        cachedFloat32ArrayMemory0 = new Float32Array(wasm.memory.buffer);
    }
    return cachedFloat32ArrayMemory0;
}

let cachedFloat64ArrayMemory0 = null;
function getFloat64ArrayMemory0() {
    if (cachedFloat64ArrayMemory0 === null || cachedFloat64ArrayMemory0.byteLength === 0) {
        cachedFloat64ArrayMemory0 = new Float64Array(wasm.memory.buffer);
    }
    return cachedFloat64ArrayMemory0;
}

let cachedInt16ArrayMemory0 = null;
function getInt16ArrayMemory0() {
    if (cachedInt16ArrayMemory0 === null || cachedInt16ArrayMemory0.byteLength === 0) {
        cachedInt16ArrayMemory0 = new Int16Array(wasm.memory.buffer);
    }
    return cachedInt16ArrayMemory0;
}

let cachedInt32ArrayMemory0 = null;
function getInt32ArrayMemory0() {
    if (cachedInt32ArrayMemory0 === null || cachedInt32ArrayMemory0.byteLength === 0) {
        cachedInt32ArrayMemory0 = new Int32Array(wasm.memory.buffer);
    }
    return cachedInt32ArrayMemory0;
}

function getStringFromWasm0(ptr, len) {
    return decodeText(ptr >>> 0, len);
}

let cachedUint32ArrayMemory0 = null;
function getUint32ArrayMemory0() {
    if (cachedUint32ArrayMemory0 === null || cachedUint32ArrayMemory0.byteLength === 0) {
        cachedUint32ArrayMemory0 = new Uint32Array(wasm.memory.buffer);
    }
    return cachedUint32ArrayMemory0;
}

let cachedUint8ArrayMemory0 = null;
function getUint8ArrayMemory0() {
    if (cachedUint8ArrayMemory0 === null || cachedUint8ArrayMemory0.byteLength === 0) {
        cachedUint8ArrayMemory0 = new Uint8Array(wasm.memory.buffer);
    }
    return cachedUint8ArrayMemory0;
}

function handleError(f, args) {
    try {
        return f.apply(this, args);
    } catch (e) {
        const idx = addToExternrefTable0(e);
        wasm.__wbindgen_exn_store(idx);
    }
}

function isLikeNone(x) {
    return x === undefined || x === null;
}

function passArray32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getUint32ArrayMemory0().set(arg, ptr / 4);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArray8ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 1, 1) >>> 0;
    getUint8ArrayMemory0().set(arg, ptr / 1);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayF32ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 4, 4) >>> 0;
    getFloat32ArrayMemory0().set(arg, ptr / 4);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passArrayF64ToWasm0(arg, malloc) {
    const ptr = malloc(arg.length * 8, 8) >>> 0;
    getFloat64ArrayMemory0().set(arg, ptr / 8);
    WASM_VECTOR_LEN = arg.length;
    return ptr;
}

function passStringToWasm0(arg, malloc, realloc) {
    if (realloc === undefined) {
        const buf = cachedTextEncoder.encode(arg);
        const ptr = malloc(buf.length, 1) >>> 0;
        getUint8ArrayMemory0().subarray(ptr, ptr + buf.length).set(buf);
        WASM_VECTOR_LEN = buf.length;
        return ptr;
    }

    let len = arg.length;
    let ptr = malloc(len, 1) >>> 0;

    const mem = getUint8ArrayMemory0();

    let offset = 0;

    for (; offset < len; offset++) {
        const code = arg.charCodeAt(offset);
        if (code > 0x7F) break;
        mem[ptr + offset] = code;
    }
    if (offset !== len) {
        if (offset !== 0) {
            arg = arg.slice(offset);
        }
        ptr = realloc(ptr, len, len = offset + arg.length * 3, 1) >>> 0;
        const view = getUint8ArrayMemory0().subarray(ptr + offset, ptr + len);
        const ret = cachedTextEncoder.encodeInto(arg, view);

        offset += ret.written;
        ptr = realloc(ptr, len, offset, 1) >>> 0;
    }

    WASM_VECTOR_LEN = offset;
    return ptr;
}

function takeFromExternrefTable0(idx) {
    const value = wasm.__wbindgen_externrefs.get(idx);
    wasm.__externref_table_dealloc(idx);
    return value;
}

let cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
cachedTextDecoder.decode();
const MAX_SAFARI_DECODE_BYTES = 2146435072;
let numBytesDecoded = 0;
function decodeText(ptr, len) {
    numBytesDecoded += len;
    if (numBytesDecoded >= MAX_SAFARI_DECODE_BYTES) {
        cachedTextDecoder = new TextDecoder('utf-8', { ignoreBOM: true, fatal: true });
        cachedTextDecoder.decode();
        numBytesDecoded = len;
    }
    return cachedTextDecoder.decode(getUint8ArrayMemory0().subarray(ptr, ptr + len));
}

const cachedTextEncoder = new TextEncoder();

if (!('encodeInto' in cachedTextEncoder)) {
    cachedTextEncoder.encodeInto = function (arg, view) {
        const buf = cachedTextEncoder.encode(arg);
        view.set(buf);
        return {
            read: arg.length,
            written: buf.length
        };
    };
}

let WASM_VECTOR_LEN = 0;

let wasmModule, wasmInstance, wasm;
function __wbg_finalize_init(instance, module) {
    wasmInstance = instance;
    wasm = instance.exports;
    wasmModule = module;
    cachedDataViewMemory0 = null;
    cachedFloat32ArrayMemory0 = null;
    cachedFloat64ArrayMemory0 = null;
    cachedInt16ArrayMemory0 = null;
    cachedInt32ArrayMemory0 = null;
    cachedUint32ArrayMemory0 = null;
    cachedUint8ArrayMemory0 = null;
    wasm.__wbindgen_start();
    return wasm;
}

async function __wbg_load(module, imports) {
    if (typeof Response === 'function' && module instanceof Response) {
        if (!module.ok) {
            throw new Error(`failed to fetch Wasm: ${module.status} ${module.statusText} fetching '${module.url}'`);
        }

        if (typeof WebAssembly.instantiateStreaming === 'function') {
            try {
                return await WebAssembly.instantiateStreaming(module, imports);
            } catch (e) {
                const validResponse = expectedResponseType(module.type);

                if (validResponse && module.headers.get('Content-Type') !== 'application/wasm') {
                    console.warn("`WebAssembly.instantiateStreaming` failed because your server does not serve Wasm with `application/wasm` MIME type. Falling back to `WebAssembly.instantiate` which is slower. Original error:\n", e);

                } else { throw e; }
            }
        }

        const bytes = await module.arrayBuffer();
        return await WebAssembly.instantiate(bytes, imports);
    } else {
        const instance = await WebAssembly.instantiate(module, imports);

        if (instance instanceof WebAssembly.Instance) {
            return { instance, module };
        } else {
            return instance;
        }
    }

    function expectedResponseType(type) {
        switch (type) {
            case 'basic': case 'cors': case 'default': return true;
        }
        return false;
    }
}

function initSync(module) {
    if (wasm !== undefined) return wasm;


    if (module !== undefined) {
        if (Object.getPrototypeOf(module) === Object.prototype) {
            ({module} = module)
        } else {
            console.warn('using deprecated parameters for `initSync()`; pass a single object instead')
        }
    }

    const imports = __wbg_get_imports();
    if (!(module instanceof WebAssembly.Module)) {
        module = new WebAssembly.Module(module);
    }
    const instance = new WebAssembly.Instance(module, imports);
    return __wbg_finalize_init(instance, module);
}

async function __wbg_init(module_or_path) {
    if (wasm !== undefined) return wasm;


    if (module_or_path !== undefined) {
        if (Object.getPrototypeOf(module_or_path) === Object.prototype) {
            ({module_or_path} = module_or_path)
        } else {
            console.warn('using deprecated parameters for the initialization function; pass a single object instead')
        }
    }

    if (module_or_path === undefined) {
        module_or_path = new URL('lensed_wasm_bg.wasm', import.meta.url);
    }
    const imports = __wbg_get_imports();

    if (typeof module_or_path === 'string' || (typeof Request === 'function' && module_or_path instanceof Request) || (typeof URL === 'function' && module_or_path instanceof URL)) {
        module_or_path = fetch(module_or_path);
    }

    const { instance, module } = await __wbg_load(await module_or_path, imports);

    return __wbg_finalize_init(instance, module);
}

export { initSync, __wbg_init as default };
