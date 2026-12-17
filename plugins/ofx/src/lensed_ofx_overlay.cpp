// Viewer overlay of the lensed OpenFX plugin: draws the tracked sources of the last tracked render.

#include "lensed_ofx.h"

namespace lensed_ofx {

// ---- Overlay ----

// The OpenGL functions the overlay draws with.
// On Linux they are looked up at run time in the OpenGL library the host has loaded, so the plugin links no OpenGL library and loads on a machine without one.
struct GlFunctions {
    void (*Begin)(GLenum);
    void (*End)();
    void (*Vertex2d)(GLdouble, GLdouble);
    void (*Color4d)(GLdouble, GLdouble, GLdouble, GLdouble);
    void (*LineWidth)(GLfloat);
    void (*Enable)(GLenum);
    void (*BlendFunc)(GLenum, GLenum);
    void (*PushAttrib)(GLbitfield);
    void (*PopAttrib)();
};

#if defined(_WIN32) || defined(__APPLE__)
// The functions of the OpenGL library the plugin links.
const GlFunctions *glFunctions() {
    static const GlFunctions gl = {glBegin, glEnd, glVertex2d, glColor4d, glLineWidth, glEnable, glBlendFunc, glPushAttrib, glPopAttrib};
    return &gl;
}
#else
// The address of an OpenGL function: in the libraries loaded globally, else in libGL.so.1 or libOpenGL.so.0 when the host has loaded one, else in libGL.so.1 loaded here.
void *glSymbol(const char *name) {
    if (void *f = dlsym(RTLD_DEFAULT, name)) return f;
    for (const char *library : {"libGL.so.1", "libOpenGL.so.0"}) {
        if (void *lib = dlopen(library, RTLD_LAZY | RTLD_NOLOAD)) {
            if (void *f = dlsym(lib, name)) return f;
        }
    }
    void *lib = dlopen("libGL.so.1", RTLD_LAZY);
    return lib ? dlsym(lib, name) : nullptr;
}

// The functions found on the first draw that finds all of them, or nullptr while one is missing.
const GlFunctions *glFunctions() {
    static std::mutex lock;
    static GlFunctions gl{};
    static bool found = false;
    std::lock_guard<std::mutex> guard(lock);
    if (found) return &gl;
    GlFunctions f{};
    f.Begin = reinterpret_cast<void (*)(GLenum)>(glSymbol("glBegin"));
    f.End = reinterpret_cast<void (*)()>(glSymbol("glEnd"));
    f.Vertex2d = reinterpret_cast<void (*)(GLdouble, GLdouble)>(glSymbol("glVertex2d"));
    f.Color4d = reinterpret_cast<void (*)(GLdouble, GLdouble, GLdouble, GLdouble)>(glSymbol("glColor4d"));
    f.LineWidth = reinterpret_cast<void (*)(GLfloat)>(glSymbol("glLineWidth"));
    f.Enable = reinterpret_cast<void (*)(GLenum)>(glSymbol("glEnable"));
    f.BlendFunc = reinterpret_cast<void (*)(GLenum, GLenum)>(glSymbol("glBlendFunc"));
    f.PushAttrib = reinterpret_cast<void (*)(GLbitfield)>(glSymbol("glPushAttrib"));
    f.PopAttrib = reinterpret_cast<void (*)()>(glSymbol("glPopAttrib"));
    if (!(f.Begin && f.End && f.Vertex2d && f.Color4d && f.LineWidth && f.Enable && f.BlendFunc && f.PushAttrib && f.PopAttrib)) return nullptr;
    gl = f;
    found = true;
    return &gl;
}
#endif

// Seven segment strokes of the digits 0 to 9 in a box 0.6 wide and 1 high: segments a (top), b, c, d (bottom), e, f, g (middle) as bits 0 to 6.
const unsigned char kDigitSegments[10] = {0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f};

void drawNumber(const GlFunctions &gl, long long value, double x, double y, double height) {
    const std::string text = std::to_string(value);
    const double wd = 0.6 * height, gap = 0.35 * height;
    const double seg[7][4] = {{0, 1, 1, 1}, {1, 1, 1, 0.5}, {1, 0.5, 1, 0}, {0, 0, 1, 0}, {0, 0.5, 0, 0}, {0, 1, 0, 0.5}, {0, 0.5, 1, 0.5}};
    gl.Begin(GL_LINES);
    for (size_t k = 0; k < text.size(); k++) {
        const unsigned char bits = kDigitSegments[text[k] - '0'];
        const double ox = x + k * (wd + gap);
        for (int i = 0; i < 7; i++) {
            if (!(bits & (1 << i))) continue;
            gl.Vertex2d(ox + seg[i][0] * wd, y + seg[i][1] * height);
            gl.Vertex2d(ox + seg[i][2] * wd, y + seg[i][3] * height);
        }
    }
    gl.End();
}

// Draws the tracked sources of the last tracked render at this time, as the app's sources pane does (host/web/panes/sourcesPane.js): amber on the plate, blue past its edge, violet carried, a carried one with its motion over 8 frames and the frames it has been carried; a fading one is drawn dimmer.
OfxStatus overlayDraw(OfxPropertySetHandle inArgs) {
    void *handle = nullptr;
    gProp->propGetPointer(inArgs, kOfxPropEffectInstance, 0, &handle);
    OfxImageEffectHandle effect = (OfxImageEffectHandle)handle;
    if (!effect) return kOfxStatReplyDefault;
    InstancePtr inst = instanceOf(effect);
    if (!inst) return kOfxStatReplyDefault;
    double time = 0.0;
    gProp->propGetDouble(inArgs, kOfxPropTime, 0, &time);
    double scale[2] = {1.0, 1.0};
    gProp->propGetDoubleN(inArgs, kOfxInteractPropPixelScale, 2, scale);
    int show = 1, track = 0, sources = kSourcesPlate;
    gParam->paramGetValueAtTime(param(effect, kParamShowTracks), time, &show);
    gParam->paramGetValueAtTime(param(effect, kParamTrack), time, &track);
    gParam->paramGetValueAtTime(param(effect, kParamSources), time, &sources);
    if (!show || !track || !readsPlate(sources)) return kOfxStatReplyDefault;
    std::vector<Instance::Mark> marks;
    {
        std::lock_guard<std::mutex> guard(inst->tracksLock);
        debugLog("overlay draw time %.3f: tracked sources of time %.3f, %zu marks", time, inst->tracksTime, inst->tracks.size());
        if (std::fabs(inst->tracksTime - time) > 0.25) return kOfxStatReplyDefault;
        marks = inst->tracks;
    }
    const GlFunctions *found = glFunctions();
    if (!found) {
        debugLog("overlay draw: no OpenGL functions in this process");
        return kOfxStatReplyDefault;
    }
    const GlFunctions &gl = *found;
    gl.PushAttrib(GL_ENABLE_BIT | GL_LINE_BIT | GL_CURRENT_BIT | GL_COLOR_BUFFER_BIT);
    gl.Enable(GL_BLEND);
    gl.BlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
    gl.Enable(GL_LINE_SMOOTH);
    const double px = scale[0], py = scale[1];
    for (const Instance::Mark &m : marks) {
        if (!m.onImage) continue;
        const double alpha = 0.35 + 0.65 * m.fade;
        if (m.carried) gl.Color4d(0xc0 / 255.0, 0x8c / 255.0, 0xf0 / 255.0, alpha);
        else if (!m.inFrame) gl.Color4d(0x5f / 255.0, 0xb4 / 255.0, 0xd9 / 255.0, alpha);
        else gl.Color4d(0xe0 / 255.0, 0xa1 / 255.0, 0x3a / 255.0, alpha);
        const double r = std::max(m.radius, 6.0 * px);
        gl.LineWidth(m.carried ? 2.0f : 1.5f);
        gl.Begin(GL_LINE_LOOP);
        for (int k = 0; k < 48; k++) {
            const double a = 2.0 * 3.14159265358979323846 * k / 48.0;
            gl.Vertex2d(m.x + r * std::cos(a), m.y + r * std::sin(a));
        }
        gl.End();
        if (m.carried) {
            gl.Begin(GL_LINES);
            gl.Vertex2d(m.x, m.y);
            gl.Vertex2d(m.x + 8.0 * m.vx, m.y + 8.0 * m.vy);
            gl.End();
            gl.LineWidth(1.5f);
            drawNumber(gl, (long long)std::llround(m.carriedFrames), m.x + r + 4.0 * px, m.y + r + 2.0 * py, 11.0 * py);
        }
    }
    gl.PopAttrib();
    return kOfxStatOK;
}

OfxStatus overlayMain(const char *action, const void *handle, OfxPropertySetHandle inArgs, OfxPropertySetHandle) {
    (void)handle;
    try {
        if (std::strcmp(action, kOfxInteractActionDraw) == 0) return overlayDraw(inArgs);
    } catch (...) {
        return kOfxStatFailed;
    }
    return kOfxStatReplyDefault;
}

}  // namespace lensed_ofx
