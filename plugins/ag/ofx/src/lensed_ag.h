// Shared declarations of the Lensed effect for Maxon Autograph: parameter names, the rig field tables, the per instance state, and the functions its translation units call in each other.
// A copy of plugins/ofx/src/lensed_ofx.h that diverges for Autograph; every change is marked "Autograph:" so fixes of the original can be ported by hand.
// lensed_ag.cpp holds the load, describe, instance, and entry actions; lensed_ag_params.cpp the parameters and their sync with the rig; lensed_ag_render.cpp the render action; lensed_ag_depth.cpp the reading of the Depth input;
// lensed_ag_camera.cpp the reading of the composition camera; lensed_ag_overlay.cpp the overlay.
// Autograph: the legacy OpenGL overlay of the original (lensed_ofx_overlay.cpp) is replaced by one in the draw suite's style, since Autograph never creates a legacy one.

#ifndef LENSED_AG_H
#define LENSED_AG_H

#include <cmath>
#include <cstdarg>
#include <cstdio>
#include <algorithm>
#include <cctype>
#include <climits>
#include <cstdlib>
#include <cstring>
#include <chrono>
#include <cstdlib>
#include <fstream>
#include <atomic>
#include <map>
#include <memory>
#include <mutex>
#include <sstream>
#include <string>
#include <vector>

#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
#else
#include <dlfcn.h>
#endif

#include "ofxCore.h"
#include "ofxImageEffect.h"
#include "ofxInteract.h"
#include "ofxMessage.h"
#include "ofxParam.h"
#include "ofxProperty.h"

#include "lensed.h"

