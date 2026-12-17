// Render action of the lensed OpenFX plugin: the plate and scene are read from the host, handed to the engine through the C ABI of engine/lensed-ffi, and the frame is written back.

#include "lensed_ofx.h"

#include <filesystem>
#include <system_error>

namespace lensed_ofx {

// ---- Render ----

// An image fetched from a clip, released when it goes out of scope.
struct Image {
    OfxPropertySetHandle handle = nullptr;
    void *data = nullptr;
    OfxRectI bounds = {0, 0, 0, 0};
    int rowBytes = 0;
    std::string depth;
    std::string components;
    ~Image() {
        if (handle) gEffect->clipReleaseImage(handle);
    }
    bool fetch(OfxImageEffectHandle effect, const char *clipName, OfxTime time) {
        OfxImageClipHandle clip;
        if (gEffect->clipGetHandle(effect, clipName, &clip, nullptr) != kOfxStatOK) return false;
        if (gEffect->clipGetImage(clip, time, nullptr, &handle) != kOfxStatOK) {
            handle = nullptr;
            return false;
        }
        char *s = nullptr;
        gProp->propGetPointer(handle, kOfxImagePropData, 0, &data);
        gProp->propGetIntN(handle, kOfxImagePropBounds, 4, &bounds.x1);
        gProp->propGetInt(handle, kOfxImagePropRowBytes, 0, &rowBytes);
        gProp->propGetString(handle, kOfxImageEffectPropPixelDepth, 0, &s);
        depth = s ? s : "";
        s = nullptr;
        gProp->propGetString(handle, kOfxImageEffectPropComponents, 0, &s);
        components = s ? s : "";
        return data != nullptr;
    }
    int channels() const {
        return components == kOfxImageComponentRGBA ? 4 : components == kOfxImageComponentRGB ? 3 : 0;
    }
    float *row(int y) const {
        return reinterpret_cast<float *>(static_cast<char *>(data) + (ptrdiff_t)(y - bounds.y1) * rowBytes);
    }
};

struct AbortContext {
    OfxImageEffectHandle effect;
};

int32_t abortRequested(void *user) {
    AbortContext *a = static_cast<AbortContext *>(user);
    return gEffect->abort(a->effect) ? 1 : 0;
}

// Appends a line to the file named by the LENSED_OFX_LOG environment variable; without the variable it does nothing.
// A host check reads the file to see what the host handed each render: the time, the source clip's frame range, and the frames read for tracking.
const char *debugLogPath() {
    static const std::string path = [] {
#ifdef _WIN32
        char *value = nullptr;
        size_t size = 0;
        std::string text;
        if (_dupenv_s(&value, &size, "LENSED_OFX_LOG") == 0 && value) text = value;
        std::free(value);
        return text;
#else
        const char *value = std::getenv("LENSED_OFX_LOG");
        return std::string(value ? value : "");
#endif
    }();
    return path.empty() ? nullptr : path.c_str();
}

void debugLog(const char *format, ...) {
    const char *path = debugLogPath();
    if (!path) return;
    static std::mutex lock;
    std::lock_guard<std::mutex> guard(lock);
#ifdef _WIN32
    FILE *f = nullptr;
    if (_wfopen_s(&f, widen(path).c_str(), L"a") != 0) f = nullptr;
#else
    FILE *f = std::fopen(path, "a");
#endif
    if (!f) return;
    va_list args;
    va_start(args, format);
    std::vfprintf(f, format, args);
    va_end(args);
    std::fputc('\n', f);
    std::fclose(f);
}

OfxStatus failWith(OfxImageEffectHandle effect, const std::string &what, OfxStatus status = kOfxStatFailed) {
    postError(effect, "Lensed: " + what);
    return status;
}

// A rig file or lens reference without its folder, a user reference's prefix, and its .json extension.
std::string lensStem(const std::string &rig) {
    const size_t slash = rig.find_last_of("/\\");
    std::string name = slash == std::string::npos ? rig : rig.substr(slash + 1);
    if (name.rfind("user:", 0) == 0) name = name.substr(5);
    if (name.size() >= 5 && name.compare(name.size() - 5, 5, ".json") == 0) name.resize(name.size() - 5);
    return name;
}

// The pack id of the message of docs/PACKS.md for a reference whose pack is not installed, or empty for any other message.
std::string missingPack(const std::string &message) {
    const std::string head = "lens pack ", tail = " is not installed (lens ";
    if (message.rfind(head, 0) != 0) return std::string();
    const size_t end = message.find(tail, head.size());
    return end == std::string::npos ? std::string() : message.substr(head.size(), end - head.size());
}

// Whether a path names a file on this machine.
bool isFile(const std::string &path) {
    std::error_code ec;
#ifdef _WIN32
    return std::filesystem::is_regular_file(std::filesystem::path(widen(path)), ec);
#else
    return std::filesystem::is_regular_file(std::filesystem::path(path), ec);
#endif
}

// Writes the causes of a render whose rig does not read to the log, one line each, worded as the After Effects Warnings rows.
// path is the rig file that did not read, ref the lens reference, and error the message of a reference that does not resolve.
void logRigFailure(long long frame, const std::string &path, const std::string &ref, const std::string &error) {
    const std::string lens = lensStem(ref.empty() ? path : ref);
    const std::string pack = missingPack(error);
    if (!pack.empty()) debugLog("failed frame %lld: No pack: %s", frame, pack.c_str());
    if (error.empty() && isFile(path)) {
        debugLog("failed frame %lld: Unreadable rig: %s", frame, lensStem(path).c_str());
    } else {
        debugLog("failed frame %lld: Missing lens: %s", frame, lens.c_str());
    }
}

std::string engineError(const char *step) {
    return std::string(step) + ": " + lensed_last_error();
}

// Pixel aspect ratio of a clip, 1 when the host does not say.
double clipPixelAspect(OfxImageEffectHandle effect, const char *clipName) {
    OfxImageClipHandle clip;
    OfxPropertySetHandle props;
    if (gEffect->clipGetHandle(effect, clipName, &clip, &props) != kOfxStatOK || !props) return 1.0;
    double aspect = 1.0;
    if (gProp->propGetDouble(props, kOfxImagePropPixelAspectRatio, 0, &aspect) != kOfxStatOK || !(aspect > 0.0)) return 1.0;
    return aspect;
}

bool clipConnected(OfxImageEffectHandle effect, const char *clipName) {
    OfxImageClipHandle clip;
    OfxPropertySetHandle props;
    if (gEffect->clipGetHandle(effect, clipName, &clip, &props) != kOfxStatOK || !props) return true;
    int connected = 1;
    gProp->propGetInt(props, kOfxImageClipPropConnected, 0, &connected);
    return connected != 0;
}

// Whether an optional clip is connected: a clip the host does not have, or does not report as connected, is not.
bool optionalClipConnected(OfxImageEffectHandle effect, const char *clipName) {
    OfxImageClipHandle clip;
    OfxPropertySetHandle props;
    if (gEffect->clipGetHandle(effect, clipName, &clip, &props) != kOfxStatOK || !props) return false;
    int connected = 0;
    if (gProp->propGetInt(props, kOfxImageClipPropConnected, 0, &connected) != kOfxStatOK) return false;
    return connected != 0;
}

// Copies an image to rows top first and three channels, as the engine takes a plate, decoded to linear by its transfer; OpenFX rows run bottom first.
void copyPlate(const Image &img, std::vector<float> &out, Transfer transfer) {
    const int w = img.bounds.x2 - img.bounds.x1, h = img.bounds.y2 - img.bounds.y1, ch = img.channels();
    out.resize((size_t)w * h * 3);
    for (int row = 0; row < h; row++) {
        const float *src = img.row(img.bounds.y2 - 1 - row);
        float *dst = &out[(size_t)row * w * 3];
        for (int x = 0; x < w; x++) {
            for (int c = 0; c < 3; c++) {
                // A host may hand over values that are not finite, such as a half float EXR's overflow: NaN and negative infinity become 0, positive infinity the largest finite half float.
                float v = src[x * ch + c];
                if (std::isnan(v) || v == -INFINITY) v = 0.0f;
                else if (v == INFINITY) v = 65504.0f;
                dst[x * 3 + c] = decodeTransfer(v, transfer);
            }
        }
    }
}

// First (end 0) or last (end 1) frame of a clip's frame range, or `fallback` when the host does not say.
long long clipRangeEnd(OfxImageEffectHandle effect, const char *clipName, int end, long long fallback) {
    OfxImageClipHandle clip;
    OfxPropertySetHandle props;
    if (gEffect->clipGetHandle(effect, clipName, &clip, &props) != kOfxStatOK || !props) return fallback;
    double range[2] = {0.0, 0.0};
    if (gProp->propGetDoubleN(props, kOfxImageEffectPropFrameRange, 2, range) != kOfxStatOK || !std::isfinite(range[end])) return fallback;
    return (long long)std::floor(range[end] + 0.5);
}

long long clipFirstFrame(OfxImageEffectHandle effect, const char *clipName, long long fallback) {
    return clipRangeEnd(effect, clipName, 0, fallback);
}

long long clipLastFrame(OfxImageEffectHandle effect, const char *clipName, long long fallback) {
    return clipRangeEnd(effect, clipName, 1, fallback);
}

// Frames read past Carry frames on each side of the rendered frame, so a source at its last carried frame has frames to measure its motion from.
constexpr long long kTrackMargin = 10;

// The source frames tracking reads for one frame: those before it from `first`, and with Backward those after it up to `last`, where the backward pass starts.
// A source is carried at most Carry frames (sources.track.maxCarryFrames), so frames farther away than that and the margin do not reach the rendered frame.
// A host may report a frame range far longer than the clip, as DaVinci Resolve does for a still (0 to 1440000), so the range alone does not bound what is read.
struct TrackSpan {
    long long first, last;
};

TrackSpan trackSpan(OfxImageEffectHandle effect, OfxTime time, long long frame) {
    int carry = 240;
    gParam->paramGetValueAtTime(param(effect, "trackCarryFrames"), time, &carry);
    const long long reach = std::max(0, carry) + kTrackMargin;
    const long long clipFirst = std::min(frame, clipFirstFrame(effect, kOfxImageEffectSimpleSourceClipName, frame));
    const long long clipLast = std::max(frame, clipLastFrame(effect, kOfxImageEffectSimpleSourceClipName, frame));
    // The backward pass is held for one last frame, so the frames of a block of `reach` frames, counted from the start of the clip, share one, at least `reach` frames after each of them.
    const long long blockLast = clipFirst + ((frame - clipFirst) / reach + 2) * reach - 1;
    return {std::max(clipFirst, frame - reach), std::min(clipLast, blockLast)};
}

// The source frames a render may read: this frame, and while tracking the plate's sources, the frames before it and with Backward those after it (trackSpan).
// The host is asked for an earlier frame only when the render reads it.
OfxStatus framesNeeded(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs) {
    OfxTime time = 0;
    gProp->propGetDouble(inArgs, kOfxPropTime, 0, &time);
    int track = 0, sources = kSourcesPlate;
    gParam->paramGetValueAtTime(param(effect, kParamTrack), time, &track);
    gParam->paramGetValueAtTime(param(effect, kParamSources), time, &sources);
    double range[2] = {time, time};
    if (track && readsPlate(sources)) {
        const long long frame = (long long)std::floor(time + 0.5);
        const TrackSpan span = trackSpan(effect, time, frame);
        range[0] = std::min(time, (double)span.first);
        int backward = 1;
        gParam->paramGetValueAtTime(param(effect, "trackBackward"), time, &backward);
        if (backward) range[1] = std::max(time, (double)span.last);
    }
    gProp->propSetDoubleN(outArgs, "OfxImageClipPropFrameRange_Source", 2, range);
    return kOfxStatOK;
}

// The values the rig the instance renders with holds at the rig paths of `paths` (one per line), as JSON text, from the rig file under the rig overrides (lensed_rig_field_values); empty when they do not read.
std::vector<std::string> rigValues(const Instance &inst, const char *paths) {
    const std::string overrides = inst.overrides == "null" ? std::string() : inst.overrides;
    std::string text;
    std::vector<std::string> out;
    if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_rig_field_values(inst.rigText.c_str(), overrides.c_str(), paths, dst, cap, len); }, text)) return out;
    for (size_t at = 0; at <= text.size();) {
        const size_t end = std::min(text.find('\n', at), text.size());
        out.push_back(text.substr(at, end - at));
        at = end + 1;
    }
    return out;
}

