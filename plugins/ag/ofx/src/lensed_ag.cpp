// OpenFX image effect of Lensed for Maxon Autograph: the source clip is the plate, an optional Depth clip gives it a depth for the depth of field, and the engine renders through the C ABI of engine/lensed-ffi.
// A copy of plugins/ofx/src/lensed_ofx.cpp that diverges for Autograph; every change is marked "Autograph:".
// The plugin uses the OpenFX C API directly, with the headers vendored under plugins/ofx/third_party/openfx.

#include "lensed_ag.h"

#include <condition_variable>
#include <deque>
#include <functional>
#include <thread>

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
bool gPointsScaled = false;
bool gIsAutograph = false;

// ---- Trace (Autograph) ----

bool traceOn() {
    static const bool trace = [] {
#ifdef _WIN32
        char *value = nullptr;
        size_t size = 0;
        const bool on = _dupenv_s(&value, &size, "LENSED_AG_TRACE") == 0 && value;
        std::free(value);
        return on;
#else
        return std::getenv("LENSED_AG_TRACE") != nullptr;
#endif
    }();
    return trace;
}

void traceStep(const char *what) {
    if (traceOn()) debugLog("TRACE %s thread %llx", what, (unsigned long long)std::hash<std::thread::id>()(std::this_thread::get_id()));
}

// ---- Checked suite calls (Autograph) ----

namespace {

OfxStatus refused(OfxStatus status, const char *what, const char *name) {
    if (status != kOfxStatOK && status != kOfxStatReplyDefault) debugLog("the host refused %s %s: status %d", what, name ? name : "(no name)", (int)status);
    return status;
}

// The name of each parameter handle param() has looked up, so a write through the handle can be held under the parameter's name (heldWrite).
std::mutex gHandleLock;
std::map<OfxParamHandle, std::string> gHandleNames;

// The instance whose writes are held on this thread (HoldScope), and its effect.
thread_local Instance *tHoldInst = nullptr;
thread_local OfxImageEffectHandle tHoldEffect = nullptr;

// Holds the value a write of the plugin's own left in a parameter (Instance::held), while a HoldScope is open on this thread.
void heldWrite(OfxParamHandle h) {
    if (!tHoldInst) return;
    std::string name;
    {
        std::lock_guard<std::mutex> guard(gHandleLock);
        const auto it = gHandleNames.find(h);
        if (it == gHandleNames.end()) return;
        name = it->second;
    }
    tHoldInst->held[name] = paramText(tHoldEffect, name.c_str());
}

}  // namespace

HoldScope::HoldScope(OfxImageEffectHandle effect, Instance &inst) : effect(tHoldEffect), inst(tHoldInst) {
    tHoldEffect = effect;
    tHoldInst = &inst;
}

HoldScope::~HoldScope() {
    tHoldEffect = effect;
    tHoldInst = inst;
}

OfxStatus propSetInt(OfxPropertySetHandle props, const char *name, int index, int value) {
    if (!props) return refused(kOfxStatErrBadHandle, "a property of a missing object:", name);
    return refused(gProp->propSetInt(props, name, index, value), "the property", name);
}

OfxStatus propSetDouble(OfxPropertySetHandle props, const char *name, int index, double value) {
    if (!props) return refused(kOfxStatErrBadHandle, "a property of a missing object:", name);
    return refused(gProp->propSetDouble(props, name, index, value), "the property", name);
}

OfxStatus propSetString(OfxPropertySetHandle props, const char *name, int index, const char *value) {
    if (!props) return refused(kOfxStatErrBadHandle, "a property of a missing object:", name);
    return refused(gProp->propSetString(props, name, index, value), "the property", name);
}

OfxStatus propSetPointer(OfxPropertySetHandle props, const char *name, int index, void *value) {
    if (!props) return refused(kOfxStatErrBadHandle, "a property of a missing object:", name);
    return refused(gProp->propSetPointer(props, name, index, value), "the property", name);
}

