// A minimal OpenFX host that loads the Lensed effect for Autograph (plugins/ag) and runs it without Autograph.
// Derived from plugins/ofx/testhost/testhost.cpp: the same property, parameter, clip, and message emulation, with what Autograph does that the stock host does not, and a weaker host to check the effect against.
//   - a clip's image may start anywhere (Autograph's canonical origin is the layer's center), and an optional clip that is not connected hands out a blank image (--blank);
//   - a host named net.maxon.Autograph (--host) hands XY parameters over multiplied by the render scale while it renders;
//   - a weak host (--weak) refuses the Group, PushButton, Double2D, Double3D, and RGB parameters, the Depth clip, and some properties;
//   - every property or parameter write on a null handle, and every message whose format holds a conversion (which Autograph garbles), is counted as a failure;
//   - Autograph's notifications (--autograph): the plugin's own parameter writes are reported back later, as user's edits, after the next directive; the burst directive reports every parameter, as Autograph does when it shows the panel;
//   - Autograph's composition camera, through its metadata suite and its property suite's getSet (the camera directives), and the draw suite of an overlay (the overlay directive).
// Usage: lensed_autograph_testhost --job <bundle dir> <job file> [--weak] [--blank] [--autograph] [--host <name>] [--binary <file>] [--binary <file>]
// plugins/ag/test.ps1 writes the inputs, runs the jobs, and compares a depth of field frame with lensed render of the same scene.
#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iterator>
#include <limits>
#include <map>
#include <memory>
#include <string>
#include <thread>
#include <vector>
#include <atomic>
#include <mutex>

#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
// The process memory counters of the many instances mode.
#include <psapi.h>
#else
#include <dlfcn.h>
#include <unistd.h>
#endif

#include "ofxCore.h"
#include "ofxImageEffect.h"
#include "ofxMemory.h"
#include "ofxMessage.h"
#include "ofxParam.h"
#include "ofxProperty.h"