// Narrows [lo, hi] to the valid range of the rig field at `path` (kRigFields); a field without a bound keeps that side.
void fieldRange(const char *path, double &lo, double &hi) {
    for (int i = 0; i < kRigFieldCount; i++) {
        if (std::strcmp(kRigFields[i].path, path) != 0) continue;
        if (kRigFields[i].min[0] != kFieldNoMin) lo = std::max(lo, kRigFields[i].min[0]);
        if (kRigFields[i].max[0] != kFieldNoMax) hi = std::min(hi, kRigFields[i].max[0]);
    }
}

// A JSON number of rigValues, or `fallback` for anything else.
double jsonNumber(const std::string &v, double fallback) {
    char *end = nullptr;
    const double x = std::strtod(v.c_str(), &end);
    return end && end != v.c_str() && *end == '\0' ? x : fallback;
}

// The depth in mm under a frame point (u, v from the top left, as shares of the frame) in the depth layers the engine holds, or NaN where no layer covers it.
// The frame point maps to the plate point of the same direction from the plate camera: across the frame plus the rig's depthOfField.plateOverscan on each side, scaled by the rig's depthOfField.plateFocalMm over the lens's efl when Plate focal is set (frameToPlate, docs/schema/depthoffield.md, Focus picker).
// The depth is the median of the 3 by 3 covered pixels of the nearest layer whose alpha is above 0 at the point, a depth that is not finite or not positive sorting as infinity and the lower middle taken for an even count.
double sampleDepth(const Instance &inst, double u, double v) {
    if (!inst.depthSet || inst.depthWidth <= 0 || inst.depthHeight <= 0) return NAN;
    const std::vector<std::string> values = rigValues(inst, "depthOfField.plateOverscan\ndepthOfField.plateFocalMm");
    const double overscan = values.size() == 2 ? jsonNumber(values[0], 0.0) : 0.0, plateFocal = values.size() == 2 ? jsonNumber(values[1], 0.0) : 0.0;
    double ratio = 1.0;
    if (plateFocal > 0.0) {
        double efl = 0.0, focus = 0.0, plate = 0.0;
        if (lensed_frame_focal(inst.rigText.c_str(), &efl, &focus, &plate) == LENSED_OK && efl > 0.0) ratio = plateFocal / efl;
    }
    const double scale = ratio / (1.0 + 2.0 * std::max(0.0, overscan));
    const int pw = inst.depthWidth, ph = inst.depthHeight;
    const int ix = (int)std::floor((0.5 + (u - 0.5) * scale) * pw), iy = (int)std::floor((0.5 + (v - 0.5) * scale) * ph);
    if (ix < 0 || iy < 0 || ix >= pw || iy >= ph) return NAN;
    const size_t n = (size_t)pw * ph;
    for (int k = 0; k < inst.depthLayers; k++) {
        const size_t base = (size_t)k * n;
        if (!(inst.depthRgba[(base + (size_t)iy * pw + ix) * 4 + 3] > 0.0f)) continue;
        std::vector<double> depths;
        for (int y = std::max(0, iy - kDepthSampleRadius); y <= std::min(ph - 1, iy + kDepthSampleRadius); y++) {
            for (int x = std::max(0, ix - kDepthSampleRadius); x <= std::min(pw - 1, ix + kDepthSampleRadius); x++) {
                const size_t i = base + (size_t)y * pw + x;
                if (!(inst.depthRgba[i * 4 + 3] > 0.0f)) continue;
                const double z = inst.depthMm[i];
                depths.push_back(std::isfinite(z) && z > 0.0 ? z : INFINITY);
            }
        }
        std::sort(depths.begin(), depths.end());
        return depths[(depths.size() - 1) / 2];
    }
    return NAN;
}