// A parameter the host did not define has no handle: reading it leaves the caller's default, and setting it does nothing.
OfxStatus paramGet(OfxParamHandle h, int *v) {
    return h ? gParam->paramGetValue(h, v) : kOfxStatErrBadHandle;
}
OfxStatus paramGet(OfxParamHandle h, double *v) {
    return h ? gParam->paramGetValue(h, v) : kOfxStatErrBadHandle;
}
OfxStatus paramGet(OfxParamHandle h, char **v) {
    return h ? gParam->paramGetValue(h, v) : kOfxStatErrBadHandle;
}
OfxStatus paramGet(OfxParamHandle h, double *x, double *y) {
    return h ? gParam->paramGetValue(h, x, y) : kOfxStatErrBadHandle;
}
OfxStatus paramGet(OfxParamHandle h, double *x, double *y, double *z) {
    return h ? gParam->paramGetValue(h, x, y, z) : kOfxStatErrBadHandle;
}
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, int *v) {
    return h ? gParam->paramGetValueAtTime(h, time, v) : kOfxStatErrBadHandle;
}
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, double *v) {
    return h ? gParam->paramGetValueAtTime(h, time, v) : kOfxStatErrBadHandle;
}
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, char **v) {
    return h ? gParam->paramGetValueAtTime(h, time, v) : kOfxStatErrBadHandle;
}
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, double *x, double *y) {
    return h ? gParam->paramGetValueAtTime(h, time, x, y) : kOfxStatErrBadHandle;
}
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, double *x, double *y, double *z) {
    return h ? gParam->paramGetValueAtTime(h, time, x, y, z) : kOfxStatErrBadHandle;
}
OfxStatus paramSet(OfxParamHandle h, int v) {
    if (!h) return kOfxStatErrBadHandle;
    const OfxStatus st = refused(gParam->paramSetValue(h, v), "a value of", "a parameter");
    if (st == kOfxStatOK) heldWrite(h);
    return st;
}
OfxStatus paramSet(OfxParamHandle h, double v) {
    if (!h) return kOfxStatErrBadHandle;
    const OfxStatus st = refused(gParam->paramSetValue(h, v), "a value of", "a parameter");
    if (st == kOfxStatOK) heldWrite(h);
    return st;
}
OfxStatus paramSet(OfxParamHandle h, const char *v) {
    if (!h) return kOfxStatErrBadHandle;
    const OfxStatus st = refused(gParam->paramSetValue(h, v), "a value of", "a parameter");
    if (st == kOfxStatOK) heldWrite(h);
    return st;
}
OfxStatus paramSet(OfxParamHandle h, double x, double y) {
    if (!h) return kOfxStatErrBadHandle;
    const OfxStatus st = refused(gParam->paramSetValue(h, x, y), "a value of", "a parameter");
    if (st == kOfxStatOK) heldWrite(h);
    return st;
}
OfxStatus paramSet(OfxParamHandle h, double x, double y, double z) {
    if (!h) return kOfxStatErrBadHandle;
    const OfxStatus st = refused(gParam->paramSetValue(h, x, y, z), "a value of", "a parameter");
    if (st == kOfxStatOK) heldWrite(h);
    return st;
}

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

std::string formatOf(const std::string &text) {
    std::string out;
    out.reserve(text.size());
    for (char c : text) {
        out += c;
        if (c == '%') out += '%';
    }
    return out;
}

// ---- Messages ----