namespace lensed_ofx {

// Autograph: an identifier of its own, so the effect installs beside the stock org.lensed.lens.
const char *const kPluginId = "org.lensed.autograph";

// Parameter names.
const char *const kParamRig = "rigFile";
// The hidden lens reference of the rig file (docs/PACKS.md, References): a path under the lens library, or a pack or user reference; a render reads the file it resolves to when Rig file is not on this machine.
const char *const kParamLensRef = "lensRef";
// Autograph: the bundle's Resources folder, hidden, read only, and never saved, so the Lensed panel finds the lens library of the installed effect without a path of its own.
const char *const kParamResourcesDir = "resourcesDir";
// Autograph: the unique name of the layer the Lensed panel hid when it wired that layer to the Depth input, so the panel shows it again on a disconnect and never a layer the user hid; hidden, saved, takes no part in a render.
const char *const kParamDepthLayerHidden = "depthLayerHidden";
// A parameter of earlier versions that a saved project may hold, kept hidden so the project loads without an unknown parameter; it takes no part in a render.
const char *const kParamRetiredGatherSamples = "rig_depthOfField_gatherSamples";
// The Rig file parameter's default under the lens library: the lens of a saved project that holds no Rig file value, and of a new instance when the library lacks the first look's lens (kFirstLookLens).
const char *const kDefaultRig = "dgauss.50mm.json";
const char *const kParamColorspace = "colorspace";
const char *const kParamThreshold = "threshold";
const char *const kParamTrack = "track";
const char *const kParamExposure = "exposure";
const char *const kParamGhostScale = "ghostScale";
// The share of GPU memory the engines may use (lensed_engine_set_memory_share), its default and range, and its tooltip; the Nuke panel and the After Effects plugin use the same.
// Autograph: in Autograph the effect's instances render on a pool of one GPU engine (lensed_ag_render.cpp, createEngine), which takes the whole share; the stock pool of two splits it between its engines.
// There the default is high enough that an integrated GPU, whose engine budget is otherwise a quarter of its memory, fits a 1080p depth of field frame; any other host keeps the stock default (memoryShareDefault).
const char *const kParamMemoryShare = "memoryShare";
const double kMemoryShareDefault = 0.7;
const double kMemoryShareAutograph = 0.9;
const double kMemoryShareMin = 0.2;
const double kMemoryShareMax = 0.9;
const char *const kMemoryShareTip = "Sets the share of GPU memory the Lensed engine may use; a higher value keeps more cached between edits and leaves less for Autograph.";
const char *const kParamOutput = "output";
const char *const kParamLayers = "layersGroup";
const char *const kParamSources = "sources";
const char *const kParamSceneLights = "sceneLights";
const char *const kParamSceneLightSelection = "sceneLightSelection";
const char *const kParamFlareTint = "flareTint";
const char *const kParamFlareTintColor = "flareTintColor";
const char *const kParamCameraAperture = "cameraAperture";
const char *const kParamCameraFocal = "cameraFocal";
const char *const kParamPlateSqueeze = "plateSqueeze";

// Autograph: one depth layer instead of the original's three pairs of FG, MG, and BG clips.
// The Source clip is the layer's colour and the optional Depth clip carries its depth in the first channel (red); Autograph shows each optional clip as an image input of the effect.
const char *const kDepthClip = "Depth";
const char *const kSectionDepth = "section_depth";
// Autograph: the depth of field section of the rig fields (kRigSections), defined as a group of its own near the top of the panel.
const char *const kSectionDepthOfField = "section_flare_depth_of_field";
const char *const kParamDepthUnit = "depthUnit";
// Choices of the depth unit parameter and their millimeters per unit (inputs.depth.depthUnit of docs/SCENE.md).
// Autograph: the last choice is Autograph's 3D unit, half the composition's width, whose millimeters Scene scale sets.
const int kDepthUnitCount = 6;
const char *const kDepthUnitLabels[kDepthUnitCount] = {"mm", "cm", "m", "in", "ft", "Autograph 3D units"};
const double kDepthUnitMm[kDepthUnitCount] = {1.0, 10.0, 1000.0, 25.4, 304.8, 0.0};
const int kDepthUnit3D = 5;
// Autograph: the meters one Autograph 3D unit stands for.
const char *const kParamDepthSceneScale = "depthSceneScale";
// Autograph: how a depth value encodes the distance, replacing the original's Inverse depth switch: the distance, its inverse (unit / value), or a value from 0 to 1 between Near and Far, either way round.
const char *const kParamDepthEncoding = "depthEncoding";
const int kDepthEncodingCount = 4;
const char *const kDepthEncodingLabels[kDepthEncodingCount] = {"Distance", "Inverse (1 / distance)", "Normalized, 0 near", "Normalized, 1 near"};
enum DepthEncoding { kDepthDistance = 0, kDepthInverse = 1, kDepthNormalizedNear0 = 2, kDepthNormalizedNear1 = 3 };
const char *const kParamDepthNear = "depthNear";
const char *const kParamDepthFar = "depthFar";
// Autograph: whether a depth value is the distance along the view axis (a planar Z pass, Autograph's CameraDepth) or from the camera center (a radial pass, Autograph's Depth), and the camera's field of view that turns the second into the first.
const char *const kParamDepthKind = "depthKind";
const char *const kDepthKindLabels[] = {"Along the view axis", "From the camera"};
const char *const kParamDepthFov = "depthFov";
// Autograph: how the Depth image is laid over Source: by position in the composition, or stretched over Source's bounds.
const char *const kParamDepthFit = "depthFit";
const char *const kDepthFitLabels[] = {"By position", "Stretch to Source"};
// A depth at or past this many millimeters is infinity (the engine's infinity is any depth that is not finite or not above 0).
const double kDepthInfinityMm = 1e9;
// The largest thin lens blur radius a depth may give, as a share of the frame's longer side; nearer depths are drawn at the depth that gives it, with a warning (clampNearDepth).
const double kMaxBlurShare = 0.25;
// Autograph: the resolution the depth of field is computed at (render.plateEffectsOutput), full or half of the rendered frame.
const char *const kParamBlurResolution = "blurResolution";
const char *const kBlurResolutionLabels[] = {"Full", "Half"};

// The focus parameters: where the focus comes from, a focus distance and a depth that animate, and the point whose depth sets the focus.
const char *const kSectionFocus = "section_focus";
const char *const kParamFocusFrom = "focusFrom";
const char *const kParamFocusDistance = "focusDistance";
const char *const kParamFocusDepth = "focusDepth";
const char *const kParamFocusPoint = "focusPoint";
// The default of Focus point: the center of the frame, as fractions of it.
const double kFocusPointDefault[2] = {0.5, 0.5};
// Autograph: two more sources after the original's four, so a saved choice keeps its meaning: a raw value of the Depth input (Focus depth value) and the composition camera's focus distance.
const int kFocusFromCount = 6;
const char *const kFocusFromLabels[kFocusFromCount] = {"Rig", "Distance", "Depth", "Point", "Depth value", "Camera"};
enum FocusFrom { kFocusRig = 0, kFocusDistance = 1, kFocusDepth = 2, kFocusPoint = 3, kFocusDepthValue = 4, kFocusCamera = 5 };
// Autograph: a value in the Depth input's own unit and encoding, read as the Depth group reads the input, whose depth Focus from Depth value focuses on.
const char *const kParamFocusDepthValue = "focusDepthValue";
// Autograph: following the composition camera (lensed_ag_camera.cpp): off, or its f-number and field of view, each switchable; its focus distance is Focus from Camera.
const char *const kSectionCamera = "section_camera";
const char *const kParamCamera = "camera";
const char *const kCameraLabels[] = {"Off", "Follow composition camera"};
const char *const kParamCameraFollowFNumber = "cameraFollowFNumber";
const char *const kParamCameraFollowFov = "cameraFollowFov";
// Autograph: the output's alpha: Source's, or Source's alpha imaged through the lens in a second pass, so the matte is defocused as the colour is.
const char *const kParamAlpha = "alpha";
const char *const kAlphaLabels[] = {"Source", "Through the lens"};
// The largest focus distance the focus controls hold, which stands for infinity (FOCUS_INFINITY_MM of plugins/nuke/lensed_nuke_focus.py).
const double kFocusInfinityMm = 1e9;
// The hidden per frame rig fields a host panel drives while its knob animates: the f-number and the zoom position read at each frame and patched over the rig; 0 and -1 keep the rig's.
const char *const kParamFrameFNumber = "frameFNumber";
const char *const kParamFrameZoom = "frameZoom";
// Half the side of the square of plate pixels whose median depth Focus point reads (DEPTH_SAMPLE_RADIUS, docs/schema/depthoffield.md, Focus picker).
const int kDepthSampleRadius = 1;

// Choices of the plate squeeze parameter: from the source clip's pixel aspect, a spherical or desqueezed plate, or a squeezed anamorphic plate (sources.plateSqueeze).
const char *const kPlateSqueezeLabels[] = {"Auto", "Spherical or desqueezed", "Squeezed anamorphic"};
const char *const kParamSceneUnit = "sceneUnit";
const char *const kParamCameraFit = "cameraFit";
const char *const kCameraFitLabels[] = {"Fit to camera", "Physical"};
const char *const kCameraFitValues[] = {"camera", "physical"};
const char *const kParamFlicker = "flickerGroup";

// The flicker and tracking parameters, kFlickerParams and kTrackParams, are in lensed_fields.inc (generated by tools/nuke_panel_data.mjs).
const char *const kParamTrackGroup = "trackGroup";
const char *const kParamShowTracks = "showTracks";
const char *const kParamRetrack = "retrack";
const char *const kParamTrackEpoch = "trackEpoch";
const char *const kParamTrackFile = "trackFile";
const char *const kParamSourceGain = "sourceGain";
const char *const kParamRigOverrides = "rigOverrides";
// The read only squeeze of the Lens group: the rig file's nominal squeeze (lensed_lens_squeeze).
const char *const kParamLensSqueeze = "lensSqueeze";
const char *const kParamPlateSources = "plateSources";
const char *const kParamLight = "light";
const char *const kParamLightPosition = "lightPosition";
const char *const kParamLightBrightness = "lightBrightness";
const char *const kParamLightSize = "lightSize";
const char *const kParamMoreLights = "moreLightsGroup";
const char *const kParamViewRows = "viewRows";
// The hidden marker of the one time conversion of the layer rows: 0 before it, kRowsVersion after (convertRows).
const char *const kParamRowsVersion = "rowsVersion";
const int kRowsVersion = 1;
// The hidden marker of the placement of the positions whose default is a fraction of the frame: 0 before it, 1 after (placeFractionDefaults).
const char *const kParamFractionsPlaced = "fractionsPlaced";
// The view rows the engine lets switch a rig section off but not on (VIEW_ROWS of lensed-session): a saved project with Switch sections on renders them as Enable and the rig's own.
const char *const kOnlyOffRows[] = {"contamination", "edgeScatter", "noise", "grain", "sensorResponse"};

// Light slots: the first keeps the unnumbered names, slot i (from 0) adds the number i + 1 to them.
const int kMaxLights = 16;

std::string lightParam(const char *base, int slot);

// Choices of the sources parameter: emitters from the plate, from the lights of a 3D scene (sceneLights), from the manual source (the first light slot), or from the plate and the 3D scene together.
const char *const kSourcesLabels[] = {"Plate", "3D", "Manual", "Plate + 3D"};
const int kSourcesCount = 4;
enum Sources { kSourcesPlate = 0, kSources3D = 1, kSourcesManual = 2, kSourcesPlate3D = 3 };

// The number of plate sources at which a render posts the many sources warning (docs/PLUGINS.md, Render).
const size_t kManySources = 64;

// Whether a Sources choice extracts the plate's sources, and whether it maps the lights of a 3D scene.
bool readsPlate(int sources);
bool readsScene(int sources);

// Choices of the colorspace parameter: the three linear spaces in the order of the LENSED_COLORSPACE_ values, then two display encodings of Rec. 709 (docs/INPUTS.md, Input color spaces).
const char *const kColorspaceLabels[] = {"Linear Rec. 709", "ACEScg", "ACES2065-1", "sRGB", "Rec. 709 (BT.1886)"};
const int kColorspaceCount = 5;
enum Transfer { kTransferLinear = 0, kTransferSrgb = 1, kTransferBt1886 = 2 };

Transfer transferOf(int colorspace);
float decodeTransfer(float x, Transfer t);
float encodeTransfer(float v, Transfer t);

extern OfxHost *gHost;
extern const OfxPropertySuiteV1 *gProp;
extern const OfxImageEffectSuiteV1 *gEffect;
extern const OfxParameterSuiteV1 *gParam;
extern const OfxMessageSuiteV1 *gMessage;
extern const OfxMessageSuiteV2 *gMessage2;
extern const OfxInteractSuiteV1 *gInteract;

// Autograph: whether the host hands an XY parameter over already multiplied by the render scale while it renders, which Autograph 2027 does at any viewer zoom below 100 %; read from the host's name at load.
extern bool gPointsScaled;
// Autograph: whether the host is Autograph (its name, read at load); the changes Autograph needs and other hosts do not are made only there.
extern bool gIsAutograph;
// The default of GPU memory share on this host.
inline double memoryShareDefault() {
    return gIsAutograph ? kMemoryShareAutograph : kMemoryShareDefault;
}

// Autograph: the property and parameter suite calls of the effect, checked: a null handle is never written through or read, and a call the host refuses is logged (debugLog) and its status returned.
// The getters leave the value as it was when they fail, so a caller's default stands.
OfxStatus propSetInt(OfxPropertySetHandle props, const char *name, int index, int value);
OfxStatus propSetDouble(OfxPropertySetHandle props, const char *name, int index, double value);
OfxStatus propSetString(OfxPropertySetHandle props, const char *name, int index, const char *value);
OfxStatus propSetPointer(OfxPropertySetHandle props, const char *name, int index, void *value);
OfxStatus paramGet(OfxParamHandle h, int *v);
OfxStatus paramGet(OfxParamHandle h, double *v);
OfxStatus paramGet(OfxParamHandle h, char **v);
OfxStatus paramGet(OfxParamHandle h, double *x, double *y);
OfxStatus paramGet(OfxParamHandle h, double *x, double *y, double *z);
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, int *v);
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, double *v);
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, char **v);
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, double *x, double *y);
OfxStatus paramGetAt(OfxParamHandle h, OfxTime time, double *x, double *y, double *z);
OfxStatus paramSet(OfxParamHandle h, int v);
OfxStatus paramSet(OfxParamHandle h, double v);
OfxStatus paramSet(OfxParamHandle h, const char *v);
OfxStatus paramSet(OfxParamHandle h, double x, double y);
OfxStatus paramSet(OfxParamHandle h, double x, double y, double z);

