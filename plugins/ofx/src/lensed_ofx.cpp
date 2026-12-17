// OpenFX image effect of Lensed: the source clip is the plate, emitters are extracted from it, and the engine renders the lens artifacts through the C ABI of engine/lensed-ffi.
// docs/PLUGINS.md lists the parameters, the bundle layout, and what is untested on a real host.
// The plugin uses the OpenFX C API directly, with the headers vendored under third_party/openfx.

#include "lensed_ofx.h"

// GPU render properties of ofxGPURender.h, which is not vendored; the plugin declares every GPU path unsupported because the engine brings its own wgpu device.
#define LENSED_OFX_PROP_OPENGL_RENDER_SUPPORTED "OfxImageEffectPropOpenGLRenderSupported"
#define LENSED_OFX_PROP_CUDA_RENDER_SUPPORTED "OfxImageEffectPropCudaRenderSupported"
#define LENSED_OFX_PROP_OPENCL_RENDER_SUPPORTED "OfxImageEffectPropOpenCLRenderSupported"
#define LENSED_OFX_PROP_METAL_RENDER_SUPPORTED "OfxImageEffectPropMetalRenderSupported"

namespace lensed_ofx {

std::string lightParam(const char *base, int slot) {
    return slot == 0 ? std::string(base) : std::string(base) + std::to_string(slot + 1);
}

// Whether a Sources choice extracts the plate's sources, and whether it maps the lights of a 3D scene.
bool readsPlate(int sources) {
    return sources == kSourcesPlate || sources == kSourcesPlate3D;
}

bool readsScene(int sources) {
    return sources == kSources3D || sources == kSourcesPlate3D;
}

// The transfer of a colorspace choice: linear for the three linear spaces, else the curve the plate is encoded with.
Transfer transferOf(int colorspace) {
    return colorspace == 3 ? kTransferSrgb : colorspace == 4 ? kTransferBt1886 : kTransferLinear;
}

// Decodes an encoded value to linear: the sRGB piecewise curve (IEC 61966-2-1) or a pure 2.4 power (ITU-R BT.1886 with a black level of 0), continued above 1 by the same formula; negative values pass through.
float decodeTransfer(float x, Transfer t) {
    if (t == kTransferLinear || !(x > 0.0f)) return x;
    if (t == kTransferSrgb) return x <= 0.04045f ? x / 12.92f : (float)std::pow((x + 0.055) / 1.055, 2.4);
    return (float)std::pow((double)x, 2.4);
}

// Encodes a linear value with the inverse of decodeTransfer.
float encodeTransfer(float v, Transfer t) {
    if (t == kTransferLinear || !(v > 0.0f)) return v;
    if (t == kTransferSrgb) return v <= 0.0031308f ? v * 12.92f : (float)(1.055 * std::pow((double)v, 1.0 / 2.4) - 0.055);
    return (float)std::pow((double)v, 1.0 / 2.4);
}

OfxHost *gHost = nullptr;
const OfxPropertySuiteV1 *gProp = nullptr;
const OfxImageEffectSuiteV1 *gEffect = nullptr;
const OfxParameterSuiteV1 *gParam = nullptr;
const OfxMessageSuiteV1 *gMessage = nullptr;
const OfxMessageSuiteV2 *gMessage2 = nullptr;
const OfxInteractSuiteV1 *gInteract = nullptr;

// The registry layers of the engine, read once at load.
std::vector<std::string> gLayers;
// How the composite takes each of gLayers (lensed_registry_layer_mix).
std::vector<std::string> gLayerMix;
// The view rows (lensed_view_row_name): the layer switches of the app's quick panel, most of them registry layers.
std::vector<std::string> gViewRows;

// The bundle's Contents/Resources folder, UTF-8.
std::string gResources;

#ifdef _WIN32
std::wstring widen(const std::string &s) {
    if (s.empty()) return std::wstring();
    int n = MultiByteToWideChar(CP_UTF8, 0, s.c_str(), (int)s.size(), nullptr, 0);
    std::wstring w(n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.c_str(), (int)s.size(), &w[0], n);
    return w;
}

std::string narrow(const std::wstring &w) {
    if (w.empty()) return std::string();
    int n = WideCharToMultiByte(CP_UTF8, 0, w.c_str(), (int)w.size(), nullptr, 0, nullptr, nullptr);
    std::string s(n, '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.c_str(), (int)w.size(), &s[0], n, nullptr, nullptr);
    return s;
}

// The folder of this binary, <bundle>/Contents/Win64.
std::wstring binaryDir() {
    HMODULE module = nullptr;
    GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, reinterpret_cast<LPCWSTR>(&binaryDir), &module);
    wchar_t path[MAX_PATH * 4];
    DWORD n = GetModuleFileNameW(module, path, (DWORD)(sizeof(path) / sizeof(path[0])));
    std::wstring p(path, n);
    size_t slash = p.find_last_of(L"\\/");
    return slash == std::wstring::npos ? p : p.substr(0, slash);
}
#else
// The folder of this binary, <bundle>/Contents/<MacOS or Linux-x86-64>.
std::string binaryDir() {
    Dl_info info;
    if (!dladdr(reinterpret_cast<const void *>(&binaryDir), &info) || !info.dli_fname) return std::string();
    std::string p(info.dli_fname);
    size_t slash = p.find_last_of('/');
    return slash == std::string::npos ? std::string() : p.substr(0, slash);
}
#endif

bool readFile(const std::string &path, std::string &out) {
#ifdef _WIN32
    std::ifstream f(widen(path), std::ios::binary);
#else
    std::ifstream f(path, std::ios::binary);
#endif
    if (!f) return false;
    std::ostringstream ss;
    ss << f.rdbuf();
    out = ss.str();
    return true;
}

// Posts an error on the instance: a persistent message where the host has the V2 message suite, a plain message otherwise.
void postError(OfxImageEffectHandle effect, const std::string &text) {
    if (gMessage2 && gMessage2->setPersistentMessage) {
        gMessage2->setPersistentMessage(effect, kOfxMessageError, "", "%s", text.c_str());
    } else if (gMessage && gMessage->message) {
        gMessage->message(effect, kOfxMessageError, "", "%s", text.c_str());
    }
}

void clearError(OfxImageEffectHandle effect) {
    if (gMessage2 && gMessage2->clearPersistentMessage) gMessage2->clearPersistentMessage(effect);
}

// Posts a warning on the instance that stays until the next render clears or replaces it, where the host has the V2 message suite.
void postWarning(OfxImageEffectHandle effect, const std::string &text) {
    if (gMessage2 && gMessage2->setPersistentMessage) gMessage2->setPersistentMessage(effect, kOfxMessageWarning, "", "%s", text.c_str());
}

// Words of a layer or view row name for a hint, as the app's quick panel names its rows: camel case split into lower case words, and dust as sensor dust.
std::string wordsOf(const std::string &name) {
    if (name == "dust") return "sensor dust";
    std::string s;
    for (char c : name) {
        if (c >= 'A' && c <= 'Z') {
            s += ' ';
            s += (char)(c - 'A' + 'a');
        } else {
            s += c;
        }
    }
    return s;
}

// Label of a layer or view row name for the parameter panel: its words with the first letter in upper case.
std::string labelOf(const std::string &name) {
    std::string s = wordsOf(name);
    if (!s.empty() && s[0] >= 'a' && s[0] <= 'z') s[0] = (char)(s[0] - 'a' + 'A');
    return s;
}

InstancePtr instanceOf(OfxImageEffectHandle effect) {
    OfxPropertySetHandle props;
    if (gEffect->getPropertySet(effect, &props) != kOfxStatOK) return nullptr;
    void *p = nullptr;
    gProp->propGetPointer(props, kOfxPropInstanceData, 0, &p);
    return p ? *static_cast<InstancePtr *>(p) : nullptr;
}

OfxParamHandle param(OfxImageEffectHandle effect, const char *name) {
    OfxParamSetHandle set;
    gEffect->getParamSet(effect, &set);
    OfxParamHandle h = nullptr;
    gParam->paramGetHandle(set, name, &h, nullptr);
    return h;
}

// ---- Load ----

OfxStatus onLoad() {
    if (!gHost) return kOfxStatErrMissingHostFeature;
    gProp = static_cast<const OfxPropertySuiteV1 *>(gHost->fetchSuite(gHost->host, kOfxPropertySuite, 1));
    gEffect = static_cast<const OfxImageEffectSuiteV1 *>(gHost->fetchSuite(gHost->host, kOfxImageEffectSuite, 1));
    gParam = static_cast<const OfxParameterSuiteV1 *>(gHost->fetchSuite(gHost->host, kOfxParameterSuite, 1));
    gMessage = static_cast<const OfxMessageSuiteV1 *>(gHost->fetchSuite(gHost->host, kOfxMessageSuite, 1));
    gMessage2 = static_cast<const OfxMessageSuiteV2 *>(gHost->fetchSuite(gHost->host, kOfxMessageSuite, 2));
    gInteract = static_cast<const OfxInteractSuiteV1 *>(gHost->fetchSuite(gHost->host, kOfxInteractSuite, 1));
    if (!gProp || !gEffect || !gParam) return kOfxStatErrMissingHostFeature;
    if (lensed_abi_check(sizeof(LensedEngineOptions), sizeof(LensedEmitter), sizeof(LensedLayerGain), sizeof(LensedView)) != LENSED_OK) return kOfxStatErrFatal;
    gLayers.clear();
    gLayerMix.clear();
    for (uint32_t i = 0; i < lensed_registry_layer_count(); i++) {
        gLayers.push_back(lensed_registry_layer_name(i));
        gLayerMix.push_back(lensed_registry_layer_mix(i));
    }
    gViewRows.clear();
    for (uint32_t i = 0; i < lensed_view_row_count(); i++) gViewRows.push_back(lensed_view_row_name(i));
    buildQuery();
#ifdef _WIN32
    std::wstring win64 = binaryDir();
    size_t slash = win64.find_last_of(L"\\/");
    gResources = narrow((slash == std::wstring::npos ? win64 : win64.substr(0, slash)) + L"\\Resources");
    // Paths the plugin hands the host use forward slashes.
    // Nuke evaluates a file parameter as TCL, where a backslash starts an escape, and a backslash default crashes Nuke 17 on the first render.
    std::replace(gResources.begin(), gResources.end(), '\\', '/');
    // The engine finds the DXC compiler through LENSED_DXC, the PATH, or the Windows SDK; a dxcompiler.dll shipped in the bundle is offered through LENSED_DXC.
    std::wstring dxc = win64 + L"\\dxcompiler.dll";
    if (GetEnvironmentVariableW(L"LENSED_DXC", nullptr, 0) == 0 && GetFileAttributesW(dxc.c_str()) != INVALID_FILE_ATTRIBUTES) {
        SetEnvironmentVariableW(L"LENSED_DXC", dxc.c_str());
    }
#else
    std::string arch = binaryDir();
    size_t slash = arch.find_last_of('/');
    gResources = slash == std::string::npos ? std::string() : arch.substr(0, slash) + "/Resources";
#endif
    return kOfxStatOK;
}

// ---- Describe ----

OfxStatus describe(OfxImageEffectHandle effect) {
    OfxPropertySetHandle props;
    gEffect->getPropertySet(effect, &props);
    gProp->propSetString(props, kOfxPropLabel, 0, "Lensed");
    gProp->propSetString(props, kOfxImageEffectPluginPropGrouping, 0, "Filter");
    gProp->propSetString(props, kOfxPropPluginDescription, 0,
                         "Renders the lens artifacts (ghosts, starburst, glare, bloom, halation, dust, sensor response) of the bright sources of the plate.");
    gProp->propSetString(props, kOfxImageEffectPropSupportedContexts, 0, kOfxImageEffectContextFilter);
    // Float is the only supported depth; a host that sends byte or short gets an error message on render.
    gProp->propSetString(props, kOfxImageEffectPropSupportedPixelDepths, 0, kOfxBitDepthFloat);
    gProp->propSetInt(props, kOfxImageEffectPropSupportsMultipleClipDepths, 0, 0);
    gProp->propSetInt(props, kOfxImageEffectPluginPropSingleInstance, 0, 0);
    gProp->propSetInt(props, kOfxImageEffectPluginPropHostFrameThreading, 0, 0);
    // One render at a time per instance, which the instance mutex also enforces.
    gProp->propSetString(props, kOfxImageEffectPluginRenderThreadSafety, 0, kOfxImageEffectRenderInstanceSafe);
    // The engine draws the whole frame, so tiles are not supported.
    gProp->propSetInt(props, kOfxImageEffectPropSupportsTiles, 0, 0);
    gProp->propSetInt(props, kOfxImageEffectPropSupportsMultiResolution, 0, 0);
    // Tracking reads the source at earlier frames to rebuild the tracker's history when a frame is rendered out of order (render), so a frame gives the same sources whatever order the host renders in.
    gProp->propSetInt(props, kOfxImageEffectPropTemporalClipAccess, 0, 1);
    gProp->propSetInt(props, kOfxImageEffectInstancePropSequentialRender, 0, 0);
    // The overlay draws the tracked sources in the viewer, on and off the frame (overlayMain).
    gProp->propSetPointer(props, kOfxImageEffectPluginPropOverlayInteractV1, 0, (void *)overlayMain);
    gProp->propSetString(props, LENSED_OFX_PROP_OPENGL_RENDER_SUPPORTED, 0, "false");
    gProp->propSetString(props, LENSED_OFX_PROP_CUDA_RENDER_SUPPORTED, 0, "false");
    gProp->propSetString(props, LENSED_OFX_PROP_OPENCL_RENDER_SUPPORTED, 0, "false");
    gProp->propSetString(props, LENSED_OFX_PROP_METAL_RENDER_SUPPORTED, 0, "false");
    return kOfxStatOK;
}

// ---- Instances ----

OfxStatus createInstance(OfxImageEffectHandle effect) {
    OfxPropertySetHandle props;
    gEffect->getPropertySet(effect, &props);
    gProp->propSetPointer(props, kOfxPropInstanceData, 0, new InstancePtr(std::make_shared<Instance>()));
    // OpenFX 1.4 also carries tile support on the instance, where the reference host library (HostSupport) defaults it to 1 instead of copying the descriptor's 0.
    // A host that reads the instance would otherwise split the frame into tiles, each a full engine render, and feed the tracker several calls per frame.
    gProp->propSetInt(props, kOfxImageEffectPropSupportsTiles, 0, 0);
    // The layer rows of a saved project or a new instance are converted once, then the rig fields, the Lens choice and the preset choices follow the rig the instance was restored with, since a library of another size would leave the stored Lens choice on another lens.
    convertRows(effect, *instanceOf(effect));
    // Positions still at their default fractions are placed in canonical pixels of the frame (placeFractionDefaults).
    placeFractionDefaults(effect, *instanceOf(effect));
    syncRig(effect, *instanceOf(effect));
    return kOfxStatOK;
}

OfxStatus destroyInstance(OfxImageEffectHandle effect) {
    OfxPropertySetHandle props;
    gEffect->getPropertySet(effect, &props);
    void *p = nullptr;
    gProp->propGetPointer(props, kOfxPropInstanceData, 0, &p);
    gProp->propSetPointer(props, kOfxPropInstanceData, 0, nullptr);
    // A render in flight holds its own reference, so the engine is destroyed after that render returns.
    delete static_cast<InstancePtr *>(p);
    return kOfxStatOK;
}

OfxStatus purgeCaches(OfxImageEffectHandle effect) {
    InstancePtr inst = instanceOf(effect);
    if (!inst) return kOfxStatReplyDefault;
    std::lock_guard<std::mutex> guard(inst->lock);
    // The engine drops its GPU side and its last render and keeps its inputs, pack cache, and tracker history, so the next render repacks nothing it can reuse.
    // An engine that refuses (after a panic) is destroyed instead, and the next render makes a new one.
    if (inst->engine && lensed_engine_release_gpu(inst->engine) != LENSED_OK) {
        lensed_engine_destroy(inst->engine);
        inst->engine = nullptr;
        inst->depthSet = false;
        inst->rigPath.clear();
        inst->rigText.clear();
        inst->patch.clear();
        inst->lensFit = -1;
        inst->viewRows.clear();
        inst->overrides.clear();
    }
    std::vector<float>().swap(inst->plate);
    std::vector<float>().swap(inst->pixels);
    std::vector<float>().swap(inst->earlier);
    std::vector<float>().swap(inst->depthRgba);
    std::vector<float>().swap(inst->depthMm);
    // Without the copy of the depth layers the next render cannot compare them, so it sets them again.
    inst->depthWidth = inst->depthHeight = inst->depthLayers = 0;
    return kOfxStatOK;
}

// The whole source frame is needed for any output region.
OfxStatus regionsOfInterest(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs) {
    OfxTime time = 0;
    gProp->propGetDouble(inArgs, kOfxPropTime, 0, &time);
    OfxImageClipHandle source;
    if (gEffect->clipGetHandle(effect, kOfxImageEffectSimpleSourceClipName, &source, nullptr) != kOfxStatOK) return kOfxStatReplyDefault;
    OfxRectD rod;
    if (gEffect->clipGetRegionOfDefinition(source, time, &rod) != kOfxStatOK) return kOfxStatReplyDefault;
    double r[4] = {rod.x1, rod.y1, rod.x2, rod.y2};
    gProp->propSetDoubleN(outArgs, "OfxImageClipPropRoI_Source", 4, r);
    // The depth layers are read whole too.
    for (int k = 0; k < kDepthLayerCount; k++) {
        for (const char *name : {kDepthColorClips[k], kDepthClips[k]}) {
            OfxImageClipHandle clip;
            OfxRectD d;
            if (gEffect->clipGetHandle(effect, name, &clip, nullptr) != kOfxStatOK || gEffect->clipGetRegionOfDefinition(clip, time, &d) != kOfxStatOK) continue;
            double dr[4] = {d.x1, d.y1, d.x2, d.y2};
            gProp->propSetDoubleN(outArgs, (std::string("OfxImageClipPropRoI_") + name).c_str(), 4, dr);
        }
    }
    return kOfxStatOK;
}

// ---- Entry ----

OfxStatus mainEntry(const char *action, const void *handle, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs) {
    OfxImageEffectHandle effect = (OfxImageEffectHandle)handle;
    try {
        if (std::strcmp(action, kOfxActionLoad) == 0) return onLoad();
        if (std::strcmp(action, kOfxActionUnload) == 0) return kOfxStatOK;
        if (std::strcmp(action, kOfxActionDescribe) == 0) return describe(effect);
        if (std::strcmp(action, kOfxImageEffectActionDescribeInContext) == 0) return describeInContext(effect, inArgs);
        if (std::strcmp(action, kOfxActionCreateInstance) == 0) return createInstance(effect);
        if (std::strcmp(action, kOfxActionDestroyInstance) == 0) return destroyInstance(effect);
        if (std::strcmp(action, kOfxActionPurgeCaches) == 0) return purgeCaches(effect);
        if (std::strcmp(action, kOfxImageEffectActionGetRegionsOfInterest) == 0) return regionsOfInterest(effect, inArgs, outArgs);
        if (std::strcmp(action, kOfxImageEffectActionGetFramesNeeded) == 0) return framesNeeded(effect, inArgs, outArgs);
        if (std::strcmp(action, kOfxImageEffectActionGetClipPreferences) == 0) return clipPreferences(outArgs);
        if (std::strcmp(action, kOfxImageEffectActionRender) == 0) return render(effect, inArgs);
        if (std::strcmp(action, kOfxActionInstanceChanged) == 0) return instanceChanged(effect, inArgs);
        // A host that sends no instance changed action for a change made from a script (Nuke, when the Lensed Group writes Rig overrides) asks the plugin to sync before it saves, so the rig field parameters are saved as the rig renders.
        if (std::strcmp(action, kOfxActionSyncPrivateData) == 0) {
            InstancePtr inst = instanceOf(effect);
            if (inst && !inst->syncing) {
                convertRows(effect, *inst);
                placeFractionDefaults(effect, *inst);
                syncRig(effect, *inst);
            }
            return kOfxStatOK;
        }
        // Nuke stops rendering a node that holds an error message, and changes made from Python or by expressions send no instance changed action, so the error of the last render is cleared when Nuke validates the node again (is identity, before the render it then asks for); the render posts it again if it still fails.
        if (std::strcmp(action, kOfxImageEffectActionIsIdentity) == 0) {
            clearError(effect);
            return kOfxStatReplyDefault;
        }
    } catch (const std::exception &ex) {
        // Failed, not fatal: a fatal status can make the host abort the whole process.
        if (effect) postError(effect, std::string("Lensed: ") + ex.what());
        return kOfxStatFailed;
    } catch (...) {
        return kOfxStatFailed;
    }
    return kOfxStatReplyDefault;
}

void setHost(OfxHost *host) {
    gHost = host;
}

OfxPlugin gPlugin = {kOfxImageEffectPluginApi, kOfxImageEffectPluginApiVersion, kPluginId, 0, 1, setHost, mainEntry};

}  // namespace lensed_ofx