namespace {

// A message call: E an error, W a warning, C a clear, for an effect whose instance the plugin still has; Autograph: or R, a redraw of the instance's overlay.
struct MessageTask {
    InstancePtr inst;
    OfxImageEffectHandle effect;
    char kind;
    std::string text;
};

// The instance of the render on this thread, so the render's messages need no host call to find it (messageInstance).
thread_local InstancePtr tRenderInst;

// Autograph: the message calls wait in a queue for one worker thread, started at the first; a render never calls the message suite itself.
// A render thread's message call can wait for Autograph's main thread while that thread waits for the render (a script's setGeneratorEffect): the render could never return.
std::mutex gMessageLock;
std::condition_variable gMessageWake;
std::deque<MessageTask> gMessages;
// The worker is made once and never destroyed (a thread still joinable at the plugin's static destruction would end the process), and is waited for at unload only so long (stopMessages).
std::thread *gMessageThread = nullptr;
bool gMessageStop = false;
bool gMessageDone = false;
std::condition_variable gMessageDoneWake;

// Makes one message call; the text is the format itself (formatOf), since Autograph garbles a "%s" argument.
void sendMessage(const MessageTask &t) {
    // Autograph: the overlay shows the focus of the frame a render made, so it is drawn again once the render is done; Autograph draws it on its own only when a parameter or the time changes.
    if (t.kind == 'R') {
        void *overlay = t.inst ? t.inst->overlay.load() : nullptr;
        traceStep("before overlay redraw");
        if (overlay && gInteract && gInteract->interactRedraw) gInteract->interactRedraw(static_cast<OfxInteractHandle>(overlay));
        traceStep("after overlay redraw");
        return;
    }
    if (t.kind == 'C') {
        traceStep("before clear persistent message");
        if (gMessage2 && gMessage2->clearPersistentMessage) gMessage2->clearPersistentMessage(t.effect);
        traceStep("after clear persistent message");
        return;
    }
    const std::string format = formatOf(t.text);
    traceStep("before post message");
    if (gMessage2 && gMessage2->setPersistentMessage) {
        gMessage2->setPersistentMessage(t.effect, t.kind == 'E' ? kOfxMessageError : kOfxMessageWarning, "", format.c_str());
    } else if (t.kind == 'E' && gMessage && gMessage->message) {
        gMessage->message(t.effect, kOfxMessageError, "", format.c_str());
    }
    traceStep("after post message");
}

// Autograph: the lifetime rule: the worker calls the host for an instance only while it holds the instance's host lock and the instance is alive (and for a redraw, its overlay is), and destroy instance and the overlay's destroy take that lock before the handles die,
// so no call is made with a handle the host has destroyed. A task with no instance is dropped. The worker stops after the tasks queued when unload asks it to.
void messageLoop() {
    for (;;) {
        MessageTask t;
        {
            std::unique_lock<std::mutex> guard(gMessageLock);
            gMessageWake.wait(guard, [] { return gMessageStop || !gMessages.empty(); });
            if (gMessages.empty()) {
                gMessageDone = true;
                gMessageDoneWake.notify_all();
                return;
            }
            t = std::move(gMessages.front());
            gMessages.pop_front();
        }
        if (!t.inst) continue;
        std::lock_guard<std::timed_mutex> host(t.inst->hostLock);
        if (!t.inst->alive) continue;
        sendMessage(t);
    }
}

// Makes a message call: on Autograph through the worker, in order, on any other host at once.
void deliver(MessageTask t) {
    if (!gIsAutograph) {
        sendMessage(t);
        return;
    }
    std::lock_guard<std::mutex> guard(gMessageLock);
    if (!gMessageThread) {
        gMessageStop = false;
        gMessageDone = false;
        gMessageThread = new std::thread(messageLoop);
    }
    gMessages.push_back(std::move(t));
    gMessageWake.notify_one();
}

InstancePtr messageInstance(OfxImageEffectHandle effect) {
    return tRenderInst ? tRenderInst : instanceOf(effect);
}

// Autograph: a message the instance holds already is not posted again, since each post can show Autograph's notification; clearError forgets it.
bool alreadyPosted(const InstancePtr &inst, const std::string &text) {
    if (!inst) return false;
    std::lock_guard<std::mutex> guard(inst->postedLock);
    if (inst->posted == text) return true;
    inst->posted = text;
    return false;
}

}  // namespace

RenderMessages::RenderMessages(const InstancePtr &inst) {
    tRenderInst = inst;
}

RenderMessages::~RenderMessages() {
    tRenderInst.reset();
}

void stopMessages() {
    std::unique_lock<std::mutex> guard(gMessageLock);
    if (!gMessageThread) return;
    // Autograph: the tasks still queued are dropped, so after unload the worker makes no host call it has not already begun.
    // A call already in progress cannot be recalled: a worker that has not finished within 2 s waits in that call, possibly for the thread that unloads, and is left, not joined, so unload cannot wait on it forever.
    gMessages.clear();
    gMessageStop = true;
    gMessageWake.notify_one();
    const bool done = gMessageDoneWake.wait_for(guard, std::chrono::seconds(2), [] { return gMessageDone; });
    std::thread *worker = gMessageThread;
    gMessageThread = nullptr;
    guard.unlock();
    if (done) {
        worker->join();
        delete worker;
    } else {
        debugLog("unload: the message worker is still in a host call after 2 s; it is left running");
        worker->detach();
    }
}

// Posts an error on the instance: a persistent message where the host has the V2 message suite, a plain message otherwise.
// Autograph: the text is the format itself (formatOf), since Autograph garbles a "%s" argument; the log keeps it too.
void postError(OfxImageEffectHandle effect, const std::string &text) {
    debugLog("error: %s", text.c_str());
    InstancePtr inst = messageInstance(effect);
    if (alreadyPosted(inst, "E" + text)) return;
    deliver(MessageTask{inst, effect, 'E', text});
}