// The registry layers of the engine, how the composite takes each, and the view rows, read once at load (lensed_ag.cpp).
extern std::vector<std::string> gLayers;
extern std::vector<std::string> gLayerMix;
extern std::vector<std::string> gViewRows;

// The bundle's Contents/Resources folder, UTF-8.
extern std::string gResources;

#ifdef _WIN32
std::wstring widen(const std::string &s);
std::string narrow(const std::wstring &w);
#endif
bool readFile(const std::string &path, std::string &out);
// Autograph: a message as a format string that prints it as it is, every % doubled; Autograph garbles a message's variable arguments, so the effect posts its text as the format with none.
std::string formatOf(const std::string &text);
void postError(OfxImageEffectHandle effect, const std::string &text);
void clearError(OfxImageEffectHandle effect);
void postWarning(OfxImageEffectHandle effect, const std::string &text);
// Autograph: asks the message worker to draw the instance's overlay again (lensed_ag.cpp); nothing without an overlay or off Autograph.
void redrawOverlay(OfxImageEffectHandle effect);
// Autograph: stops the message worker (lensed_ag.cpp), at unload.
void stopMessages();
std::string wordsOf(const std::string &name);
std::string labelOf(const std::string &name);

// The per instance state: one engine behind a mutex, created at the first render, and the rig text it was last given.
struct Instance {
    std::mutex lock;
    LensedEngine *engine = nullptr;
    std::string rigPath;
    std::string rigText;
    std::string patch;
    // The lens fit the engine's rig last took (camera.fit), or -1 before the first.
    int lensFit = -1;
    std::string viewRows;
    // The rig overrides last handed to the engine (Rig overrides).
    std::string overrides;
    // Above 0 while the plugin sets its own parameters (Syncing), so the instance changed actions those sets raise do nothing.
    int syncing = 0;
    // The plate and output buffers of a render in progress; a render frees them once the engine holds its own copies.
    std::vector<float> plate;
    std::vector<float> pixels;
    // The plate of an earlier frame read to rebuild the tracker's history (render).
    std::vector<float> earlier;
    // The depth layers of the last render (premultiplied RGBA and depth in mm, layers one after another), and whether the engine holds a depth plate.
    std::vector<float> depthRgba;
    std::vector<float> depthMm;
    bool depthSet = false;
    // The size, layer count, and colorspace of the depth plate the engine holds, so a render whose layers are the same does not set it again.
    int depthWidth = 0, depthHeight = 0, depthLayers = 0, depthColorspace = -1;
    // The depth layers a render reads, compared with the held ones before they replace them.
    std::vector<float> depthRgbaNew;
    std::vector<float> depthMmNew;
    // Autograph: each parameter's value as the plugin last knew it, by name (paramText): every value at create instance and sync private data (holdAll), then the value of each parameter Autograph reports and of each one the plugin writes (HoldScope).
    // Autograph reports every parameter as a user's edit when it shows the panel, and the plugin's own writes come back later as user's edits too; an instance changed action for a parameter that still holds its value is neither, and does nothing.
    std::map<std::string, std::string> held;
    // Autograph: the held value a reported change replaced (instanceChanged), so a handler can tell what the parameter held before.
    std::string heldBefore;
    // Autograph: whether a frame was rendered (the Lens rule of parameterChanged), whether the next render forgets the tracked frames (Retrack), and whether the host still has the instance (the message worker).
    std::atomic<bool> rendered{false};
    std::atomic<bool> retrack{false};
    std::atomic<bool> alive{true};
    // Autograph: held by the message worker around each host call for the instance, and by destroy instance and the overlay's destroy before the effect's or the overlay's handle dies (lensed_ag.cpp, messageLoop).
    std::timed_mutex hostLock;
    // Autograph: the message the instance holds (its type, E or W, then its text), empty after clearError, so the same is not posted at every render.
    std::mutex postedLock;
    std::string posted;
    // Autograph: the settings that set the depth of field's memory (share, blur resolution, quality, sensor response) and the frame's pixels at which a full resolution depth of field did not fit in GPU memory, so later renders of them at least as large start at half resolution (render); empty when none failed, and cleared by purge caches.
    std::string halfBlurKey;
    long long halfBlurPixels = 0;
    // Autograph: the alpha of the last passes that imaged Source's alpha through the lens (Alpha), rows top first, and a hash of everything they read, so a render whose passes would read the same takes it as it is.
    std::vector<float> lensAlpha;
    unsigned long long lensAlphaKey = 0;
    // Autograph: whether the engine holds the alpha pass's plates instead of the colour's, so the next render sets the colour's again.
    bool engineHoldsAlpha = false;
    // Autograph: what each rendered frame focused on and with, for the overlay's readout (lensed_ag_overlay.cpp), by frame; readoutLock guards it, since the overlay draws on the main thread while a render may run.
    struct Readout {
        // The depth in focus from the plate camera center in mm, or NaN when the focus is a lens focus distance (Rig, Distance); the lens's focus distance in mm, NaN for the rig's own.
        double depthMm = NAN, focusMm = NAN;
        int from = 0;
        // The Depth unit's millimeters per unit and its label, for the readout in the chosen unit.
        double unitMm = 1000.0;
        std::string unit;
        // The f-number the lens rendered at (0 for the rig's own) and the camera's f-stop it follows (0 for none).
        double fNumber = 0.0, cameraFStop = 0.0;
        // Source's bounds in canonical coordinates, where the overlay writes.
        double x1 = 0.0, y1 = 0.0, x2 = 0.0, y2 = 0.0;
        // Why the focus or f-number fell back to the typed values, or what they could not follow, one per line; empty when nothing did.
        std::string note;
        // The focus settings the frame rendered with (focusSettingsKey), so the overlay does not show a readout that settings changed since.
        std::string key;
    };
    std::mutex readoutLock;
    std::map<long long, Readout> readouts;
    // Autograph: the interact of the instance's overlay while the host has one, for its redraw after a render (redrawOverlay).
    std::atomic<void *> overlay{nullptr};
    // The tracked sources of the last tracked render in canonical coordinates, for the overlay, and the time they are for; tracksLock guards them, since the overlay draws while a render may run.
    std::mutex tracksLock;
    struct Mark {
        double x, y, radius, vx, vy, fade, carriedFrames;
        bool carried, onImage, inFrame;
    };
    std::vector<Mark> tracks;
    double tracksTime = -1e300;
    ~Instance() {
        if (engine) lensed_engine_destroy(engine);
    }
};

