// Render action of the Lensed effect for Autograph: the plate, its depth, and the scene are read from the host, handed to the engine through the C ABI of engine/lensed-ffi, and the frame is written back.
// A copy of plugins/ofx/src/lensed_ofx_render.cpp that diverges for Autograph; every change is marked "Autograph:".

#include "lensed_ag.h"

#include <filesystem>
#ifdef _WIN32
#include <share.h>
#endif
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
        release();
    }
    // Autograph: releases the image now, before the render's lock and messages; the destructor then does nothing.
    void release() {
        if (!handle) return;
        traceStep("before release image");
        gEffect->clipReleaseImage(handle);
        traceStep("after release image");
        handle = nullptr;
        data = nullptr;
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

// Autograph: whether the host asks the render to stop (the image effect suite's abort).
// Not asked in Autograph 2027.1: in 16 test runs its abort never stopped a render in progress, and twice it did not return, once for about 300 s until the next viewer change and once at all while a script call on its main thread waited for the render; any other host is asked as in the original.
bool hostAborts(OfxImageEffectHandle effect) {
    return !gIsAutograph && gEffect->abort(effect);
}

struct AbortContext {
    OfxImageEffectHandle effect;
    // Autograph: how often the engine asked, and whether the host said to stop, for the log.
    int polls = 0;
    bool aborted = false;
};

int32_t abortRequested(void *user) {
    AbortContext *a = static_cast<AbortContext *>(user);
    a->polls++;
    if (hostAborts(a->effect)) a->aborted = true;
    return a->aborted ? 1 : 0;
}

// Autograph: in Autograph the effect's instances render on a pool of one GPU engine (LENSED_ENGINES 1 while the pool of the bundle's kernels is made), so the engine takes the whole memory share; any other host gets the stock pool.
// The stock pool of two engines gives each half the share, which on an integrated GPU refused a 1080p depth of field frame inside Autograph that the same share renders alone; Autograph renders one frame of an effect at a time, so a second engine would only hold memory.
// A LENSED_ENGINES the user set, empty included, is left as it is; on Windows an unset one is set for the call and removed again, so another plugin's pool in the process is made as it would be, and on POSIX it is set once at load (onLoad).
LensedEngine *createEngine(const LensedEngineOptions &options) {
    if (!gIsAutograph) return lensed_engine_create_pooled(&options);
#ifdef _WIN32
    static std::mutex lock;
    std::lock_guard<std::mutex> guard(lock);
    SetLastError(ERROR_SUCCESS);
    const bool userSet = GetEnvironmentVariableW(L"LENSED_ENGINES", nullptr, 0) > 0 || GetLastError() != ERROR_ENVVAR_NOT_FOUND;
    if (!userSet) SetEnvironmentVariableW(L"LENSED_ENGINES", L"1");
    LensedEngine *e = lensed_engine_create_pooled(&options);
    if (!userSet) SetEnvironmentVariableW(L"LENSED_ENGINES", nullptr);
    return e;
#else
    return lensed_engine_create_pooled(&options);
#endif
}

// Autograph: whether an engine message is the refusal of a frame that does not fit the GPU memory budget, or a GPU that ran out of memory.
bool isMemoryError(const std::string &message) {
    return message.find("GPU memory") != std::string::npos || message.find("out of memory") != std::string::npos || message.find("Out of Memory") != std::string::npos;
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
    // Autograph: opened shared, so a line is not lost while a test script reads the log.
    FILE *f = _wfsopen(widen(path).c_str(), L"a", _SH_DENYNO);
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
    paramGetAt(param(effect, "trackCarryFrames"), time, &carry);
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
    paramGetAt(param(effect, kParamTrack), time, &track);
    paramGetAt(param(effect, kParamSources), time, &sources);
    double range[2] = {time, time};
    if (track && readsPlate(sources)) {
        const long long frame = (long long)std::floor(time + 0.5);
        const TrackSpan span = trackSpan(effect, time, frame);
        range[0] = std::min(time, (double)span.first);
        int backward = 1;
        paramGetAt(param(effect, "trackBackward"), time, &backward);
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
    // Autograph: this render's messages find the instance without a host call, and on Autograph go to the message worker.
    RenderMessages renderMessages(inst);
    OfxTime time = 0;
    gProp->propGetDouble(inArgs, kOfxPropTime, 0, &time);
    OfxRectI window;
    gProp->propGetIntN(inArgs, kOfxImageEffectPropRenderWindow, 4, &window.x1);
    // Autograph: how the host asked for the frame, for the log: whether the viewer waits for it and whether it is one of a sequence (a frame Autograph renders ahead).
    // Autograph 2027.1 asks for a frame the viewer shows twice: interactive, then again as one of a sequence while it renders the frames around it ahead.
    int interactive = -1, sequential = -1;
    gProp->propGetInt(inArgs, kOfxImageEffectPropInteractiveRenderStatus, 0, &interactive);
    gProp->propGetInt(inArgs, kOfxImageEffectPropSequentialRenderStatus, 0, &sequential);
    debugLog("asked frame %lld: interactive %d, sequential %d", (long long)std::floor(time + 0.5), interactive, sequential);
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
        paramGetAt(param(effect, kParamRig), time, &s);
        rigPath = s ? s : "";
    }
    paramGetAt(param(effect, kParamColorspace), time, &colorspace);
    // A display encoded plate is decoded to linear Rec. 709 for the engine, and the output encoded back with the same curve.
    const Transfer transfer = transferOf(colorspace);
    if (transfer != kTransferLinear || colorspace < 0 || colorspace > 2) colorspace = LENSED_COLORSPACE_LINEAR_REC709;
    paramGetAt(param(effect, kParamThreshold), time, &threshold);
    paramGetAt(param(effect, kParamTrack), time, &track);
    paramGetAt(param(effect, kParamExposure), time, &exposure);
    paramGetAt(param(effect, kParamGhostScale), time, &ghostScale);
    double cameraAperture = 0.0, sceneUnit = 0.0;
    paramGetAt(param(effect, kParamCameraAperture), time, &cameraAperture);
    double cameraFocal = 0.0;
    paramGetAt(param(effect, kParamCameraFocal), time, &cameraFocal);
    int plateSqueeze = 0;
    paramGetAt(param(effect, kParamPlateSqueeze), time, &plateSqueeze);
    paramGetAt(param(effect, kParamSceneUnit), time, &sceneUnit);
    int cameraFit = 0;
    paramGetAt(param(effect, kParamCameraFit), time, &cameraFit);
    cameraFit = std::min(1, std::max(0, cameraFit));
    int switchSections = 0, rowsVersion = kRowsVersion;
    paramGetAt(param(effect, kParamViewRows), time, &switchSections);
    paramGetAt(param(effect, kParamRowsVersion), time, &rowsVersion);
    paramGetAt(param(effect, kParamOutput), time, &outputMode);
    int sources = kSourcesPlate;
    paramGetAt(param(effect, kParamSources), time, &sources);
    std::string sceneLights;
    std::string trackFile;
    {
        char *s = nullptr;
        paramGetAt(param(effect, kParamTrackFile), time, &s);
        trackFile = s ? s : "";
    }
    std::string lightSelection;
    if (readsScene(sources)) {
        char *s = nullptr;
        paramGetAt(param(effect, kParamSceneLights), time, &s);
        sceneLights = s ? s : "";
        s = nullptr;
        paramGetAt(param(effect, kParamSceneLightSelection), time, &s);
        lightSelection = s ? s : "";
        // Only a JSON object is a selection; anything else leaves the rig's.
        const size_t first = lightSelection.find_first_not_of(" \t\r\n");
        if (first == std::string::npos || lightSelection[first] != '{') lightSelection.clear();
    }
    int flareTint = 0;
    double tint[3] = {1.0, 1.0, 1.0};
    paramGetAt(param(effect, kParamFlareTint), time, &flareTint);
    paramGetAt(param(effect, kParamFlareTintColor), time, &tint[0], &tint[1], &tint[2]);
    // The manual source is the first light slot; it is added to the sources of any Sources choice while its Light parameter is on (with Manual alone, it is the only source).
    struct Light {
        double x, y, brightness, size;
    };
    std::vector<Light> lights;
    {
        int on = 0;
        paramGetAt(param(effect, kParamLight), time, &on);
        if (on) {
            Light l{0.0, 0.0, 100.0, 2.0};
            paramGetAt(param(effect, kParamLightPosition), time, &l.x, &l.y);
            paramGetAt(param(effect, kParamLightBrightness), time, &l.brightness);
            paramGetAt(param(effect, kParamLightSize), time, &l.size);
            lights.push_back(l);
        }
    }
    double renderScale[2] = {1.0, 1.0};
    gProp->propGetDoubleN(inArgs, kOfxImageEffectPropRenderScale, 2, renderScale);
    // Autograph: the scale that takes an XY parameter to pixels of this render: the render scale, or 1 on a host that has applied it already (gPointsScaled).
    const double pointScale[2] = {gPointsScaled ? 1.0 : renderScale[0], gPointsScaled ? 1.0 : renderScale[1]};
    int blurResolution = 0;
    paramGetAt(param(effect, kParamBlurResolution), time, &blurResolution);
    std::vector<LensedLayerGain> gains;
    for (const std::string &name : gLayers) {
        int enabled = 1;
        double gain = 1.0;
        paramGetAt(param(effect, (name + "Enable").c_str()), time, &enabled);
        paramGetAt(param(effect, (name + "Gain").c_str()), time, &gain);
        gains.push_back(LensedLayerGain{nullptr, enabled ? (float)gain : 0.0f});
    }
    for (size_t i = 0; i < gLayers.size(); i++) gains[i].name = gLayers[i].c_str();
    // Autograph: the composition camera this frame follows (Camera) or focuses with (Focus from Camera), read at this frame before the instance is locked, as the parameters are; and the output's alpha.
    int cameraMode = 0, followFNumber = 1, followFov = 1, focusFromCamera = kFocusRig, alphaMode = 0;
    paramGetAt(param(effect, kParamCamera), time, &cameraMode);
    paramGetAt(param(effect, kParamCameraFollowFNumber), time, &followFNumber);
    paramGetAt(param(effect, kParamCameraFollowFov), time, &followFov);
    paramGetAt(param(effect, kParamFocusFrom), time, &focusFromCamera);
    paramGetAt(param(effect, kParamAlpha), time, &alphaMode);
    CompCamera compCamera;
    std::string cameraWhy;
    const bool cameraRead = (cameraMode == 1 || focusFromCamera == kFocusCamera) && readCompCamera(effect, time, compCamera, cameraWhy);
    // The camera's film back and field of view are followed for a perspective camera that gives them; its f-stop when Autograph writes one (only above 0, never for its default camera).
    const bool fovFollowed = cameraMode == 1 && followFov && cameraRead && compCamera.perspective && compCamera.apertureMm() > 0.0;
    const bool fNumberFollowed = cameraMode == 1 && followFNumber && cameraRead && compCamera.fStop > 0.0;
    // What falls back to the typed values, worded for the render's warning and the overlay's readout.
    std::vector<std::string> cameraNotes;
    if (cameraMode == 1 && !cameraRead) cameraNotes.push_back("Camera follows the composition camera, but " + cameraWhy + "; the typed values are used");
    if (cameraMode == 1 && cameraRead && followFov && !fovFollowed) cameraNotes.push_back("the composition camera gives no field of view (an orthographic camera?); Camera aperture and Camera FOV are used");
    if (cameraMode == 1 && cameraRead && followFNumber && !fNumberFollowed) cameraNotes.push_back("the composition camera has no f-stop (set it above 0; Autograph's default camera has none); the lens's f-number is used");
    if (focusFromCamera == kFocusCamera && !cameraRead) cameraNotes.push_back("Focus from Camera: " + cameraWhy + "; the rig's focus is used");
    if (focusFromCamera == kFocusCamera && cameraRead && !(compCamera.focusPx > 0.0 && compCamera.unitScale > 0.0)) cameraNotes.push_back("the composition camera has no focus distance (set it above 0; Autograph's default camera has none); the rig's focus is used");
    double sceneScaleM = 1.0;
    paramGetAt(param(effect, kParamDepthSceneScale), time, &sceneScaleM);
    sceneScaleM = std::max(1e-9, sceneScaleM);
    // The focus depth the camera gives: its focus distance in composition pixels over the pixels of a 3D unit, in Scene scale meters, so a depth from Autograph's 3D render in 3D units and the camera's focus agree.
    const double cameraFocusDepthMm = cameraRead && compCamera.focusPx > 0.0 && compCamera.unitScale > 0.0 ? compCamera.focusPx / compCamera.unitScale * sceneScaleM * 1000.0 : NAN;
    // The camera's field spans the composition's width; Source, in the layer's own canonical pixels, spans its share of it, so the aperture the camera gives across Source is the aperture across the composition times Source's width over the composition's.
    // The composition's width is the metadata's, else the project's; the layer is taken as unscaled and centred, since an effect cannot read its layer's transform.
    double compWidth = cameraRead ? compCamera.compSize[0] : 0.0;
    if (!(compWidth > 0.0)) {
        OfxPropertySetHandle effectProps = nullptr;
        double size[2] = {0.0, 0.0};
        if (gEffect->getPropertySet(effect, &effectProps) == kOfxStatOK && effectProps && gProp->propGetDoubleN(effectProps, kOfxImageEffectPropProjectSize, 2, size) == kOfxStatOK) compWidth = size[0];
    }
    const double sourceWidth = (source.bounds.x2 - source.bounds.x1) / (renderScale[0] > 0.0 ? renderScale[0] : 1.0);
    const double sourceShare = compWidth > 0.0 && sourceWidth > 0.0 ? sourceWidth / compWidth : 1.0;
    const double cameraApertureMm = fovFollowed ? compCamera.apertureMm() * sourceShare : 0.0;
    if (fovFollowed && !(compWidth > 0.0)) cameraNotes.push_back("the composition's width is not known, so Source is taken to span the camera's whole field");
    if (fovFollowed && std::fabs(sourceShare - 1.0) > 1e-3) {
        char share[200];
        std::snprintf(share, sizeof share, "Source is %.0f px wide in a %.0f px composition: it is taken to span that share of the camera's field, unscaled and centred", sourceWidth, compWidth);
        cameraNotes.push_back(share);
    }
    if (cameraRead)
        debugLog("camera frame %lld: %s%s, f-stop %g, focus %g px = %g units = %g mm, focal %g mm, film back %g by %g mm, %s, field of view %g by %g degrees, aperture across %g mm",
                 (long long)std::floor(time + 0.5), compCamera.name.c_str(), compCamera.isDefault ? " (default)" : "", compCamera.fStop, compCamera.focusPx, compCamera.unitScale > 0.0 ? compCamera.focusPx / compCamera.unitScale : 0.0,
                 cameraFocusDepthMm, compCamera.focalMm, compCamera.filmBack[0], compCamera.filmBack[1], compCamera.filmFit.c_str(), compCamera.fov[0], compCamera.fov[1], compCamera.apertureMm());

    const double tParams = sinceStart();
    // Autograph: released before the render posts its messages (below).
    std::unique_lock<std::mutex> guard(inst->lock);
    tLocked = sinceStart();
    AbortContext abortContext{effect};
    if (hostAborts(effect)) {
        // Autograph: logged, so a frame the host abandons shows in the log.
        debugLog("render time %g: abandoned at the host's request before it started", time);
        return kOfxStatFailed;
    }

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
            inst->engineHoldsAlpha = false;
        }
        return failWith(effect, text);
    };

    if (!inst->engine) {
        std::string kernels = gResources + "/kernels";
        LensedEngineOptions options{gResources.empty() ? nullptr : kernels.c_str(), 0};
        // Every instance renders on the process's engine pool (LENSED_ENGINES GPU engines), so GPU memory does not grow with the number of instances.
        inst->engine = createEngine(options);
        if (!inst->engine) return failWith(effect, engineError("engine"));
        // A render keeps only the output layer, and the engine drops its readback buffers after each render (docs/PLUGINS.md, Memory).
        LensedStatus policy = lensed_engine_set_memory_policy(inst->engine, LENSED_MEMORY_KEEP_REQUESTED_LAYERS | LENSED_MEMORY_RELEASE_READBACK);
        if (policy != LENSED_OK) return failWith(effect, engineError("memory policy"));
    }
    LensedEngine *e = inst->engine;
    // Autograph: Retrack pressed since the last render forgets the tracked frames now (Instance::retrack).
    if (inst->retrack.exchange(false)) lensed_scene_track_clear(e);
    inst->rendered = true;
    LensedStatus st = LENSED_OK;
    {
        // The share of GPU memory takes effect at this render; the same share again changes nothing.
        double share = memoryShareDefault();
        paramGetAt(param(effect, kParamMemoryShare), time, &share);
        if ((st = lensed_engine_set_memory_share(e, std::min(kMemoryShareMax, std::max(kMemoryShareMin, share)))) != LENSED_OK) return engineFail(st, "memory share");
    }

    // The rig overrides of the rig panel, under the rig patch below; the engine takes them before the rig file, so a new rig file reads with them.
    {
        char *s = nullptr;
        paramGetAt(param(effect, kParamRigOverrides), time, &s);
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
            paramGetAt(param(effect, kParamLensRef), time, &s);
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

    // A 3D scene's camera, read from the scene lights of this frame, sets the sensor; the Camera aperture and focal length parameters stand in only when the scene has none.
    double apertureMm = cameraAperture, focalMm = cameraFocal;
    if (readsScene(sources) && !sceneLights.empty()) {
        double a = 0.0, f = 0.0;
        if (lensed_scene_lights_camera(sceneLights.c_str(), &a, &f) == LENSED_OK) {
            apertureMm = a;
            focalMm = f;
        }
    }
    // Autograph: the followed composition camera sets the sensor in their place: its aperture across the composition at its focal length, so Source spans the camera's field.
    if (fovFollowed) {
        apertureMm = cameraApertureMm;
        focalMm = compCamera.focalMm;
    }
    // The sensor width below reads the rig's camera.fit, so a new lens fit goes into the rig first; the patch that follows replaces this one, and carries the fit.
    // Autograph: made before the depth is read, whose near clamp and radial reading take the sensor width too.
    if (apertureMm > 0.0 && inst->lensFit != cameraFit) {
        char fit[96];
        std::snprintf(fit, sizeof(fit), "{\"camera\":{\"fit\":\"%s\"}}", kCameraFitValues[cameraFit]);
        if ((st = lensed_scene_patch_rig(e, fit)) != LENSED_OK) return engineFail(st, "lens fit");
        inst->patch.clear();
        inst->lensFit = cameraFit;
    }
    // The lens's numbers this frame renders with, which the radial reading, the near clamp, and the followed f-number read: its efl and plate camera focal length in mm, and the sensor width.
    // They come from the rig file under the overrides (merged leaf by leaf, as lensed_rig_overrides_merge merges a patch into overrides) at this frame's zoom, and the sensor width a camera's aperture sets.
    double efl = 0.0, plateFocal = 0.0, sensorWidth = 0.0;
    {
        std::string merged = inst->rigText;
        auto mergeInto = [&](const std::string &patchText) {
            std::string m;
            if (ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_rig_overrides_merge("{}", merged.c_str(), patchText.c_str(), dst, cap, len); }, m)) merged = m;
        };
        if (!inst->overrides.empty() && inst->overrides != "null") mergeInto(inst->overrides);
        double frameZoom = -1.0;
        paramGetAt(param(effect, kParamFrameZoom), time, &frameZoom);
        if (frameZoom >= 0.0 && std::isfinite(frameZoom)) {
            char zoom[96];
            std::snprintf(zoom, sizeof zoom, "{\"lens\":{\"zoom\":{\"position\":%.17g}}}", std::min(1.0, frameZoom));
            const std::string unzoomed = merged;
            mergeInto(zoom);
            double probe = 0.0;
            if (lensed_frame_focal(merged.c_str(), &probe, nullptr, nullptr) != LENSED_OK) merged = unzoomed;
        }
        double focusFocal = 0.0;
        if (lensed_frame_focal(merged.c_str(), &efl, &focusFocal, &plateFocal) != LENSED_OK && lensed_frame_focal(inst->rigText.c_str(), &efl, &focusFocal, &plateFocal) != LENSED_OK) efl = plateFocal = 0.0;
        const std::vector<std::string> width = rigValues(*inst, "sensor.width");
        sensorWidth = jsonNumber(width.empty() ? std::string() : width[0], 36.0);
        // Autograph: a camera's aperture sets the width as lensed_scene_camera_sensor_width does, here without the image scale's change with the focus (the aperture times the efl over the camera's focal length, or over the lens's squeeze),
        // since the engine's rig still holds the last render's focus; the radial reading and the near clamp read this width, so they do not depend on which frame was rendered before. The patch takes the exact width at this frame's focus (below).
        if (apertureMm > 0.0) {
            double squeeze = 1.0;
            if (lensed_lens_squeeze(inst->rigText.c_str(), &squeeze) != LENSED_OK || !(squeeze > 0.0)) squeeze = 1.0;
            sensorWidth = cameraFit == 0 && focalMm > 0.0 && efl > 0.0 ? apertureMm * efl / focalMm : apertureMm / squeeze;
        }
    }
    // Autograph: the f-number the followed camera's f-stop sets at a sensor width, NaN when none is followed.
    // With its field of view followed, the lens takes the f-number whose blur is the camera's: a blur diameter in pixels of the entrance pupil (efl over f-number) times the efl times the change of inverse depth over the sensor width,
    // against the camera's focal length over its f-stop times its focal length over its aperture, so N = f-stop (efl / focal length)^2 (aperture / sensor width): with Fit to camera about the f-stop times efl / focal length, the f-number of an equivalent format.
    // Without it the lens keeps its own field, and takes the f-stop as it is.
    auto cameraFNumberWanted = [&](double width) {
        if (!fNumberFollowed) return (double)NAN;
        if (fovFollowed && efl > 0.0 && width > 0.0 && compCamera.focalMm > 0.0) return compCamera.fStop * (efl / compCamera.focalMm) * (efl / compCamera.focalMm) * (cameraApertureMm / width);
        return compCamera.fStop;
    };
    // The lens cannot open wider than its prescription's wide open f-number, at which the engine's iris stops (iris.fNumber below it renders as it); the lens file states it (meta.tags.aperture.fNumber, from the prescription; for a zoom, at one of its positions).
    // A followed f-number below it is drawn at it, and the readout shows the f-number drawn, with a warning of how much less blur that gives than the camera's.
    double lensOpenFNumber = 0.0;
    if (fNumberFollowed) {
        const std::vector<std::string> open = rigValues(*inst, "meta.tags.aperture.fNumber");
        lensOpenFNumber = open.empty() ? 0.0 : std::max(0.0, jsonNumber(open[0], 0.0));
    }
    auto cameraFNumberAt = [&](double width) {
        const double n = cameraFNumberWanted(width);
        return lensOpenFNumber > 0.0 && n < lensOpenFNumber ? lensOpenFNumber : n;
    };
    double cameraLensFNumber = cameraFNumberAt(sensorWidth);
    // Autograph: one depth layer, Source's premultiplied RGBA with the depth of the Depth input under each of its pixels (readDepth), while Depth is connected and the depth of field uses depth, or Focus from is Point; otherwise the engine holds no depth plate.
    // The original reads up to three layers from pairs of FG, MG, and BG clips of one size each; Autograph's Depth image may differ from Source in size and place.
    // A layer equal to the one the engine holds already is not set again, so a new exposure or a repeated frame keeps the packed plate, its fill, and the depth of field's held state.
    std::vector<std::string> warnings = cameraNotes;
    // Autograph: whether the output's alpha is imaged through the lens (Alpha), which images the layer as an opaque picture.
    const bool alphaThrough = alphaMode == 1 && outputMode == 0 && inCh == 4 && outCh == 4;
    int depthLayers = 0, depthW = 0, depthH = 0;
    bool dofOn = false;
    const bool depthConnected = optionalClipConnected(effect, kDepthClip);
    int focusFrom = kFocusRig;
    paramGetAt(param(effect, kParamFocusFrom), time, &focusFrom);
    // Autograph: the Depth group's reading, for the Depth input and for Focus depth value.
    const DepthReading depthSettings = depthReadingAt(effect, time);
    // Autograph: the depth in focus that Focus from Depth value or Camera gives, known before the depth is read; NaN for the other sources.
    double knownFocusDepthMm = NAN;
    if (focusFrom == kFocusDepthValue) {
        double value = 3.0;
        paramGetAt(param(effect, kParamFocusDepthValue), time, &value);
        // A value is read as the Depth input's value on the axis, where a distance from the camera is the distance along it; one that gives no distance is infinity.
        knownFocusDepthMm = depthMmOf(value, depthSettings);
    } else if (focusFrom == kFocusCamera) {
        knownFocusDepthMm = cameraFocusDepthMm;
    }
    {
        const std::vector<std::string> dof = rigValues(*inst, "depthOfField.enabled\ndepthOfField.useDepth\nsensor.width\niris.fNumber\ndepthOfField.plateOverscan\nsensor.focusDistanceMm");
        dofOn = dof.size() == 6 && dof[0] == "true";
        const bool useDepth = dof.size() == 6 && dof[1] != "false";
        auto rigAt = [&](size_t k) { return k < dof.size() ? dof[k] : std::string(); };
        std::vector<float> &rgba = inst->depthRgbaNew;
        std::vector<float> &mm = inst->depthMmNew;
        rgba.clear();
        mm.clear();
        if (depthConnected && ((dofOn && useDepth) || focusFrom == kFocusPoint)) {
            Image depth;
            // A connected input that delivers no image is an upstream error or a cancel, which the host reports.
            if (!depth.fetch(effect, kDepthClip, time)) return kOfxStatFailed;
            const int dc = depth.components == kOfxImageComponentAlpha ? 1 : depth.channels();
            if (depth.depth != kOfxBitDepthFloat || !dc) return failWith(effect, "the Depth input needs a 32 bit float image.", kOfxStatErrUnsupported);
            double fov = 0.0;
            paramGetAt(param(effect, kParamDepthFov), time, &fov);
            DepthReading reading = depthSettings;
            const int dw = depth.bounds.x2 - depth.bounds.x1;
            // Autograph: or the followed camera's field of view across the composition, in place of Camera FOV, whose centre is the layer's (canonical 0, 0) for a Depth input laid by position.
            double fovWidth = dw;
            if (fovFollowed && compWidth > 0.0) {
                fov = compCamera.fov[0];
                // A Depth image stretched over Source has pixels of Source's width over its own, so the composition's width in them is that many times fewer.
                fovWidth = compWidth * renderScale[0] * (reading.stretch ? (double)dw / w : 1.0);
            }
            // The lens's numbers (efl, plate focal, sensorWidth above) the radial correction and the near clamp read, with the f-number of this frame.
            const double overscan = std::max(0.0, jsonNumber(rigAt(4), 0.0));
            if (reading.radial) {
                // The Depth image's width spans Camera FOV, about its own center.
                // Without one, the lens's plate camera spans the frame and the plate overscan on each side: Source's width about Source's center by position, the Depth image's stretched over it.
                if (fov > 0.0) {
                    reading.focalPx = focalPxOfFov(fov, fovWidth);
                    if (fovFollowed && compWidth > 0.0 && !reading.stretch) reading.centerX = reading.centerY = 0.0;
                } else if (sensorWidth > 0.0) {
                    reading.focalPx = plateFocal * (reading.stretch ? dw : w) / (sensorWidth * (1.0 + 2.0 * overscan));
                    if (!reading.stretch) {
                        reading.centerX = 0.5 * (source.bounds.x1 + source.bounds.x2);
                        reading.centerY = 0.5 * (source.bounds.y1 + source.bounds.y2);
                    }
                }
                if (!(reading.focalPx > 0.0)) warnings.push_back("the Depth input's distances from the camera are read along the axis, since the lens gives no field of view; set Camera FOV");
            }
            PixelView view;
            view.data = depth.data;
            view.bounds = depth.bounds;
            view.rowBytes = depth.rowBytes;
            view.channels = dc;
            DepthStats stats;
            readDepth(view, source.bounds, reading, mm, stats);
            // Depths so near that the blur would cover a quarter of the frame are drawn at the nearest depth that does not, with a warning: a wrong unit or scale (millimeters read as meters) would otherwise take minutes a frame or exceed the engine's depth bands.
            // The blur radius is the thin lens one of the lens at this frame's f-number and focus, in pixels of this render; the frame's size cancels out, so the clamp is the same at any render scale.
            {
                double fNumber = jsonNumber(rigAt(3), 0.0), frameFNumber = 0.0;
                paramGetAt(param(effect, kParamFrameFNumber), time, &frameFNumber);
                if (frameFNumber > 0.0) fNumber = frameFNumber;
                // Autograph: the f-number the followed camera sets.
                if (std::isfinite(cameraLensFNumber)) fNumber = cameraLensFNumber;
                double focusAt = jsonNumber(rigAt(5), kFocusInfinityMm);
                if (focusFrom == kFocusDistance) paramGetAt(param(effect, kParamFocusDistance), time, &focusAt);
                else if (focusFrom == kFocusDepth) paramGetAt(param(effect, kParamFocusDepth), time, &focusAt);
                else if (focusFrom == kFocusPoint) focusAt = kFocusInfinityMm;
                // Autograph: the depth Focus depth value or the camera gives.
                else if (!std::isnan(knownFocusDepthMm)) focusAt = knownFocusDepthMm;
                if (efl > 0.0 && fNumber > 0.0 && sensorWidth > 0.0 && std::isfinite(stats.nearestMm)) {
                    const double slope = efl / (2.0 * fNumber) * efl / 1000.0 * w / sensorWidth;
                    const double maxBlur = kMaxBlurShare * std::max(w, h);
                    const double qFocus = focusAt > 0.0 && focusAt < kFocusInfinityMm ? 1000.0 / focusAt : 0.0;
                    const double minMm = 1000.0 / (qFocus + maxBlur / slope);
                    if (stats.nearestMm < minMm) {
                        const size_t n = clampNearDepth(mm, minMm);
                        float nearest = INFINITY;
                        for (float z : mm) nearest = std::min(nearest, z);
                        debugLog("depth frame %lld: %zu of %zu depths nearer than %.9g mm drawn at it, nearest now %.9g mm", frameNumber, n, stats.total, minMm, (double)nearest);
                        char text[256];
                        std::snprintf(text, sizeof text, "%.3g%% of the depth is nearer than %.4g m, where the blur would pass %.0f px; it is drawn at %.4g m. Check Depth unit and Scene scale",
                                      100.0 * (double)n / (double)std::max<size_t>(1, stats.total), minMm / 1000.0, maxBlur, minMm / 1000.0);
                        warnings.push_back(text);
                    }
                }
            }
            if (stats.outside * 100 > stats.total) {
                char text[160];
                std::snprintf(text, sizeof text, "the Depth input covers %.3g%% of Source; the rest reads the depth at its nearest edge", 100.0 - 100.0 * (double)stats.outside / (double)stats.total);
                warnings.push_back(text);
            }
            if (stats.infinite == stats.total) warnings.push_back("every depth of the Depth input is infinity or not a distance; check Depth unit and Depth values");
            // The layer's colour: Source's premultiplied RGBA, decoded by its transfer, a value that is not finite as 0.
            rgba.resize((size_t)w * h * 4);
            for (int row = 0; row < h; row++) {
                const float *src = source.row(source.bounds.y2 - 1 - row);
                for (int x = 0; x < w; x++) {
                    const size_t i = (size_t)row * w + x;
                    for (int c = 0; c < 4; c++) {
                        float v = c < inCh ? src[x * inCh + c] : 1.0f;
                        if (!std::isfinite(v)) v = 0.0f;
                        rgba[i * 4 + c] = c < 3 ? decodeTransfer(v, transfer) : v;
                    }
                }
            }
            // Autograph: with Alpha through the lens the layer is imaged as an opaque picture (coverage 1 at every pixel), its empty pixels at the depth of the nearest pixel that is there, and its alpha goes through the same lens as a channel of its own (below).
            // The engine hides a farther band's light by its nearer bands' coverage, so imaged with its own alpha a thin layer (smoke at 2 %) would not hide its own far parts behind its blurred near ones, and its colour would not be its opaque render's.
            if (alphaThrough) {
                bool any = false;
                for (size_t i = 0; i < mm.size() && !any; i++) any = rgba[i * 4 + 3] > 0.0f;
                if (any) {
                    std::vector<int> queue;
                    queue.reserve(mm.size());
                    std::vector<unsigned char> done(mm.size(), 0);
                    for (size_t i = 0; i < mm.size(); i++)
                        if (rgba[i * 4 + 3] > 0.0f) done[i] = 1, queue.push_back((int)i);
                    for (size_t q = 0; q < queue.size(); q++) {
                        const int i = queue[q], x = i % w, y = i / w;
                        const int next[4] = {x > 0 ? i - 1 : -1, x + 1 < w ? i + 1 : -1, y > 0 ? i - w : -1, y + 1 < h ? i + w : -1};
                        for (int nb : next) {
                            if (nb < 0 || done[(size_t)nb]) continue;
                            done[(size_t)nb] = 1;
                            mm[(size_t)nb] = mm[(size_t)i];
                            queue.push_back(nb);
                        }
                    }
                }
                for (size_t i = 0; i < mm.size(); i++) rgba[i * 4 + 3] = 1.0f;
            }
            depthLayers = 1;
            depthW = w;
            depthH = h;
            debugLog("depth frame %lld: Depth %d by %d at %d %d over Source %d by %d at %d %d, %s, unit %g mm, values %d, %s focal %g px, nearest %g mm, farthest %g mm, %zu of %zu infinite, %zu outside",
                     frameNumber, dw, depth.bounds.y2 - depth.bounds.y1, depth.bounds.x1, depth.bounds.y1, w, h, source.bounds.x1, source.bounds.y1, reading.stretch ? "stretched" : "by position", reading.unitMm, reading.encoding,
                     reading.radial ? "radial" : "planar", reading.focalPx, stats.nearestMm, stats.farthestMm, stats.infinite, stats.total, stats.outside);
        }
        if (depthLayers > 0) {
            // Autograph: an engine that holds the alpha pass's plate (Alpha through the lens) takes the colour's again.
            const bool same = !inst->engineHoldsAlpha && inst->depthSet && inst->depthWidth == depthW && inst->depthHeight == depthH && inst->depthLayers == depthLayers && inst->depthColorspace == colorspace &&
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
            debugLog("depth frame %lld: %d layers of %d by %d, %s", frameNumber, depthLayers, depthW, depthH, same ? "held" : "set");
        } else if (inst->depthSet) {
            if ((st = lensed_scene_set_depth_plate(e, 0, 0, 0, nullptr, nullptr, colorspace)) != LENSED_OK) return engineFail(st, "depth layers");
            inst->depthSet = false;
            inst->depthRgba.clear();
            inst->depthMm.clear();
        }
        std::vector<float>().swap(rgba);
        std::vector<float>().swap(mm);
        // Autograph: the engine holds the colour's depth plate now, or none.
        inst->engineHoldsAlpha = false;
    }

    // The focus of this frame: the rig's, Focus (mm), the distance that focuses on Focus depth (mm), or on the depth under Focus point (lensed_scene_focus_for_depth); NaN keeps the rig's.
    // Autograph: or on the depth Focus depth value or the composition camera gives (knownFocusDepthMm).
    double focusMm = NAN, focusDepthMm = NAN;
    {
        double depthMm = NAN;
        if (focusFrom == kFocusDepthValue || focusFrom == kFocusCamera) {
            depthMm = knownFocusDepthMm;
        } else if (focusFrom == kFocusDistance) {
            paramGetAt(param(effect, kParamFocusDistance), time, &focusMm);
            focusMm = std::min(kFocusInfinityMm, std::max(1e-6, focusMm));
        } else if (focusFrom == kFocusDepth) {
            paramGetAt(param(effect, kParamFocusDepth), time, &depthMm);
        } else if (focusFrom == kFocusPoint) {
            if (!inst->depthSet) {
                warnings.push_back("Focus point needs the Depth input; the rig's focus distance is used");
            } else {
                double px = 0.0, py = 0.0;
                paramGetAt(param(effect, kParamFocusPoint), time, &px, &py);
                depthMm = sampleDepth(*inst, (px * pointScale[0] - source.bounds.x1) / w, (source.bounds.y2 - py * pointScale[1]) / h);
                if (std::isnan(depthMm)) warnings.push_back("Source has no pixel under Focus point; the rig's focus distance is used");
            }
        }
        if (!std::isnan(depthMm)) {
            if ((st = lensed_scene_focus_for_depth(e, depthMm, &focusMm)) != LENSED_OK) return engineFail(st, "focus depth");
        }
        focusDepthMm = depthMm;
        if (!std::isnan(focusMm)) debugLog("focus frame %lld: from %s, depth %g mm, focus %g mm", frameNumber, kFocusFromLabels[std::min(kFocusFromCount - 1, std::max(0, focusFrom))], depthMm, focusMm);
    }

    // Autograph: the settings that set the depth of field's memory: a render of the settings of one whose full resolution depth of field did not fit in GPU memory, with at least as many pixels, starts at half resolution.
    // Other edits keep it, since a failed attempt costs seconds; another setting or a purge of the caches tries full resolution again.
    double memoryShare = memoryShareDefault();
    paramGetAt(param(effect, kParamMemoryShare), time, &memoryShare);
    int sensorResponse = 0;
    paramGetAt(param(effect, "sensorResponseEnable"), time, &sensorResponse);
    const std::vector<std::string> quality = rigValues(*inst, "depthOfField.quality");
    const std::string halfBlurKey = std::to_string(memoryShare) + " " + std::to_string(blurResolution) + " " + (quality.empty() ? std::string() : quality[0]) + " " + std::to_string(sensorResponse);
    const bool halfBlurKnown = inst->halfBlurKey == halfBlurKey && (long long)w * h >= inst->halfBlurPixels;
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
        // Autograph: the resolution of the depth of field (Blur resolution), half also when a full resolution frame of these settings did not fit in GPU memory before (halfBlurKey).
        render += std::string(",\"plateEffectsOutput\":") + (blurResolution == 1 || halfBlurKnown ? "0.5" : "1");
        patch += "\"render\":{" + render + "}";
    }
    // Autograph: the lens fit goes into the rig before the depth is read (above).
    // Autograph: the sensor width, focus, and f-number parts of the patch as written, which the width and focus at this frame's own patch may replace once the patch is set (below).
    std::string widthPart, focusPart, fNumberPart;
    double patchWidth = 0.0;
    {
        // The sensor: the width from a 3D camera's aperture, and the focus of this frame with the sensor plane automatic, as setting the focus makes it.
        std::string sensor;
        if (apertureMm > 0.0) {
            if ((st = lensed_scene_camera_sensor_width(e, apertureMm, focalMm, &patchWidth)) != LENSED_OK) return engineFail(st, "camera aperture");
            std::snprintf(part, sizeof(part), "\"width\":%.17g", patchWidth);
            sensor += part;
            widthPart = part;
            // Autograph: the followed f-number at this width.
            if (std::isfinite(cameraLensFNumber)) cameraLensFNumber = cameraFNumberAt(patchWidth);
        }
        if (!std::isnan(focusMm)) {
            std::snprintf(part, sizeof(part), "%s\"focusDistanceMm\":%.17g,\"z\":\"auto\"", sensor.empty() ? "" : ",", focusMm);
            sensor += part;
            focusPart = part;
        }
        if (!sensor.empty()) patch += (patch.empty() ? "\"sensor\":{" : ",\"sensor\":{") + sensor + "}";
    }
    // The plate's squeeze (sources.plateSqueeze): as chosen, or on Auto a source clip of pixel aspect above 1.01 is a squeezed anamorphic plate, one sensor pixel per plate pixel, and any other desqueezed or spherical, as the app reads an EXR's pixel aspect.
    const bool squeezed = plateSqueeze == 2 || (plateSqueeze == 0 && clipPixelAspect(effect, kOfxImageEffectSimpleSourceClipName) > 1.01);
    double sourceGain = 1.0;
    paramGetAt(param(effect, kParamSourceGain), time, &sourceGain);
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
                paramGetAt(param(effect, t.name), time, &v);
                std::snprintf(value, sizeof(value), "%.17g", v);
            } else {
                int v = (int)t.def;
                paramGetAt(param(effect, t.name), time, &v);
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
                paramGetAt(param(effect, f.name), time, &v);
                if (f.kind == 'b') std::snprintf(value, sizeof(value), "%s", v ? "true" : "false");
                else if (f.kind == 'l') std::snprintf(value, sizeof(value), "%d", kFlickerLineHz[v >= 0 && v < kFlickerLineCount ? v : (int)f.def]);
                else std::snprintf(value, sizeof(value), "%d", v);
            } else {
                double v = 0.0;
                paramGetAt(param(effect, f.name), time, &v);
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
    // Autograph: the f-number it sets, for the overlay's readout; 0 for the rig's.
    double renderedFNumber = 0.0;
    {
        double frameFNumber = 0.0, frameZoom = -1.0;
        paramGetAt(param(effect, kParamFrameFNumber), time, &frameFNumber);
        paramGetAt(param(effect, kParamFrameZoom), time, &frameZoom);
        // Autograph: the f-number the followed camera sets replaces it.
        if (std::isfinite(cameraLensFNumber)) frameFNumber = cameraLensFNumber;
        if (frameFNumber > 0.0 && std::isfinite(frameFNumber)) {
            double lo = 0.0, hi = INFINITY;
            fieldRange("iris.fNumber", lo, hi);
            frameFNumber = std::min(hi, std::max(lo, frameFNumber));
            std::snprintf(part, sizeof(part), ",\"iris\":{\"fNumber\":%.17g}", frameFNumber);
            patch += part;
            renderedFNumber = frameFNumber;
            fNumberPart = part;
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
    // Autograph: a camera's width is the lens's image scale at the focus, and a focus on a depth is solved on the rig's sensor; both were asked of the engine's rig while it held the last render's patch.
    // With this frame's patch set, a width or a focus that changed goes in again, with the followed f-number at the width, until both hold (to 1e-9 of themselves, at most 4 times),
    // so the patch a frame renders with does not depend on the frame rendered before it, and a frame rendered again comes out the same.
    for (int pass = 0; pass < 4 && apertureMm > 0.0 && !widthPart.empty(); pass++) {
        double atFocus = 0.0, refocus = focusMm;
        if (lensed_scene_camera_sensor_width(e, apertureMm, focalMm, &atFocus) != LENSED_OK || !(atFocus > 0.0)) break;
        if (!std::isnan(focusDepthMm) && !focusPart.empty() && (lensed_scene_focus_for_depth(e, focusDepthMm, &refocus) != LENSED_OK || !std::isfinite(refocus))) refocus = focusMm;
        const bool widthHolds = std::fabs(atFocus - patchWidth) <= 1e-9 * atFocus;
        const bool focusHolds = std::isnan(focusMm) || std::fabs(refocus - focusMm) <= 1e-9 * std::fabs(focusMm);
        if (widthHolds && focusHolds) break;
        std::string fixed = inst->patch;
        const size_t widthAt = fixed.find(widthPart);
        if (widthAt == std::string::npos) break;
        std::snprintf(part, sizeof(part), "\"width\":%.17g", atFocus);
        fixed.replace(widthAt, widthPart.size(), part);
        widthPart = part;
        const size_t focusAt = focusHolds || focusPart.empty() ? std::string::npos : fixed.find(focusPart);
        if (focusAt != std::string::npos) {
            std::snprintf(part, sizeof(part), ",\"focusDistanceMm\":%.17g,\"z\":\"auto\"", refocus);
            fixed.replace(focusAt, focusPart.size(), part);
            focusPart = part;
            debugLog("focus frame %lld: focus %.12g mm on the rig's last patch, %.12g mm on this frame's", frameNumber, focusMm, refocus);
            focusMm = refocus;
        }
        const size_t fNumberAt = fNumberPart.empty() ? std::string::npos : fixed.find(fNumberPart);
        if (std::isfinite(cameraLensFNumber) && fNumberAt != std::string::npos) {
            double lo = 0.0, hi = INFINITY;
            fieldRange("iris.fNumber", lo, hi);
            cameraLensFNumber = cameraFNumberAt(atFocus);
            renderedFNumber = std::min(hi, std::max(lo, cameraLensFNumber));
            std::snprintf(part, sizeof(part), ",\"iris\":{\"fNumber\":%.17g}", renderedFNumber);
            fixed.replace(fNumberAt, fNumberPart.size(), part);
            fNumberPart = part;
        }
        debugLog("camera frame %lld: sensor width %.12g mm asked at the rig's last focus, %.12g mm at this frame's", frameNumber, patchWidth, atFocus);
        if ((st = lensed_scene_patch_rig(e, fixed.c_str())) != LENSED_OK) return engineFail(st, "rig patch");
        inst->patch = fixed;
        patchWidth = atFocus;
    }
    // Autograph: the patch the frame renders with, so a check can render the same rig with lensed render.
    debugLog("patch frame %lld: %s", frameNumber, inst->patch.c_str());
    // Autograph: the warning of a followed f-number the lens cannot open to.
    std::string apertureNote;
    if (fNumberFollowed) {
        const double wanted = cameraFNumberWanted(apertureMm > 0.0 ? patchWidth : sensorWidth);
        if (lensOpenFNumber > 0.0 && wanted < lensOpenFNumber * (1.0 - 1e-9)) {
            char text[200];
            std::snprintf(text, sizeof text, "the lens opens only to f/%.3g; the camera's f/%.3g needs f/%.3g, so the blur is %.2gx smaller than the camera's", lensOpenFNumber, compCamera.fStop, wanted, lensOpenFNumber / wanted);
            apertureNote = text;
            warnings.push_back(text);
        }
    }
    if (fNumberFollowed)
        debugLog("camera frame %lld: lens f-number %.9g for the camera's f/%g at %g mm, efl %.9g mm, sensor width %.9g mm, camera aperture %.9g mm", frameNumber, renderedFNumber, compCamera.fStop, compCamera.focalMm, efl,
                 apertureMm > 0.0 ? patchWidth : sensorWidth, cameraApertureMm);
    // The view rows: {key: shown} from each row's Enable, the switch of its effect, folded into the rig by the engine.
    // An instance whose rows are not converted yet renders them as the conversion would set them (convertedRows).
    std::vector<int> shown(gViewRows.size(), 1);
    for (size_t i = 0; i < gViewRows.size(); i++) paramGetAt(param(effect, (gViewRows[i] + "Enable").c_str()), time, &shown[i]);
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
        if (dof.size() == 2 && dof[0] == "true" && dof[1] != "false" && depthLayers == 0) warnings.push_back(depthConnected ? "depth of field is on and the Depth input gives no depth, so it is not drawn" : "depth of field is on with Use depth and the Depth input is not connected, so it is not drawn");
        std::string text;
        if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_scene_rig_warnings(e, dst, cap, len); }, text)) return engineFail(LENSED_ERROR, "rig warnings");
        for (size_t at = 0; at < text.size();) {
            const size_t end = std::min(text.find('\n', at), text.size());
            if (end > at) warnings.push_back("rig: " + text.substr(at, end - at));
            at = end + 1;
        }
        for (const std::string &line : warnings) debugLog("warning frame %lld: %s", frameNumber, line.c_str());
    }

    // Autograph: Alpha through the lens: the output's alpha is Source's alpha imaged through the lens, over the same lens imaging light 1, so the colour and alpha stay one premultiplied image and an opaque layer stays opaque.
    // The engine's depth of field bins each pixel's light and coverage into depth bands and adds each band's light less the share its nearer bands' coverage hides (docs/schema/depthoffield.md, Compositing); so the coverage the plate holds decides what the layer's blurred nearer parts hide.
    // With Alpha through the lens the depth plate holds coverage 1 at every pixel, its empty pixels at the depth of the nearest pixel that is there (the depth block above): one operator, linear in the light, images the colour (light = premultiplied colour),
    // the alpha pass (light = alpha), and the coverage pass (light = 1), and the matte is the alpha pass over the coverage pass. So a layer of uniform alpha a gives a with its opaque render's colour times a, scaling the alpha and the
    // premultiplied colour scales both, an opaque layer gives 1, the colour never exceeds its alpha where Source's unpremultiplied colour is at most 1, and the lens's own losses (its falloff, and the light a single layer lacks behind a
    // blurred nearer edge) stay in the colour, where they darken.
    // Both passes have no emitters, only the plate's layers at unit gain, no exposure, and every mask layer (sensor dust) at gain 0, which leaves the composite as it is; so no flare, bloom, sensor response, or dust reaches the matte.
    // A Source whose alpha is within kAlphaWhole of 1 everywhere, or of 0 everywhere, keeps its own alpha with no pass (an error of at most that); a Source with any pixel past it, such as a small hole, takes the passes.
    // The passes are kept under a hash of everything they read, the rig patch they were drawn with included, so an exposure, flare, or gain edit takes them as they are.
    // They run before the colour, so each render ends with the engine holding the colour and an edit after it repacks nothing.
    // A pass that does not fit in GPU memory at full resolution is drawn at half, as the colour is; the passes and the colour of a render are then all drawn at half (passes drawn at full are drawn again), so the matte and the colour never differ in resolution. One that still fails leaves Source's alpha, with a warning.
    const float kAlphaWhole = 1e-3f;
    std::vector<float> lensAlpha;
    std::vector<float> alphaValues, alphaFilled;
    std::vector<LensedLayerGain> alphaGains;
    std::string alphaPatch;
    bool alphaPasses = false;
    const std::string fullBlur = "\"plateEffectsOutput\":1";
    // The hash of what both passes read; FNV-1a.
    auto fnv = [](unsigned long long key, const void *data, size_t bytes) {
        const unsigned char *b = static_cast<const unsigned char *>(data);
        for (size_t k = 0; k < bytes; k++) key = (key ^ b[k]) * 1099511628211ull;
        return key;
    };
    auto alphaKeyOf = [&](const std::string &patchText) {
        unsigned long long key = 1469598103934665603ull;
        if (depthLayers > 0) key = fnv(key, alphaFilled.data(), alphaFilled.size() * sizeof(float));
        const std::string *texts[] = {&inst->rigText, &inst->overrides, &patchText, &inst->viewRows};
        for (const std::string *s : texts) key = fnv(key, s->data(), s->size());
        const long long sizes[4] = {frameNumber, w, h, depthLayers};
        key = fnv(key, sizes, sizeof sizes);
        for (const LensedLayerGain &g : alphaGains) key = fnv(key, &g.gain, sizeof g.gain);
        key = fnv(key, &colorspace, sizeof colorspace);
        return fnv(key, alphaValues.data(), alphaValues.size() * sizeof(float));
    };
    // Images light `light` (or 1 everywhere when null) at coverage 1 through the lens; the mean of the composite's RGB per pixel goes to `out`.
    // Returns 1 when drawn, 0 when it did not fit or failed (the reason is logged), -1 on an engine fault, whose status is in `fault`.
    auto alphaPass = [&](const std::vector<float> *light, std::vector<float> &out, const char *what, LensedStatus &fault) {
        fault = LENSED_OK;
        inst->engineHoldsAlpha = true;
        const size_t n = alphaValues.size();
        {
            std::vector<float> plate3(n * 3);
            for (size_t i = 0; i < n; i++) plate3[i * 3] = plate3[i * 3 + 1] = plate3[i * 3 + 2] = light ? (*light)[i] : 1.0f;
            if ((fault = lensed_scene_set_plate(e, (uint32_t)w, (uint32_t)h, 3, plate3.data(), colorspace)) != LENSED_OK) return -1;
        }
        if (depthLayers > 0) {
            std::vector<float> rgba(n * 4);
            for (size_t i = 0; i < n; i++) {
                rgba[i * 4] = rgba[i * 4 + 1] = rgba[i * 4 + 2] = light ? (*light)[i] : 1.0f;
                rgba[i * 4 + 3] = 1.0f;
            }
            if ((fault = lensed_scene_set_depth_plate(e, (uint32_t)depthW, (uint32_t)depthH, (uint32_t)depthLayers, rgba.data(), alphaFilled.data(), colorspace)) != LENSED_OK) return -1;
        }
        if ((fault = lensed_scene_set_emitters(e, nullptr, 0)) != LENSED_OK) return -1;
        const char *const composite[] = {"composite"};
        LensedView passView{0.0, 0, 0, alphaGains.data(), alphaGains.size(), abortRequested, &abortContext, composite, 1};
        traceStep("before alpha render");
        LensedStatus s = lensed_render(e, &passView);
        traceStep("after alpha render");
        if (s == LENSED_ERROR && dofOn && isMemoryError(lensed_last_error()) && inst->patch.find(fullBlur) != std::string::npos) {
            debugLog("alpha frame %lld: full resolution %s pass refused: %s", frameNumber, what, lensed_last_error());
            std::string half = inst->patch;
            half.replace(half.find(fullBlur), fullBlur.size(), "\"plateEffectsOutput\":0.5");
            if ((fault = lensed_scene_patch_rig(e, half.c_str())) != LENSED_OK) return -1;
            inst->patch = half;
            inst->halfBlurKey = halfBlurKey;
            inst->halfBlurPixels = (long long)w * h;
            s = lensed_render(e, &passView);
        }
        if (s == LENSED_PANIC) {
            fault = s;
            return -1;
        }
        if (s != LENSED_OK) {
            debugLog("alpha frame %lld: the %s pass failed: %s", frameNumber, what, lensed_last_error());
            return 0;
        }
        uint32_t aw = 0, ah = 0, ac = 0;
        if ((fault = lensed_layer_get(e, "composite", &aw, &ah, &ac, nullptr, 0)) != LENSED_OK) return -1;
        std::vector<float> rgb((size_t)aw * ah * ac);
        if ((fault = lensed_layer_get(e, "composite", &aw, &ah, &ac, rgb.data(), rgb.size())) != LENSED_OK) return -1;
        if ((int)aw != w || (int)ah != h || ac < 3) return 0;
        out.resize(n);
        for (size_t i = 0; i < n; i++) out[i] = (rgb[i * ac] + rgb[i * ac + 1] + rgb[i * ac + 2]) / 3.0f;
        return 1;
    };
    // Draws both passes at the rig patch the engine holds, again at half when either fell back to half, and sets lensAlpha and its cache; returns as alphaPass does.
    auto drawPasses = [&](LensedStatus &fault) {
        const double tAlpha = sinceStart();
        std::vector<float> through, coverage;
        int ok = alphaPass(&alphaValues, through, "alpha", fault);
        const std::string throughPatch = inst->patch;
        if (ok == 1) ok = alphaPass(nullptr, coverage, "coverage", fault);
        if (ok == 1 && inst->patch != throughPatch) ok = alphaPass(&alphaValues, through, "alpha (again, at half)", fault);
        if (ok != 1) return ok;
        lensAlpha.resize(alphaValues.size());
        for (size_t i = 0; i < alphaValues.size(); i++) {
            const float v = coverage[i] > 1e-6f ? through[i] / coverage[i] : 0.0f;
            lensAlpha[i] = std::isfinite(v) ? std::min(1.0f, std::max(0.0f, v)) : 0.0f;
        }
        alphaPatch = inst->patch;
        inst->lensAlpha = lensAlpha;
        inst->lensAlphaKey = alphaKeyOf(alphaPatch);
        debugLog("alpha frame %lld: imaged through the lens in %.0f ms, at %s resolution", frameNumber, sinceStart() - tAlpha, alphaPatch.find(fullBlur) != std::string::npos ? "full" : "half");
        return 1;
    };
    if (alphaThrough) {
        alphaValues.resize((size_t)w * h);
        float lowest = 1.0f, highest = 0.0f;
        for (int row = 0; row < h; row++) {
            const float *src = source.row(source.bounds.y2 - 1 - row);
            for (int x = 0; x < w; x++) {
                const float v = src[x * 4 + 3];
                const float c = std::isfinite(v) ? std::min(1.0f, std::max(0.0f, v)) : 0.0f;
                alphaValues[(size_t)row * w + x] = c;
                lowest = std::min(lowest, c);
                highest = std::max(highest, c);
            }
        }
        if (lowest >= 1.0f - kAlphaWhole || highest <= kAlphaWhole) {
            debugLog("alpha frame %lld: Source is %s everywhere (alpha %g to %g), its alpha is kept", frameNumber, lowest >= 1.0f - kAlphaWhole ? "opaque" : "empty", lowest, highest);
            std::vector<float>().swap(alphaValues);
        } else {
            alphaPasses = true;
            alphaGains = gains;
            for (size_t i = 0; i < gLayers.size(); i++) {
                const bool plateLight = gLayerMix[i] == "plate" || gLayers[i] == "primary";
                alphaGains[i].gain = plateLight && gains[i].gain > 0.0f ? 1.0f : 0.0f;
            }
            // The depth plate holds the empty pixels at the depth of the nearest pixel that is there already (the depth block).
            if (depthLayers > 0) alphaFilled = inst->depthMm;
            if (alphaKeyOf(inst->patch) == inst->lensAlphaKey && inst->lensAlpha.size() == alphaValues.size()) {
                lensAlpha = inst->lensAlpha;
                alphaPatch = inst->patch;
                debugLog("alpha frame %lld: the last passes' alpha, held", frameNumber);
            } else {
                LensedStatus fault = LENSED_OK;
                const int ok = drawPasses(fault);
                if (ok < 0) return engineFail(fault, "alpha");
                if (ok == 0) {
                    lensAlpha.clear();
                    alphaPasses = false;
                    warnings.push_back("Alpha through the lens could not be drawn (see the log), so the output has Source's alpha");
                }
                // The engine takes the colour's depth plate again; the colour's plate and emitters are set below.
                if (depthLayers > 0) {
                    if ((st = lensed_scene_set_depth_plate(e, (uint32_t)depthW, (uint32_t)depthH, (uint32_t)depthLayers, inst->depthRgba.data(), inst->depthMm.data(), colorspace)) != LENSED_OK) return engineFail(st, "depth layers");
                }
                inst->engineHoldsAlpha = false;
            }
        }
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
            if (hostAborts(effect)) return kOfxStatFailed;
            bool fetched = true;
            if (!setEarlier(t, fetched)) {
                debugLog("track frame %lld: earlier frame %lld %s", frameNumber, t, fetched ? "has another size or format" : "was not delivered");
                // A host stops delivering images while it aborts, so an undelivered frame ends the render only then; otherwise the frame is outside the source the host reported and tracking goes on without it.
                if (!fetched && hostAborts(effect)) return kOfxStatFailed;
                if (st != LENSED_OK) return engineFail(st, "plate");
                continue;
            }
            if ((st = extract(1)) != LENSED_OK) return engineFail(st, "source extraction");
        }
        // The backward pass (Backward, sources.track.backward) runs from the last frame of trackSpan down, so a frame also needs the frames after it: those from the one before the earliest the pass holds (or the last frame) down to this one are read and stepped first.
        int backward = 1;
        paramGetAt(param(effect, "trackBackward"), time, &backward);
        if (backward) {
            const long long last = span.last;
            int64_t earliest = -1;
            if ((st = lensed_scene_track_backward_earliest_after(e, threshold, (uint32_t)frameNumber, (uint32_t)last, &earliest)) != LENSED_OK) return engineFail(st, "tracking");
            const long long top = earliest >= 0 ? earliest - 1 : last;
            debugLog("track frame %lld: backward pass holds down to %lld, reads %lld down to %lld", frameNumber, (long long)earliest, top, frameNumber + 1);
            for (long long t = top; t > frameNumber; t--) {
                if (hostAborts(effect)) return kOfxStatFailed;
                bool fetched = true;
                if (!setEarlier(t, fetched)) {
                    debugLog("track frame %lld: later frame %lld %s", frameNumber, t, fetched ? "has another size or format" : "was not delivered");
                    // A host stops delivering images while it aborts, so an undelivered frame ends the render only then; otherwise the frame is outside the source the host reported and the pass goes on without it.
                    if (!fetched && hostAborts(effect)) return kOfxStatFailed;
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
    // Autograph: the lights the 3D scene gives, which with the plate's and the manual source make the emitters the flare layers draw.
    size_t sceneCount = 0;
    if (sources == kSourcesPlate3D && !sceneLights.empty()) {
        // The scene's lights join the plate's sources, and a plate source a scene light stands for is dropped, so a light in both draws once.
        if ((st = lensed_scene_add_scene_lights(e, sceneLights.c_str(), &sceneCount)) != LENSED_OK) return engineFail(st, "3D scene");
    } else if (sources == kSources3D) {
        // No scene plugged in gives no lights; the engine maps the scene's lights against the rig, as the app maps a USD import.
        if (sceneLights.empty()) {
            if ((st = lensed_scene_set_emitters(e, nullptr, 0)) != LENSED_OK) return engineFail(st, "3D scene");
        } else {
            if ((st = lensed_scene_set_scene_lights(e, sceneLights.c_str(), &sceneCount)) != LENSED_OK) return engineFail(st, "3D scene");
        }
    }
    // The manual source, a disk of its size around its position on the frame at its brightness (lensed_scene_add_manual_source), added after the tracked plate sources so their track state is kept.
    for (size_t k = 0; k < lights.size(); k++) {
        const Light &l = lights[k];
        const double cx = l.x * pointScale[0] - source.bounds.x1;
        const double cy = source.bounds.y2 - l.y * pointScale[1];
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
            paramGetAt(param(effect, (gLayers[k] + "Gain").c_str()), time, &gain);
            if (mix == "difference") {
                layerGain = (float)gain;
            } else {
                for (size_t i = 0; i < gLayers.size(); i++) gains[i].gain = i == k ? (float)gain : 0.0f;
                layer = "composite";
            }
        }
    }
    // Autograph: with no emitter the layers the emitters draw are empty, so the composite does not read them back from the GPU; a depth of field frame then reads the plate and the sensor's layers alone.
    const size_t emitters = (readsPlate(sources) ? extracted : 0) + sceneCount + lights.size();
    if (emitters == 0 && outputMode <= 1) {
        for (size_t i = 0; i < gLayers.size(); i++) {
            const std::string &n = gLayers[i];
            if (n == "primary" || n == "ghosts" || n == "barrel" || n == "starburst" || n == "glare" || n == "contamination" || n == "edgeScatter") gains[i].gain = 0.0f;
        }
    }
    const char *const layers[] = {layer};
    LensedView view{exposure, 0, 0, gains.data(), gains.size(), abortRequested, &abortContext, layers, 1};
    tScene = sinceStart();
    traceStep("before engine render");
    LensedStatus status = lensed_render(e, &view);
    traceStep("after engine render");
    // Autograph: a full resolution depth of field that does not fit in GPU memory beside Autograph's own (a refusal of the engine's budget, or a GPU out of memory) is drawn again at half resolution, with a warning, and renders of the same settings start there (halfBlurKey).
    if (status == LENSED_ERROR && dofOn && isMemoryError(lensed_last_error()) && inst->patch.find(fullBlur) != std::string::npos) {
        const std::string message = lensed_last_error();
        debugLog("render frame %lld: full resolution depth of field refused after %.0f ms: %s", frameNumber, sinceStart() - tScene, message.c_str());
        std::string half = inst->patch;
        half.replace(half.find(fullBlur), fullBlur.size(), "\"plateEffectsOutput\":0.5");
        if ((st = lensed_scene_patch_rig(e, half.c_str())) != LENSED_OK) return engineFail(st, "rig patch");
        inst->patch = half;
        inst->halfBlurKey = halfBlurKey;
        inst->halfBlurPixels = (long long)w * h;
        status = lensed_render(e, &view);
    }
    if (status == LENSED_OK && dofOn && blurResolution == 0 && inst->patch.find(fullBlur) == std::string::npos)
        warnings.push_back("the depth of field did not fit in GPU memory at full resolution, so it is drawn at half; raise GPU memory share, lower Quality, or set Blur resolution to Half");
    tDrawn = sinceStart();
    if (status == LENSED_CANCELLED || abortContext.aborted) {
        debugLog("render frame %lld: cancelled by the host after %.0f ms, %d polls", frameNumber, sinceStart(), abortContext.polls);
        return kOfxStatFailed;
    }
    // A GPU out of memory that ended the engine (a panic) makes the next render of the same settings start at half resolution, on a new engine.
    if (status == LENSED_PANIC && dofOn && isMemoryError(lensed_last_error())) {
        inst->halfBlurKey = halfBlurKey;
        inst->halfBlurPixels = (long long)w * h;
    }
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
    // Autograph: a colour drawn at half after the alpha passes were drawn (or held) at full has its passes drawn again at half, now that its pixels are read, so the matte and the colour share a resolution; the next render sets the colour's plates again (engineHoldsAlpha).
    if (alphaPasses && !lensAlpha.empty() && alphaPatch != inst->patch) {
        LensedStatus fault = LENSED_OK;
        const int ok = drawPasses(fault);
        inst->engineHoldsAlpha = true;
        if (ok < 0) return engineFail(fault, "alpha");
        if (ok == 0) {
            lensAlpha.clear();
            warnings.push_back("Alpha through the lens could not be drawn (see the log), so the output has Source's alpha");
        }
    }
    tRead = sinceStart();
    if (debugLogPath()) {
        double sum = 0.0;
        for (float v : pixels) sum += v;
        debugLog("render frame %lld: output %s, sum %.6g, %.0f ms", frameNumber, layer, sum, std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - renderStart).count());
    }
    // Autograph: what this frame focused on and with, for the overlay's readout, in canonical coordinates; the last frames rendered are kept.
    {
        Instance::Readout r;
        r.depthMm = focusDepthMm;
        r.focusMm = focusMm;
        r.from = focusFrom;
        r.unitMm = depthSettings.unitMm;
        r.unit = depthSettings.unit == kDepthUnit3D ? "units" : kDepthUnitLabels[depthSettings.unit];
        r.fNumber = renderedFNumber;
        r.cameraFStop = fNumberFollowed ? compCamera.fStop : 0.0;
        r.x1 = source.bounds.x1 / renderScale[0];
        r.y1 = source.bounds.y1 / renderScale[1];
        r.x2 = source.bounds.x2 / renderScale[0];
        r.y2 = source.bounds.y2 / renderScale[1];
        for (const std::string &n : cameraNotes) r.note += (r.note.empty() ? "" : "\n") + n;
        if (!apertureNote.empty()) r.note += (r.note.empty() ? "" : "\n") + apertureNote;
        r.key = focusSettingsKey(effect, time);
        std::lock_guard<std::mutex> readoutGuard(inst->readoutLock);
        inst->readouts[frameNumber] = r;
        while (inst->readouts.size() > 512) inst->readouts.erase(inst->readouts.begin());
    }
    // Autograph: logged, so a frame the host abandons shows in the log.
    if (hostAborts(effect)) {
        debugLog("render frame %lld: abandoned at the host's request before the output was written after %.0f ms", frameNumber, sinceStart());
        return kOfxStatFailed;
    }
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
            // Autograph: or with Alpha through the lens, the alpha the lens imaged.
            if (outCh == 4) dst[3] = (outputMode == 0 && inCh == 4) ? (lensAlpha.empty() ? source.row(y)[lx * 4 + 3] : lensAlpha[(size_t)ly * w + lx]) : 1.0f;
        }
    }
    debugLog("frame %lld times: source image %.1f ms, output image %.1f, parameters %.1f, waited for the engine %.1f, rig %.1f, plate copy %.1f, plate and sources %.1f, render %.1f, layer read %.1f, output copy %.1f, total %.1f, window %d %d %d %d, scale %g",
             frameNumber, tSource, tFetched - tSource, tParams - tFetched, tLocked - tParams, tRig - tLocked, tPlate - tRig, tScene - tPlate, tDrawn - tScene, tRead - tDrawn, sinceStart() - tWrite, sinceStart(), window.x1, window.y1, window.x2, window.y2, renderScale[0]);
    debugLog("frame %lld: depth of field %s, blur %s, emitters %zu, %d abort polls, engine %s", frameNumber, dofOn ? (depthLayers ? "on with depth" : "on without depth") : "off",
             inst->patch.find(fullBlur) != std::string::npos ? "full" : "half", emitters, abortContext.polls, lensed_engine_info(e));
    // The engine keeps the output layer of this render, so the copy written to the host is freed.
    std::vector<float>().swap(pixels);
    // Autograph: the images go back to the host and the instance is unlocked before the messages, so nothing the host may wait on is held while they are posted.
    source.release();
    output.release();
    guard.unlock();
    // A plate that gives many sources gets a warning on the node, since the ghosts, starburst, and glare are drawn for each source.
    if (readsPlate(sources) && extracted >= kManySources) {
        warnings.push_back(std::to_string(extracted) + " sources on the plate at threshold " + numberText(threshold) + "; ghosts, starburst, and glare are drawn for each. Raise Threshold or lower Max sources to draw fewer.");
    }
    // The warnings show as one persistent message, which the next render without a warning clears.
    // Autograph: cleared only while the instance holds a message (postWarning, postError).
    if (warnings.empty()) {
        bool holds = true;
        {
            std::lock_guard<std::mutex> postedGuard(inst->postedLock);
            holds = !inst->posted.empty();
        }
        if (holds) clearError(effect);
    } else {
        std::string text = "Lensed: ";
        for (size_t i = 0; i < warnings.size(); i++) text += (i ? "; " : "") + warnings[i];
        postWarning(effect, text);
    }
    // Autograph: the overlay shows this frame's focus once it is drawn again; asked after a frame the viewer waits for, and not after the frames Autograph renders ahead, whose redraws kept it rendering further ahead.
    if (interactive == 1) redrawOverlay(effect);
    return kOfxStatOK;
}

