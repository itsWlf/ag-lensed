// Viewer overlay of the Lensed effect for Autograph: the focus the frame rendered with, and the tracked sources of the last tracked render.
// A copy of the drawing of plugins/ofx/src/lensed_ofx_overlay.cpp in the draw suite's style (OpenFX 1.5, kOfxImageEffectPluginPropOverlayInteractV2).
// Autograph: Autograph 2027.1 leaves out the last character of a drawn text when that glyph was never drawn before ("f/4" drew "f/"), so every text ends in a space, which the readout draws earlier anyway.
// Autograph: Autograph never creates the original's legacy OpenGL overlay, and draws a draw suite overlay while the effect is selected; the overlay reads nothing a render holds a lock on, and never reads OfxInteractPropViewport, which kills Autograph 2027.1.

#include "lensed_ag.h"
#include "ofxPixels.h"

// The draw suite of OpenFX 1.5, which the vendored headers of plugins/ofx (OpenFX 1.4) lack, as the standard's ofxDrawSuite.h declares it.
#ifndef kOfxDrawSuite
#define kOfxDrawSuite "OfxDrawSuite"
#define kOfxInteractPropDrawContext "OfxInteractPropDrawContext"
typedef struct OfxDrawContext *OfxDrawContextHandle;
typedef enum OfxStandardColour {
    kOfxStandardColourOverlayBackground,
    kOfxStandardColourOverlayActive,
    kOfxStandardColourOverlaySelected,
    kOfxStandardColourOverlayDeselected,
    kOfxStandardColourOverlayMarqueeFG,
    kOfxStandardColourOverlayMarqueeBG,
    kOfxStandardColourOverlayText
} OfxStandardColour;
typedef enum OfxDrawLineStipplePattern {
    kOfxDrawLineStipplePatternSolid,
    kOfxDrawLineStipplePatternDot,
    kOfxDrawLineStipplePatternDash,
    kOfxDrawLineStipplePatternAltDash,
    kOfxDrawLineStipplePatternDotDash
} OfxDrawLineStipplePattern;
typedef enum OfxDrawPrimitive {
    kOfxDrawPrimitiveLines,
    kOfxDrawPrimitiveLineStrip,
    kOfxDrawPrimitiveLineLoop,
    kOfxDrawPrimitiveRectangle,
    kOfxDrawPrimitivePolygon,
    kOfxDrawPrimitiveEllipse
} OfxDrawPrimitive;
typedef enum OfxDrawTextAlignment {
    kOfxDrawTextAlignmentLeft = 0x0001,
    kOfxDrawTextAlignmentRight = 0x0002,
    kOfxDrawTextAlignmentTop = 0x0004,
    kOfxDrawTextAlignmentBottom = 0x008,
    kOfxDrawTextAlignmentBaseline = 0x010,
    kOfxDrawTextAlignmentCenterH = (kOfxDrawTextAlignmentLeft | kOfxDrawTextAlignmentRight),
    kOfxDrawTextAlignmentCenterV = (kOfxDrawTextAlignmentTop | kOfxDrawTextAlignmentBaseline)
} OfxDrawTextAlignment;
typedef struct OfxDrawSuiteV1 {
    OfxStatus (*getColour)(OfxDrawContextHandle context, OfxStandardColour std_colour, OfxRGBAColourF *colour);
    OfxStatus (*setColour)(OfxDrawContextHandle context, const OfxRGBAColourF *colour);
    OfxStatus (*setLineWidth)(OfxDrawContextHandle context, float width);
    OfxStatus (*setLineStipple)(OfxDrawContextHandle context, OfxDrawLineStipplePattern pattern);
    OfxStatus (*draw)(OfxDrawContextHandle context, OfxDrawPrimitive primitive, const OfxPointD *points, int point_count);
    OfxStatus (*drawText)(OfxDrawContextHandle context, const char *text, const OfxPointD *pos, int alignment);
} OfxDrawSuiteV1;
#endif