// The host's instance data pointer holds a shared pointer, so a render that is running keeps its Instance alive when the host destroys the effect meanwhile.
using InstancePtr = std::shared_ptr<Instance>;

// Autograph: while one is open on a render's thread, the messages the render posts find their instance without a host call.
struct RenderMessages {
    explicit RenderMessages(const InstancePtr &inst);
    ~RenderMessages();
};

InstancePtr instanceOf(OfxImageEffectHandle effect);
OfxParamHandle param(OfxImageEffectHandle effect, const char *name);

// Autograph: the parameters describe defined, by name and type, in order (defineParam).
struct ParamInfo {
    std::string name, type;
};
extern std::vector<ParamInfo> gParamInfo;
// A parameter's value as text, the same for the same value; empty for a button, a group, or a page, and for a parameter the host does not have.
std::string paramText(OfxImageEffectHandle effect, const char *name);
// Records every parameter's value as the plugin knows it now (Instance::held), at create instance and sync private data.
void holdAll(OfxImageEffectHandle effect, Instance &inst);
// While one is open on a thread, every parameter the plugin writes through paramSet there holds the value it wrote, and nothing else is read again (instanceChanged).
struct HoldScope {
    HoldScope(OfxImageEffectHandle effect, Instance &inst);
    ~HoldScope();
    OfxImageEffectHandle effect;
    Instance *inst;
};