std::string focusSettingsKey(OfxImageEffectHandle effect, OfxTime time) {
    std::string key;
    for (const char *name : {kParamRig, kParamRigOverrides}) {
        char *s = nullptr;
        paramGetAt(param(effect, name), time, &s);
        key += std::string(s ? s : "") + "\n";
    }
    char part[64];
    for (const char *name : {kParamFocusFrom, kParamCamera, kParamCameraFollowFNumber, kParamCameraFollowFov, kParamDepthUnit, kParamDepthEncoding}) {
        int v = 0;
        paramGetAt(param(effect, name), time, &v);
        std::snprintf(part, sizeof part, "%d ", v);
        key += part;
    }
    for (const char *name : {kParamFocusDistance, kParamFocusDepth, kParamFocusDepthValue, kParamDepthSceneScale, kParamDepthNear, kParamDepthFar, kParamFrameFNumber}) {
        double v = 0.0;
        paramGetAt(param(effect, name), time, &v);
        std::snprintf(part, sizeof part, "%.17g ", v);
        key += part;
    }
    double x = 0.0, y = 0.0;
    paramGetAt(param(effect, kParamFocusPoint), time, &x, &y);
    std::snprintf(part, sizeof part, "%.17g %.17g", x, y);
    key += part;
    return key;
}

}  // namespace lensed_ofx