namespace {

// Relative tolerance of the beauty sum, that of the engine equivalence gate.
const double kTolerance = 1e-4;

int gFailures = 0;
std::string gLastMessage;
// The plugin may post its messages from a thread of its own (on Autograph, a worker), so the last message is guarded.
std::mutex gLastMessageLock;
std::string lastMessage() {
    std::lock_guard<std::mutex> guard(gLastMessageLock);
    return gLastMessage;
}
void setLastMessage(const std::string &text) {
    std::lock_guard<std::mutex> guard(gLastMessageLock);
    gLastMessage = text;
}
// The thread a render action runs on while it runs, and the message suite calls made on it (--autograph counts each as a failure: a render's own message call can wait for Autograph's main thread while that thread waits for the render).
std::atomic<bool> gInRender{false};
std::thread::id gRenderThread;
std::atomic<int> gRenderThreadMessages{0};
void noteMessageCall() {
    if (gInRender && std::this_thread::get_id() == gRenderThread) gRenderThreadMessages++;
}

void expect(bool ok, const std::string &what) {
    std::printf("%s %s\n", ok ? "ok  " : "FAIL", what.c_str());
    if (!ok) gFailures++;
}

// The value of an environment variable, empty when it is not set.
std::string envText(const char *name) {
#ifdef _WIN32
    char *value = nullptr;
    size_t size = 0;
    std::string out;
    if (_dupenv_s(&value, &size, name) == 0 && value) out = value;
    std::free(value);
    return out;
#else
    const char *value = std::getenv(name);
    return value ? value : "";
#endif
}

// ---- Properties ----

struct Prop {
    enum Type { Int, Double, String, Pointer } type = Int;
    std::vector<int> i;
    std::vector<double> d;
    std::vector<std::string> s;
    std::vector<void *> p;
};

struct PropSet {
    std::map<std::string, Prop> props;
    // Child sets by name, as Autograph's metadata tree has them (its property suite 2's getSet walks them).
    std::map<std::string, std::shared_ptr<PropSet>> children;
    Prop &at(const char *name, Prop::Type type) {
        Prop &p = props[name];
        p.type = type;
        return p;
    }
    const Prop *find(const char *name) const {
        auto it = props.find(name);
        return it == props.end() ? nullptr : &it->second;
    }
};

PropSet *ps(OfxPropertySetHandle h) {
    return reinterpret_cast<PropSet *>(h);
}

OfxPropertySetHandle handleOf(PropSet *p) {
    return reinterpret_cast<OfxPropertySetHandle>(p);
}

template <typename T>
void put(std::vector<T> &v, int index, const T &value) {
    if ((int)v.size() <= index) v.resize(index + 1);
    v[index] = value;
}

// A property set call on a null handle is counted (a plugin must never make one) and refused; a weak host also refuses the properties it does not know (--weak).
int gNullWrites = 0;
std::vector<std::string> gRefusedProps;
OfxStatus writable(OfxPropertySetHandle h, const char *n) {
    if (!h) {
        gNullWrites++;
        std::printf("     null handle write: %s\n", n ? n : "(null)");
        return kOfxStatErrBadHandle;
    }
    for (const std::string &r : gRefusedProps)
        if (n && r == n) return kOfxStatErrUnknown;
    return kOfxStatOK;
}
OfxStatus propSetPointer(OfxPropertySetHandle h, const char *n, int i, void *v) {
    if (OfxStatus s = writable(h, n)) return s;
    put(ps(h)->at(n, Prop::Pointer).p, i, v);
    return kOfxStatOK;
}
OfxStatus propSetString(OfxPropertySetHandle h, const char *n, int i, const char *v) {
    if (OfxStatus s = writable(h, n)) return s;
    put(ps(h)->at(n, Prop::String).s, i, std::string(v ? v : ""));
    return kOfxStatOK;
}
OfxStatus propSetDouble(OfxPropertySetHandle h, const char *n, int i, double v) {
    if (OfxStatus s = writable(h, n)) return s;
    put(ps(h)->at(n, Prop::Double).d, i, v);
    return kOfxStatOK;
}
OfxStatus propSetInt(OfxPropertySetHandle h, const char *n, int i, int v) {
    if (OfxStatus s = writable(h, n)) return s;
    put(ps(h)->at(n, Prop::Int).i, i, v);
    return kOfxStatOK;
}
OfxStatus propSetPointerN(OfxPropertySetHandle h, const char *n, int c, void *const *v) {
    for (int k = 0; k < c; k++) propSetPointer(h, n, k, v[k]);
    return kOfxStatOK;
}
OfxStatus propSetStringN(OfxPropertySetHandle h, const char *n, int c, const char *const *v) {
    for (int k = 0; k < c; k++) propSetString(h, n, k, v[k]);
    return kOfxStatOK;
}
OfxStatus propSetDoubleN(OfxPropertySetHandle h, const char *n, int c, const double *v) {
    for (int k = 0; k < c; k++) propSetDouble(h, n, k, v[k]);
    return kOfxStatOK;
}
OfxStatus propSetIntN(OfxPropertySetHandle h, const char *n, int c, const int *v) {
    for (int k = 0; k < c; k++) propSetInt(h, n, k, v[k]);
    return kOfxStatOK;
}
OfxStatus propGetPointer(OfxPropertySetHandle h, const char *n, int i, void **v) {
    if (!h) return kOfxStatErrBadHandle;
    const Prop *p = ps(h)->find(n);
    if (!p) return kOfxStatErrUnknown;
    if (i >= (int)p->p.size()) return kOfxStatErrBadIndex;
    *v = p->p[i];
    return kOfxStatOK;
}
OfxStatus propGetString(OfxPropertySetHandle h, const char *n, int i, char **v) {
    if (!h) return kOfxStatErrBadHandle;
    const Prop *p = ps(h)->find(n);
    if (!p) return kOfxStatErrUnknown;
    if (i >= (int)p->s.size()) return kOfxStatErrBadIndex;
    *v = const_cast<char *>(p->s[i].c_str());
    return kOfxStatOK;
}
OfxStatus propGetDouble(OfxPropertySetHandle h, const char *n, int i, double *v) {
    if (!h) return kOfxStatErrBadHandle;
    const Prop *p = ps(h)->find(n);
    if (!p) return kOfxStatErrUnknown;
    if (p->type == Prop::Int && i < (int)p->i.size()) {
        *v = p->i[i];
        return kOfxStatOK;
    }
    if (i >= (int)p->d.size()) return kOfxStatErrBadIndex;
    *v = p->d[i];
    return kOfxStatOK;
}
OfxStatus propGetInt(OfxPropertySetHandle h, const char *n, int i, int *v) {
    if (!h) return kOfxStatErrBadHandle;
    const Prop *p = ps(h)->find(n);
    if (!p) return kOfxStatErrUnknown;
    if (i >= (int)p->i.size()) return kOfxStatErrBadIndex;
    *v = p->i[i];
    return kOfxStatOK;
}
OfxStatus propGetPointerN(OfxPropertySetHandle h, const char *n, int c, void **v) {
    for (int k = 0; k < c; k++)
        if (OfxStatus s = propGetPointer(h, n, k, &v[k])) return s;
    return kOfxStatOK;
}
OfxStatus propGetStringN(OfxPropertySetHandle h, const char *n, int c, char **v) {
    for (int k = 0; k < c; k++)
        if (OfxStatus s = propGetString(h, n, k, &v[k])) return s;
    return kOfxStatOK;
}
OfxStatus propGetDoubleN(OfxPropertySetHandle h, const char *n, int c, double *v) {
    for (int k = 0; k < c; k++)
        if (OfxStatus s = propGetDouble(h, n, k, &v[k])) return s;
    return kOfxStatOK;
}
OfxStatus propGetIntN(OfxPropertySetHandle h, const char *n, int c, int *v) {
    for (int k = 0; k < c; k++)
        if (OfxStatus s = propGetInt(h, n, k, &v[k])) return s;
    return kOfxStatOK;
}
OfxStatus propReset(OfxPropertySetHandle, const char *) {
    return kOfxStatOK;
}
OfxStatus propGetDimension(OfxPropertySetHandle h, const char *n, int *count) {
    const Prop *p = ps(h)->find(n);
    if (!p) return kOfxStatErrUnknown;
    *count = (int)(p->type == Prop::Int ? p->i.size() : p->type == Prop::Double ? p->d.size() : p->type == Prop::String ? p->s.size() : p->p.size());
    return kOfxStatOK;
}

OfxPropertySuiteV1 gPropertySuite = {propSetPointer, propSetString, propSetDouble, propSetInt, propSetPointerN, propSetStringN, propSetDoubleN, propSetIntN,
                                     propGetPointer, propGetString, propGetDouble, propGetInt, propGetPointerN, propGetStringN, propGetDoubleN, propGetIntN,
                                     propReset, propGetDimension};

// Autograph's property suite 2: the 18 functions of version 1, then its extras, of which entry 24 is getSet(props, name, &child), the one the effect walks the metadata tree with.
OfxStatus propGetSet(OfxPropertySetHandle h, const char *name, OfxPropertySetHandle *child) {
    if (!h || !name || !child) return kOfxStatErrBadHandle;
    auto it = ps(h)->children.find(name);
    if (it == ps(h)->children.end()) return kOfxStatErrUnknown;
    *child = handleOf(it->second.get());
    return kOfxStatOK;
}
void *gPropertySuite2[32] = {
    (void *)propSetPointer, (void *)propSetString, (void *)propSetDouble, (void *)propSetInt, (void *)propSetPointerN, (void *)propSetStringN, (void *)propSetDoubleN, (void *)propSetIntN,
    (void *)propGetPointer, (void *)propGetString, (void *)propGetDouble, (void *)propGetInt, (void *)propGetPointerN, (void *)propGetStringN, (void *)propGetDoubleN, (void *)propGetIntN,
    (void *)propReset, (void *)propGetDimension, nullptr, nullptr, nullptr, nullptr, nullptr, nullptr, (void *)propGetSet};

// ---- The composition camera (Autograph's metadata suite) ----

// The camera the job sets (the camera and camera-key directives): each value by its short name, as numbers that may be keyed by time, and its text values.
// Mode none: the metadata call fails; default: Autograph's default camera (50 mm, no f-stop or focus distance); set: the values given.
struct CameraValue {
    std::vector<double> v;
    std::map<double, std::vector<double>> keys;
    std::vector<double> at(double time) const {
        if (keys.empty()) return v;
        auto hi = keys.lower_bound(time);
        if (hi == keys.end()) return std::prev(hi)->second;
        if (hi == keys.begin() || hi->first == time) return hi->second;
        auto lo = std::prev(hi);
        const double t = (time - lo->first) / (hi->first - lo->first);
        std::vector<double> out(lo->second.size());
        for (size_t k = 0; k < out.size() && k < hi->second.size(); k++) out[k] = lo->second[k] + t * (hi->second[k] - lo->second[k]);
        return out;
    }
};
std::string gCameraMode = "default";
std::map<std::string, CameraValue> gCameraNumbers;
std::map<std::string, std::string> gCameraTexts;
// The metadata trees handed out, kept for the action that asked (Autograph keeps each for the current action).
std::vector<std::shared_ptr<PropSet>> gMetadataTrees;
int gMetadataCalls = 0;
// The short names of the camera directive and the properties they set.
const std::map<std::string, std::string> kCameraProps = {
    {"fstop", "OfxCameraFStop"}, {"focus", "OfxCameraFocusDistance"}, {"focal", "OfxCameraFocalLength"}, {"filmback", "OfxCameraFilmBack"},
    {"fov", "OfxCameraFieldOfView"}, {"zoom", "OfxCameraZoom"}, {"fit", "OfxCameraFilmFit"}, {"type", "OfxCameraType"}, {"name", "OfxCameraName"},
    {"unitscale", "OfxCompNativeUnitScale"}, {"compsize", "OfxCompSize"}};

OfxStatus getClipMetadataAtTime(OfxPropertySetHandle, OfxImageClipHandle clip, OfxTime time, int, const char *const *const *, const int *, int, OfxPropertySetHandle *root) {
    gMetadataCalls++;
    if (!clip || !root) return kOfxStatErrBadHandle;
    if (gCameraMode == "none") return kOfxStatFailed;
    auto tree = std::make_shared<PropSet>();
    auto global = std::make_shared<PropSet>();
    auto comp = std::make_shared<PropSet>();
    auto camera = std::make_shared<PropSet>();
    tree->children["Global"] = global;
    global->children["Composition"] = comp;
    global->children["ActiveCamera"] = camera;
    global->children["Lights"] = std::make_shared<PropSet>();
    comp->at("OfxCompSize", Prop::Double).d = {1920.0, 1080.0};
    comp->at("OfxCompNativeUnitScale", Prop::Double).d = {960.0};
    camera->at("OfxCameraType", Prop::String).s = {"OfxCameraTypePerspective"};
    camera->at("OfxCameraFilmFit", Prop::String).s = {"OfxCameraFilmFitVertical"};
    camera->at("OfxCameraName", Prop::String).s = {"Default"};
    // Autograph's default camera: 50 mm, film back 20.955 by 15.2908 mm fitted vertically to 16:9, and no f-stop or focus distance.
    camera->at("OfxCameraIsDefault", Prop::Int).i = {gCameraMode == "default" ? 1 : 0};
    camera->at("OfxCameraFocalLength", Prop::Double).d = {50.0};
    camera->at("OfxCameraFilmBack", Prop::Double).d = {20.955, 15.2908};
    camera->at("OfxCameraFieldOfView", Prop::Double).d = {30.4114, 17.3961};
    if (gCameraMode == "set") {
        for (const auto &n : gCameraNumbers) {
            const std::string &prop = kCameraProps.at(n.first);
            PropSet &into = prop.rfind("OfxComp", 0) == 0 ? *comp : *camera;
            into.at(prop.c_str(), Prop::Double).d = n.second.at(time);
        }
        for (const auto &t : gCameraTexts) camera->at(kCameraProps.at(t.first).c_str(), Prop::String).s = {t.second};
    }
    gMetadataTrees.push_back(tree);
    *root = handleOf(tree.get());
    return kOfxStatOK;
}
void *gMetadataSuite[2] = {nullptr, (void *)getClipMetadataAtTime};

// ---- The draw suite of an overlay ----

// What the overlay drew at its last draw action: its texts and the number of primitives.
std::vector<std::string> gDrawTexts;
int gDrawPrimitives = 0;
OfxStatus drawNothing() {
    return kOfxStatOK;
}
OfxStatus drawPrimitive(void *, int, const void *, int) {
    gDrawPrimitives++;
    return kOfxStatOK;
}
OfxStatus drawText(void *, const char *text, const void *, int) {
    gDrawTexts.push_back(text ? text : "");
    return kOfxStatOK;
}
void *gDrawSuite[6] = {(void *)drawNothing, (void *)drawNothing, (void *)drawNothing, (void *)drawNothing, (void *)drawPrimitive, (void *)drawText};

// ---- Parameters ----

struct Param {
    PropSet props;
    std::string type;
    int i = 0;
    double d = 0.0;
    double d2 = 0.0;
    double d3 = 0.0;
    std::string s;
    // Keys of a double parameter by time (the job's key directive): a value at a time between keys is linear between them, and the first or last key's outside them.
    std::map<double, std::array<double, 3>> keys;
};

struct ParamSet {
    PropSet props;
    std::map<std::string, std::unique_ptr<Param>> params;
    std::vector<std::string> order;
};

// The parameter types a weak host refuses (--weak), and the parameters it refused.
std::vector<std::string> gRefusedTypes;
int gRefusedParams = 0;

OfxStatus paramDefine(OfxParamSetHandle set, const char *type, const char *name, OfxPropertySetHandle *props) {
    ParamSet *s = reinterpret_cast<ParamSet *>(set);
    if (s->params.count(name)) return kOfxStatErrExists;
    for (const std::string &t : gRefusedTypes) {
        if (t == type) {
            gRefusedParams++;
            return kOfxStatErrUnsupported;
        }
    }
    auto p = std::make_unique<Param>();
    p->type = type;
    p->props.at(kOfxParamPropType, Prop::String).s = {type};
    p->props.at(kOfxPropName, Prop::String).s = {name};
    if (props) *props = handleOf(&p->props);
    s->order.push_back(name);
    s->params[name] = std::move(p);
    return kOfxStatOK;
}

OfxStatus paramGetHandle(OfxParamSetHandle set, const char *name, OfxParamHandle *param, OfxPropertySetHandle *props) {
    ParamSet *s = reinterpret_cast<ParamSet *>(set);
    auto it = s->params.find(name);
    if (it == s->params.end()) return kOfxStatErrUnknown;
    if (param) *param = reinterpret_cast<OfxParamHandle>(it->second.get());
    if (props) *props = handleOf(&it->second->props);
    return kOfxStatOK;
}

OfxStatus paramSetGetPropertySet(OfxParamSetHandle set, OfxPropertySetHandle *props) {
    *props = handleOf(&reinterpret_cast<ParamSet *>(set)->props);
    return kOfxStatOK;
}

OfxStatus paramGetPropertySet(OfxParamHandle param, OfxPropertySetHandle *props) {
    *props = handleOf(&reinterpret_cast<Param *>(param)->props);
    return kOfxStatOK;
}

bool isIntLike(const std::string &t) {
    return t == kOfxParamTypeInteger || t == kOfxParamTypeBoolean || t == kOfxParamTypeChoice;
}

OfxStatus getValue(Param *p, va_list ap) {
    if (!p) return kOfxStatErrBadHandle;
    if (p->type == kOfxParamTypeDouble) {
        *va_arg(ap, double *) = p->d;
    } else if (p->type == kOfxParamTypeDouble2D) {
        *va_arg(ap, double *) = p->d;
        *va_arg(ap, double *) = p->d2;
    } else if (p->type == kOfxParamTypeRGB || p->type == kOfxParamTypeDouble3D) {
        *va_arg(ap, double *) = p->d;
        *va_arg(ap, double *) = p->d2;
        *va_arg(ap, double *) = p->d3;
    } else if (isIntLike(p->type)) {
        *va_arg(ap, int *) = p->i;
    } else if (p->type == kOfxParamTypeString) {
        *va_arg(ap, const char **) = p->s.c_str();
    } else {
        return kOfxStatErrUnsupported;
    }
    return kOfxStatOK;
}

OfxStatus paramGetValue(OfxParamHandle h, ...) {
    va_list ap;
    va_start(ap, h);
    OfxStatus s = getValue(reinterpret_cast<Param *>(h), ap);
    va_end(ap);
    return s;
}

// While a render runs on a host that hands XY parameters over multiplied by the render scale (--host net.maxon.Autograph, as Autograph 2027 does), the render scale; 1 otherwise.
double gPointScale = 1.0;

OfxStatus paramGetValueAtTime(OfxParamHandle h, OfxTime time, ...) {
    va_list ap;
    va_start(ap, time);
    Param *p = reinterpret_cast<Param *>(h);
    OfxStatus s;
    if (p && p->type == kOfxParamTypeDouble2D && gPointScale != 1.0 && p->keys.empty()) {
        Param at;
        at.type = p->type;
        at.d = p->d * gPointScale;
        at.d2 = p->d2 * gPointScale;
        s = getValue(&at, ap);
    } else if (p && !p->keys.empty()) {
        // The keyed value at the time, handed out through a copy of the parameter.
        auto hi = p->keys.lower_bound(time);
        std::array<double, 3> v;
        if (hi == p->keys.end()) v = std::prev(hi)->second;
        else if (hi == p->keys.begin() || hi->first == time) v = hi->second;
        else {
            auto lo = std::prev(hi);
            const double t = (time - lo->first) / (hi->first - lo->first);
            for (int k = 0; k < 3; k++) v[k] = lo->second[k] + t * (hi->second[k] - lo->second[k]);
        }
        Param at;
        at.type = p->type;
        at.d = v[0];
        at.d2 = v[1];
        at.d3 = v[2];
        s = getValue(&at, ap);
    } else {
        s = getValue(p, ap);
    }
    va_end(ap);
    return s;
}

// The names of the parameters the plugin wrote since the last delivery, which Autograph reports back later as user's edits (--autograph); recorded only while gEchoWrites is set.
bool gEchoWrites = false;
std::vector<std::string> gEchoPending;

OfxStatus paramSetValue(OfxParamHandle h, ...) {
    Param *p = reinterpret_cast<Param *>(h);
    if (!p) {
        gNullWrites++;
        std::printf("     null handle write: a parameter value\n");
        return kOfxStatErrBadHandle;
    }
    if (gEchoWrites) {
        const Prop *n = p->props.find(kOfxPropName);
        if (n && !n->s.empty()) gEchoPending.push_back(n->s[0]);
    }
    va_list ap;
    va_start(ap, h);
    if (p->type == kOfxParamTypeDouble) {
        p->d = va_arg(ap, double);
    } else if (p->type == kOfxParamTypeDouble2D) {
        p->d = va_arg(ap, double);
        p->d2 = va_arg(ap, double);
    } else if (p->type == kOfxParamTypeRGB || p->type == kOfxParamTypeDouble3D) {
        p->d = va_arg(ap, double);
        p->d2 = va_arg(ap, double);
        p->d3 = va_arg(ap, double);
    } else if (isIntLike(p->type)) {
        p->i = va_arg(ap, int);
    } else if (p->type == kOfxParamTypeString) {
        p->s = va_arg(ap, const char *);
    }
    va_end(ap);
    return kOfxStatOK;
}

OfxStatus paramUnsupported() {
    return kOfxStatErrUnsupported;
}

OfxParameterSuiteV1 makeParameterSuite() {
    OfxParameterSuiteV1 s;
    std::memset(&s, 0, sizeof(s));
    s.paramDefine = paramDefine;
    s.paramGetHandle = paramGetHandle;
    s.paramSetGetPropertySet = paramSetGetPropertySet;
    s.paramGetPropertySet = paramGetPropertySet;
    s.paramGetValue = paramGetValue;
    s.paramGetValueAtTime = paramGetValueAtTime;
    s.paramSetValue = paramSetValue;
    return s;
}

OfxParameterSuiteV1 gParameterSuite = makeParameterSuite();

// ---- Clips, images, and effects ----

struct ImageRec {
    PropSet props;
};

struct Clip {
    PropSet props;
    std::string name;
    int width = 0, height = 0, channels = 4;
    // The pixel of the image's bottom left corner: Autograph's canonical origin is the layer's center, so a 960 by 540 image starts at -480, -270.
    int x1 = 0, y1 = 0;
    // Zeros handed out for an optional clip that is not connected, the size of the output, as Autograph hands them out (--blank).
    std::vector<float> blank;
    // Rows handed out top first with negative row bytes (the flip directive), and the copy they are handed out from.
    bool flip = false;
    std::vector<float> flipped;
    std::string depth = kOfxBitDepthFloat;
    // Rows bottom first, as OpenFX lays images out.
    std::vector<float> pixels;
    std::vector<std::unique_ptr<ImageRec>> live;
    // The last frame the clip hands out, for a host whose reported frame range runs past the frames it has.
    double deliverLast = std::numeric_limits<double>::infinity();
    // The number of images handed out, and the first and last time one was asked for at.
    int fetches = 0;
    double firstAsked = std::numeric_limits<double>::infinity(), lastAsked = -std::numeric_limits<double>::infinity();
};

struct Effect {
    PropSet props;
    ParamSet params;
    std::map<std::string, std::unique_ptr<Clip>> clips;
    bool abortFlag = false;
};

Effect *fx(OfxImageEffectHandle h) {
    return reinterpret_cast<Effect *>(h);
}

OfxStatus getPropertySet(OfxImageEffectHandle h, OfxPropertySetHandle *props) {
    *props = handleOf(&fx(h)->props);
    return kOfxStatOK;
}

OfxStatus getParamSet(OfxImageEffectHandle h, OfxParamSetHandle *set) {
    *set = reinterpret_cast<OfxParamSetHandle>(&fx(h)->params);
    return kOfxStatOK;
}

// The clips a weak host refuses (--weak).
std::vector<std::string> gRefusedClips;
// Whether an optional clip that is not connected hands out a blank image instead of failing, as Autograph's does (--blank).
bool gBlankUnconnected = false;
// The output clip's size and origin, which a blank image takes.
int gOutX1 = 0, gOutY1 = 0, gOutW = 0, gOutH = 0;

OfxStatus clipDefine(OfxImageEffectHandle h, const char *name, OfxPropertySetHandle *props) {
    for (const std::string &r : gRefusedClips) {
        if (r == name) {
            if (props) *props = nullptr;
            return kOfxStatErrUnsupported;
        }
    }
    auto c = std::make_unique<Clip>();
    c->name = name;
    c->props.at(kOfxPropName, Prop::String).s = {name};
    if (props) *props = handleOf(&c->props);
    fx(h)->clips[name] = std::move(c);
    return kOfxStatOK;
}

OfxStatus clipGetHandle(OfxImageEffectHandle h, const char *name, OfxImageClipHandle *clip, OfxPropertySetHandle *props) {
    auto it = fx(h)->clips.find(name);
    if (it == fx(h)->clips.end()) return kOfxStatErrUnknown;
    if (clip) *clip = reinterpret_cast<OfxImageClipHandle>(it->second.get());
    if (props) *props = handleOf(&it->second->props);
    return kOfxStatOK;
}

OfxStatus clipGetPropertySet(OfxImageClipHandle clip, OfxPropertySetHandle *props) {
    *props = handleOf(&reinterpret_cast<Clip *>(clip)->props);
    return kOfxStatOK;
}

OfxStatus clipGetImage(OfxImageClipHandle h, OfxTime time, const OfxRectD *, OfxPropertySetHandle *image) {
    Clip *c = reinterpret_cast<Clip *>(h);
    c->fetches++;
    c->firstAsked = std::min(c->firstAsked, time);
    c->lastAsked = std::max(c->lastAsked, time);
    const Prop *connected = c->props.find(kOfxImageClipPropConnected);
    const bool unconnected = connected && !connected->i.empty() && connected->i[0] == 0;
    if (gBlankUnconnected && unconnected && c->pixels.empty()) {
        c->blank.assign((size_t)gOutW * gOutH * 4, 0.0f);
        auto rec = std::make_unique<ImageRec>();
        PropSet &p = rec->props;
        p.at(kOfxPropType, Prop::String).s = {kOfxTypeImage};
        p.at(kOfxImagePropData, Prop::Pointer).p = {c->blank.data()};
        p.at(kOfxImagePropBounds, Prop::Int).i = {gOutX1, gOutY1, gOutX1 + gOutW, gOutY1 + gOutH};
        p.at(kOfxImagePropRegionOfDefinition, Prop::Int).i = {gOutX1, gOutY1, gOutX1 + gOutW, gOutY1 + gOutH};
        p.at(kOfxImagePropRowBytes, Prop::Int).i = {gOutW * 4 * (int)sizeof(float)};
        p.at(kOfxImageEffectPropPixelDepth, Prop::String).s = {kOfxBitDepthFloat};
        p.at(kOfxImageEffectPropComponents, Prop::String).s = {kOfxImageComponentRGBA};
        *image = handleOf(&rec->props);
        c->live.push_back(std::move(rec));
        return kOfxStatOK;
    }
    if (c->pixels.empty() || time > c->deliverLast) return kOfxStatFailed;
    auto rec = std::make_unique<ImageRec>();
    PropSet &p = rec->props;
    p.at(kOfxPropType, Prop::String).s = {kOfxTypeImage};
    const int rowFloats = c->width * c->channels;
    if (c->flip) {
        // Rows from the top down in memory: the data pointer is the bottom row's, and each row above it lies rowBytes (negative) further on.
        c->flipped.resize(c->pixels.size());
        for (int y = 0; y < c->height; y++) std::memcpy(&c->flipped[(size_t)(c->height - 1 - y) * rowFloats], &c->pixels[(size_t)y * rowFloats], (size_t)rowFloats * sizeof(float));
        p.at(kOfxImagePropData, Prop::Pointer).p = {c->flipped.data() + (size_t)(c->height - 1) * rowFloats};
        p.at(kOfxImagePropRowBytes, Prop::Int).i = {-rowFloats * (int)sizeof(float)};
    } else {
        p.at(kOfxImagePropData, Prop::Pointer).p = {c->pixels.data()};
        p.at(kOfxImagePropRowBytes, Prop::Int).i = {rowFloats * (int)sizeof(float)};
    }
    p.at(kOfxImagePropBounds, Prop::Int).i = {c->x1, c->y1, c->x1 + c->width, c->y1 + c->height};
    p.at(kOfxImagePropRegionOfDefinition, Prop::Int).i = {c->x1, c->y1, c->x1 + c->width, c->y1 + c->height};
    p.at(kOfxImageEffectPropPixelDepth, Prop::String).s = {c->depth};
    p.at(kOfxImageEffectPropComponents, Prop::String).s = {c->channels == 4 ? kOfxImageComponentRGBA : c->channels == 3 ? kOfxImageComponentRGB : kOfxImageComponentAlpha};
    p.at(kOfxImageEffectPropPreMultiplication, Prop::String).s = {kOfxImagePreMultiplied};
    p.at(kOfxImageEffectPropRenderScale, Prop::Double).d = {1.0, 1.0};
    p.at(kOfxImagePropPixelAspectRatio, Prop::Double).d = {1.0};
    p.at(kOfxImagePropField, Prop::String).s = {kOfxImageFieldNone};
    *image = handleOf(&rec->props);
    c->live.push_back(std::move(rec));
    return kOfxStatOK;
}

// Images handed out but not yet released, for the check that the plugin releases every one.
int liveImages(Effect &e) {
    int n = 0;
    for (auto &c : e.clips) n += (int)c.second->live.size();
    return n;
}

Effect *gInstance = nullptr;

OfxStatus clipReleaseImage(OfxPropertySetHandle image) {
    if (!gInstance) return kOfxStatErrBadHandle;
    for (auto &c : gInstance->clips) {
        auto &live = c.second->live;
        for (auto it = live.begin(); it != live.end(); ++it) {
            if (handleOf(&(*it)->props) == image) {
                live.erase(it);
                return kOfxStatOK;
            }
        }
    }
    return kOfxStatErrBadHandle;
}

OfxStatus clipGetRegionOfDefinition(OfxImageClipHandle h, OfxTime, OfxRectD *bounds) {
    Clip *c = reinterpret_cast<Clip *>(h);
    *bounds = OfxRectD{(double)c->x1, (double)c->y1, (double)(c->x1 + c->width), (double)(c->y1 + c->height)};
    return kOfxStatOK;
}

int abortEffect(OfxImageEffectHandle h) {
    return fx(h)->abortFlag ? 1 : 0;
}

OfxImageEffectSuiteV1 makeEffectSuite() {
    OfxImageEffectSuiteV1 s;
    std::memset(&s, 0, sizeof(s));
    s.getPropertySet = getPropertySet;
    s.getParamSet = getParamSet;
    s.clipDefine = clipDefine;
    s.clipGetHandle = clipGetHandle;
    s.clipGetPropertySet = clipGetPropertySet;
    s.clipGetImage = clipGetImage;
    s.clipReleaseImage = clipReleaseImage;
    s.clipGetRegionOfDefinition = clipGetRegionOfDefinition;
    s.abort = abortEffect;
    return s;
}

OfxImageEffectSuiteV1 gEffectSuite = makeEffectSuite();

// ---- Messages ----

// Messages whose format holds a conversion, which Autograph would fill with garbage: the effect must post its text as the format, every % doubled.
int gBadFormats = 0;

OfxStatus record(const char *type, const char *format, va_list ap) {
    for (const char *c = format; *c; c++) {
        if (*c != '%') continue;
        if (c[1] == '%') {
            c++;
            continue;
        }
        gBadFormats++;
        std::printf("     message format with a conversion: %s\n", format);
        break;
    }
    char buf[2048];
    std::vsnprintf(buf, sizeof(buf), format, ap);
    noteMessageCall();
    setLastMessage(buf);
    std::printf("     message (%s): %s\n", type, buf);
    return kOfxStatOK;
}

OfxStatus message(void *, const char *type, const char *, const char *format, ...) {
    va_list ap;
    va_start(ap, format);
    OfxStatus s = record(type, format, ap);
    va_end(ap);
    return s;
}

OfxStatus clearPersistentMessage(void *) {
    noteMessageCall();
    setLastMessage("");
    return kOfxStatOK;
}

OfxMessageSuiteV1 gMessageSuite = {message};
OfxMessageSuiteV2 gMessageSuite2 = {message, message, clearPersistentMessage};

// ---- Host ----

PropSet gHostProps;

const void *fetchSuite(OfxPropertySetHandle, const char *name, int version) {
    if (!std::strcmp(name, kOfxPropertySuite) && version == 1) return &gPropertySuite;
    if (!std::strcmp(name, kOfxImageEffectSuite) && version == 1) return &gEffectSuite;
    if (!std::strcmp(name, kOfxParameterSuite) && version == 1) return &gParameterSuite;
    if (!std::strcmp(name, kOfxMessageSuite) && version == 1) return &gMessageSuite;
    if (!std::strcmp(name, kOfxMessageSuite) && version == 2) return &gMessageSuite2;
    // Autograph's: the property suite with its extras, the metadata suite of the composition camera, and the draw suite of an overlay.
    if (!std::strcmp(name, kOfxPropertySuite) && version == 2) return gPropertySuite2;
    if (!std::strcmp(name, "OfxImageEffectMetadataSuite") && version == 1) return gMetadataSuite;
    if (!std::strcmp(name, "OfxDrawSuite") && version == 1) return gDrawSuite;
    return nullptr;
}

OfxHost gHost = {handleOf(&gHostProps), fetchSuite};

// ---- The test ----

struct Plugin {
    OfxPlugin *p = nullptr;
    OfxStatus call(const char *action, const void *handle, PropSet *in = nullptr, PropSet *out = nullptr) {
        return p->mainEntry(action, handle, in ? handleOf(in) : nullptr, out ? handleOf(out) : nullptr);
    }
};

// The instance of a described effect: the descriptor's parameters at their defaults and its clips.
void instantiate(Effect &desc, Effect &inst) {
    inst.props.at(kOfxPropType, Prop::String).s = {kOfxTypeImageEffectInstance};
    inst.props.at(kOfxImageEffectPropContext, Prop::String).s = {kOfxImageEffectContextFilter};
    for (const std::string &name : desc.params.order) {
        Param *d = desc.params.params[name].get();
        auto p = std::make_unique<Param>();
        p->props = d->props;
        p->type = d->type;
        if (const Prop *def = d->props.find(kOfxParamPropDefault)) {
            if (def->type == Prop::Double && !def->d.empty()) p->d = def->d[0];
            if (def->type == Prop::Double && def->d.size() > 1) p->d2 = def->d[1];
            if (def->type == Prop::Double && def->d.size() > 2) p->d3 = def->d[2];
            if (def->type == Prop::Int && !def->i.empty()) p->i = def->i[0];
            if (def->type == Prop::String && !def->s.empty()) p->s = def->s[0];
        }
        inst.params.order.push_back(name);
        inst.params.params[name] = std::move(p);
    }
    for (auto &c : desc.clips) {
        auto clip = std::make_unique<Clip>();
        clip->props = c.second->props;
        clip->name = c.first;
        inst.clips[c.first] = std::move(clip);
    }
}

Param *paramOf(Effect &e, const char *name) {
    auto it = e.params.params.find(name);
    return it == e.params.params.end() ? nullptr : it->second.get();
}

int choiceIndex(Effect &e, const char *param, const char *option) {
    const Prop *p = paramOf(e, param)->props.find(kOfxParamPropChoiceOption);
    for (size_t k = 0; p && k < p->s.size(); k++)
        if (p->s[k] == option) return (int)k;
    return -1;
}

double outputSum(Clip &out) {
    double s = 0.0;
    for (size_t k = 0; k < out.pixels.size(); k += 4) s += (double)out.pixels[k] + out.pixels[k + 1] + out.pixels[k + 2];
    return s;
}

OfxStatus renderFrame(Plugin &plugin, Effect &inst, double time) {
    PropSet in;
    Clip &out = *inst.clips[kOfxImageEffectOutputClipName];
    std::fill(out.pixels.begin(), out.pixels.end(), -1.0f);
    in.at(kOfxPropTime, Prop::Double).d = {time};
    in.at(kOfxImageEffectPropFieldToRender, Prop::String).s = {kOfxImageFieldNone};
    in.at(kOfxImageEffectPropRenderWindow, Prop::Int).i = {0, 0, out.width, out.height};
    in.at(kOfxImageEffectPropRenderScale, Prop::Double).d = {1.0, 1.0};
    in.at(kOfxImageEffectPropSequentialRenderStatus, Prop::Int).i = {0};
    in.at(kOfxImageEffectPropInteractiveRenderStatus, Prop::Int).i = {0};
    in.at(kOfxImageEffectPropRenderQualityDraft, Prop::Int).i = {0};
    return plugin.call(kOfxImageEffectActionRender, &inst, &in);
}

double rel(double a, double b) {
    return std::fabs(a - b) / std::max(std::fabs(b), 1e-30);
}

}  // namespace