// The rig fields of the Nuke node's tabs, their limits, and the presets (generated by tools/nuke_panel_data.mjs).
#include "lensed_fields.inc"

// Group parameters of the tabs and of the sections that are not rig field sections.
const char *const kTabLensed = "tab_lensed";
const char *const kTabSources = "tab_sources";
const char *const kTabLens = "tab_lens";
const char *const kTabFlare = "tab_flare";
const char *const kTabContamination = "tab_contamination";
const char *const kTabSensor = "tab_sensor";
const char *const kSectionLens = "section_lens";
const char *const kSectionLook = "section_look";
const char *const kSectionSources = "section_sources";
const char *const kSectionInput = "section_input";
const char *const kSection3dScene = "section_3d_scene";
const char *const kParamLens = "lens";
const char *const kParamResetToLens = "resetToLens";
const char *const kParamBarrelPreset = "barrelPreset";
const char *const kParamContaminationPreset = "contaminationPreset";
// The last option of the Lens choice: the rig file is not one of the library's.
const char *const kCustomRigLabel = "Custom rig file...";

// A lens of the Lens choice: its path under the bundle's lens library (empty for a pack or user lens), its menu label, its reference, and its file.
// The library's rigs come from lensed_lens_library, then the lenses of the installed packs and the user lens folder from lensed_lens_menu.
struct LensEntry {
    std::string rel, label, ref, path;
};