OfxExport int OfxGetNumberOfPlugins(void) {
    return 1;
}

OfxExport OfxPlugin *OfxGetPlugin(int nth) {
    return nth == 0 ? &lensed_ofx::gPlugin : nullptr;
}

extern "C" {

// Writes the focus distance in mm that focuses a rig document on a depth of the depth of field plate (lensed_focus_for_depth), for a host panel that sets the focus from its depth input; the Nuke node calls it through ctypes (plugins/nuke/lensed_nuke_focus.py).
// Returns 0 on success, else the engine's status, with the message in lensed_last_error.
OfxExport int LensedFocusForDepth(const char *rigJson, double depthMm, double *outFocusMm) {
    return lensed_focus_for_depth(rigJson, depthMm, outFocusMm);
}

// Writes the focal lengths in mm that relate a rig document's frame to directions from the plate camera center (lensed_frame_focal): its efl at infinity, its magnification at the focus times that distance, and the plate camera's; the Nuke node calls it through ctypes for Fit to plate.
// Returns 0 on success, else the engine's status, with the message in lensed_last_error.
OfxExport int LensedFrameFocal(const char *rigJson, double *outEflMm, double *outFocusMm, double *outPlateMm) {
    return lensed_frame_focal(rigJson, outEflMm, outFocusMm, outPlateMm);
}

// Writes the sensor height in mm a frame of cols by rows pixels sets on a rig document (lensed_frame_sensor_height), as the plugin's renders set it; the Nuke node calls it through ctypes for the sizes it shows.
// Returns 0 on success, else the engine's status, with the message in lensed_last_error.
OfxExport int LensedFrameSensorHeight(const char *rigJson, unsigned int cols, unsigned int rows, double *outHeightMm) {
    return lensed_frame_sensor_height(rigJson, cols, rows, outHeightMm);
}

// Writes the nominal anamorphic squeeze of a rig document's lens (lensed_lens_squeeze); the Nuke node calls it through ctypes for its Squeeze knob.
// Returns 0 on success, else the engine's status, with the message in lensed_last_error.
OfxExport int LensedLensSqueeze(const char *rigJson, double *outSqueeze) {
    return lensed_lens_squeeze(rigJson, outSqueeze);
}

// The engine's message for the last failed call on this thread.
OfxExport const char *LensedLastError(void) {
    return lensed_last_error();
}

}  // extern "C"
