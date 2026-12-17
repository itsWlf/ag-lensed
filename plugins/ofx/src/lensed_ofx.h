// Shared declarations of the lensed OpenFX plugin: parameter names, the rig field tables, the per instance state, and the functions its translation units call in each other.
// lensed_ofx.cpp holds the load, describe, instance, and entry actions; lensed_ofx_params.cpp the parameters and their sync with the rig; lensed_ofx_render.cpp the render action; lensed_ofx_overlay.cpp the viewer overlay.

#ifndef LENSED_OFX_H
#define LENSED_OFX_H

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
#include <memory>
#include <mutex>
#include <sstream>
#include <string>
#include <vector>

#ifdef _WIN32
#define NOMINMAX
#include <windows.h>
#include <GL/gl.h>
#elif defined(__APPLE__)
#include <dlfcn.h>
#include <OpenGL/gl.h>
#else
#include <dlfcn.h>
#include <GL/gl.h>
#endif

#include "ofxCore.h"
#include "ofxImageEffect.h"
#include "ofxInteract.h"
#include "ofxMessage.h"
#include "ofxParam.h"
#include "ofxProperty.h"

#include "lensed.h"

namespace lensed_ofx {

const char *const kPluginId = "org.lensed.lens";

// Parameter names.
const char *const kParamRig = "rigFile";
// The hidden lens reference of the rig file (docs/PACKS.md, References): a path under the lens library, or a pack or user reference; a render reads the file it resolves to when Rig file is not on this machine.
const char *const kParamLensRef = "lensRef";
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
const char *const kParamMemoryShare = "memoryShare";
const double kMemoryShareDefault = 0.7;
const double kMemoryShareMin = 0.2;
const double kMemoryShareMax = 0.9;
const char *const kMemoryShareTip = "Sets the share of GPU memory the Lensed engines may use; a higher value keeps more cached between edits and leaves less for the host.";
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

// The depth layer clips of the depth of field stage (docs/schema/depthoffield.md), nearest first: each layer's RGBA clip and the clip whose first channel holds its depth.
const int kDepthLayerCount = 3;
const char *const kDepthColorClips[kDepthLayerCount] = {"FG", "MG", "BG"};
const char *const kDepthClips[kDepthLayerCount] = {"FGDepth", "MGDepth", "BGDepth"};
const char *const kDepthClipLabels[kDepthLayerCount] = {"FG depth", "MG depth", "BG depth"};
const char *const kSectionDepth = "section_depth";
const char *const kParamDepthUnit = "depthUnit";
const char *const kParamDepthInverse = "depthInverse";
// Choices of the depth unit parameter and their millimeters per unit (inputs.depth.depthUnit of docs/SCENE.md).
const int kDepthUnitCount = 5;
const char *const kDepthUnitLabels[kDepthUnitCount] = {"mm", "cm", "m", "in", "ft"};
const double kDepthUnitMm[kDepthUnitCount] = {1.0, 10.0, 1000.0, 25.4, 304.8};

// The focus parameters: where the focus comes from, a focus distance and a depth that animate, and the point whose depth sets the focus.
const char *const kSectionFocus = "section_focus";
const char *const kParamFocusFrom = "focusFrom";
const char *const kParamFocusDistance = "focusDistance";
const char *const kParamFocusDepth = "focusDepth";
const char *const kParamFocusPoint = "focusPoint";
// The default of Focus point: the center of the frame, as fractions of it.
const double kFocusPointDefault[2] = {0.5, 0.5};
const int kFocusFromCount = 4;
const char *const kFocusFromLabels[kFocusFromCount] = {"Rig", "Distance", "Depth", "Point"};
enum FocusFrom { kFocusRig = 0, kFocusDistance = 1, kFocusDepth = 2, kFocusPoint = 3 };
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

// The registry layers of the engine, how the composite takes each, and the view rows, read once at load (lensed_ofx.cpp).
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
void postError(OfxImageEffectHandle effect, const std::string &text);
void clearError(OfxImageEffectHandle effect);
void postWarning(OfxImageEffectHandle effect, const std::string &text);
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

InstancePtr instanceOf(OfxImageEffectHandle effect);
OfxParamHandle param(OfxImageEffectHandle effect, const char *name);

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

// Parameters (lensed_ofx_params.cpp).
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

// Render (lensed_ofx_render.cpp).
void debugLog(const char *format, ...);
OfxStatus framesNeeded(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs);
OfxStatus render(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs);

// The overlay's entry (lensed_ofx_overlay.cpp), named in describe.
OfxStatus overlayMain(const char *action, const void *handle, OfxPropertySetHandle inArgs, OfxPropertySetHandle outArgs);

}  // namespace lensed_ofx

#endif