// The text a lensed_ call writes into a buffer: asked for its length first, then written; false when the call fails.
template <typename Call>
bool ffiText(Call call, std::string &out) {
    size_t n = 0;
    if (call(nullptr, 0, &n) != LENSED_OK) return false;
    std::vector<char> buf(n + 1, '\0');
    if (call(buf.data(), buf.size(), &n) != LENSED_OK) return false;
    out.assign(buf.data(), n);
    return true;
}

// Parameters (lensed_ag_params.cpp).
// The file a lens reference names (lensed_lens_resolve), true when it resolves; otherwise `error` holds the message of docs/PACKS.md.
bool resolveLensRef(const std::string &ref, std::string &path, std::string &error);
// Lists the rig paths a sync asks for, at load.
void buildQuery();
OfxStatus describeInContext(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs);
OfxStatus clipPreferences(OfxPropertySetHandle outArgs);
void syncRig(OfxImageEffectHandle effect, Instance &inst);
// Whether each row of kRowSwitches is on in the rig file under the overrides, then whether the rig names an edge finish (lensed_rig_rows_on); false when the rig does not read.
bool rowsOn(const std::string &rigText, const std::string &overrides, std::vector<bool> &out);
// The index of a row in kRowSwitches, or -1.
int rowIndex(const std::string &key);
// Each view row's Enable as the one time conversion sets it, from the Enable values of gViewRows, Switch sections, and the rows the rig has on.
std::vector<int> convertedRows(const std::vector<int> &enable, bool switchSections, const std::vector<bool> &on);
// Converts the layer rows of an instance once (the hidden Rows version marker): the rule for a saved project, then the first look for a new one; `keep` names a parameter the conversion leaves as it is.
void convertRows(OfxImageEffectHandle effect, Instance &inst, const char *keep = nullptr);
// Sets the manual source and Focus point from their default fractions to canonical pixels of the frame until the hidden Fractions placed marker is set.
void placeFractionDefaults(OfxImageEffectHandle effect, Instance &inst);
OfxStatus instanceChanged(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs);