OfxStatus render(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs) {
    InstancePtr inst = instanceOf(effect);
    if (!inst) return kOfxStatErrBadHandle;
    OfxTime time = 0;
    gProp->propGetDouble(inArgs, kOfxPropTime, 0, &time);
    OfxRectI window;
    gProp->propGetIntN(inArgs, kOfxImageEffectPropRenderWindow, 4, &window.x1);
    const auto renderStart = std::chrono::steady_clock::now();
    // Times of the steps of this render in milliseconds since renderStart, for the log.
    auto sinceStart = [&] { return std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - renderStart).count(); };
    double tSource = 0.0, tFetched = 0.0, tLocked = 0.0, tPlate = 0.0, tScene = 0.0, tDrawn = 0.0, tRead = 0.0;

    Image source, output;
    // A host that cancels a render (Nuke does when a knob changes mid render) fails the image fetch, and abort() may not report it yet.
    // A connected input that fails to deliver an image is an upstream error or a cancel, which the host reports on the upstream node, so nothing is posted for it.
    if (!source.fetch(effect, kOfxImageEffectSimpleSourceClipName, time)) {
        if (!clipConnected(effect, kOfxImageEffectSimpleSourceClipName)) {
            return failWith(effect, "the Source input is not connected.");
        }
        return kOfxStatFailed;
    }
    tSource = sinceStart();
    if (!output.fetch(effect, kOfxImageEffectOutputClipName, time)) return kOfxStatFailed;
    tFetched = sinceStart();
    if (source.depth != kOfxBitDepthFloat || output.depth != kOfxBitDepthFloat) {
        return failWith(effect, "only 32 bit float images are supported; the host sent " + source.depth + " and " + output.depth + ".", kOfxStatErrUnsupported);
    }
    int inCh = source.channels(), outCh = output.channels();
    if (!inCh || !outCh) return failWith(effect, "only RGBA and RGB images are supported.", kOfxStatErrUnsupported);

    std::string rigPath;
    int colorspace = 0, outputMode = 0, track = 0;
    double threshold = 1.0, exposure = 0.0, ghostScale = 0.0;
    {
        char *s = nullptr;
        gParam->paramGetValueAtTime(param(effect, kParamRig), time, &s);
        rigPath = s ? s : "";
    }
    gParam->paramGetValueAtTime(param(effect, kParamColorspace), time, &colorspace);
    // A display encoded plate is decoded to linear Rec. 709 for the engine, and the output encoded back with the same curve.
    const Transfer transfer = transferOf(colorspace);
    if (transfer != kTransferLinear || colorspace < 0 || colorspace > 2) colorspace = LENSED_COLORSPACE_LINEAR_REC709;
    gParam->paramGetValueAtTime(param(effect, kParamThreshold), time, &threshold);
    gParam->paramGetValueAtTime(param(effect, kParamTrack), time, &track);
    gParam->paramGetValueAtTime(param(effect, kParamExposure), time, &exposure);
    gParam->paramGetValueAtTime(param(effect, kParamGhostScale), time, &ghostScale);
    double cameraAperture = 0.0, sceneUnit = 0.0;
    gParam->paramGetValueAtTime(param(effect, kParamCameraAperture), time, &cameraAperture);
    double cameraFocal = 0.0;
    gParam->paramGetValueAtTime(param(effect, kParamCameraFocal), time, &cameraFocal);
    int plateSqueeze = 0;
    gParam->paramGetValueAtTime(param(effect, kParamPlateSqueeze), time, &plateSqueeze);
    gParam->paramGetValueAtTime(param(effect, kParamSceneUnit), time, &sceneUnit);
    int cameraFit = 0;
    gParam->paramGetValueAtTime(param(effect, kParamCameraFit), time, &cameraFit);
    cameraFit = std::min(1, std::max(0, cameraFit));
    int switchSections = 0, rowsVersion = kRowsVersion;
    gParam->paramGetValueAtTime(param(effect, kParamViewRows), time, &switchSections);
    gParam->paramGetValueAtTime(param(effect, kParamRowsVersion), time, &rowsVersion);
    gParam->paramGetValueAtTime(param(effect, kParamOutput), time, &outputMode);
    int sources = kSourcesPlate;
    gParam->paramGetValueAtTime(param(effect, kParamSources), time, &sources);
    std::string sceneLights;
    std::string trackFile;
    {
        char *s = nullptr;
        gParam->paramGetValueAtTime(param(effect, kParamTrackFile), time, &s);
        trackFile = s ? s : "";
    }
    std::string lightSelection;
    if (readsScene(sources)) {
        char *s = nullptr;
        gParam->paramGetValueAtTime(param(effect, kParamSceneLights), time, &s);
        sceneLights = s ? s : "";
        s = nullptr;
        gParam->paramGetValueAtTime(param(effect, kParamSceneLightSelection), time, &s);
        lightSelection = s ? s : "";
        // Only a JSON object is a selection; anything else leaves the rig's.
        const size_t first = lightSelection.find_first_not_of(" \t\r\n");
        if (first == std::string::npos || lightSelection[first] != '{') lightSelection.clear();
    }
    int flareTint = 0;
    double tint[3] = {1.0, 1.0, 1.0};
    gParam->paramGetValueAtTime(param(effect, kParamFlareTint), time, &flareTint);
    gParam->paramGetValueAtTime(param(effect, kParamFlareTintColor), time, &tint[0], &tint[1], &tint[2]);
    // The manual source is the first light slot; it is added to the sources of any Sources choice while its Light parameter is on (with Manual alone, it is the only source).
    struct Light {
        double x, y, brightness, size;
    };
    std::vector<Light> lights;
    {
        int on = 0;
        gParam->paramGetValueAtTime(param(effect, kParamLight), time, &on);
        if (on) {
            Light l{0.0, 0.0, 100.0, 2.0};
            gParam->paramGetValueAtTime(param(effect, kParamLightPosition), time, &l.x, &l.y);
            gParam->paramGetValueAtTime(param(effect, kParamLightBrightness), time, &l.brightness);
            gParam->paramGetValueAtTime(param(effect, kParamLightSize), time, &l.size);
            lights.push_back(l);
        }
    }
    double renderScale[2] = {1.0, 1.0};
    gProp->propGetDoubleN(inArgs, kOfxImageEffectPropRenderScale, 2, renderScale);
    std::vector<LensedLayerGain> gains;
    for (const std::string &name : gLayers) {
        int enabled = 1;
        double gain = 1.0;
        gParam->paramGetValueAtTime(param(effect, (name + "Enable").c_str()), time, &enabled);
        gParam->paramGetValueAtTime(param(effect, (name + "Gain").c_str()), time, &gain);
        gains.push_back(LensedLayerGain{nullptr, enabled ? (float)gain : 0.0f});
    }
    for (size_t i = 0; i < gLayers.size(); i++) gains[i].name = gLayers[i].c_str();

    const double tParams = sinceStart();
    std::lock_guard<std::mutex> guard(inst->lock);
    tLocked = sinceStart();
    AbortContext abortContext{effect};
    if (gEffect->abort(effect)) return kOfxStatFailed;

    // An engine that panicked refuses every further call, so it is destroyed here and the next render makes a new one.
    auto engineFail = [&](LensedStatus status, const char *step) {
        std::string text = engineError(step);
        if (status == LENSED_PANIC && inst->engine) {
            lensed_engine_destroy(inst->engine);
            inst->engine = nullptr;
            inst->depthSet = false;
            inst->depthWidth = inst->depthHeight = inst->depthLayers = 0;
            inst->rigPath.clear();
            inst->rigText.clear();
            inst->patch.clear();
            inst->lensFit = -1;
            inst->viewRows.clear();
            inst->overrides.clear();
        }
        return failWith(effect, text);
    };

    if (!inst->engine) {
        std::string kernels = gResources + "/kernels";
        LensedEngineOptions options{gResources.empty() ? nullptr : kernels.c_str(), 0};
        // Every instance renders on the process's engine pool (LENSED_ENGINES GPU engines), so GPU memory does not grow with the number of instances.
        inst->engine = lensed_engine_create_pooled(&options);
        if (!inst->engine) return failWith(effect, engineError("engine"));
        // A render keeps only the output layer, and the engine drops its readback buffers after each render (docs/PLUGINS.md, Memory).
        LensedStatus policy = lensed_engine_set_memory_policy(inst->engine, LENSED_MEMORY_KEEP_REQUESTED_LAYERS | LENSED_MEMORY_RELEASE_READBACK);
        if (policy != LENSED_OK) return failWith(effect, engineError("memory policy"));
    }
    LensedEngine *e = inst->engine;
    LensedStatus st = LENSED_OK;
    {
        // The share of GPU memory takes effect at this render; the same share again changes nothing.
        double share = kMemoryShareDefault;
        gParam->paramGetValueAtTime(param(effect, kParamMemoryShare), time, &share);
        if ((st = lensed_engine_set_memory_share(e, std::min(kMemoryShareMax, std::max(kMemoryShareMin, share)))) != LENSED_OK) return engineFail(st, "memory share");
    }

    // The rig overrides of the rig panel, under the rig patch below; the engine takes them before the rig file, so a new rig file reads with them.
    {
        char *s = nullptr;
        gParam->paramGetValueAtTime(param(effect, kParamRigOverrides), time, &s);
        std::string overrides = s && *s ? s : "null";
        if (overrides != inst->overrides) {
            if ((st = lensed_scene_set_rig_overrides(e, overrides.c_str())) != LENSED_OK) return engineFail(st, "rig overrides");
            inst->overrides = overrides;
        }
    }

    // The rig file is read on every render, so a file written again under the same path takes effect; the engine gets it only when its text changed.
    {
        std::string text;
        if (!readFile(rigPath, text)) {
            // A rig file that is not on this machine is read through the lens reference; a pack that is not installed is refused by name, never replaced by another lens.
            char *s = nullptr;
            gParam->paramGetValueAtTime(param(effect, kParamLensRef), time, &s);
            const std::string ref = s ? s : "";
            std::string resolved, error;
            const long long failedFrame = (long long)std::max(0.0, std::floor(time + 0.5));
            if (ref.empty()) {
                logRigFailure(failedFrame, rigPath, ref, error);
                return failWith(effect, "cannot read the rig file " + rigPath);
            }
            if (!resolveLensRef(ref, resolved, error)) {
                logRigFailure(failedFrame, rigPath, ref, error);
                return failWith(effect, error);
            }
            if (!readFile(resolved, text)) {
                logRigFailure(failedFrame, resolved, ref, error);
                return failWith(effect, "cannot read the rig file " + resolved);
            }
            rigPath = resolved;
        }
        if (rigPath != inst->rigPath || text != inst->rigText) {
            if ((st = lensed_scene_set_rig_json(e, text.c_str())) != LENSED_OK) return engineFail(st, "rig");
            inst->rigPath = rigPath;
            inst->rigText = text;
        }
    }
    // The sensor size and the frame, before the focus is found from the rig at this frame.
    const int w = source.bounds.x2 - source.bounds.x1, h = source.bounds.y2 - source.bounds.y1;
    if (w <= 0 || h <= 0) return failWith(effect, "the source image is empty.");
    if ((st = lensed_scene_set_sensor_size(e, (uint32_t)w, (uint32_t)h)) != LENSED_OK) return engineFail(st, "sensor size");
    const long long frameNumber = (long long)std::max(0.0, std::floor(time + 0.5));
    if ((st = lensed_scene_set_frame(e, (uint32_t)frameNumber)) != LENSED_OK) return engineFail(st, "frame");

    // The depth layers whose RGBA and depth clips are both connected, nearest first, all of the first one's size; without one the engine holds no depth plate.
    // Layers equal to those the engine holds already are not set again, so a new exposure or a repeated frame keeps the packed plate, its fill, and the depth of field's held state.
    int depthLayers = 0, depthW = 0, depthH = 0;
    {
        int depthUnit = 2, depthInverse = 0;
        gParam->paramGetValueAtTime(param(effect, kParamDepthUnit), time, &depthUnit);
        gParam->paramGetValueAtTime(param(effect, kParamDepthInverse), time, &depthInverse);
        const double unitMm = kDepthUnitMm[std::min(kDepthUnitCount - 1, std::max(0, depthUnit))];
        std::vector<float> &rgba = inst->depthRgbaNew;
        std::vector<float> &mm = inst->depthMmNew;
        rgba.clear();
        mm.clear();
        for (int k = 0; k < kDepthLayerCount; k++) {
            if (!optionalClipConnected(effect, kDepthColorClips[k]) || !optionalClipConnected(effect, kDepthClips[k])) continue;
            Image color, depth;
            if (!color.fetch(effect, kDepthColorClips[k], time) || !depth.fetch(effect, kDepthClips[k], time)) return kOfxStatFailed;
            const int cw = color.bounds.x2 - color.bounds.x1, chh = color.bounds.y2 - color.bounds.y1;
            const int cc = color.channels();
            const int dc = depth.components == kOfxImageComponentAlpha ? 1 : depth.channels();
            if (color.depth != kOfxBitDepthFloat || depth.depth != kOfxBitDepthFloat || !cc || !dc) {
                return failWith(effect, std::string("the ") + kDepthColorClips[k] + " depth layer needs 32 bit float RGBA and depth images.", kOfxStatErrUnsupported);
            }
            if (depth.bounds.x1 != color.bounds.x1 || depth.bounds.y1 != color.bounds.y1 || depth.bounds.x2 != color.bounds.x2 || depth.bounds.y2 != color.bounds.y2) {
                return failWith(effect, std::string("the ") + kDepthColorClips[k] + " clip and its depth clip have different bounds.");
            }
            if (depthLayers == 0) {
                depthW = cw;
                depthH = chh;
            } else if (cw != depthW || chh != depthH) {
                return failWith(effect, std::string("the ") + kDepthColorClips[k] + " depth layer has another size than the nearer layers.");
            }
            const size_t base = mm.size();
            rgba.resize((base + (size_t)cw * chh) * 4);
            mm.resize(base + (size_t)cw * chh);
            for (int row = 0; row < chh; row++) {
                const float *src = color.row(color.bounds.y2 - 1 - row);
                const float *zs = depth.row(depth.bounds.y2 - 1 - row);
                for (int x = 0; x < cw; x++) {
                    const size_t i = base + (size_t)row * cw + x;
                    for (int c = 0; c < 4; c++) {
                        float v = c < cc ? src[x * cc + c] : 1.0f;
                        if (!std::isfinite(v)) v = 0.0f;
                        rgba[i * 4 + c] = c < 3 ? decodeTransfer(v, transfer) : v;
                    }
                    const double z = zs[x * dc];
                    mm[i] = (float)(depthInverse ? unitMm / z : z * unitMm);
                }
            }
            depthLayers++;
        }
        if (depthLayers > 0) {
            const bool same = inst->depthSet && inst->depthWidth == depthW && inst->depthHeight == depthH && inst->depthLayers == depthLayers && inst->depthColorspace == colorspace &&
                              inst->depthRgba.size() == rgba.size() && inst->depthMm.size() == mm.size() &&
                              std::memcmp(inst->depthRgba.data(), rgba.data(), rgba.size() * sizeof(float)) == 0 && std::memcmp(inst->depthMm.data(), mm.data(), mm.size() * sizeof(float)) == 0;
            if (!same) {
                if ((st = lensed_scene_set_depth_plate(e, (uint32_t)depthW, (uint32_t)depthH, (uint32_t)depthLayers, rgba.data(), mm.data(), colorspace)) != LENSED_OK) return engineFail(st, "depth layers");
                inst->depthRgba.swap(rgba);
                inst->depthMm.swap(mm);
                inst->depthSet = true;
                inst->depthWidth = depthW;
                inst->depthHeight = depthH;
                inst->depthLayers = depthLayers;
                inst->depthColorspace = colorspace;
            }
            debugLog("depth frame %lld: %d layers of %d by %d, source %d by %d, unit %g mm, inverse %d, %s", frameNumber, depthLayers, depthW, depthH, w, h, unitMm, depthInverse, same ? "held" : "set");
        } else if (inst->depthSet) {
            if ((st = lensed_scene_set_depth_plate(e, 0, 0, 0, nullptr, nullptr, colorspace)) != LENSED_OK) return engineFail(st, "depth layers");
            inst->depthSet = false;
            inst->depthRgba.clear();
            inst->depthMm.clear();
        }
        std::vector<float>().swap(rgba);
        std::vector<float>().swap(mm);
    }

    // The focus of this frame: the rig's, Focus (mm), the distance that focuses on Focus depth (mm), or on the depth under Focus point (lensed_scene_focus_for_depth); NaN keeps the rig's.
    std::vector<std::string> warnings;
    double focusMm = NAN;
    {
        int focusFrom = kFocusRig;
        gParam->paramGetValueAtTime(param(effect, kParamFocusFrom), time, &focusFrom);
        double depthMm = NAN;
        if (focusFrom == kFocusDistance) {
            gParam->paramGetValueAtTime(param(effect, kParamFocusDistance), time, &focusMm);
            focusMm = std::min(kFocusInfinityMm, std::max(1e-6, focusMm));
        } else if (focusFrom == kFocusDepth) {
            gParam->paramGetValueAtTime(param(effect, kParamFocusDepth), time, &depthMm);
        } else if (focusFrom == kFocusPoint) {
            if (!inst->depthSet) {
                warnings.push_back("Focus point needs a depth layer; the rig's focus distance is used");
            } else {
                double px = 0.0, py = 0.0;
                gParam->paramGetValueAtTime(param(effect, kParamFocusPoint), time, &px, &py);
                depthMm = sampleDepth(*inst, (px * renderScale[0] - source.bounds.x1) / w, (source.bounds.y2 - py * renderScale[1]) / h);
                if (std::isnan(depthMm)) warnings.push_back("no depth layer covers Focus point; the rig's focus distance is used");
            }
        }
        if (!std::isnan(depthMm)) {
            if ((st = lensed_scene_focus_for_depth(e, depthMm, &focusMm)) != LENSED_OK) return engineFail(st, "focus depth");
        }
        if (!std::isnan(focusMm)) debugLog("focus frame %lld: from %s, depth %g mm, focus %g mm", frameNumber, kFocusFromLabels[std::min(kFocusFromCount - 1, std::max(0, focusFrom))], depthMm, focusMm);
    }

    // The rig patch: each of ghost scale, the sensor width from a 3D camera's aperture, and scene unit that is above 0, the flare tint, the plate's squeeze from its pixel aspect, the scene light selection, and the flicker.
    std::string patch;
    char part[192];
    {
        std::string render;
        if (ghostScale > 0.0) {
            // The rig accepts [1/16, 1]; a smaller value from a slider is raised to the lowest.
            ghostScale = std::min(1.0, std::max(1.0 / 16.0, ghostScale));
            std::snprintf(part, sizeof(part), "\"ghostScale\":%.17g,", ghostScale);
            render += part;
        }
        // The node's flare tint is the rig's, as the flicker is; a negative channel is taken as 0.
        std::snprintf(part, sizeof(part), "\"flareTint\":{\"enabled\":%s,\"color\":[%.17g,%.17g,%.17g]}", flareTint ? "true" : "false",
                      std::max(0.0, tint[0]), std::max(0.0, tint[1]), std::max(0.0, tint[2]));
        render += part;
        patch += "\"render\":{" + render + "}";
    }
    // A 3D scene's camera, read from the scene lights of this frame, sets the sensor; the Camera aperture and focal length parameters stand in only when the scene has none.
    double apertureMm = cameraAperture, focalMm = cameraFocal;
    if (readsScene(sources) && !sceneLights.empty()) {
        double a = 0.0, f = 0.0;
        if (lensed_scene_lights_camera(sceneLights.c_str(), &a, &f) == LENSED_OK) {
            apertureMm = a;
            focalMm = f;
        }
    }
    // The sensor width below reads the rig's camera.fit, so a new lens fit goes into the rig first; the patch that follows replaces this one, and carries the fit.
    if (apertureMm > 0.0 && inst->lensFit != cameraFit) {
        std::snprintf(part, sizeof(part), "{\"camera\":{\"fit\":\"%s\"}}", kCameraFitValues[cameraFit]);
        if ((st = lensed_scene_patch_rig(e, part)) != LENSED_OK) return engineFail(st, "lens fit");
        inst->patch.clear();
        inst->lensFit = cameraFit;
    }
    {
        // The sensor: the width from a 3D camera's aperture, and the focus of this frame with the sensor plane automatic, as setting the focus makes it.
        std::string sensor;
        if (apertureMm > 0.0) {
            double sensorWidth = 0.0;
            if ((st = lensed_scene_camera_sensor_width(e, apertureMm, focalMm, &sensorWidth)) != LENSED_OK) return engineFail(st, "camera aperture");
            std::snprintf(part, sizeof(part), "\"width\":%.17g", sensorWidth);
            sensor += part;
        }
        if (!std::isnan(focusMm)) {
            std::snprintf(part, sizeof(part), "%s\"focusDistanceMm\":%.17g,\"z\":\"auto\"", sensor.empty() ? "" : ",", focusMm);
            sensor += part;
        }
        if (!sensor.empty()) patch += (patch.empty() ? "\"sensor\":{" : ",\"sensor\":{") + sensor + "}";
    }
    // The plate's squeeze (sources.plateSqueeze): as chosen, or on Auto a source clip of pixel aspect above 1.01 is a squeezed anamorphic plate, one sensor pixel per plate pixel, and any other desqueezed or spherical, as the app reads an EXR's pixel aspect.
    const bool squeezed = plateSqueeze == 2 || (plateSqueeze == 0 && clipPixelAspect(effect, kOfxImageEffectSimpleSourceClipName) > 1.01);
    double sourceGain = 1.0;
    gParam->paramGetValueAtTime(param(effect, kParamSourceGain), time, &sourceGain);
    std::snprintf(part, sizeof(part), "%s\"sources\":{\"plateSqueeze\":\"%s\",\"gain\":%.17g", patch.empty() ? "" : ",", squeezed ? "squeezed" : "desqueezed", std::max(0.0, sourceGain));
    patch += part;
    // The node's choice of the scene's lights merges into the rig's sources.usd.lights.
    if (!lightSelection.empty()) patch += ",\"usd\":{\"lights\":" + lightSelection + "}";
    // The tracking section: the node's tracking settings are the rig's, as the flicker's are.
    {
        std::string fields;
        for (const PluginParam &t : kTrackParams) {
            char value[64];
            if (t.kind == 'd') {
                double v = t.def;
                gParam->paramGetValueAtTime(param(effect, t.name), time, &v);
                std::snprintf(value, sizeof(value), "%.17g", v);
            } else {
                int v = (int)t.def;
                gParam->paramGetValueAtTime(param(effect, t.name), time, &v);
                if (t.kind == 'b') std::snprintf(value, sizeof(value), "%s", v ? "true" : "false");
                else std::snprintf(value, sizeof(value), "%d", v);
            }
            fields += std::string(fields.empty() ? "\"" : ",\"") + t.field + "\":" + value;
        }
        patch += ",\"track\":{" + fields + "}}";
    }
    if (sceneUnit > 0.0 || apertureMm > 0.0) {
        std::string camera;
        if (apertureMm > 0.0) camera = std::string("\"fit\":\"") + kCameraFitValues[cameraFit] + "\"";
        if (sceneUnit > 0.0) {
            std::snprintf(part, sizeof(part), "%s\"sceneUnitToMm\":%.17g", camera.empty() ? "" : ",", sceneUnit);
            camera += part;
        }
        patch += (patch.empty() ? "\"camera\":{" : ",\"camera\":{") + camera + "}";
    }
    // The flicker section, always: the node's flicker settings are the rig's.
    {
        std::string flicker;
        std::string mains, organic, twinkle;
        for (const PluginParam &f : kFlickerParams) {
            char value[64];
            if (f.kind == 'b' || f.kind == 'i' || f.kind == 'l') {
                int v = 0;
                gParam->paramGetValueAtTime(param(effect, f.name), time, &v);
                if (f.kind == 'b') std::snprintf(value, sizeof(value), "%s", v ? "true" : "false");
                else if (f.kind == 'l') std::snprintf(value, sizeof(value), "%d", kFlickerLineHz[v >= 0 && v < kFlickerLineCount ? v : (int)f.def]);
                else std::snprintf(value, sizeof(value), "%d", v);
            } else {
                double v = 0.0;
                gParam->paramGetValueAtTime(param(effect, f.name), time, &v);
                std::snprintf(value, sizeof(value), "%.17g", v);
            }
            const std::string field = f.field;
            const size_t dot = field.find('.');
            const std::string key = dot == std::string::npos ? field : field.substr(dot + 1);
            std::string &into = dot == std::string::npos ? flicker : field.compare(0, dot, "mains") == 0 ? mains : field.compare(0, dot, "organic") == 0 ? organic : twinkle;
            into += (into.empty() ? "\"" : ",\"") + key + "\":" + value;
        }
        flicker += ",\"mains\":{" + mains + "},\"organic\":{" + organic + "},\"twinkle\":{" + twinkle + "}";
        patch += (patch.empty() ? "\"flicker\":{" : ",\"flicker\":{") + flicker + "}";
    }
    // The per frame f-number and zoom position: above 0 (the f-number) or at 0 and above (the zoom) they replace the rig's at this frame, kept to the field's valid range; the zoom only for a lens with lens.zoom.
    {
        double frameFNumber = 0.0, frameZoom = -1.0;
        gParam->paramGetValueAtTime(param(effect, kParamFrameFNumber), time, &frameFNumber);
        gParam->paramGetValueAtTime(param(effect, kParamFrameZoom), time, &frameZoom);
        if (frameFNumber > 0.0 && std::isfinite(frameFNumber)) {
            double lo = 0.0, hi = INFINITY;
            fieldRange("iris.fNumber", lo, hi);
            frameFNumber = std::min(hi, std::max(lo, frameFNumber));
            std::snprintf(part, sizeof(part), ",\"iris\":{\"fNumber\":%.17g}", frameFNumber);
            patch += part;
        }
        if (frameZoom >= 0.0 && std::isfinite(frameZoom)) {
            const std::vector<std::string> gaps = rigValues(*inst, "lens.zoom.gaps");
            if (gaps.size() == 1 && gaps[0] != "null") {
                double lo = 0.0, hi = 1.0;
                fieldRange("lens.zoom.position", lo, hi);
                frameZoom = std::min(hi, std::max(lo, frameZoom));
                std::snprintf(part, sizeof(part), ",\"lens\":{\"zoom\":{\"position\":%.17g}}", frameZoom);
                patch += part;
            } else {
                frameZoom = -1.0;
            }
        }
        if (frameFNumber > 0.0 || frameZoom >= 0.0) debugLog("animated frame %lld: f-number %g, zoom %g", frameNumber, frameFNumber, frameZoom);
    }
    patch = "{" + patch + "}";
    if (inst->patch != patch) {
        if ((st = lensed_scene_patch_rig(e, patch.c_str())) != LENSED_OK) return engineFail(st, "rig patch");
        inst->patch = patch;
    }
    // The view rows: {key: shown} from each row's Enable, the switch of its effect, folded into the rig by the engine.
    // An instance whose rows are not converted yet renders them as the conversion would set them (convertedRows).
    std::vector<int> shown(gViewRows.size(), 1);
    for (size_t i = 0; i < gViewRows.size(); i++) gParam->paramGetValueAtTime(param(effect, (gViewRows[i] + "Enable").c_str()), time, &shown[i]);
    std::vector<bool> on;
    if (rowsVersion < kRowsVersion && rowsOn(inst->rigText, inst->overrides == "null" ? std::string() : inst->overrides, on)) shown = convertedRows(shown, switchSections != 0, on);
    std::string viewRows = "{";
    for (size_t i = 0; i < gViewRows.size(); i++) viewRows += (i ? ",\"" : "\"") + gViewRows[i] + "\":" + (shown[i] ? "true" : "false");
    viewRows += "}";
    if (inst->viewRows != viewRows) {
        if ((st = lensed_scene_set_view_rows(e, viewRows.c_str())) != LENSED_OK) return engineFail(st, "layer switches");
        inst->viewRows = viewRows;
    }
    // The warnings of this render: the depth of field on with Use depth and no depth layer, and the rig warnings of the engine (unknown fields, a focus clamped to the closest focus).
    {
        const std::vector<std::string> dof = rigValues(*inst, "depthOfField.enabled\ndepthOfField.useDepth");
        if (dof.size() == 2 && dof[0] == "true" && dof[1] != "false" && depthLayers == 0) warnings.push_back("depth of field is on with Use depth and no depth layer is connected, so it is not drawn");
        std::string text;
        if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_scene_rig_warnings(e, dst, cap, len); }, text)) return engineFail(LENSED_ERROR, "rig warnings");
        for (size_t at = 0; at < text.size();) {
            const size_t end = std::min(text.find('\n', at), text.size());
            if (end > at) warnings.push_back("rig: " + text.substr(at, end - at));
            at = end + 1;
        }
        for (const std::string &line : warnings) debugLog("warning frame %lld: %s", frameNumber, line.c_str());
    }

    // The plate: the source frame, rows top first, as the engine takes it; OpenFX rows run bottom first.
    std::vector<float> &plate = inst->plate;
    const double tRig = sinceStart();
    copyPlate(source, plate, transfer);
    tPlate = sinceStart();

    // A number as the panel shows it, with up to 4 significant digits.
    auto numberText = [](double v) {
        char buf[32];
        std::snprintf(buf, sizeof buf, "%.4g", v);
        return std::string(buf);
    };
    // The number of sources the last extraction found, for the many sources warning.
    size_t extracted = 0;
    auto extract = [&](int tracked) { return lensed_scene_extract_emitters(e, threshold, tracked, nullptr, 0, &extracted); };

    // Emitters come from the plate or from the lights of a 3D scene, and the manual source is added to them below; with Manual it is the only source.
    if (sources == kSourcesManual) {
        if ((st = lensed_scene_set_emitters(e, nullptr, 0)) != LENSED_OK) return engineFail(st, "manual source");
    }
    // The tracker keeps the state of every frame it tracked (lensed_scene_track_latest_before), so a frame tracks from the frame before it whatever order the host renders in.
    // When the frames between the latest one it holds (or the first of trackSpan, when that is later) and this one are missing, the source is read at each of them and tracked first; an abort stops there, and the frames tracked so far are kept.
    const bool tracking = readsPlate(sources) && track;
    if (tracking) {
        int64_t latest = -1;
        if ((st = lensed_scene_track_latest_before(e, threshold, (uint32_t)frameNumber, &latest)) != LENSED_OK) return engineFail(st, "tracking");
        const TrackSpan span = trackSpan(effect, time, frameNumber);
        const long long start = latest >= 0 ? std::max((long long)latest + 1, span.first) : span.first;
        // The pixel rows of the frame set as the plate last, empty when there is none.
        // A frame with the same pixels, such as each frame of a still, keeps that plate and what was extracted from it.
        std::vector<float> held;
        // Sets the source at frame t as the plate and frame, or returns false for a frame of another size or format, which is not tracked, so tracking starts again after it.
        auto setEarlier = [&](long long t, bool &fetched) {
            fetched = true;
            Image other;
            if (!other.fetch(effect, kOfxImageEffectSimpleSourceClipName, (OfxTime)t)) {
                fetched = false;
                return false;
            }
            if (other.depth != kOfxBitDepthFloat || !other.channels() || other.bounds.x2 - other.bounds.x1 != w || other.bounds.y2 - other.bounds.y1 != h) return false;
            const size_t rowFloats = (size_t)w * other.channels(), rowSize = rowFloats * sizeof(float);
            bool same = held.size() == rowFloats * h;
            for (int y = 0; y < h && same; y++) same = std::memcmp(&held[y * rowFloats], other.row(other.bounds.y1 + y), rowSize) == 0;
            if (!same) {
                held.resize(rowFloats * h);
                for (int y = 0; y < h; y++) std::memcpy(&held[y * rowFloats], other.row(other.bounds.y1 + y), rowSize);
                copyPlate(other, inst->earlier, transfer);
                if ((st = lensed_scene_set_plate(e, (uint32_t)w, (uint32_t)h, 3, inst->earlier.data(), colorspace)) != LENSED_OK) return false;
            }
            return (st = lensed_scene_set_frame(e, (uint32_t)t)) == LENSED_OK;
        };
        debugLog("track frame %lld: tracker holds up to %lld, source range %lld to %lld, reads %lld to %lld", frameNumber, (long long)latest, clipFirstFrame(effect, kOfxImageEffectSimpleSourceClipName, -1), clipLastFrame(effect, kOfxImageEffectSimpleSourceClipName, -1), start, frameNumber - 1);
        for (long long t = start; t < frameNumber; t++) {
            if (gEffect->abort(effect)) return kOfxStatFailed;
            bool fetched = true;
            if (!setEarlier(t, fetched)) {
                debugLog("track frame %lld: earlier frame %lld %s", frameNumber, t, fetched ? "has another size or format" : "was not delivered");
                // A host stops delivering images while it aborts, so an undelivered frame ends the render only then; otherwise the frame is outside the source the host reported and tracking goes on without it.
                if (!fetched && gEffect->abort(effect)) return kOfxStatFailed;
                if (st != LENSED_OK) return engineFail(st, "plate");
                continue;
            }
            if ((st = extract(1)) != LENSED_OK) return engineFail(st, "source extraction");
        }
        // The backward pass (Backward, sources.track.backward) runs from the last frame of trackSpan down, so a frame also needs the frames after it: those from the one before the earliest the pass holds (or the last frame) down to this one are read and stepped first.
        int backward = 1;
        gParam->paramGetValueAtTime(param(effect, "trackBackward"), time, &backward);
        if (backward) {
            const long long last = span.last;
            int64_t earliest = -1;
            if ((st = lensed_scene_track_backward_earliest_after(e, threshold, (uint32_t)frameNumber, (uint32_t)last, &earliest)) != LENSED_OK) return engineFail(st, "tracking");
            const long long top = earliest >= 0 ? earliest - 1 : last;
            debugLog("track frame %lld: backward pass holds down to %lld, reads %lld down to %lld", frameNumber, (long long)earliest, top, frameNumber + 1);
            for (long long t = top; t > frameNumber; t--) {
                if (gEffect->abort(effect)) return kOfxStatFailed;
                bool fetched = true;
                if (!setEarlier(t, fetched)) {
                    debugLog("track frame %lld: later frame %lld %s", frameNumber, t, fetched ? "has another size or format" : "was not delivered");
                    // A host stops delivering images while it aborts, so an undelivered frame ends the render only then; otherwise the frame is outside the source the host reported and the pass goes on without it.
                    if (!fetched && gEffect->abort(effect)) return kOfxStatFailed;
                    if (st != LENSED_OK) return engineFail(st, "plate");
                    continue;
                }
                if ((st = lensed_scene_track_backward(e, threshold, (uint32_t)last)) != LENSED_OK) return engineFail(st, "backward tracking");
            }
            if ((st = lensed_scene_set_plate(e, (uint32_t)w, (uint32_t)h, 3, plate.data(), colorspace)) != LENSED_OK) return engineFail(st, "plate");
            if ((st = lensed_scene_set_frame(e, (uint32_t)frameNumber)) != LENSED_OK) return engineFail(st, "frame");
            if ((st = lensed_scene_track_backward(e, threshold, (uint32_t)last)) != LENSED_OK) return engineFail(st, "backward tracking");
        }
        if ((st = lensed_scene_set_frame(e, (uint32_t)frameNumber)) != LENSED_OK) return engineFail(st, "frame");
    }
    if ((st = lensed_scene_set_plate(e, (uint32_t)w, (uint32_t)h, 3, plate.data(), colorspace)) != LENSED_OK) return engineFail(st, "plate");
    // The engine holds its own copy of the plate, so the host side copies are freed.
    std::vector<float>().swap(plate);
    std::vector<float>().swap(inst->earlier);
    if (readsPlate(sources)) {
        if ((st = extract(tracking ? 1 : 0)) != LENSED_OK) return engineFail(st, "source extraction");
    }
    if (sources == kSourcesPlate3D && !sceneLights.empty()) {
        // The scene's lights join the plate's sources, and a plate source a scene light stands for is dropped, so a light in both draws once.
        size_t count = 0;
        if ((st = lensed_scene_add_scene_lights(e, sceneLights.c_str(), &count)) != LENSED_OK) return engineFail(st, "3D scene");
    } else if (sources == kSources3D) {
        // No scene plugged in gives no lights; the engine maps the scene's lights against the rig, as the app maps a USD import.
        if (sceneLights.empty()) {
            if ((st = lensed_scene_set_emitters(e, nullptr, 0)) != LENSED_OK) return engineFail(st, "3D scene");
        } else {
            size_t count = 0;
            if ((st = lensed_scene_set_scene_lights(e, sceneLights.c_str(), &count)) != LENSED_OK) return engineFail(st, "3D scene");
        }
    }
    // The manual source, a disk of its size around its position on the frame at its brightness (lensed_scene_add_manual_source), added after the tracked plate sources so their track state is kept.
    for (size_t k = 0; k < lights.size(); k++) {
        const Light &l = lights[k];
        const double cx = l.x * renderScale[0] - source.bounds.x1;
        const double cy = source.bounds.y2 - l.y * renderScale[1];
        const double r = std::max(0.5, l.size * renderScale[0]);
        if ((st = lensed_scene_add_manual_source(e, cx, cy, r, l.brightness, l.brightness, l.brightness, (uint32_t)k)) != LENSED_OK) return engineFail(st, "manual source");
    }
    // The tracked sources for the overlay, in canonical coordinates: plate pixels from the source's bottom left corner over the render scale, y up.
    {
        std::vector<Instance::Mark> marks;
        if (tracking) {
            size_t n = 0;
            if ((st = lensed_scene_tracked_sources(e, sizeof(LensedTrackedSource), nullptr, 0, &n)) != LENSED_OK) return engineFail(st, "tracked sources");
            std::vector<LensedTrackedSource> list(n);
            if (n && (st = lensed_scene_tracked_sources(e, sizeof(LensedTrackedSource), list.data(), n, &n)) != LENSED_OK) return engineFail(st, "tracked sources");
            for (const LensedTrackedSource &t : list) {
                Instance::Mark m;
                m.onImage = std::isfinite(t.x) && std::isfinite(t.y);
                m.x = (source.bounds.x1 + t.x) / renderScale[0];
                m.y = (source.bounds.y2 - t.y) / renderScale[1];
                m.inFrame = m.onImage && t.x >= 0.0 && t.x <= w && t.y >= 0.0 && t.y <= h;
                m.radius = t.radius / renderScale[0];
                m.vx = t.vx / renderScale[0];
                m.vy = -t.vy / renderScale[1];
                m.fade = t.fade;
                m.carriedFrames = t.carried_frames;
                m.carried = t.carried != 0;
                marks.push_back(m);
            }
        }
        size_t carried = 0;
        for (const Instance::Mark &m : marks) carried += m.carried ? 1 : 0;
        if (debugLogPath() && !marks.empty()) {
            // The three largest tracked sources, in plate pixels from the top left.
            std::vector<Instance::Mark> largest = marks;
            std::sort(largest.begin(), largest.end(), [](const Instance::Mark &a, const Instance::Mark &b) { return a.radius > b.radius; });
            for (size_t k = 0; k < largest.size() && k < 3; k++) {
                const Instance::Mark &m = largest[k];
                debugLog("  source %zu: x %.1f y %.1f radius %.2f px, %s, carried %.0f frames, fade %.3f", k, m.x * renderScale[0] - source.bounds.x1, source.bounds.y2 - m.y * renderScale[1], m.radius * renderScale[0], m.carried ? "carried" : "seen", m.carriedFrames, m.fade);
            }
        }
        debugLog("render time %.3f frame %lld: %d by %d, threshold %g, tracking %d, tracked sources %zu, carried %zu, %.0f ms so far", time, frameNumber, w, h, threshold, tracking ? 1 : 0, marks.size(), carried,
                 std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - renderStart).count());
        std::lock_guard<std::mutex> marksGuard(inst->tracksLock);
        inst->tracks = std::move(marks);
        inst->tracksTime = time;
    }
    // The sources carried off the plate at this frame, for a host's link to the app (the Tracked sources file): {frame, emitters} with each emitter as core/sources.js gives one, plus its track fields.
    if (tracking && !trackFile.empty()) {
        size_t n = 0;
        if ((st = lensed_scene_tracked_sources(e, sizeof(LensedTrackedSource), nullptr, 0, &n)) != LENSED_OK) return engineFail(st, "tracked sources");
        std::vector<LensedTrackedSource> tracked(n);
        std::vector<LensedEmitter> emitters(n);
        size_t m = 0;
        if (n && (st = lensed_scene_tracked_sources(e, sizeof(LensedTrackedSource), tracked.data(), n, &n)) != LENSED_OK) return engineFail(st, "tracked sources");
        // The extraction of this frame again: the tracker gives back the state it holds, so this only copies the emitters out, in the order of the tracked sources.
        if (n && (st = lensed_scene_extract_emitters(e, threshold, 1, emitters.data(), n, &m)) != LENSED_OK) return engineFail(st, "source extraction");
        std::string json = "{\"frame\":" + std::to_string(frameNumber) + ",\"emitters\":[";
        bool first = true;
        char item[512];
        for (size_t i = 0; i < std::min(n, m); i++) {
            if (!tracked[i].carried) continue;
            const LensedEmitter &em = emitters[i];
            std::snprintf(item, sizeof(item),
                          "%s{\"dir\":[%.17g,%.17g,%.17g],\"distanceMm\":%.17g,\"radiance\":[%.17g,%.17g,%.17g],\"angularRadius\":%.17g,\"trackId\":%llu,\"carried\":true,\"carriedFrames\":%.17g,\"carriedBackward\":%s,\"carryFade\":%.17g}",
                          first ? "" : ",", em.dir[0], em.dir[1], em.dir[2], std::isfinite(em.distance_mm) ? em.distance_mm : 1e9, em.radiance[0], em.radiance[1], em.radiance[2], em.angular_radius,
                          (unsigned long long)tracked[i].track_id, tracked[i].carried_frames, tracked[i].backward ? "true" : "false", tracked[i].fade);
            json += item;
            first = false;
        }
        json += "]}";
#ifdef _WIN32
        std::ofstream out(widen(trackFile), std::ios::binary | std::ios::trunc);
#else
        std::ofstream out(trackFile, std::ios::binary | std::ios::trunc);
#endif
        if (out) out << json;
    }

    // Only the output layer is read back from the GPU; the composite reads the layers it sums.
    // Beauty, the plate, and a light layer alone are the engine's composite with the other gains at zero, so the gain and exposure apply by the engine's own rule.
    // Response, noise, and grain come from the sum the composite adds them to, plate included, so each is read as it is with the composite's gains and takes its own gain here.
    // A mask layer (the dust map) and a layer the composite does not take are read as they are.
    const char *layer = outputMode == 0 ? "composite" : outputMode == 1 ? "composite" : gLayers[(size_t)outputMode - 2].c_str();
    float layerGain = 1.0f;
    if (outputMode == 1) {
        for (size_t i = 0; i < gLayers.size(); i++) {
            if (gLayerMix[i] == "plate") gains[i].gain = 0.0f;
        }
    } else if (outputMode >= 2) {
        size_t k = (size_t)outputMode - 2;
        const std::string &mix = gLayerMix[k];
        if (mix == "light" || mix == "difference" || mix == "plate") {
            double gain = 1.0;
            gParam->paramGetValueAtTime(param(effect, (gLayers[k] + "Gain").c_str()), time, &gain);
            if (mix == "difference") {
                layerGain = (float)gain;
            } else {
                for (size_t i = 0; i < gLayers.size(); i++) gains[i].gain = i == k ? (float)gain : 0.0f;
                layer = "composite";
            }
        }
    }
    const char *const layers[] = {layer};
    LensedView view{exposure, 0, 0, gains.data(), gains.size(), abortRequested, &abortContext, layers, 1};
    tScene = sinceStart();
    LensedStatus status = lensed_render(e, &view);
    tDrawn = sinceStart();
    if (status == LENSED_CANCELLED) return kOfxStatFailed;
    if (status != LENSED_OK) return engineFail(status, "render");

    uint32_t lw = 0, lh = 0, lc = 0;
    std::vector<float> &pixels = inst->pixels;
    st = lensed_layer_get(e, layer, &lw, &lh, &lc, nullptr, 0);
    if (st == LENSED_NOT_FOUND && outputMode >= 2) {
        // A layer whose section the rig has off is not drawn; its output is what the composite takes from it: nothing, or for a mask (the dust map) no change.
        const bool mask = gLayerMix[(size_t)outputMode - 2] == "mask";
        lw = (uint32_t)w;
        lh = (uint32_t)h;
        lc = 3;
        pixels.assign((size_t)w * h * 3, mask ? 1.0f : 0.0f);
    } else {
        if (st != LENSED_OK) return engineFail(st, layer);
        pixels.resize((size_t)lw * lh * lc);
        if ((st = lensed_layer_get(e, layer, &lw, &lh, &lc, pixels.data(), pixels.size())) != LENSED_OK) return engineFail(st, layer);
        if (layerGain != 1.0f) {
            for (float &v : pixels) v *= layerGain;
        }
    }
    if ((int)lw != w || (int)lh != h) return failWith(effect, "the layer size differs from the source.");
    tRead = sinceStart();
    if (debugLogPath()) {
        double sum = 0.0;
        for (float v : pixels) sum += v;
        debugLog("render frame %lld: output %s, sum %.6g, %.0f ms", frameNumber, layer, sum, std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - renderStart).count());
    }
    if (gEffect->abort(effect)) return kOfxStatFailed;
    const double tWrite = sinceStart();

    // Write the render window: output pixel (x, y) is layer pixel (x - x1, y2 - 1 - y) of the source bounds; alpha is the source alpha in the composite and 1 for a layer alone.
    int y0 = std::max(window.y1, output.bounds.y1), y1 = std::min(window.y2, output.bounds.y2);
    int x0 = std::max(window.x1, output.bounds.x1), x1 = std::min(window.x2, output.bounds.x2);
    for (int y = y0; y < y1; y++) {
        float *dst = output.row(y) + (ptrdiff_t)(x0 - output.bounds.x1) * outCh;
        int ly = source.bounds.y2 - 1 - y;
        bool inside = ly >= 0 && ly < h;
        for (int x = x0; x < x1; x++, dst += outCh) {
            int lx = x - source.bounds.x1;
            if (!inside || lx < 0 || lx >= w) {
                for (int c = 0; c < outCh; c++) dst[c] = 0.0f;
                continue;
            }
            const float *p = &pixels[((size_t)ly * w + lx) * 3];
            dst[0] = encodeTransfer(p[0], transfer);
            dst[1] = encodeTransfer(p[1], transfer);
            dst[2] = encodeTransfer(p[2], transfer);
            if (outCh == 4) dst[3] = (outputMode == 0 && inCh == 4) ? source.row(y)[lx * 4 + 3] : 1.0f;
        }
    }
    debugLog("frame %lld times: source image %.1f ms, output image %.1f, parameters %.1f, waited for the engine %.1f, rig %.1f, plate copy %.1f, plate and sources %.1f, render %.1f, layer read %.1f, output copy %.1f, total %.1f, window %d %d %d %d, scale %g",
             frameNumber, tSource, tFetched - tSource, tParams - tFetched, tLocked - tParams, tRig - tLocked, tPlate - tRig, tScene - tPlate, tDrawn - tScene, tRead - tDrawn, sinceStart() - tWrite, sinceStart(), window.x1, window.y1, window.x2, window.y2, renderScale[0]);
    // The engine keeps the output layer of this render, so the copy written to the host is freed.
    std::vector<float>().swap(pixels);
    // A plate that gives many sources gets a warning on the node, since the ghosts, starburst, and glare are drawn for each source.
    if (readsPlate(sources) && extracted >= kManySources) {
        warnings.push_back(std::to_string(extracted) + " sources on the plate at threshold " + numberText(threshold) + "; ghosts, starburst, and glare are drawn for each. Raise Threshold or lower Max sources to draw fewer.");
    }
    // The warnings show as one persistent message, which the next render without a warning clears.
    if (warnings.empty()) {
        clearError(effect);
    } else {
        std::string text = "Lensed: ";
        for (size_t i = 0; i < warnings.size(); i++) text += (i ? "; " : "") + warnings[i];
        postWarning(effect, text);
    }
    return kOfxStatOK;
}

}  // namespace lensed_ofx
