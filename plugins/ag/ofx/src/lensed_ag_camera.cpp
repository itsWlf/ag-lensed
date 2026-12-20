// The composition camera of the Lensed effect for Autograph: its f-stop, focus distance, focal length, film back, and field of view at a frame, read through Autograph's metadata suite.
// It has no counterpart in plugins/ofx. Autograph 2027.1 documents none of it; the layout below was found by reading its AppLib.dll and confirmed by a probe effect, so it is used on Autograph alone.
//   - The effect says it uses the composition camera (OfxImageEffectPropUsesCompCamera, describe), and Autograph then adds a hidden input of its own named __ofxCompCamera: the effect must never define a parameter of that name, which stops the composition rendering.
//   - fetchSuite("OfxImageEffectMetadataSuite", 1) has two functions; the second, getClipMetadataAtTime(NULL, clip, time, 0, NULL, NULL, 0, &root), returns a property tree for the current action.
//   - fetchSuite("OfxPropertySuite", 2) is the property suite's 18 functions and Autograph's extras; entry 24 is getSet(props, name, &child), which walks the tree.
//   - The tree is Global/Composition (size, native unit scale) and Global/ActiveCamera (OfxCameraFStop, OfxCameraFocusDistance in composition pixels, focal length and film back in mm, field of view in degrees, film fit); without a camera layer the active camera is a default one with no f-stop or focus distance.

#include "lensed_ag.h"