// Render (lensed_ag_render.cpp).
void debugLog(const char *format, ...);
// Autograph: with LENSED_AG_TRACE set, a step and its thread go to the log (traceStep); traceOn says whether it is set.
bool traceOn();
void traceStep(const char *what);
OfxStatus framesNeeded(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs);
OfxStatus render(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs);


// Autograph: the reading of the Depth input (lensed_ag_depth.cpp).
// A float image as an OpenFX host lays it out: rows from bounds.y1 up, rowBytes apart, `channels` floats per pixel.
struct PixelView {
    const void *data = nullptr;
    OfxRectI bounds = {0, 0, 0, 0};
    int rowBytes = 0;
    int channels = 0;
    const float *row(int y) const {
        return reinterpret_cast<const float *>(static_cast<const char *>(data) + (ptrdiff_t)(y - bounds.y1) * rowBytes);
    }
};
// How the values of the Depth input's first channel become depths in mm along the optical axis.
struct DepthReading {
    // Millimeters per unit of the value (Depth unit, and Scene scale for Autograph's 3D unit), and the Depth unit's index.
    double unitMm = 1000.0;
    int unit = 2;
    int encoding = kDepthDistance;
    // Near and Far of a normalized value, in the unit.
    double nearUnits = 1.0, farUnits = 100.0;
    // A distance from the camera center, turned into the distance along the axis with the focal length in pixels of the Depth image's width.
    bool radial = false;
    double focalPx = 0.0;
    // The point in canonical pixels the camera's axis passes through, which a radial distance is measured off; NAN for the center of the Depth image.
    double centerX = NAN, centerY = NAN;
    // Laid over Source by position (canonical coordinates) or stretched over Source's bounds.
    bool stretch = false;
};
// What a read of the Depth input found: the pixels of Source it does not cover (read from its nearest edge pixel), those at infinity, and the nearest and farthest finite depths in mm.
struct DepthStats {
    size_t total = 0, outside = 0, infinite = 0;
    double nearestMm = INFINITY, farthestMm = 0.0;
};
// The depth in mm along the axis of one value of the Depth input, before any radial correction: infinity for a value that is not finite, or gives no positive distance below kDepthInfinityMm.
double depthMmOf(double value, const DepthReading &reading);
// The depth in mm of each pixel of a picture of bounds `picture`, rows top first as the engine takes them, sampled from the Depth image at the pixel's center (nearest pixel, so no depth between a foreground and a background is made up at an edge).
void readDepth(const PixelView &depth, const OfxRectI &picture, const DepthReading &reading, std::vector<float> &mm, DepthStats &stats);
// Sets every finite depth nearer than `minMm` to it; returns how many it set.
size_t clampNearDepth(std::vector<float> &mm, double minMm);
// The horizontal focal length in pixels of an image `widthPx` wide that spans a field of view of `fovDeg` degrees, or 0 for a field of view outside (0, 180).
double focalPxOfFov(double fovDeg, double widthPx);
// Autograph: the Depth group's settings at a time: unit, scene scale, encoding, near and far, distance kind, and fit (the radial focal length and center are the render's to set).
DepthReading depthReadingAt(OfxImageEffectHandle effect, OfxTime time);