#ifdef _WIN32
std::wstring widen(const std::string &s) {
    int n = MultiByteToWideChar(CP_UTF8, 0, s.c_str(), -1, nullptr, 0);
    std::wstring w(n > 0 ? n - 1 : 0, L'\0');
    if (n > 1) MultiByteToWideChar(CP_UTF8, 0, s.c_str(), -1, &w[0], n);
    return w;
}

// The plugin binary of a bundle, its two entry points, and how to release it.
using Module = HMODULE;
Module openModule(const std::string &path) {
    return LoadLibraryW(widen(path).c_str());
}
void *symbol(Module m, const char *name) {
    return reinterpret_cast<void *>(GetProcAddress(m, name));
}
void closeModule(Module m) {
    FreeLibrary(m);
}
const char *const kArchDir = "Win64";
#else
using Module = void *;
Module openModule(const std::string &path) {
    Module m = dlopen(path.c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!m) std::fprintf(stderr, "%s\n", dlerror());
    return m;
}
void *symbol(Module m, const char *name) {
    return dlsym(m, name);
}
void closeModule(Module m) {
    dlclose(m);
}
#ifdef __APPLE__
const char *const kArchDir = "MacOS";
#else
const char *const kArchDir = "Linux-x86-64";
#endif
#endif


// Reads a raw image: width and height as two uint32, then `channels` float32 per pixel, rows top first.
bool readRaw(const std::string &path, int channels, int &w, int &h, std::vector<float> &top) {
#ifdef _WIN32
    std::ifstream f(widen(path), std::ios::binary);
#else
    std::ifstream f(path, std::ios::binary);
#endif
    uint32_t dims[2] = {0, 0};
    f.read(reinterpret_cast<char *>(dims), sizeof(dims));
    w = (int)dims[0];
    h = (int)dims[1];
    if (!f || w <= 0 || h <= 0) return false;
    top.resize((size_t)w * h * channels);
    f.read(reinterpret_cast<char *>(top.data()), (std::streamsize)(top.size() * sizeof(float)));
    return (bool)f;
}