void clearError(OfxImageEffectHandle effect) {
    InstancePtr inst = messageInstance(effect);
    if (inst) {
        std::lock_guard<std::mutex> guard(inst->postedLock);
        inst->posted.clear();
    }
    deliver(MessageTask{inst, effect, 'C', std::string()});
}

// Posts a warning on the instance that stays until the next render clears or replaces it, where the host has the V2 message suite.
void postWarning(OfxImageEffectHandle effect, const std::string &text) {
    InstancePtr inst = messageInstance(effect);
    if (alreadyPosted(inst, "W" + text)) return;
    if (gMessage2 && gMessage2->setPersistentMessage) deliver(MessageTask{inst, effect, 'W', text});
}

// Autograph: asks for the instance's overlay to be drawn again, through the message worker, so a render never calls the host for it.
void redrawOverlay(OfxImageEffectHandle effect) {
    InstancePtr inst = messageInstance(effect);
    if (!gIsAutograph || !inst || !inst->overlay.load()) return;
    deliver(MessageTask{inst, effect, 'R', std::string()});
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

// Autograph: an instance changed action can arrive before create instance has set the instance data (a saved project's clip), which gives null here.
InstancePtr instanceOf(OfxImageEffectHandle effect) {
    OfxPropertySetHandle props = nullptr;
    if (!effect || gEffect->getPropertySet(effect, &props) != kOfxStatOK || !props) return nullptr;
    traceStep("instance data read");
    void *p = nullptr;
    if (gProp->propGetPointer(props, kOfxPropInstanceData, 0, &p) != kOfxStatOK) return nullptr;
    return p ? *static_cast<InstancePtr *>(p) : nullptr;
}

OfxParamHandle param(OfxImageEffectHandle effect, const char *name) {
    OfxParamSetHandle set = nullptr;
    if (gEffect->getParamSet(effect, &set) != kOfxStatOK || !set) return nullptr;
    OfxParamHandle h = nullptr;
    if (gParam->paramGetHandle(set, name, &h, nullptr) != kOfxStatOK) return nullptr;
    // Autograph: the handle's name, for the held value of a write through it (heldWrite).
    if (h) {
        std::lock_guard<std::mutex> guard(gHandleLock);
        // A handle the host gives again for another parameter (of another instance) takes that name.
        gHandleNames[h] = name;
    }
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
    // Autograph: the host's name says whether it is Autograph.
    // Autograph 2027.1 hands an XY parameter over multiplied by the render scale while it renders, so the render does not scale it again there.
    // Nothing in the host's properties tells this apart, so it follows the host's name: check it again with every Autograph update, since a fixed host would get points at half their place below 100 % zoom.
    {
        char *name = nullptr;
        gIsAutograph = gHost->host && gProp->propGetString(gHost->host, kOfxPropName, 0, &name) == kOfxStatOK && name && std::strncmp(name, "net.maxon.Autograph", 19) == 0;
        gPointsScaled = gIsAutograph;
        debugLog("load: host %s, XY parameters %s by the render scale", name ? name : "(unnamed)", gPointsScaled ? "already multiplied" : "in canonical coordinates");
    }
#ifndef _WIN32
    // Autograph: its instances share a pool of one GPU engine (createEngine of lensed_ag_render.cpp); on POSIX the variable is set once here, on the loading thread, since changing the environment while other threads read it is undefined, and a value the user set is kept.
    if (gIsAutograph && !std::getenv("LENSED_ENGINES")) setenv("LENSED_ENGINES", "1", 0);
#endif
    // Autograph: the composition camera's metadata suite and the draw suite of the overlay, on Autograph alone.
    loadCameraSuites();
    loadDrawSuite();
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
    OfxPropertySetHandle props = nullptr;
    if (gEffect->getPropertySet(effect, &props) != kOfxStatOK || !props) return kOfxStatErrBadHandle;
    propSetString(props, kOfxPropLabel, 0, "Lensed");
    propSetString(props, kOfxImageEffectPluginPropGrouping, 0, "Filter");
    // Autograph: the depth of field from a Depth input comes first in the description.
    propSetString(props, kOfxPropPluginDescription, 0,
                  "Renders the layer through a real lens: depth of field and bokeh from a Depth input, and the lens artifacts (ghosts, starburst, glare, bloom, halation, dust, sensor response) of its bright sources.");
    propSetString(props, kOfxImageEffectPropSupportedContexts, 0, kOfxImageEffectContextFilter);
    // Float is the only supported depth; a host that sends byte or short gets an error message on render.
    propSetString(props, kOfxImageEffectPropSupportedPixelDepths, 0, kOfxBitDepthFloat);
    propSetInt(props, kOfxImageEffectPropSupportsMultipleClipDepths, 0, 0);
    propSetInt(props, kOfxImageEffectPluginPropSingleInstance, 0, 0);
    propSetInt(props, kOfxImageEffectPluginPropHostFrameThreading, 0, 0);
    // One render at a time per instance, which the instance mutex also enforces.
    propSetString(props, kOfxImageEffectPluginRenderThreadSafety, 0, kOfxImageEffectRenderInstanceSafe);
    // The engine draws the whole frame, so tiles are not supported.
    propSetInt(props, kOfxImageEffectPropSupportsTiles, 0, 0);
    propSetInt(props, kOfxImageEffectPropSupportsMultiResolution, 0, 0);
    // Tracking reads the source at earlier frames to rebuild the tracker's history when a frame is rendered out of order (render), so a frame gives the same sources whatever order the host renders in.
    propSetInt(props, kOfxImageEffectPropTemporalClipAccess, 0, 1);
    propSetInt(props, kOfxImageEffectInstancePropSequentialRender, 0, 0);
    // Autograph: Autograph never creates the original's legacy OpenGL overlay, and draws its own handle for each XY parameter; on Autograph the overlay is in the draw suite's style (lensed_ag_overlay.cpp) and shows the focus readout and the tracked sources.
    // Autograph: on Autograph the effect reads the composition camera (lensed_ag_camera.cpp), which also makes a change of the camera render the effect again; Autograph then adds an input named __ofxCompCamera, which no parameter may be named.
    if (gIsAutograph) {
        propSetPointer(props, kOfxImageEffectPluginPropOverlayInteractV2, 0, reinterpret_cast<void *>(&overlayMain));
        propSetInt(props, "OfxImageEffectPropUsesCompCamera", 0, 1);
    }
    propSetString(props, LENSED_OFX_PROP_OPENGL_RENDER_SUPPORTED, 0, "false");
    propSetString(props, LENSED_OFX_PROP_CUDA_RENDER_SUPPORTED, 0, "false");
    propSetString(props, LENSED_OFX_PROP_OPENCL_RENDER_SUPPORTED, 0, "false");
    propSetString(props, LENSED_OFX_PROP_METAL_RENDER_SUPPORTED, 0, "false");
    return kOfxStatOK;
}

// ---- Instances ----

OfxStatus createInstance(OfxImageEffectHandle effect) {
    OfxPropertySetHandle props = nullptr;
    if (gEffect->getPropertySet(effect, &props) != kOfxStatOK || !props) return kOfxStatErrBadHandle;
    InstancePtr *data = new InstancePtr(std::make_shared<Instance>());
    if (propSetPointer(props, kOfxPropInstanceData, 0, data) != kOfxStatOK) {
        delete data;
        return kOfxStatFailed;
    }
    // OpenFX 1.4 also carries tile support on the instance, where the reference host library (HostSupport) defaults it to 1 instead of copying the descriptor's 0.
    // A host that reads the instance would otherwise split the frame into tiles, each a full engine render, and feed the tracker several calls per frame.
    propSetInt(props, kOfxImageEffectPropSupportsTiles, 0, 0);
    // The layer rows of a saved project or a new instance are converted once, then the rig fields, the Lens choice and the preset choices follow the rig the instance was restored with, since a library of another size would leave the stored Lens choice on another lens.
    InstancePtr inst = instanceOf(effect);
    if (!inst) return kOfxStatFailed;
    convertRows(effect, *inst);
    // Positions still at their default fractions are placed in canonical pixels of the frame (placeFractionDefaults).
    placeFractionDefaults(effect, *inst);
    syncRig(effect, *inst);
    // Autograph: the values the instance starts with, so a later report of the same is not taken for a change (instanceChanged).
    holdAll(effect, *inst);
    return kOfxStatOK;
}

OfxStatus destroyInstance(OfxImageEffectHandle effect) {
    OfxPropertySetHandle props = nullptr;
    if (gEffect->getPropertySet(effect, &props) != kOfxStatOK || !props) return kOfxStatErrBadHandle;
    void *p = nullptr;
    if (gProp->propGetPointer(props, kOfxPropInstanceData, 0, &p) != kOfxStatOK) p = nullptr;
    propSetPointer(props, kOfxPropInstanceData, 0, nullptr);
    // A render in flight holds its own reference, so the engine is destroyed after that render returns.
    // Autograph: a message still queued for the instance is dropped (messageLoop).
    // Autograph: the worker's host call for the instance, if one is running, ends first (Instance::hostLock); one that has not ended within 2 s waits on the host, and the instance is marked dead without it.
    if (p && *static_cast<InstancePtr *>(p)) {
        Instance &dying = **static_cast<InstancePtr *>(p);
        const bool locked = dying.hostLock.try_lock_for(std::chrono::seconds(2));
        dying.alive = false;
        if (locked) dying.hostLock.unlock();
        else debugLog("destroy instance: a host call of the message worker is still running after 2 s");
    }
    delete static_cast<InstancePtr *>(p);
    return kOfxStatOK;
}

OfxStatus purgeCaches(OfxImageEffectHandle effect) {
    InstancePtr inst = instanceOf(effect);
    if (!inst) return kOfxStatReplyDefault;
    // Autograph: a purge is advisory, so it is skipped while a render holds the instance, rather than wait for it on the host's main thread.
    std::unique_lock<std::mutex> guard(inst->lock, std::try_to_lock);
    if (!guard.owns_lock()) return kOfxStatOK;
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
        inst->engineHoldsAlpha = false;
    }
    std::vector<float>().swap(inst->plate);
    std::vector<float>().swap(inst->pixels);
    std::vector<float>().swap(inst->earlier);
    std::vector<float>().swap(inst->depthRgba);
    std::vector<float>().swap(inst->depthMm);
    // Without the copy of the depth layers the next render cannot compare them, so it sets them again.
    inst->depthWidth = inst->depthHeight = inst->depthLayers = 0;
    // Autograph: GPU memory may have come free, so the next depth of field tries full resolution again.
    inst->halfBlurKey.clear();
    inst->halfBlurPixels = 0;
    // Autograph: the alpha of the last alpha pass is dropped, and the next render with Alpha through the lens images it again.
    std::vector<float>().swap(inst->lensAlpha);
    inst->lensAlphaKey = 0;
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
    // The Depth image is read whole too.
    // Autograph: one Depth clip instead of the original's depth layer clips; a host that refused it at describe has no handle for it.
    OfxImageClipHandle clip;
    OfxRectD d;
    if (gEffect->clipGetHandle(effect, kDepthClip, &clip, nullptr) == kOfxStatOK && clip && gEffect->clipGetRegionOfDefinition(clip, time, &d) == kOfxStatOK) {
        double dr[4] = {d.x1, d.y1, d.x2, d.y2};
        gProp->propSetDoubleN(outArgs, (std::string("OfxImageClipPropRoI_") + kDepthClip).c_str(), 4, dr);
    }
    return kOfxStatOK;
}