namespace lensed_ofx {

namespace {

typedef OfxStatus (*MetadataAtTime)(OfxPropertySetHandle, OfxImageClipHandle, OfxTime, int, const char *const *const *, const int *, int, OfxPropertySetHandle *);
typedef OfxStatus (*PropGetSet)(OfxPropertySetHandle, const char *, OfxPropertySetHandle *);

MetadataAtTime gMetadataAtTime = nullptr;
PropGetSet gPropGetSet = nullptr;
// Why the camera is not read on this host, or in this session once a tree did not read as expected; empty while it is.
std::string gCameraOff = "the host gives no composition camera";
std::mutex gCameraOffLock;
std::atomic<bool> gCameraBroken{false};

// Whether a property of the camera tree reads as a property of `count` values (a check that getSet gave a property set).
bool hasValues(OfxPropertySetHandle props, const char *name, int count) {
    int n = 0;
    return gProp->propGetDimension(props, name, &n) == kOfxStatOK && n == count;
}

// The property suite's entries are those of OfxPropertySuiteV1, then Autograph's extras (32 entries in Autograph 2027.1); getSet is entry 24.
const int kPropGetSetEntry = 24;

double number(OfxPropertySetHandle props, const char *name, int index, double fallback) {
    double v = fallback;
    if (gProp->propGetDouble(props, name, index, &v) != kOfxStatOK || !std::isfinite(v)) return fallback;
    return v;
}

std::string text(OfxPropertySetHandle props, const char *name) {
    char *s = nullptr;
    if (gProp->propGetString(props, name, 0, &s) != kOfxStatOK || !s) return std::string();
    return s;
}

}  // namespace

double CompCamera::apertureMm() const {
    if (!(focalMm > 0.0) || !(fov[0] > 0.0 && fov[0] < 180.0)) return 0.0;
    return 2.0 * focalMm * std::tan(0.5 * fov[0] * 3.14159265358979323846 / 180.0);
}

void loadCameraSuites() {
    gMetadataAtTime = nullptr;
    gPropGetSet = nullptr;
    gCameraBroken = false;
    gCameraOff = "the host gives no composition camera";
    if (!gIsAutograph) return;
    // The suites' layout is known for Autograph 2027 alone: another version reads no camera, and says so, until it is checked.
    int version[2] = {0, 0};
    if (gProp->propGetIntN(gHost->host, kOfxPropVersion, 2, version) != kOfxStatOK || version[0] != 2027) {
        gCameraOff = "the composition camera is read on Autograph 2027 only (this is version " + std::to_string(version[0]) + "." + std::to_string(version[1]) + ")";
        debugLog("load: %s", gCameraOff.c_str());
        return;
    }
    const void *metadata = gHost->fetchSuite(gHost->host, "OfxImageEffectMetadataSuite", 1);
    const void *props = gHost->fetchSuite(gHost->host, kOfxPropertySuite, 2);
    if (!metadata || !props) {
        debugLog("load: no metadata suite (%p) or property suite 2 (%p), so no composition camera", metadata, props);
        return;
    }
    void *const *m = static_cast<void *const *>(metadata);
    void *const *p = static_cast<void *const *>(props);
    // The extras follow the 18 functions of the version 1 suite; a table whose first entries are not functions is not the one this was written for.
    bool laidOut = true;
    for (int i = 0; i < 18 && laidOut; i++) laidOut = p[i] != nullptr;
    if (!laidOut || !m[1] || !p[kPropGetSetEntry]) {
        debugLog("load: the metadata suite or property suite 2 is not laid out as in Autograph 2027.1, so no composition camera");
        return;
    }
    gMetadataAtTime = reinterpret_cast<MetadataAtTime>(m[1]);
    gPropGetSet = reinterpret_cast<PropGetSet>(p[kPropGetSetEntry]);
    gCameraOff.clear();
    debugLog("load: composition camera through the metadata suite");
}

bool readCompCamera(OfxImageEffectHandle effect, OfxTime time, CompCamera &camera, std::string &why) {
    camera = CompCamera();
    if (!gMetadataAtTime || !gPropGetSet || gCameraBroken) {
        std::lock_guard<std::mutex> guard(gCameraOffLock);
        why = gCameraOff.empty() ? "the host gives no composition camera" : gCameraOff;
        return false;
    }
    OfxImageClipHandle clip = nullptr;
    if (gEffect->clipGetHandle(effect, kOfxImageEffectSimpleSourceClipName, &clip, nullptr) != kOfxStatOK || !clip) {
        why = "the Source input has no handle";
        return false;
    }
    OfxPropertySetHandle root = nullptr, global = nullptr, active = nullptr, comp = nullptr;
    traceStep("before camera metadata");
    const OfxStatus st = gMetadataAtTime(nullptr, clip, time, 0, nullptr, nullptr, 0, &root);
    traceStep("after camera metadata");
    if (st != kOfxStatOK || !root) {
        why = "Autograph gave no composition metadata (status " + std::to_string((int)st) + ")";
        return false;
    }
    if (gPropGetSet(root, "Global", &global) != kOfxStatOK || !global || gPropGetSet(global, "ActiveCamera", &active) != kOfxStatOK || !active) {
        why = "the composition has no active camera";
        return false;
    }
    if (gPropGetSet(global, "Composition", &comp) != kOfxStatOK) comp = nullptr;
    // The sets getSet gave must read as property sets holding the camera's values; otherwise the layout is not the one known, and the camera is not read again in this session.
    if (!hasValues(active, "OfxCameraFocalLength", 1) || (comp && !hasValues(comp, "OfxCompSize", 2))) {
        gCameraBroken = true;
        std::lock_guard<std::mutex> guard(gCameraOffLock);
        gCameraOff = "the composition metadata does not read as in Autograph 2027.1, so the camera is not read";
        why = gCameraOff;
        debugLog("camera: %s", why.c_str());
        return false;
    }
    int isDefault = 0;
    if (gProp->propGetInt(active, "OfxCameraIsDefault", 0, &isDefault) != kOfxStatOK) isDefault = 0;
    camera.isDefault = isDefault != 0;
    camera.perspective = text(active, "OfxCameraType") != "OfxCameraTypeOrthographic";
    camera.fStop = number(active, "OfxCameraFStop", 0, 0.0);
    camera.focusPx = number(active, "OfxCameraFocusDistance", 0, 0.0);
    camera.focalMm = number(active, "OfxCameraFocalLength", 0, 0.0);
    camera.filmBack[0] = number(active, "OfxCameraFilmBack", 0, 0.0);
    camera.filmBack[1] = number(active, "OfxCameraFilmBack", 1, 0.0);
    camera.fov[0] = number(active, "OfxCameraFieldOfView", 0, 0.0);
    camera.fov[1] = number(active, "OfxCameraFieldOfView", 1, 0.0);
    camera.name = text(active, "OfxCameraName");
    camera.filmFit = text(active, "OfxCameraFilmFit");
    if (comp) {
        camera.unitScale = number(comp, "OfxCompNativeUnitScale", 0, 0.0);
        camera.compSize[0] = number(comp, "OfxCompSize", 0, 0.0);
        camera.compSize[1] = number(comp, "OfxCompSize", 1, 0.0);
    }
    // A composition that does not give its unit scale has Autograph's: half its width.
    if (!(camera.unitScale > 0.0) && camera.compSize[0] > 0.0) camera.unitScale = 0.5 * camera.compSize[0];
    camera.read = true;
    return true;
}

}  // namespace lensed_ofx