// The bundle's plugin binary; --binary names another, such as the stock effect's lensed.ofx, to run it in the same host.
std::string gBinary = "lensed_autograph.ofx";

// Job mode: lensed_autograph_testhost --job <bundle dir> <job file> [--weak] [--blank] [--host <name>] [--binary <file>]
// Runs the directives of the job file on one instance, one per line, in order; a line starting with # is a comment.
//   source <rgba.raw> [x1 y1]         the Source clip (RGBA rows top first) with its bottom left pixel at x1 y1 (0 0 by default), and the output's size and place
//   depth <z.raw> [x1 y1] [rgb|alpha] the Depth clip, connected: one float per pixel, handed over in red with green and blue 0 and alpha 1, as Autograph hands a Z pass; or as RGB, or as an Alpha image
//   flip <source|depth|output>        hands that clip's images over with their rows top first and negative row bytes
//   window <x1 y1 x2 y2> | window off the render window of the renders that follow (pixels outside it must stay untouched), or the whole output
//   burst                             reports every parameter but the buttons and groups as a user's edit, with its value unchanged, as Autograph does when it shows the panel
//   expect-param <name> <value>       expects a parameter to hold the value: a string the rest of the line, an integer, or numbers within 1e-6
//   expect-param-has <name> <text>    expects a string parameter to hold the text
//   expect-param-lacks <name> <text>  expects a string parameter not to hold the text
//   print-options <name>              prints a choice parameter's options, one per line, as "option <index>\t<label>"
//   drop-echoes                       drops the plugin's writes not yet reported (--autograph), as Autograph does when it puts a value back instead
//   undepth                           disconnects the Depth clip
//   param <name> <values>             sets a parameter: one number for a double, integer, or boolean, two for a 2D double, the rest of the line for a string
//   choice <name> <option>            sets a choice parameter to the option with that label
//   key <name> <time> <values>        sets a key of a double, 2D, or 3D parameter at a time
//   changed <name>                    sends instance changed for a parameter, as a user's edit
//   scale <s>                         sets the render scale of the renders that follow
//   render <label> <time> <out.raw> [rgba]  renders and writes the output as width, height, then RGB (or RGBA) float32 rows top first; "-" writes nothing
//   camera none | camera default      Autograph's metadata call fails, or gives its default camera (no f-stop or focus distance)
//   camera <name> <values>            sets a value of the composition camera: fstop, focus (composition pixels), focal, filmback (2), fov (2), zoom, unitscale, compsize (2), or the text fit, type, name
//   camera-key <name> <time> <values> sets a key of a camera value, linear between keys
//   overlay <time>                    runs the overlay's draw action at a time and prints the texts it drew
//   expect-overlay <text>             expects a text of the last overlay draw to hold the text
//   fail <label> <time>               renders and expects the render to fail with a message
//   expect-message <text>             expects the last message posted to hold the text
//   expect-no-message                 expects no message after the last render
//   print <name>                      prints a parameter's value
// Prints one line per render with its time in ms, the output sum, and the message the plugin posted.
int job(const std::vector<std::string> &argv) {
    if (argv.size() < 4) {
        std::fprintf(stderr, "usage: lensed_autograph_testhost --job <bundle dir> <job file> [--weak] [--blank] [--autograph] [--host <name>] [--binary <file>]\n");
        return 2;
    }
    const std::string &bundle = argv[2];
    bool autographNotes = false;
    std::string hostName = "org.lensed.testhost";
    for (size_t k = 4; k < argv.size(); k++) {
        if (argv[k] == "--weak") {
            gRefusedTypes = {kOfxParamTypeGroup, kOfxParamTypePushButton, kOfxParamTypeDouble2D, kOfxParamTypeDouble3D, kOfxParamTypeRGB};
            gRefusedClips = {"Depth"};
            gRefusedProps = {kOfxParamPropHint, kOfxImageEffectPropSupportsTiles, kOfxParamPropGroupOpen, kOfxParamPropSecret};
        } else if (argv[k] == "--blank") {
            gBlankUnconnected = true;
        } else if (argv[k] == "--autograph") {
            autographNotes = true;
        } else if (argv[k] == "--binary" && k + 1 < argv.size()) {
            gBinary = argv[++k];
        } else if (argv[k] == "--host" && k + 1 < argv.size()) {
            hostName = argv[++k];
        }
    }
    const bool scalesPoints = hostName.rfind("net.maxon.Autograph", 0) == 0;
#ifdef _WIN32
    std::ifstream jf(widen(argv[3]));
#else
    std::ifstream jf(argv[3]);
#endif
    if (!jf) {
        std::fprintf(stderr, "cannot read %s\n", argv[3].c_str());
        return 2;
    }
    std::string binary = bundle + "/Contents/" + kArchDir + "/" + gBinary;
    Module module = openModule(binary);
    if (!module) {
        std::fprintf(stderr, "cannot load %s\n", binary.c_str());
        return 1;
    }
    auto getPlugin = reinterpret_cast<OfxPlugin *(*)(int)>(symbol(module, "OfxGetPlugin"));
    if (!getPlugin) return 1;
    Plugin plugin{getPlugin(0)};
    gHostProps.at(kOfxPropName, Prop::String).s = {hostName};
    gHostProps.at(kOfxPropLabel, Prop::String).s = {"lensed test host"};
    // Autograph's version, which the effect checks before it reads the composition camera.
    gHostProps.at(kOfxPropVersion, Prop::Int).i = scalesPoints ? std::vector<int>{2027, 1, 0} : std::vector<int>{1, 0, 0};
    gHostProps.at(kOfxImageEffectHostPropIsBackground, Prop::Int).i = {1};
    plugin.p->setHost(&gHost);
    std::printf("plugin %s v%u.%u, host %s%s%s\n", plugin.p->pluginIdentifier, plugin.p->pluginVersionMajor, plugin.p->pluginVersionMinor, hostName.c_str(), gRefusedTypes.empty() ? "" : ", weak", gBlankUnconnected ? ", blank unconnected clips" : "");
    Effect desc;
    PropSet ctx;
    ctx.at(kOfxImageEffectPropContext, Prop::String).s = {kOfxImageEffectContextFilter};
    if (plugin.call(kOfxActionLoad, nullptr) != kOfxStatOK || plugin.call(kOfxActionDescribe, &desc) != kOfxStatOK ||
        plugin.call(kOfxImageEffectActionDescribeInContext, &desc, &ctx) != kOfxStatOK) {
        std::fprintf(stderr, "the plugin did not load\n");
        return 1;
    }
    std::printf("described: %zu parameters, %zu clips, %d parameters refused, %d null handle writes\n", desc.params.order.size(), desc.clips.size(), gRefusedParams, gNullWrites);
    Effect inst;
    gInstance = &inst;
    instantiate(desc, inst);
    for (auto &c : inst.clips) {
        if (c.first != kOfxImageEffectSimpleSourceClipName && c.first != kOfxImageEffectOutputClipName) c.second->props.at(kOfxImageClipPropConnected, Prop::Int).i = {0};
    }
    // Autograph reports the plugin's own writes from create instance on, later, as user's edits.
    gEchoWrites = autographNotes;
    if (plugin.call(kOfxActionCreateInstance, &inst) != kOfxStatOK) {
        std::fprintf(stderr, "create instance failed\n");
        return 1;
    }
    // Reports a parameter's change as Autograph does, as a user's edit at time 0.
    auto notify = [&](const std::string &name) {
        PropSet in;
        in.at(kOfxPropType, Prop::String).s = {kOfxTypeParameter};
        in.at(kOfxPropName, Prop::String).s = {name};
        in.at(kOfxPropChangeReason, Prop::String).s = {kOfxChangeUserEdited};
        in.at(kOfxPropTime, Prop::Double).d = {0.0};
        in.at(kOfxImageEffectPropRenderScale, Prop::Double).d = {1.0, 1.0};
        plugin.call(kOfxActionInstanceChanged, &inst, &in);
    };
    // The plugin's writes of the directive before last, reported after the next directive, as Autograph reports them late.
    std::vector<std::string> echoDue;
    auto deliverEchoes = [&]() {
        if (!autographNotes) return;
        std::vector<std::string> due;
        due.swap(echoDue);
        echoDue.swap(gEchoPending);
        for (const std::string &n : due) notify(n);
    };
    bool windowSet = false;
    int windowRect[4] = {0, 0, 0, 0};
    double scale = 1.0;
    int failures = 0;
    std::string line;
    int lineNo = 0;
    while (std::getline(jf, line)) {
        lineNo++;
        Clip &src = *inst.clips[kOfxImageEffectSimpleSourceClipName];
        Clip &out = *inst.clips[kOfxImageEffectOutputClipName];
        Clip *depthClip = inst.clips.count("Depth") ? inst.clips["Depth"].get() : nullptr;
        if (!line.empty() && line.back() == '\r') line.pop_back();
        const size_t first = line.find_first_not_of(" \t");
        if (first == std::string::npos || line[first] == '#') continue;
        std::vector<std::string> words;
        for (size_t at = first; at < line.size();) {
            const size_t end = line.find_first_of(" \t", at);
            words.push_back(line.substr(at, end == std::string::npos ? std::string::npos : end - at));
            if (end == std::string::npos) break;
            at = line.find_first_not_of(" \t", end);
            if (at == std::string::npos) break;
        }
        // The text after the first `n` words, for a string value that holds spaces.
        auto restAfter = [&](size_t n) {
            size_t at = first;
            for (size_t k = 0; k < n && at != std::string::npos; k++) {
                at = line.find_first_of(" \t", at);
                if (at != std::string::npos) at = line.find_first_not_of(" \t", at);
            }
            return at == std::string::npos ? std::string() : line.substr(at);
        };
        const std::string &op = words[0];
        auto bad = [&](const std::string &what) {
            std::printf("FAIL line %d: %s\n", lineNo, what.c_str());
            failures++;
        };
        if (op == "source" && (words.size() == 2 || words.size() == 4)) {
            int w = 0, h = 0;
            std::vector<float> top;
            if (!readRaw(words[1], 4, w, h, top)) {
                bad("cannot read " + words[1]);
                break;
            }
            src.width = out.width = w;
            src.height = out.height = h;
            src.x1 = out.x1 = words.size() == 4 ? std::atoi(words[2].c_str()) : 0;
            src.y1 = out.y1 = words.size() == 4 ? std::atoi(words[3].c_str()) : 0;
            src.channels = out.channels = 4;
            src.pixels.resize(top.size());
            for (int y = 0; y < h; y++) std::memcpy(&src.pixels[(size_t)y * w * 4], &top[(size_t)(h - 1 - y) * w * 4], (size_t)w * 4 * sizeof(float));
            out.pixels.assign(src.pixels.size(), 0.0f);
        } else if (op == "depth" && words.size() >= 2 && words.size() <= 5) {
            // The format word, last, picks RGBA (the default), RGB, or Alpha.
            std::string format = "rgba";
            if (words.back() == "rgb" || words.back() == "alpha" || words.back() == "rgba") {
                format = words.back();
                words.pop_back();
            }
            int w = 0, h = 0;
            std::vector<float> z;
            if (!depthClip) {
                std::printf("     the plugin has no Depth clip: %s ignored\n", words[1].c_str());
                continue;
            }
            if (!readRaw(words[1], 1, w, h, z)) {
                bad("cannot read " + words[1]);
                break;
            }
            Clip &d = *depthClip;
            d.width = w;
            d.height = h;
            d.x1 = words.size() == 4 ? std::atoi(words[2].c_str()) : 0;
            d.y1 = words.size() == 4 ? std::atoi(words[3].c_str()) : 0;
            d.channels = format == "alpha" ? 1 : format == "rgb" ? 3 : 4;
            d.pixels.assign((size_t)w * h * d.channels, 0.0f);
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) {
                    d.pixels[((size_t)y * w + x) * d.channels] = z[(size_t)(h - 1 - y) * w + x];
                    if (d.channels == 4) d.pixels[((size_t)y * w + x) * 4 + 3] = 1.0f;
                }
            }
            d.props.at(kOfxImageClipPropConnected, Prop::Int).i = {1};
        } else if (op == "undepth") {
            if (depthClip) {
                depthClip->props.at(kOfxImageClipPropConnected, Prop::Int).i = {0};
                std::vector<float>().swap(depthClip->pixels);
            }
        } else if (op == "param" && words.size() >= 2) {
            Param *p = paramOf(inst, words[1].c_str());
            if (!p) {
                std::printf("     no parameter %s: ignored\n", words[1].c_str());
                continue;
            }
            // A string parameter takes the rest of the line, empty when there is none; any other needs a value.
            if (p->type == kOfxParamTypeString) p->s = restAfter(2);
            else if (words.size() < 3) bad("parameter " + words[1] + " needs a value");
            else if (p->type == kOfxParamTypeDouble) p->d = std::atof(words[2].c_str());
            else if (p->type == kOfxParamTypeDouble2D && words.size() >= 4) {
                p->d = std::atof(words[2].c_str());
                p->d2 = std::atof(words[3].c_str());
            } else if (isIntLike(p->type)) p->i = std::atoi(words[2].c_str());
            else bad("parameter " + words[1] + " has a type the job cannot set");
        } else if (op == "choice" && words.size() >= 3) {
            Param *p = paramOf(inst, words[1].c_str());
            const int index = p ? choiceIndex(inst, words[1].c_str(), restAfter(2).c_str()) : -1;
            if (index < 0) {
                bad("no option " + restAfter(2) + " of " + words[1]);
                continue;
            }
            p->i = index;
        } else if (op == "key" && words.size() >= 4) {
            Param *p = paramOf(inst, words[1].c_str());
            if (!p || !(p->type == kOfxParamTypeDouble || p->type == kOfxParamTypeDouble2D || p->type == kOfxParamTypeDouble3D || p->type == kOfxParamTypeRGB)) {
                bad("no double parameter " + words[1]);
                continue;
            }
            std::array<double, 3> v = {0.0, 0.0, 0.0};
            for (size_t k = 3; k < words.size() && k < 6; k++) v[k - 3] = std::atof(words[k].c_str());
            p->keys[std::atof(words[2].c_str())] = v;
        } else if (op == "changed" && words.size() == 2) {
            PropSet in;
            in.at(kOfxPropType, Prop::String).s = {kOfxTypeParameter};
            in.at(kOfxPropName, Prop::String).s = {words[1]};
            in.at(kOfxPropChangeReason, Prop::String).s = {kOfxChangeUserEdited};
            in.at(kOfxPropTime, Prop::Double).d = {0.0};
            in.at(kOfxImageEffectPropRenderScale, Prop::Double).d = {1.0, 1.0};
            plugin.call(kOfxActionInstanceChanged, &inst, &in);
        } else if (op == "scale" && words.size() == 2) {
            scale = std::atof(words[1].c_str());
        } else if (op == "expect-message" && words.size() >= 2) {
            const std::string want = restAfter(1);
            if (lastMessage().find(want) == std::string::npos) bad("the last message does not hold \"" + want + "\": " + lastMessage());
            else std::printf("ok   message holds \"%s\"\n", want.c_str());
        } else if (op == "print" && words.size() == 2) {
            Param *p = paramOf(inst, words[1].c_str());
            if (!p) std::printf("     %s: no such parameter\n", words[1].c_str());
            else if (p->type == kOfxParamTypeString) std::printf("     %s = %s\n", words[1].c_str(), p->s.c_str());
            else if (isIntLike(p->type)) std::printf("     %s = %d\n", words[1].c_str(), p->i);
            else std::printf("     %s = %g %g %g\n", words[1].c_str(), p->d, p->d2, p->d3);
        } else if (op == "expect-no-message") {
            if (!lastMessage().empty()) bad("a message was posted: " + lastMessage());
            else std::printf("ok   no message\n");
        } else if ((op == "render" && (words.size() == 4 || (words.size() == 5 && words[4] == "rgba"))) || (op == "fail" && words.size() == 3)) {
            const double time = std::atof(words[2].c_str());
            PropSet in;
            std::fill(out.pixels.begin(), out.pixels.end(), -1.0f);
            gOutX1 = out.x1;
            gOutY1 = out.y1;
            gOutW = out.width;
            gOutH = out.height;
            in.at(kOfxPropTime, Prop::Double).d = {time};
            in.at(kOfxImageEffectPropFieldToRender, Prop::String).s = {kOfxImageFieldNone};
            if (windowSet) in.at(kOfxImageEffectPropRenderWindow, Prop::Int).i = {windowRect[0], windowRect[1], windowRect[2], windowRect[3]};
            else in.at(kOfxImageEffectPropRenderWindow, Prop::Int).i = {out.x1, out.y1, out.x1 + out.width, out.y1 + out.height};
            in.at(kOfxImageEffectPropRenderScale, Prop::Double).d = {scale, scale};
            in.at(kOfxImageEffectPropSequentialRenderStatus, Prop::Int).i = {0};
            in.at(kOfxImageEffectPropInteractiveRenderStatus, Prop::Int).i = {0};
            in.at(kOfxImageEffectPropRenderQualityDraft, Prop::Int).i = {0};
            setLastMessage("");
            gPointScale = scalesPoints ? scale : 1.0;
            const auto t0 = std::chrono::steady_clock::now();
            gRenderThread = std::this_thread::get_id();
            gInRender = true;
            const OfxStatus st = plugin.call(kOfxImageEffectActionRender, &inst, &in);
            gInRender = false;
            // A plugin that posts from a thread of its own (on Autograph) has its messages in a moment.
            if (scalesPoints) std::this_thread::sleep_for(std::chrono::milliseconds(300));
            const double ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
            gPointScale = 1.0;
            if (out.flip && out.flipped.size() == out.pixels.size()) {
                const size_t rowFloats = (size_t)out.width * out.channels;
                for (int y = 0; y < out.height; y++) std::memcpy(&out.pixels[(size_t)y * rowFloats], &out.flipped[(size_t)(out.height - 1 - y) * rowFloats], rowFloats * sizeof(float));
            }
            if (windowSet && st == kOfxStatOK) {
                // Every output pixel outside the render window keeps the -1 it was filled with.
                size_t touched = 0;
                for (int y = 0; y < out.height; y++)
                    for (int x = 0; x < out.width; x++) {
                        const int cx = out.x1 + x, cy = out.y1 + y;
                        const bool inside = cx >= windowRect[0] && cx < windowRect[2] && cy >= windowRect[1] && cy < windowRect[3];
                        if (!inside && out.pixels[((size_t)y * out.width + x) * 4] != -1.0f) touched++;
                    }
                if (touched) bad(std::to_string(touched) + " pixels outside the render window were written");
                else std::printf("ok   nothing outside the render window was written\n");
            }
            if (op == "fail") {
                const bool ok = st != kOfxStatOK && !lastMessage().empty();
                std::printf("%s %s: status %d, %.0f ms, message: %s\n", ok ? "FAILED AS EXPECTED" : "FAIL", words[1].c_str(), (int)st, ms, lastMessage().c_str());
                if (!ok) failures++;
                continue;
            }
            if (st != kOfxStatOK) {
                std::printf("FAIL %s: status %d, %.0f ms, message: %s\n", words[1].c_str(), (int)st, ms, lastMessage().c_str());
                failures++;
                continue;
            }
            std::printf("RENDER %s time %g scale %g: %d by %d, %.0f ms, sum %.9g, message: %s\n", words[1].c_str(), time, scale, out.width, out.height, ms, outputSum(out), lastMessage().c_str());
            if (words[3] != "-") {
#ifdef _WIN32
                std::ofstream f(widen(words[3]), std::ios::binary);
#else
                std::ofstream f(words[3], std::ios::binary);
#endif
                const uint32_t dims[2] = {(uint32_t)out.width, (uint32_t)out.height};
                f.write(reinterpret_cast<const char *>(dims), sizeof(dims));
                // RGB, or RGBA with the rgba word.
                const int nc = words.size() == 5 ? 4 : 3;
                std::vector<float> rgb((size_t)out.width * out.height * nc);
                for (int y = 0; y < out.height; y++)
                    for (int x = 0; x < out.width; x++)
                        for (int ch = 0; ch < nc; ch++) rgb[((size_t)y * out.width + x) * nc + ch] = out.pixels[((size_t)(out.height - 1 - y) * out.width + x) * 4 + ch];
                f.write(reinterpret_cast<const char *>(rgb.data()), (std::streamsize)(rgb.size() * sizeof(float)));
                if (!f) bad("cannot write " + words[3]);
            }
        } else if (op == "camera" && words.size() == 2 && (words[1] == "none" || words[1] == "default")) {
            gCameraMode = words[1];
            gCameraNumbers.clear();
            gCameraTexts.clear();
        } else if ((op == "camera" && words.size() >= 3) || (op == "camera-key" && words.size() >= 4)) {
            if (!kCameraProps.count(words[1])) {
                bad("no camera value " + words[1]);
                continue;
            }
            gCameraMode = "set";
            if (words[1] == "fit" || words[1] == "type" || words[1] == "name") {
                gCameraTexts[words[1]] = restAfter(2);
            } else {
                std::vector<double> v;
                for (size_t k = op == "camera" ? 2 : 3; k < words.size(); k++) v.push_back(std::atof(words[k].c_str()));
                CameraValue &c = gCameraNumbers[words[1]];
                if (op == "camera") c.v = v, c.keys.clear();
                else c.keys[std::atof(words[2].c_str())] = v;
            }
        } else if (op == "overlay" && words.size() == 2) {
            // The overlay's draw action at a time, as Autograph sends it while the effect is selected: its texts and primitives are recorded.
            const Prop *entry = desc.props.find(kOfxImageEffectPluginPropOverlayInteractV2);
            if (!entry || entry->p.empty() || !entry->p[0]) {
                bad("the plugin has no overlay");
                continue;
            }
            auto overlayEntry = reinterpret_cast<OfxPluginEntryPoint *>(entry->p[0]);
            static PropSet interact;
            static bool created = false;
            if (!created) {
                overlayEntry(kOfxActionDescribe, &interact, nullptr, nullptr);
                overlayEntry(kOfxActionCreateInstance, &interact, nullptr, nullptr);
                created = true;
            }
            PropSet in;
            in.at(kOfxPropEffectInstance, Prop::Pointer).p = {&inst};
            in.at(kOfxPropTime, Prop::Double).d = {std::atof(words[1].c_str())};
            in.at("OfxInteractPropPixelScale", Prop::Double).d = {1.0, 1.0};
            in.at("OfxInteractPropDrawContext", Prop::Pointer).p = {&gDrawTexts};
            gDrawTexts.clear();
            gDrawPrimitives = 0;
            const OfxStatus st = overlayEntry(kOfxInteractActionDraw, &interact, handleOf(&in), nullptr);
            std::printf("OVERLAY time %s: status %d, %d primitives, texts:", words[1].c_str(), (int)st, gDrawPrimitives);
            for (const std::string &t : gDrawTexts) std::printf(" [%s]", t.c_str());
            std::printf("\n");
            // Autograph 2027.1 leaves out a text's last character when that glyph was never drawn before ("f/4" drew "f/"), so every text must end in a space; and none may be longer than the 77 characters it was seen to draw whole (72 kept).
            for (const std::string &t : gDrawTexts) {
                if (t.empty() || t.back() != ' ') bad("an overlay text does not end in a space, so Autograph may leave out its last character: [" + t + "]");
                if (t.size() > 72) bad("an overlay text is longer than 72 characters: [" + t + "]");
            }
        } else if (op == "expect-overlay" && words.size() >= 2) {
            const std::string want = restAfter(1);
            bool found = false;
            for (const std::string &t : gDrawTexts) found = found || t.find(want) != std::string::npos;
            if (!found) bad("the overlay drew no text holding \"" + want + "\"");
            else std::printf("ok   overlay shows \"%s\"\n", want.c_str());
        } else if (op == "drop-echoes") {
            // Autograph sometimes never reports a write of the plugin's own (it puts the value back instead): the queued reports are dropped.
            gEchoPending.clear();
            echoDue.clear();
        } else if (op == "expect-param-lacks" && words.size() >= 3) {
            Param *p = paramOf(inst, words[1].c_str());
            const std::string want = restAfter(2);
            if (!p || p->s.find(want) != std::string::npos) bad(words[1] + " holds \"" + want + "\": " + (p ? p->s : std::string("(no such parameter)")));
            else std::printf("ok   %s does not hold %s\n", words[1].c_str(), want.c_str());
        } else if (op == "print-options" && words.size() == 2) {
            Param *p = paramOf(inst, words[1].c_str());
            const Prop *o = p ? p->props.find(kOfxParamPropChoiceOption) : nullptr;
            if (!o) bad(words[1] + " has no options");
            for (size_t k = 0; o && k < o->s.size(); k++) std::printf("option %d\t%s\n", (int)k, o->s[k].c_str());
        } else if (op == "expect-param-has" && words.size() >= 3) {
            Param *p = paramOf(inst, words[1].c_str());
            const std::string want = restAfter(2);
            if (!p || p->s.find(want) == std::string::npos) bad(words[1] + " does not hold \"" + want + "\": " + (p ? p->s : std::string("(no such parameter)")));
            else std::printf("ok   %s holds %s\n", words[1].c_str(), want.c_str());
        } else if (op == "burst") {
            for (const std::string &name : inst.params.order) {
                const std::string &type = inst.params.params[name]->type;
                if (type == kOfxParamTypePushButton || type == kOfxParamTypeGroup || type == kOfxParamTypePage) continue;
                notify(name);
            }
        } else if (op == "flip" && words.size() == 2) {
            const char *clip = words[1] == "source" ? kOfxImageEffectSimpleSourceClipName : words[1] == "output" ? kOfxImageEffectOutputClipName : "Depth";
            if (inst.clips.count(clip)) inst.clips[clip]->flip = true;
        } else if (op == "window" && (words.size() == 5 || (words.size() == 2 && words[1] == "off"))) {
            windowSet = words.size() == 5;
            for (int k = 0; windowSet && k < 4; k++) windowRect[k] = std::atoi(words[(size_t)k + 1].c_str());
        } else if (op == "expect-param" && words.size() >= 2) {
            Param *p = paramOf(inst, words[1].c_str());
            const std::string want = restAfter(2);
            bool ok = p != nullptr;
            std::string got;
            if (p && p->type == kOfxParamTypeString) {
                got = p->s;
                ok = got == want;
            } else if (p && isIntLike(p->type)) {
                got = std::to_string(p->i);
                ok = p->i == std::atoi(want.c_str());
            } else if (p) {
                got = std::to_string(p->d);
                ok = std::fabs(p->d - std::atof(want.c_str())) <= 1e-6 * std::max(1.0, std::fabs(p->d));
            }
            if (!ok) bad(words[1] + " holds \"" + got + "\", not \"" + want + "\"");
            else std::printf("ok   %s = %s\n", words[1].c_str(), want.c_str());
        } else {
            bad("cannot read the directive: " + line);
        }
        deliverEchoes();
        std::fflush(stdout);
    }
    expect(liveImages(inst) == 0, "every fetched image is released");
    plugin.call(kOfxActionDestroyInstance, &inst);
    gInstance = nullptr;
    plugin.call(kOfxActionUnload, nullptr);
    closeModule(module);
    expect(gNullWrites == 0, "no property or parameter is written through a null handle (" + std::to_string(gNullWrites) + ")");
    expect(gBadFormats == 0, "every message is posted as its own format, with no conversion (" + std::to_string(gBadFormats) + ")");
    if (autographNotes) expect(gRenderThreadMessages == 0, "no message suite call is made on a render's own thread (" + std::to_string(gRenderThreadMessages) + ")");
    failures += gFailures;
    std::printf("%s job, %d failures\n", failures ? "FAIL" : "PASS", failures);
    return failures ? 1 : 0;
}

int run(const std::vector<std::string> &argv) {
    if (argv.size() > 1 && argv[1] == "--job") return job(argv);
    std::fprintf(stderr, "usage: lensed_autograph_testhost --job <bundle dir> <job file> [--weak] [--blank] [--host <name>] [--binary <file>]\n");
    return 2;
}

#ifdef _WIN32
int wmain(int argc, wchar_t **argv) {
    std::vector<std::string> args;
    for (int i = 0; i < argc; i++) {
        char buf[4096];
        WideCharToMultiByte(CP_UTF8, 0, argv[i], -1, buf, sizeof(buf), nullptr, nullptr);
        args.emplace_back(buf);
    }
    return run(args);
}
#else
int main(int argc, char **argv) {
    return run(std::vector<std::string>(argv, argv + argc));
}
#endif