// ---- Entry ----

OfxStatus mainEntry(const char *action, const void *handle, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs) {
    OfxImageEffectHandle effect = (OfxImageEffectHandle)handle;
    // Autograph: with LENSED_AG_TRACE set, each action and the thread it runs on go to the log on entry and exit, to see which thread waits when Autograph stops answering.
    static const bool trace = traceOn();
    const unsigned long long thread = (unsigned long long)std::hash<std::thread::id>()(std::this_thread::get_id());
    if (trace) debugLog("TRACE enter %s thread %llx", action, thread);
    struct TraceExit {
        const char *a;
        unsigned long long t;
        ~TraceExit() {
            if (trace) debugLog("TRACE leave %s thread %llx", a, t);
        }
    } traceExit{action, thread};
    try {
        if (std::strcmp(action, kOfxActionLoad) == 0) return onLoad();
        if (std::strcmp(action, kOfxActionUnload) == 0) {
            stopMessages();
            return kOfxStatOK;
        }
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
                holdAll(effect, *inst);
            }
            return kOfxStatOK;
        }
        // Nuke stops rendering a node that holds an error message, and changes made from Python or by expressions send no instance changed action, so the error of the last render is cleared when Nuke validates the node again (is identity, before the render it then asks for); the render posts it again if it still fails.
        // Autograph: not cleared in Autograph, which asks before each render; a real change clears it there (instanceChanged), and a message cleared before each render would be posted again, with its notification, at every render.
        if (std::strcmp(action, kOfxImageEffectActionIsIdentity) == 0) {
            if (!gIsAutograph) clearError(effect);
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