namespace lensed_ofx {

namespace {

const OfxDrawSuiteV1 *gDraw = nullptr;

void colour(OfxDrawContextHandle dc, double r, double g, double b, double a) {
    const OfxRGBAColourF c = {(float)r, (float)g, (float)b, (float)a};
    gDraw->setColour(dc, &c);
}

// A number with up to `digits` significant digits, as the readout shows it.
std::string shortNumber(double v, int digits = 4) {
    char buf[48];
    std::snprintf(buf, sizeof buf, "%.*g", digits, v);
    return buf;
}

// The longest line the readout writes; a longer note is wrapped at its spaces.
const size_t kReadoutLine = 60;

// The words of a text in lines of at most kReadoutLine characters.
void wrapInto(const std::string &text, std::vector<std::string> &lines) {
    std::string line, word;
    std::istringstream in(text);
    while (in >> word) {
        if (!line.empty() && line.size() + 1 + word.size() > kReadoutLine) {
            lines.push_back(line);
            line.clear();
        }
        line += (line.empty() ? "" : " ") + word;
    }
    if (!line.empty()) lines.push_back(line);
}

// The readout's lines: the focus in mm and in the Depth unit (the depth in focus, or the lens's focus distance for Rig and Distance) and where it comes from; the f-number the lens rendered at, with the camera's f-stop it follows; then why anything fell back, if it did.
std::vector<std::string> readoutLines(const Instance::Readout &r) {
    const bool depth = std::isfinite(r.depthMm);
    const double mm = depth ? r.depthMm : r.focusMm;
    std::string out = depth ? "Lensed: focus " : "Lensed: lens focus ";
    if (std::isfinite(mm)) {
        char buf[64];
        std::snprintf(buf, sizeof buf, "%.0f mm", mm);
        out += buf;
        if (r.unitMm > 0.0 && !r.unit.empty() && r.unit != "mm") out += " = " + shortNumber(mm / r.unitMm) + " " + r.unit;
    } else {
        out += "the rig's";
    }
    out += std::string(" (") + kFocusFromLabels[std::min(kFocusFromCount - 1, std::max(0, r.from))] + ")";
    std::vector<std::string> lines = {out};
    if (r.fNumber > 0.0) lines.push_back("f/" + shortNumber(r.fNumber, 3) + (r.cameraFStop > 0.0 ? " for the camera's f/" + shortNumber(r.cameraFStop, 3) : std::string()));
    // Each note (one per line of Readout::note) starts a line of its own.
    std::istringstream notes(r.note);
    for (std::string note; std::getline(notes, note);) wrapInto(note, lines);
    return lines;
}

// Draws the readout of the frame at this time, at the top left of Source's bounds, and the tracked sources as plugins/ofx draws them: amber on the plate, blue past its edge, violet carried, a carried one with its motion over 8 frames and the frames it has been carried; a fading one dimmer.
OfxStatus overlayDraw(OfxPropertySetHandle inArgs) {
    if (!gDraw) {
        debugLog("overlay draw: the host has no draw suite");
        return kOfxStatReplyDefault;
    }
    void *handle = nullptr;
    gProp->propGetPointer(inArgs, kOfxPropEffectInstance, 0, &handle);
    OfxImageEffectHandle effect = (OfxImageEffectHandle)handle;
    if (!effect) return kOfxStatReplyDefault;
    void *context = nullptr;
    if (gProp->propGetPointer(inArgs, kOfxInteractPropDrawContext, 0, &context) != kOfxStatOK || !context) {
        debugLog("overlay draw: no draw context");
        return kOfxStatReplyDefault;
    }
    OfxDrawContextHandle dc = static_cast<OfxDrawContextHandle>(context);
    InstancePtr inst = instanceOf(effect);
    if (!inst) return kOfxStatReplyDefault;
    double time = 0.0;
    gProp->propGetDouble(inArgs, kOfxPropTime, 0, &time);
    double scale[2] = {1.0, 1.0};
    gProp->propGetDoubleN(inArgs, kOfxInteractPropPixelScale, 2, scale);
    double px = scale[0] > 0.0 ? scale[0] : 1.0, py = scale[1] > 0.0 ? scale[1] : 1.0;
    // Autograph: Autograph 2027.1 hands over the screen pixels per canonical pixel (0.315 at 31 % zoom), the inverse of OpenFX's canonical size of a screen pixel, so the readout's lines fell on each other.
    if (gIsAutograph) {
        px = 1.0 / px;
        py = 1.0 / py;
    }
    const long long frame = (long long)std::floor(time + 0.5);
    bool haveReadout = false;
    Instance::Readout readout;
    {
        std::lock_guard<std::mutex> guard(inst->readoutLock);
        const auto it = inst->readouts.find(frame);
        if (it != inst->readouts.end()) {
            readout = it->second;
            haveReadout = true;
        }
    }
    bool drew = false;
    if (haveReadout) {
        std::vector<std::string> lines = readoutLines(readout);
        // The composition camera is not compared: Autograph 2027.1 gives no active camera outside a render, so a change of the camera alone shows the last render's readout until the frame renders again.
        const std::string now = focusSettingsKey(effect, time);
        if (readout.key != now) {
            lines = {"Lensed: the focus shows once this frame renders"};
            debugLog("overlay draw time %g: the focus settings changed since the render", time);
        }
        for (size_t k = 0; k < lines.size(); k++) {
            const OfxPointD at = {readout.x1 + 12.0 * px, readout.y2 - (14.0 + 18.0 * (double)k) * py};
            // A dark copy one pixel down and right keeps the text readable over a bright plate.
            colour(dc, 0.0, 0.0, 0.0, 0.8);
            const OfxPointD shadow = {at.x + px, at.y - py};
            gDraw->drawText(dc, (lines[k] + " ").c_str(), &shadow, kOfxDrawTextAlignmentLeft | kOfxDrawTextAlignmentTop);
            colour(dc, 1.0, 0.85, 0.4, 1.0);
            gDraw->drawText(dc, (lines[k] + " ").c_str(), &at, kOfxDrawTextAlignmentLeft | kOfxDrawTextAlignmentTop);
        }
        drew = true;
    }
    int show = 1, track = 0, sources = kSourcesPlate;
    paramGetAt(param(effect, kParamShowTracks), time, &show);
    paramGetAt(param(effect, kParamTrack), time, &track);
    paramGetAt(param(effect, kParamSources), time, &sources);
    std::vector<Instance::Mark> marks;
    if (show && track && readsPlate(sources)) {
        std::lock_guard<std::mutex> guard(inst->tracksLock);
        if (std::fabs(inst->tracksTime - time) <= 0.25) marks = inst->tracks;
    }
    for (const Instance::Mark &m : marks) {
        if (!m.onImage) continue;
        const double alpha = 0.35 + 0.65 * m.fade;
        if (m.carried) colour(dc, 0xc0 / 255.0, 0x8c / 255.0, 0xf0 / 255.0, alpha);
        else if (!m.inFrame) colour(dc, 0x5f / 255.0, 0xb4 / 255.0, 0xd9 / 255.0, alpha);
        else colour(dc, 0xe0 / 255.0, 0xa1 / 255.0, 0x3a / 255.0, alpha);
        const double r = std::max(m.radius, 6.0 * px);
        gDraw->setLineWidth(dc, m.carried ? 2.0f : 1.5f);
        OfxPointD loop[48];
        for (int k = 0; k < 48; k++) {
            const double a = 2.0 * 3.14159265358979323846 * k / 48.0;
            loop[k] = {m.x + r * std::cos(a), m.y + r * std::sin(a)};
        }
        gDraw->draw(dc, kOfxDrawPrimitiveLineLoop, loop, 48);
        if (m.carried) {
            const OfxPointD motion[2] = {{m.x, m.y}, {m.x + 8.0 * m.vx, m.y + 8.0 * m.vy}};
            gDraw->draw(dc, kOfxDrawPrimitiveLines, motion, 2);
            const OfxPointD at = {m.x + r + 4.0 * px, m.y + r + 2.0 * py};
            gDraw->drawText(dc, (std::to_string((long long)std::llround(m.carriedFrames)) + " ").c_str(), &at, kOfxDrawTextAlignmentLeft | kOfxDrawTextAlignmentBottom);
        }
        drew = true;
    }
    debugLog("overlay draw time %g: %s, %zu tracked sources", time, haveReadout ? "readout of the frame" : "no render of the frame yet", marks.size());
    return drew ? kOfxStatOK : kOfxStatReplyDefault;
}

}  // namespace

void loadDrawSuite() {
    gDraw = gIsAutograph ? static_cast<const OfxDrawSuiteV1 *>(gHost->fetchSuite(gHost->host, kOfxDrawSuite, 1)) : nullptr;
}

// Only drawing: pen and key events are left to the host, so Autograph's own handles (Focus point, the manual source) keep working.
// A render the viewer waited for asks for a redraw (redrawOverlay), so the readout of the frame shows once it is rendered; until then a readout of settings since changed is not shown.
OfxStatus overlayMain(const char *action, const void *handle, OfxPropertySetHandle inArgs, OfxPropertySetHandle) {
    if (std::strcmp(action, kOfxInteractActionDraw) != 0) debugLog("overlay %s", action);
    try {
        if (std::strcmp(action, kOfxActionDescribe) == 0) return kOfxStatOK;
        // The instance keeps its overlay's interact, so a render can have it drawn again (redrawOverlay).
        if (std::strcmp(action, kOfxActionCreateInstance) == 0 || std::strcmp(action, kOfxActionDestroyInstance) == 0) {
            OfxPropertySetHandle props = nullptr;
            void *effect = nullptr;
            if (gInteract && handle && gInteract->interactGetPropertySet((OfxInteractHandle)handle, &props) == kOfxStatOK && props && gProp->propGetPointer(props, kOfxPropEffectInstance, 0, &effect) == kOfxStatOK && effect) {
                if (InstancePtr inst = instanceOf((OfxImageEffectHandle)effect)) {
                    void *mine = const_cast<void *>(handle);
                    if (std::strcmp(action, kOfxActionCreateInstance) == 0) {
                        inst->overlay = mine;
                    } else {
                        // A redraw the message worker is making ends before the interact dies (Instance::hostLock).
                        const bool locked = inst->hostLock.try_lock_for(std::chrono::seconds(2));
                        inst->overlay.compare_exchange_strong(mine, nullptr);
                        if (locked) inst->hostLock.unlock();
                    }
                }
            }
            return kOfxStatOK;
        }
        if (std::strcmp(action, kOfxInteractActionDraw) == 0) return overlayDraw(inArgs);
    } catch (...) {
        return kOfxStatFailed;
    }
    return kOfxStatReplyDefault;
}

}  // namespace lensed_ofx