// Autograph: the composition camera (lensed_ag_camera.cpp).
// What Autograph's metadata suite gives of the active camera and the composition at a time; absent values are 0.
struct CompCamera {
    bool read = false;
    bool isDefault = false;
    bool perspective = true;
    // The f-stop and the focus distance in composition pixels: Autograph writes each only when it is above 0.
    double fStop = 0.0, focusPx = 0.0;
    double focalMm = 0.0, filmBack[2] = {0.0, 0.0};
    // The horizontal and vertical field of view in degrees across the composition, after the film fit.
    double fov[2] = {0.0, 0.0};
    // Composition pixels per 3D unit (half the composition's width) and the composition's size.
    double unitScale = 0.0, compSize[2] = {0.0, 0.0};
    std::string name, filmFit;
    // The horizontal aperture in mm the camera's field spans across the composition at its focal length, whatever its film fit: 2 f tan(horizontal field / 2); 0 when unknown.
    double apertureMm() const;
};
// Autograph: the parameters a frame's focus and f-number depend on at a time, as text (the overlay's readout): the focus and depth parameters, and the rig file and overrides.
// The composition camera is left out: Autograph gives no active camera outside a render, where the overlay would read it.
std::string focusSettingsKey(OfxImageEffectHandle effect, OfxTime time);
// Fetches the metadata suite and the property suite extras Autograph offers, at load; on another host it fetches nothing.
void loadCameraSuites();
// Reads the composition camera at a time through Source's clip; false with `why` when the host gives none.
bool readCompCamera(OfxImageEffectHandle effect, OfxTime time, CompCamera &camera, std::string &why);

// Autograph: the overlay in the draw suite's style (lensed_ag_overlay.cpp): the focus readout of the frame and the tracked sources.
OfxStatus overlayMain(const char *action, const void *handle, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs);
// Fetches the draw suite, at load.
void loadDrawSuite();

}  // namespace lensed_ofx

#endif
