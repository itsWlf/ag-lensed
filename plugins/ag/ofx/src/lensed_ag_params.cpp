// Parameters of the Lensed effect for Autograph: the rig field parameters, the describe in context action that defines every parameter, and the sync of the parameters with the rig and the rig overrides.
// A copy of plugins/ofx/src/lensed_ofx_params.cpp that diverges for Autograph; every change is marked "Autograph:".

#include "lensed_ag.h"

namespace lensed_ofx {

std::vector<ParamInfo> gParamInfo;
// Autograph: the Lens choice's default, the library's Double Gauss: the value Autograph puts back over the plugin's own write at create instance.
int gLensDefault = -1;

// Autograph: whether a parameter holds a value the plugin neither wrote nor was told of: Autograph changed it and its instance changed action is still to come, which decides, so a sync leaves it.
bool pendingChange(OfxImageEffectHandle effect, const Instance &inst, const char *name) {
    if (!gIsAutograph) return false;
    const auto it = inst.held.find(name);
    return it != inst.held.end() && it->second != paramText(effect, name);
}
// Autograph: the type of each parameter of gParamInfo, by name.
std::map<std::string, std::string> gParamTypes;

// Autograph: a parameter the host refuses is logged and gives no handle, and the property sets of its definition (propSetInt and the rest) then write nothing.
// A parameter the host defines is listed in gParamInfo.
OfxPropertySetHandle defineParam(OfxParamSetHandle set, const char *type, const char *name, const char *label, const char *hint, const char *parent = nullptr) {
    OfxPropertySetHandle p = nullptr;
    const OfxStatus st = gParam->paramDefine(set, type, name, &p);
    if (st != kOfxStatOK || !p) {
        debugLog("describe: the host refused the %s parameter %s: status %d", type, name, (int)st);
        return nullptr;
    }
    gParamInfo.push_back(ParamInfo{name, type});
    gParamTypes[name] = type;
    propSetString(p, kOfxPropLabel, 0, label);
    propSetString(p, kOfxParamPropScriptName, 0, name);
    if (hint) propSetString(p, kOfxParamPropHint, 0, hint);
    if (parent) propSetString(p, kOfxParamPropParent, 0, parent);
    return p;
}

void doubleRange(OfxPropertySetHandle p, double def, double min, double max, double displayMin, double displayMax) {
    propSetDouble(p, kOfxParamPropDefault, 0, def);
    propSetDouble(p, kOfxParamPropMin, 0, min);
    propSetDouble(p, kOfxParamPropMax, 0, max);
    propSetDouble(p, kOfxParamPropDisplayMin, 0, displayMin);
    propSetDouble(p, kOfxParamPropDisplayMax, 0, displayMax);
}

// ---- Rig fields ----

std::vector<LensEntry> gLibrary;



// The rig paths asked of lensed_rig_field_values on a sync: every field's path, then each preset condition's that is not a field's.
std::vector<std::string> gQueryPaths;
std::string gQueryText;
// The index in gQueryPaths of each field of kRigFields.
std::vector<int> gFieldQuery;

// The rig path of the Zoom parameter, a field only a lens with lens.zoom has.
const char *const kZoomPath = "lens.zoom.position";
// The index in gQueryPaths of lens.zoom.gaps, null for a lens without lens.zoom: the rig file's, since no override sets it.
int gZoomGapsQuery = -1;

int queryIndex(const std::string &path) {
    for (size_t i = 0; i < gQueryPaths.size(); i++)
        if (gQueryPaths[i] == path) return (int)i;
    gQueryPaths.push_back(path);
    return (int)gQueryPaths.size() - 1;
}

void buildQuery() {
    gQueryPaths.clear();
    gFieldQuery.clear();
    for (int i = 0; i < kRigFieldCount; i++) gFieldQuery.push_back(queryIndex(kRigFields[i].path));
    for (const RigPresetCondition &c : kBarrelPresetConditions) queryIndex(c.path);
    for (const RigPresetCondition &c : kContaminationPresetConditions) queryIndex(c.path);
    gZoomGapsQuery = queryIndex("lens.zoom.gaps");
    gQueryText.clear();
    for (size_t i = 0; i < gQueryPaths.size(); i++) gQueryText += (i ? "\n" : "") + gQueryPaths[i];
}

std::vector<std::string> splitLines(const std::string &text) {
    std::vector<std::string> out;
    size_t start = 0;
    while (true) {
        size_t nl = text.find('\n', start);
        out.push_back(text.substr(start, nl == std::string::npos ? std::string::npos : nl - start));
        if (nl == std::string::npos) break;
        start = nl + 1;
    }
    return out;
}

// The value each path of gQueryPaths renders with, as JSON text, for a rig file's text and the rig overrides; false when either is not JSON.
bool fieldValues(const std::string &rigText, const std::string &overrides, std::vector<std::string> &out) {
    std::string text;
    if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_rig_field_values(rigText.c_str(), overrides.c_str(), gQueryText.c_str(), dst, cap, len); }, text)) return false;
    out = splitLines(text);
    return out.size() == gQueryPaths.size();
}

std::string lensesDir() {
    return gResources.empty() ? std::string("lenses") : gResources + "/lenses";
}

std::vector<LensEntry> lensLibrary(const std::string &dir) {
    std::vector<LensEntry> out;
    std::string text;
    if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_lens_library(dir.c_str(), dst, cap, len); }, text)) text.clear();
    for (const std::string &line : text.empty() ? std::vector<std::string>() : splitLines(text)) {
        const size_t tab = line.find('\t');
        if (tab != std::string::npos) out.push_back(LensEntry{line.substr(0, tab), line.substr(tab + 1), line.substr(0, tab), dir + "/" + line.substr(0, tab)});
    }
    // The lenses of the installed packs and the user lens folder follow the library's, each line "<reference>\t<label>\t<file>".
    std::string added;
    if (ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_lens_menu(dir.c_str(), dst, cap, len); }, added) && !added.empty()) {
        for (const std::string &line : splitLines(added)) {
            const size_t a = line.find('\t');
            const size_t b = a == std::string::npos ? std::string::npos : line.find('\t', a + 1);
            if (b != std::string::npos) out.push_back(LensEntry{"", line.substr(a + 1, b - a - 1), line.substr(0, a), line.substr(b + 1)});
        }
    }
    return out;
}

bool resolveLensRef(const std::string &ref, std::string &path, std::string &error) {
    const std::string dir = lensesDir();
    if (ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_lens_resolve(dir.c_str(), ref.c_str(), dst, cap, len); }, path)) return true;
    error = lensed_last_error();
    return false;
}

// A JSON number, the whole text.
bool jsonNumber(const std::string &text, double &out) {
    if (text.empty()) return false;
    const char *s = text.c_str();
    char *end = nullptr;
    out = std::strtod(s, &end);
    return end && *end == '\0' && end != s && (std::isdigit((unsigned char)s[0]) || s[0] == '-');
}

// The numbers of a JSON array of numbers.
bool jsonNumbers(const std::string &text, std::vector<double> &out) {
    out.clear();
    if (text.size() < 2 || text.front() != '[' || text.back() != ']') return false;
    std::string body = text.substr(1, text.size() - 2);
    size_t start = 0;
    while (start <= body.size()) {
        size_t comma = body.find(',', start);
        std::string item = body.substr(start, comma == std::string::npos ? std::string::npos : comma - start);
        item.erase(0, item.find_first_not_of(" \t\r\n"));
        item.erase(item.find_last_not_of(" \t\r\n") + 1);
        double v = 0.0;
        if (!jsonNumber(item, v)) return false;
        out.push_back(v);
        if (comma == std::string::npos) break;
        start = comma + 1;
    }
    return true;
}

// Whether two numbers are the same value as a host stores it: within 1e-6 of the larger, so a host that keeps single precision compares equal.
bool sameNumber(double x, double y) {
    return std::fabs(x - y) <= 1e-6 * std::max(1.0, std::max(std::fabs(x), std::fabs(y)));
}

// Whether two JSON values are equal: numbers and arrays of numbers by value, anything else by its text.
bool jsonEqual(const std::string &a, const std::string &b) {
    double x = 0.0, y = 0.0;
    if (jsonNumber(a, x) && jsonNumber(b, y)) return sameNumber(x, y);
    std::vector<double> xs, ys;
    if (jsonNumbers(a, xs) && jsonNumbers(b, ys)) {
        if (xs.size() != ys.size()) return false;
        for (size_t i = 0; i < xs.size(); i++) {
            if (!sameNumber(xs[i], ys[i])) return false;
        }
        return true;
    }
    return a == b;
}

// A double as the shortest JSON number that reads back as the same double.
std::string jsonDouble(double v) {
    if (!std::isfinite(v)) return "0";
    char buf[64];
    for (int digits = 15; digits <= 17; digits++) {
        std::snprintf(buf, sizeof(buf), "%.*g", digits, v);
        if (std::strtod(buf, nullptr) == v) break;
    }
    return buf;
}

// A JSON merge patch that sets one rig path to a JSON value.
std::string patchOf(const std::string &path, const std::string &value) {
    std::string open, close;
    size_t start = 0;
    while (true) {
        size_t dot = path.find('.', start);
        open += "{\"" + path.substr(start, dot == std::string::npos ? std::string::npos : dot - start) + "\":";
        close += "}";
        if (dot == std::string::npos) break;
        start = dot + 1;
    }
    return open + value + close;
}

std::string lowerFirst(const char *s) {
    std::string out = s;
    if (!out.empty() && out[0] >= 'A' && out[0] <= 'Z' && !(out.size() > 1 && out[1] >= 'A' && out[1] <= 'Z')) out[0] = (char)(out[0] - 'A' + 'a');
    return out;
}

// The index of the preset the values match (the first whose conditions all hold), or `count` for custom.
int matchPreset(const RigPreset *presets, int count, const RigPresetCondition *conditions, const std::vector<std::string> &values) {
    for (int i = 0; i < count; i++) {
        bool same = true;
        for (int k = presets[i].first; same && k < presets[i].first + presets[i].count; k++) {
            int q = -1;
            for (size_t j = 0; j < gQueryPaths.size(); j++)
                if (gQueryPaths[j] == conditions[k].path) q = (int)j;
            same = q >= 0 && (size_t)q < values.size() && jsonEqual(values[(size_t)q], conditions[k].value);
        }
        if (same) return i;
    }
    return count;
}

// The option of a choice field that holds a JSON value, or -1.
int choiceIndexOf(const RigField &f, const std::string &value) {
    if (f.choices < 0) return -1;
    const RigFieldChoices &c = kRigFieldChoices[f.choices];
    for (int i = 0; i < c.count; i++)
        if (jsonEqual(c.values[i], value)) return i;
    return -1;
}

// Defines the parameter of a rig field, its default the JSON value `def` in the rig's unit; `parent` names its group, its section's by default.
void defineField(OfxParamSetHandle set, const RigField &f, const std::string &def, const char *parent = nullptr) {
    const char *type = f.kind == 'f' ? kOfxParamTypeDouble : f.kind == 'i' ? kOfxParamTypeInteger : f.kind == 'b' ? kOfxParamTypeBoolean : f.kind == 'c' ? kOfxParamTypeChoice : f.kind == 'r' ? kOfxParamTypeRGB : kOfxParamTypeDouble3D;
    OfxPropertySetHandle p = defineParam(set, type, f.name, f.label, f.hint, parent ? parent : kRigSections[f.section].name);
    if (!p) return;
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    // Autograph: Blur resolution sets render.plateEffectsOutput at each render, so its rig field is hidden.
    if (std::strcmp(f.path, "render.plateEffectsOutput") == 0) propSetInt(p, kOfxParamPropSecret, 0, 1);
    double v = 0.0;
    if (f.kind == 'f') {
        propSetDouble(p, kOfxParamPropDefault, 0, jsonNumber(def, v) ? v * f.factor : 0.0);
        if (f.min[0] != kFieldNoMin) propSetDouble(p, kOfxParamPropMin, 0, f.min[0]);
        if (f.max[0] != kFieldNoMax) propSetDouble(p, kOfxParamPropMax, 0, f.max[0]);
        propSetDouble(p, kOfxParamPropDisplayMin, 0, f.displayMin);
        propSetDouble(p, kOfxParamPropDisplayMax, 0, f.displayMax);
    } else if (f.kind == 'i') {
        auto toInt = [](double x) { return (int)std::max((double)INT_MIN, std::min((double)INT_MAX, std::floor(x + 0.5))); };
        propSetInt(p, kOfxParamPropDefault, 0, jsonNumber(def, v) ? toInt(v) : 0);
        if (f.min[0] != kFieldNoMin) propSetInt(p, kOfxParamPropMin, 0, toInt(f.min[0]));
        if (f.max[0] != kFieldNoMax) propSetInt(p, kOfxParamPropMax, 0, toInt(f.max[0]));
        propSetInt(p, kOfxParamPropDisplayMin, 0, toInt(f.displayMin));
        propSetInt(p, kOfxParamPropDisplayMax, 0, toInt(f.displayMax));
    } else if (f.kind == 'b') {
        propSetInt(p, kOfxParamPropDefault, 0, def == "true" ? 1 : 0);
    } else if (f.kind == 'c') {
        const RigFieldChoices &c = kRigFieldChoices[f.choices];
        for (int i = 0; i < c.count; i++) propSetString(p, kOfxParamPropChoiceOption, i, c.labels[i]);
        propSetInt(p, kOfxParamPropDefault, 0, std::max(0, choiceIndexOf(f, def)));
    } else {
        std::vector<double> xs;
        if (!jsonNumbers(def, xs) || xs.size() != 3) xs.assign(3, 0.0);
        for (int k = 0; k < 3; k++) {
            propSetDouble(p, kOfxParamPropDefault, k, xs[(size_t)k] * f.factor);
            if (f.min[k] != kFieldNoMin) propSetDouble(p, kOfxParamPropMin, k, f.min[k]);
            if (f.max[k] != kFieldNoMax) propSetDouble(p, kOfxParamPropMax, k, f.max[k]);
            propSetDouble(p, kOfxParamPropDisplayMin, k, std::max(f.displayMin, f.min[k]));
            propSetDouble(p, kOfxParamPropDisplayMax, k, f.displayMax);
        }
    }
}

// A path as compared with another: forward slashes, and on Windows lower case.
std::string normalizedPath(std::string p) {
    std::replace(p.begin(), p.end(), '\\', '/');
#ifdef _WIN32
    for (char &c : p)
        if (c >= 'A' && c <= 'Z') c = (char)(c - 'A' + 'a');
#endif
    return p;
}

std::string stringParam(OfxImageEffectHandle effect, const char *name) {
    char *s = nullptr;
    paramGet(param(effect, name), &s);
    return s ? s : "";
}

int intParam(OfxImageEffectHandle effect, const char *name) {
    int v = 0;
    paramGet(param(effect, name), &v);
    return v;
}

// The value of a field's parameter as JSON in the rig's unit.
std::string fieldParamJson(OfxImageEffectHandle effect, const RigField &f) {
    OfxParamHandle h = param(effect, f.name);
    if (f.kind == 'f') {
        double v = 0.0;
        paramGet(h, &v);
        return jsonDouble(v / f.factor);
    }
    if (f.kind == 'r' || f.kind == 'v') {
        double x[3] = {0.0, 0.0, 0.0};
        paramGet(h, &x[0], &x[1], &x[2]);
        return "[" + jsonDouble(x[0] / f.factor) + "," + jsonDouble(x[1] / f.factor) + "," + jsonDouble(x[2] / f.factor) + "]";
    }
    int v = 0;
    paramGet(h, &v);
    if (f.kind == 'b') return v ? "true" : "false";
    if (f.kind == 'c') {
        const RigFieldChoices &c = kRigFieldChoices[f.choices];
        return c.values[std::max(0, std::min(c.count - 1, v))];
    }
    return std::to_string(v);
}

// Whether a field's parameter shows the JSON value `value` of the rig's unit.
bool fieldParamShows(OfxImageEffectHandle effect, const RigField &f, const std::string &value) {
    const std::string shown = fieldParamJson(effect, f);
    if (f.kind == 'f' || f.kind == 'r' || f.kind == 'v') {
        std::vector<double> a, b;
        double x = 0.0, y = 0.0;
        if (f.kind == 'f') {
            if (!jsonNumber(shown, x) || !jsonNumber(value, y)) return false;
            a = {x};
            b = {y};
        } else if (!jsonNumbers(shown, a) || !jsonNumbers(value, b) || a.size() != b.size()) {
            return false;
        }
        for (size_t k = 0; k < a.size(); k++)
            if (std::fabs(a[k] - b[k]) * f.factor > 1e-9 * std::max(1.0, std::fabs(b[k] * f.factor))) return false;
        return true;
    }
    if (f.kind == 'i') {
        double x = 0.0, y = 0.0;
        return jsonNumber(shown, x) && jsonNumber(value, y) && x == std::floor(y + 0.5);
    }
    return jsonEqual(shown, value);
}

// Autograph: sets a field's parameter to the default it was defined with.
void setFieldDefault(OfxImageEffectHandle effect, const RigField &f) {
    OfxParamHandle h = param(effect, f.name);
    OfxPropertySetHandle props = nullptr;
    if (!h || gParam->paramGetPropertySet(h, &props) != kOfxStatOK || !props) return;
    if (f.kind == 'f') {
        double d = 0.0, v = 0.0;
        if (gProp->propGetDouble(props, kOfxParamPropDefault, 0, &d) == kOfxStatOK && (paramGet(h, &v) != kOfxStatOK || v != d)) paramSet(h, d);
    } else if (f.kind == 'i' || f.kind == 'b' || f.kind == 'c') {
        int d = 0, v = 0;
        if (gProp->propGetInt(props, kOfxParamPropDefault, 0, &d) == kOfxStatOK && (paramGet(h, &v) != kOfxStatOK || v != d)) paramSet(h, d);
    } else {
        double d[3] = {0.0, 0.0, 0.0}, v[3] = {0.0, 0.0, 0.0};
        for (int k = 0; k < 3; k++) gProp->propGetDouble(props, kOfxParamPropDefault, k, &d[k]);
        if (paramGet(h, &v[0], &v[1], &v[2]) != kOfxStatOK || v[0] != d[0] || v[1] != d[1] || v[2] != d[2]) paramSet(h, d[0], d[1], d[2]);
    }
}

// Sets a field's parameter to the JSON value `value` of the rig's unit; a value the parameter cannot hold leaves it.
// Autograph: a null (a field the rig has no value for, such as lens.edgeFinish of a lens without one) sets the parameter's default, so a parameter never shows a value of an earlier rig or override, which Autograph's report of every parameter as a user's edit would make an override.
void setFieldParam(OfxImageEffectHandle effect, const RigField &f, const std::string &value) {
    if (value == "null") {
        setFieldDefault(effect, f);
        return;
    }
    if (fieldParamShows(effect, f, value)) return;
    OfxParamHandle h = param(effect, f.name);
    double v = 0.0;
    if (f.kind == 'f') {
        if (jsonNumber(value, v)) paramSet(h, v * f.factor);
    } else if (f.kind == 'i') {
        if (jsonNumber(value, v)) paramSet(h, (int)std::floor(v + 0.5));
    } else if (f.kind == 'b') {
        if (value == "true" || value == "false") paramSet(h, value == "true" ? 1 : 0);
    } else if (f.kind == 'c') {
        const int i = choiceIndexOf(f, value);
        if (i >= 0) paramSet(h, i);
    } else {
        std::vector<double> xs;
        if (jsonNumbers(value, xs) && xs.size() == 3) paramSet(h, xs[0] * f.factor, xs[1] * f.factor, xs[2] * f.factor);
    }
}

// The rig file's text, or "" when it cannot be read.
std::string rigText(OfxImageEffectHandle effect) {
    std::string text;
    if (!readFile(stringParam(effect, kParamRig), text)) text.clear();
    return text;
}

OfxStatus describeInContext(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs) {
    gParamInfo.clear();
    gParamTypes.clear();
    char *context = nullptr;
    gProp->propGetString(inArgs, kOfxImageEffectPropContext, 0, &context);
    if (!context || std::strcmp(context, kOfxImageEffectContextFilter) != 0) return kOfxStatErrMissingHostFeature;

    // Autograph: each clip's definition is checked, so the properties of a clip the host refuses are never written (to it or to the clip before it).
    auto defineClip = [&](const char *name) {
        OfxPropertySetHandle clip = nullptr;
        const OfxStatus st = gEffect->clipDefine(effect, name, &clip);
        if (st != kOfxStatOK || !clip) {
            debugLog("describe: the host refused the clip %s: status %d", name, (int)st);
            return (OfxPropertySetHandle) nullptr;
        }
        return clip;
    };
    OfxPropertySetHandle clip = defineClip(kOfxImageEffectSimpleSourceClipName);
    if (!clip) return kOfxStatErrMissingHostFeature;
    propSetString(clip, kOfxImageEffectPropSupportedComponents, 0, kOfxImageComponentRGBA);
    propSetString(clip, kOfxImageEffectPropSupportedComponents, 1, kOfxImageComponentRGB);
    propSetInt(clip, kOfxImageEffectPropSupportsTiles, 0, 0);
    propSetInt(clip, kOfxImageEffectPropTemporalClipAccess, 0, 1);
    // Autograph: the optional Depth clip, whose first channel is the depth of Source's pixels, read whole; it replaces the original's FG, MG, and BG clips.
    if ((clip = defineClip(kDepthClip))) {
        propSetString(clip, kOfxPropLabel, 0, "Depth");
        propSetString(clip, kOfxImageEffectPropSupportedComponents, 0, kOfxImageComponentRGBA);
        propSetString(clip, kOfxImageEffectPropSupportedComponents, 1, kOfxImageComponentRGB);
        propSetString(clip, kOfxImageEffectPropSupportedComponents, 2, kOfxImageComponentAlpha);
        propSetInt(clip, kOfxImageEffectPropSupportsTiles, 0, 0);
        propSetInt(clip, kOfxImageClipPropOptional, 0, 1);
    }
    clip = defineClip(kOfxImageEffectOutputClipName);
    if (!clip) return kOfxStatErrMissingHostFeature;
    propSetString(clip, kOfxImageEffectPropSupportedComponents, 0, kOfxImageComponentRGBA);
    propSetString(clip, kOfxImageEffectPropSupportedComponents, 1, kOfxImageComponentRGB);
    propSetInt(clip, kOfxImageEffectPropSupportsTiles, 0, 0);

    OfxParamSetHandle set = nullptr;
    if (gEffect->getParamSet(effect, &set) != kOfxStatOK || !set) return kOfxStatErrBadHandle;

    // The parameters are arranged as the Lensed node's panel in Nuke (plugins/nuke/lensed_nuke.py, docs/NUKE.md): a group per tab, a group per section.
    std::string lenses = lensesDir();
    gLibrary = lensLibrary(lenses);
    const std::string defaultRig = lenses + "/" + kDefaultRig;
    std::string defaultRigText;
    if (!readFile(defaultRig, defaultRigText)) defaultRigText.clear();
    // The value of every rig field in the bundle's default rig, so a fresh instance shows its lens.
    std::vector<std::string> defaults;
    if (!fieldValues(defaultRigText, "", defaults) && !fieldValues("", "", defaults)) defaults.assign(gQueryPaths.size(), "null");

    auto group = [&](const char *name, const char *label, const char *hint, const char *parent, int open) {
        OfxPropertySetHandle g = defineParam(set, kOfxParamTypeGroup, name, label, hint, parent);
        propSetInt(g, kOfxParamPropGroupOpen, 0, open);
        return g;
    };

    // The Lens choice and Reset to lens come first: a host without a file browser on Rig file picks a lens here.
    OfxPropertySetHandle p = defineParam(set, kOfxParamTypeChoice, kParamLens, "Lens",
                                         "Sets the rig file to a lens of the lens library; Custom rig file... is the file named in Rig file.");
    int lensDefault = (int)gLibrary.size();
    for (size_t i = 0; i < gLibrary.size(); i++) {
        propSetString(p, kOfxParamPropChoiceOption, (int)i, gLibrary[i].label.c_str());
        if (gLibrary[i].rel == kDefaultRig) lensDefault = (int)i;
    }
    propSetString(p, kOfxParamPropChoiceOption, (int)gLibrary.size(), kCustomRigLabel);
    propSetInt(p, kOfxParamPropDefault, 0, lensDefault);
    gLensDefault = lensDefault;
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    defineParam(set, kOfxParamTypePushButton, kParamResetToLens, "Reset to lens",
                "Sets every setting of the Sources, Lens, Flare, Contamination, and Sensor groups back to the lens's own.");

    // Groups the panel opens on (the lens, the sources, the output, and the layers) start open, every other group closed.
    // Autograph: the Lens, Depth of field, Focus, and Depth groups come first, open, at the top of the panel; the Lensed group below them holds the look, the sources, and the layers, closed.
    group(kSectionLens, "Lens", "Sets the rig file and the section rows of the lens.", nullptr, 1);

    std::string rigHint = "Sets the rig document (JSON) of the lens, sensor, and artifact sections; the lens library is in " + lenses + ".";
    p = defineParam(set, kOfxParamTypeString, kParamRig, "Rig file", rigHint.c_str(), kSectionLens);
    propSetString(p, kOfxParamPropStringMode, 0, kOfxParamStringIsFilePath);
    propSetInt(p, kOfxParamPropStringFilePathExists, 0, 1);
    propSetString(p, kOfxParamPropDefault, 0, defaultRig.c_str());
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    p = defineParam(set, kOfxParamTypeString, kParamRigOverrides, "Rig overrides",
                    "Holds a JSON merge patch of rig fields applied over the rig file; empty for none.", kSectionLens);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    // The view rows that are not layers and not lens blur (hood, sensor response) are the section rows under the lens, as on the Nuke node.
    // Sensor response starts on; the one time conversion sets every row from the rig (convertRows).
    auto sectionRow = [&](const std::string &name, const char *parent) {
        std::string enable = name + "Enable";
        std::string hint = "Switches the " + wordsOf(name) + " on or off in the rig.";
        OfxPropertySetHandle r = defineParam(set, kOfxParamTypeBoolean, enable.c_str(), labelOf(name).c_str(), hint.c_str(), parent);
        const bool keeps = name == "sensorResponse";
        propSetInt(r, kOfxParamPropDefault, 0, keeps ? 1 : 0);
    };
    for (const std::string &name : gViewRows) {
        if (std::find(gLayers.begin(), gLayers.end(), name) == gLayers.end() && name != "lensBlur") sectionRow(name, kSectionLens);
    }
    // The rig fields of the Lensed tab (the f-number and the zoom) sit in its Lens group, under the section rows.
    for (int i = 0; i < kRigFieldCount; i++) {
        if (std::strcmp(kRigSections[kRigFields[i].section].tab, "Lensed") == 0) defineField(set, kRigFields[i], defaults[(size_t)gFieldQuery[(size_t)i]], kSectionLens);
    }
    // The lens's nominal squeeze, read only under the rig fields: a property of the lens file, not a rig override, set on each sync.
    p = defineParam(set, kOfxParamTypeDouble, kParamLensSqueeze, kLensSqueezeLabel, kLensSqueezeHint, kSectionLens);
    doubleRange(p, 1.0, 0.0, 100.0, 1.0, 2.0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    propSetInt(p, kOfxParamPropEnabled, 0, 0);
    propSetInt(p, kOfxParamPropEvaluateOnChange, 0, 0);
    propSetInt(p, kOfxParamPropPersistant, 0, 0);

    // Autograph: the rig fields of the depth of field section, with Blur resolution, in a group of their own under the lens instead of under the Flare tab.
    group(kSectionDepthOfField, "Depth of field", "Sets the depth of field the Depth input gives Source.", nullptr, 1);
    for (int i = 0; i < kRigFieldCount; i++) {
        if (std::strcmp(kRigSections[kRigFields[i].section].name, kSectionDepthOfField) == 0) defineField(set, kRigFields[i], defaults[(size_t)gFieldQuery[(size_t)i]], kSectionDepthOfField);
    }
    p = defineParam(set, kOfxParamTypeChoice, kParamBlurResolution, "Blur resolution",
                    "Sets the resolution the depth of field is computed at (render.plateEffectsOutput). Half is faster and keeps the bokeh's shape; a full resolution frame that does not fit in GPU memory is drawn at half.", kSectionDepthOfField);
    for (int i = 0; i < 2; i++) propSetString(p, kOfxParamPropChoiceOption, i, kBlurResolutionLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    // Autograph: the output's alpha, Source's or imaged through the lens in a second pass (render).
    p = defineParam(set, kOfxParamTypeChoice, kParamAlpha, "Alpha",
                    "Sets the output's alpha. Source: the layer's own, sharp. Through the lens: the layer's alpha defocused as its colour is, in a second pass of about the same cost, so the layer composites over another without a fringe.", kSectionDepthOfField);
    for (int i = 0; i < 2; i++) propSetString(p, kOfxParamPropChoiceOption, i, kAlphaLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    // The focus: from the rig, from a distance or a depth that animate, or from the depth under a point of the viewer.
    // Autograph: or from a raw value of the Depth input, or from the composition camera.
    group(kSectionFocus, "Focus", "Sets where the focus distance comes from at each frame.", nullptr, 1);
    p = defineParam(set, kOfxParamTypeChoice, kParamFocusFrom, "Focus from",
                    "Sets the focus source. Rig: Focus distance (mm) of the rig. Distance: Focus (mm). Depth: Focus depth (mm). Point: the depth under Focus point. Depth value: Focus depth value, read as the Depth input. "
                    "Camera: the composition camera's focus distance, in 3D units of Scene scale. With the effect selected, the viewer shows the focus each frame rendered with.", kSectionFocus);
    for (int i = 0; i < kFocusFromCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kFocusFromLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, kFocusRig);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeDouble, kParamFocusDistance, "Focus (mm)", "Sets the focus distance from the first surface vertex while Focus from is Distance.", kSectionFocus);
    doubleRange(p, 3000.0, 1e-6, kFocusInfinityMm, 100.0, 100000.0);
    p = defineParam(set, kOfxParamTypeDouble, kParamFocusDepth, "Focus depth (mm)", "Focuses on this depth from the plate camera center while Focus from is Depth.", kSectionFocus);
    doubleRange(p, 3000.0, 1e-6, kFocusInfinityMm, 100.0, 100000.0);
    // Autograph: a value as the Depth input holds it, so a depth read off the depth pass is typed as it is.
    p = defineParam(set, kOfxParamTypeDouble, kParamFocusDepthValue, "Focus depth value",
                    "Focuses on the depth this value of the Depth input stands for, read with Depth unit, Scene scale, and Depth values, while Focus from is Depth value; a distance from the camera is taken on the axis.", kSectionFocus);
    doubleRange(p, 3.0, -1e9, 1e9, 0.0, 100.0);
    p = defineParam(set, kOfxParamTypeDouble2D, kParamFocusPoint, "Focus point", "Sets Focus distance (mm) to the depth under the point; drag it in the Viewer.", kSectionFocus);
    propSetString(p, kOfxParamPropDoubleType, 0, kOfxParamDoubleTypeXYAbsolute);
    // Autograph: no normalised coordinate system; Autograph converts a normalised default as if the origin were the frame's bottom left, which puts it in a corner of its centred frame.
    // The default is handed over as the plain fraction instead, and placeFractionDefaults places it in the project's frame, as on a host that does not convert it.
    propSetDouble(p, kOfxParamPropDefault, 0, kFocusPointDefault[0]);
    propSetDouble(p, kOfxParamPropDefault, 1, kFocusPointDefault[1]);

    // Autograph: the composition camera, read at each frame (lensed_ag_camera.cpp): its f-number and field of view, each switchable; Focus from Camera takes its focus distance.
    group(kSectionCamera, "Camera", "Sets what follows the composition camera at each frame.", nullptr, 1);
    p = defineParam(set, kOfxParamTypeChoice, kParamCamera, "Camera",
                    "Off: the typed values. Follow composition camera: the switches below follow Autograph's active camera at each frame; set Focus from to Camera for its focus distance.", kSectionCamera);
    for (int i = 0; i < 2; i++) propSetString(p, kOfxParamPropChoiceOption, i, kCameraLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeBoolean, kParamCameraFollowFNumber, "Follow f-number",
                    "Opens the lens to the camera's f-stop. With Follow field of view the lens takes the f-number that gives the camera's own depth of field: its blur at a depth is the camera's at its focal length and f-stop.", kSectionCamera);
    propSetInt(p, kOfxParamPropDefault, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeBoolean, kParamCameraFollowFov, "Follow field of view",
                    "Fits the lens to the camera's focal length and film back (Lens fit) and takes the camera's field of view for a Depth input measured from the camera, in place of Camera aperture, Camera focal length, and Camera FOV.", kSectionCamera);
    propSetInt(p, kOfxParamPropDefault, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    // Autograph: how the Depth input is read, open under the focus (the original's Depth layers group of the Sources tab).
    group(kSectionDepth, "Depth", "Sets how the Depth input's first channel is read as the distance of Source's pixels.", nullptr, 1);
    p = defineParam(set, kOfxParamTypeChoice, kParamDepthUnit, "Depth unit",
                    "Sets the unit of the Depth input. Autograph 3D units: the depth of Autograph's 3D render, one unit half the composition's width, of Scene scale meters.", kSectionDepth);
    for (int i = 0; i < kDepthUnitCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kDepthUnitLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 2);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeDouble, kParamDepthSceneScale, "Scene scale (m)",
                    "Sets the meters one Autograph 3D unit stands for, while Depth unit is Autograph 3D units.", kSectionDepth);
    doubleRange(p, 1.0, 1e-6, 1e6, 0.01, 10.0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeChoice, kParamDepthEncoding, "Depth values",
                    "Sets what a value of the Depth input is. Distance: the distance in Depth unit. Inverse: 1 / distance. Normalized: 0 to 1 between Near and Far, 0 or 1 nearest.", kSectionDepth);
    for (int i = 0; i < kDepthEncodingCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kDepthEncodingLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, kDepthDistance);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeDouble, kParamDepthNear, "Near", "Sets the distance in Depth unit of the nearest value of a normalized Depth input.", kSectionDepth);
    doubleRange(p, 1.0, 0.0, 1e9, 0.0, 100.0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeDouble, kParamDepthFar, "Far", "Sets the distance in Depth unit of the farthest value of a normalized Depth input.", kSectionDepth);
    doubleRange(p, 100.0, 0.0, 1e9, 0.0, 1000.0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeChoice, kParamDepthKind, "Distance",
                    "Sets what the distance is measured along. Along the view axis: a planar Z pass, Autograph's CameraDepth. From the camera: a radial pass, Autograph's Depth, turned into the distance along the axis with Camera FOV.", kSectionDepth);
    for (int i = 0; i < 2; i++) propSetString(p, kOfxParamPropChoiceOption, i, kDepthKindLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeDouble, kParamDepthFov, "Camera FOV",
                    "Sets the horizontal field of view in degrees across the Depth input's width, for a distance from the camera; 0 takes the lens's plate camera.", kSectionDepth);
    doubleRange(p, 0.0, 0.0, 179.0, 0.0, 120.0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeChoice, kParamDepthFit, "Depth fit",
                    "Sets how the Depth input lies over Source. By position: where each sits in the composition, a pixel of Source reading the depth under its center. Stretch to Source: the Depth input's bounds over Source's.", kSectionDepth);
    for (int i = 0; i < 2; i++) propSetString(p, kOfxParamPropChoiceOption, i, kDepthFitLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    group(kTabLensed, "Lensed", "Sets the look, the sources, and the layers.", nullptr, 0);
    group(kSectionLook, "Look", "Sets the exposure and the output.", kTabLensed, 1);
    p = defineParam(set, kOfxParamTypeDouble, kParamExposure, "Exposure", "Sets the exposure of the lens light in stops; the plate keeps its level.", kSectionLook);
    doubleRange(p, 0.0, -20.0, 20.0, -5.0, 5.0);

    p = defineParam(set, kOfxParamTypeChoice, kParamOutput, "Output",
                    "Sets the output. Composite: layers over the plate. Beauty: lens light without the plate. A layer: that layer alone at its gain and exposure.", kSectionLook);
    propSetString(p, kOfxParamPropChoiceOption, 0, "Composite");
    propSetString(p, kOfxParamPropChoiceOption, 1, "Beauty");
    for (size_t i = 0; i < gLayers.size(); i++) propSetString(p, kOfxParamPropChoiceOption, (int)i + 2, gLayers[i].c_str());
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    p = defineParam(set, kOfxParamTypeDouble, kParamGhostScale, "Ghost resolution",
                    "Sets the resolution of the ghost layers relative to the sensor (render.ghostScale); 0 keeps the rig's value.", kSectionLook);
    doubleRange(p, 0.0, 0.0, 1.0, 0.0, 1.0);

    p = defineParam(set, kOfxParamTypeDouble, kParamMemoryShare, "GPU memory share", kMemoryShareTip, kSectionLook);
    doubleRange(p, memoryShareDefault(), kMemoryShareMin, kMemoryShareMax, kMemoryShareMin, kMemoryShareMax);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    group(kSectionSources, "Sources", "Sets where the sources come from.", kTabLensed, 1);
    p = defineParam(set, kOfxParamTypeChoice, kParamSources, "Sources",
                    "Sets where sources come from. Plate: pixels at or above the threshold. 3D: lights in Scene lights. Manual: the manual source. Plate + 3D: both.", kSectionSources);
    for (int i = 0; i < kSourcesCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kSourcesLabels[i]);
    // The first look's sources: the plate when it takes the plate's sources, else the manual source alone.
    propSetInt(p, kOfxParamPropDefault, 0, kFirstLookPlate ? kSourcesPlate : kSourcesManual);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    p = defineParam(set, kOfxParamTypeDouble, kParamThreshold, "Threshold",
                    "Sets the luminance a pixel of the plate must reach to become a source (sources.threshold). Every pixel above it counts toward its source's size.", kSectionSources);
    doubleRange(p, 1.0, 0.0, 1e9, 0.0, 20.0);

    p = defineParam(set, kOfxParamTypeDouble, kParamSourceGain, "Gain",
                    "Multiplies the brightness of every source taken from the plate (sources.gain); the threshold reads the plate's own values.", kSectionSources);
    doubleRange(p, 1.0, 0.0, 1e9, 0.0, 100.0);

    // The manual source is the first light slot, with the unnumbered parameter names.
    p = defineParam(set, kOfxParamTypeBoolean, kParamLight, "Add manual source", "Adds the manual source to the sources; with Sources on Manual it is the only source.", kSectionSources);
    propSetInt(p, kOfxParamPropDefault, 0, kFirstLookManual);

    p = defineParam(set, kOfxParamTypeBoolean, kParamTrack, "Track sources",
                    "Matches the plate's sources from frame to frame and carries a source that leaves the plate along its motion (sources.track).", kSectionSources);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    p = defineParam(set, kOfxParamTypeBoolean, kParamShowTracks, "Show tracks",
                    "Draws the tracked sources in the viewer: amber on the plate, blue past its edge, violet when carried.", kSectionSources);
    propSetInt(p, kOfxParamPropDefault, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    propSetInt(p, kOfxParamPropEvaluateOnChange, 0, 0);
    // Autograph: hidden on any other host, where this copy has no overlay to draw the tracks (the overlay is Autograph's alone, lensed_ag_overlay.cpp).
    if (!gIsAutograph) propSetInt(p, kOfxParamPropSecret, 0, 1);

    // Defines light slot `slot`: its switch, position, brightness, and size.
    auto lightSlot = [&](int slot, const char *parent) {
        const std::string number = slot == 0 ? "" : " " + std::to_string(slot + 1);
        const std::string base = slot == 0 ? "" : "Light" + number;
        auto label = [&](const char *first, const char *rest) { return slot == 0 ? std::string(first) : base + rest; };
        std::string name;
        OfxPropertySetHandle q;
        if (slot > 0) {
            name = lightParam(kParamLight, slot);
            q = defineParam(set, kOfxParamTypeBoolean, name.c_str(), base.c_str(), "Adds the manual source to the sources; with Sources on Manual it is the only source.", parent);
            propSetInt(q, kOfxParamPropDefault, 0, 0);
            propSetInt(q, kOfxParamPropSecret, 0, 1);
        }
        name = lightParam(kParamLightPosition, slot);
        q = defineParam(set, kOfxParamTypeDouble2D, name.c_str(), label("Position", " position").c_str(), "Sets the center of the source in canonical coordinates (pixels from the bottom left).", parent);
        propSetString(q, kOfxParamPropDoubleType, 0, kOfxParamDoubleTypeXYAbsolute);
        if (slot == 0) {
            // The manual source starts at the first look's place, a fraction of the frame from its bottom left.
            // Autograph: handed over as the plain fraction, which placeFractionDefaults places, as Focus point's.
            propSetDouble(q, kOfxParamPropDefault, 0, kFirstLookManualFrame[0]);
            propSetDouble(q, kOfxParamPropDefault, 1, kFirstLookManualFrame[1]);
        } else {
            propSetDouble(q, kOfxParamPropDefault, 0, 0.0);
            propSetDouble(q, kOfxParamPropDefault, 1, 0.0);
            propSetInt(q, kOfxParamPropSecret, 0, 1);
        }

        // The manual source starts at the scene schema's manual intensity and the first look's radius.
        name = lightParam(kParamLightBrightness, slot);
        q = defineParam(set, kOfxParamTypeDouble, name.c_str(), label("Brightness", " brightness").c_str(), "Sets the pixel value of the source disc, in the plate's linear space.", parent);
        doubleRange(q, slot == 0 ? kManualIntensity : 100.0, 0.0, 1e9, 0.0, std::max(10000.0, 2.0 * kManualIntensity));
        if (slot > 0) propSetInt(q, kOfxParamPropSecret, 0, 1);

        name = lightParam(kParamLightSize, slot);
        q = defineParam(set, kOfxParamTypeDouble, name.c_str(), label("Size", " size").c_str(), "Sets the radius of the source disc in pixels.", parent);
        doubleRange(q, slot == 0 ? kFirstLookManualSizePx : 2.0, 0.5, 1000.0, 0.5, 50.0);
        if (slot > 0) propSetInt(q, kOfxParamPropSecret, 0, 1);
    };
    lightSlot(0, kSectionSources);

    // The Layers rows in the order of the Nuke node's Layers section: the plate, lens blur, then the registry layers; a layer the node has no row for comes last.
    group(kParamLayers, "Layers", "Switches each effect in the rig and sets its gain in the composite.", kTabLensed, 1);
    std::vector<std::string> rows = {"plate", "lensBlur"};
    for (const std::string &name : gLayers) {
        if (name != "plate" && name != "response") rows.push_back(name);
    }
    for (const std::string &name : gLayers) {
        if (std::find(rows.begin(), rows.end(), name) == rows.end()) rows.push_back(name);
    }
    for (const std::string &name : rows) {
        if (std::find(gLayers.begin(), gLayers.end(), name) == gLayers.end()) {
            // A view row that is not a layer only switches its rig section, so it has no gain.
            if (std::find(gViewRows.begin(), gViewRows.end(), name) != gViewRows.end()) sectionRow(name, kParamLayers);
            continue;
        }
        std::string enable = name + "Enable";
        std::string gain = name + "Gain";
        std::string label = labelOf(name);
        std::string gainLabel = label + " gain";
        // A row that is a view row switches its effect in the rig; the plate and a layer with no view row show in the composite.
        const bool viewRow = std::find(gViewRows.begin(), gViewRows.end(), name) != gViewRows.end();
        std::string hint = name == "plate" ? std::string("Shows the plate under the lens light.")
                           : viewRow       ? "Switches the " + wordsOf(name) + " on or off in the rig."
                                           : "Shows the " + wordsOf(name) + " layer in the composite.";
        p = defineParam(set, kOfxParamTypeBoolean, enable.c_str(), label.c_str(), hint.c_str(), kParamLayers);
        propSetInt(p, kOfxParamPropDefault, 0, 1);
        hint = "Multiplies the " + wordsOf(name) + " layer in the composite.";
        p = defineParam(set, kOfxParamTypeDouble, gain.c_str(), gainLabel.c_str(), hint.c_str(), kParamLayers);
        doubleRange(p, 1.0, 0.0, 1e6, 0.0, 4.0);
    }
    // Switch sections and the Rows version marker are hidden: a saved project's Switch sections is read once by the conversion of its rows (convertRows).
    p = defineParam(set, kOfxParamTypeBoolean, kParamViewRows, "Switch sections", "Holds the Switch sections value of a saved project, read once when its rows are converted.", kParamLayers);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeInteger, kParamRowsVersion, "Rows version", "Holds the version of the layer rows' conversion; 0 before it.", kParamLayers);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    // The Fractions placed marker is hidden: placeFractionDefaults sets it once the manual source and Focus point hold canonical pixels.
    p = defineParam(set, kOfxParamTypeBoolean, kParamFractionsPlaced, "Fractions placed", "Holds whether the default positions are placed in the frame.", kParamLayers);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    propSetInt(p, kOfxParamPropEvaluateOnChange, 0, 0);

    // Defines the rig field parameters of the sections of a tab, each under its section's group.
    auto rigSections = [&](const char *tab, const char *tabName) {
        for (int s = 0; s < kRigSectionCount; s++) {
            if (std::strcmp(kRigSections[s].tab, tab) != 0) continue;
            // Autograph: the depth of field section is defined near the top.
            if (std::strcmp(kRigSections[s].name, kSectionDepthOfField) == 0) continue;
            std::string hint = "Sets the " + lowerFirst(kRigSections[s].label) + " fields of the rig.";
            group(kRigSections[s].name, kRigSections[s].label, hint.c_str(), tabName, 0);
            for (int i = 0; i < kRigFieldCount; i++) {
                if (kRigFields[i].section == s) defineField(set, kRigFields[i], defaults[(size_t)gFieldQuery[(size_t)i]]);
            }
        }
    };

    group(kTabSources, "Sources", "Sets the input, the 3D scene, tracking, and detection.", nullptr, 0);
    group(kSectionInput, "Input", "Sets what the source clip is.", kTabSources, 0);
    p = defineParam(set, kOfxParamTypeChoice, kParamPlateSqueeze, "Plate",
                    "Sets how an anamorphic lens reads the plate. Auto: squeezed above pixel aspect 1.01. Spherical or desqueezed: a desqueezed picture. Squeezed anamorphic: the camera original.", kSectionInput);
    for (int i = 0; i < 3; i++) propSetString(p, kOfxParamPropChoiceOption, i, kPlateSqueezeLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    p = defineParam(set, kOfxParamTypeChoice, kParamColorspace, "Colorspace",
                    "Sets the color space of the source clip and the output; sRGB and Rec. 709 (BT.1886) are decoded to linear Rec. 709 and encoded back.", kSectionInput);
    for (int i = 0; i < kColorspaceCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kColorspaceLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    group(kSection3dScene, "3D scene", "Sets the 3D scene whose lights are the sources.", kTabSources, 0);
    p = defineParam(set, kOfxParamTypeString, kParamSceneLights, "Scene lights",
                    "Holds the camera and lights of a 3D scene at the render frame, as JSON in the shape of usd.py lights_and_camera.", kSection3dScene);
    // A file path mode string: Nuke evaluates a TCL expression in one at each render frame (it passes other strings as they are), which a host panel uses to hand over the scene at that frame.
    propSetString(p, kOfxParamPropStringMode, 0, kOfxParamStringIsFilePath);
    propSetInt(p, kOfxParamPropStringFilePathExists, 0, 0);
    propSetString(p, kOfxParamPropDefault, 0, "");

    p = defineParam(set, kOfxParamTypeString, kParamSceneLightSelection, "Scene light selection",
                    "Holds which lights of the 3D scene emit and their gains, as JSON {lightPath: {enabled, gain}} (sources.usd.lights); empty keeps the rig's.", kSection3dScene);
    // A plain string, which the host passes as it is: the JSON's braces and brackets are not evaluated.
    propSetString(p, kOfxParamPropDefault, 0, "");
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    p = defineParam(set, kOfxParamTypeDouble, kParamCameraAperture, "Camera aperture",
                    "Sets the horizontal aperture in mm of a 3D scene's camera when the scene lights have no camera; 0 keeps the rig's sensor.", kSection3dScene);
    doubleRange(p, 0.0, 0.0, 1000.0, 0.0, 100.0);

    p = defineParam(set, kOfxParamTypeDouble, kParamCameraFocal, "Camera focal length",
                    "Sets the focal length in mm of a 3D scene's camera when the scene lights have no camera; 0 takes the lens's.", kSection3dScene);
    doubleRange(p, 0.0, 0.0, 100000.0, 0.0, 300.0);

    p = defineParam(set, kOfxParamTypeDouble, kParamSceneUnit, "Scene unit",
                    "Sets the millimeters per unit of a 3D scene whose stage does not author metersPerUnit (camera.sceneUnitToMm); 0 keeps the rig's.", kSection3dScene);
    doubleRange(p, 0.0, 0.0, 1e6, 0.0, 1000.0);

    p = defineParam(set, kOfxParamTypeChoice, kParamCameraFit, "Lens fit",
                    "Sizes the sensor (camera.fit). Fit to camera: maps the lens to the 3D camera's field. Physical: uses the camera's aperture over the lens's squeeze.", kSection3dScene);
    for (int i = 0; i < 2; i++) propSetString(p, kOfxParamPropChoiceOption, i, kCameraFitLabels[i]);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    group(kParamTrackGroup, "Tracking", "Sets how sources are matched from frame to frame and carried off the plate (sources.track).", kTabSources, 0);
    p = defineParam(set, kOfxParamTypePushButton, kParamRetrack, "Retrack",
                    "Forgets the tracked frames and tracks again from the first frame of the source.", kParamTrackGroup);
    for (const PluginParam &t : kTrackParams) {
        p = defineParam(set, t.kind == 'b' ? kOfxParamTypeBoolean : t.kind == 'i' ? kOfxParamTypeInteger : kOfxParamTypeDouble, t.name, t.label, t.hint, kParamTrackGroup);
        if (t.kind == 'd') {
            doubleRange(p, t.def, t.lo, t.hi, t.displayLo, t.displayHi);
        } else {
            propSetInt(p, kOfxParamPropDefault, 0, (int)t.def);
            if (t.kind == 'i') {
                propSetInt(p, kOfxParamPropMin, 0, (int)t.lo);
                propSetInt(p, kOfxParamPropMax, 0, (int)t.hi);
                propSetInt(p, kOfxParamPropDisplayMin, 0, (int)t.displayLo);
                propSetInt(p, kOfxParamPropDisplayMax, 0, (int)t.displayHi);
            }
        }
        propSetInt(p, kOfxParamPropAnimates, 0, 0);
    }
    p = defineParam(set, kOfxParamTypeInteger, kParamTrackEpoch, "Track epoch", "Counts the Retrack presses.", kParamTrackGroup);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    p = defineParam(set, kOfxParamTypeString, kParamTrackFile, "Tracked sources file",
                    "Names a JSON file each tracked render writes the sources carried off the plate to; empty writes none.", kParamTrackGroup);
    propSetString(p, kOfxParamPropStringMode, 0, kOfxParamStringIsFilePath);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    rigSections("Sources", kTabSources);

    group(kTabLens, "Barrel and hood", "Sets the barrel, the mount throat, the hood, and the rims.", nullptr, 0);
    p = defineParam(set, kOfxParamTypeChoice, kParamBarrelPreset, "Barrel preset",
                    "Sets the barrel's fields below and the Barrel row to a preset; custom is a barrel that matches none.", kTabLens);
    for (int i = 0; i < kBarrelPresetCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kBarrelPresets[i].label);
    propSetString(p, kOfxParamPropChoiceOption, kBarrelPresetCount, kCustomPreset);
    propSetInt(p, kOfxParamPropDefault, 0, matchPreset(kBarrelPresets, kBarrelPresetCount, kBarrelPresetConditions, defaults));
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    rigSections("Barrel and hood", kTabLens);

    group(kTabFlare, "Flare", "Sets the flare tint, the iris, the ghosts, the starburst, the glare, the lens blur, and the focus.", nullptr, 0);
    p = defineParam(set, kOfxParamTypeBoolean, kParamFlareTint, "Flare tint",
                    "Multiplies the ghosts, barrel, starburst, glare, contamination, and edge scatter by Flare tint color (render.flareTint).", kTabFlare);
    propSetInt(p, kOfxParamPropDefault, 0, 0);
    p = defineParam(set, kOfxParamTypeRGB, kParamFlareTintColor, "Flare tint color", "Sets the color the flare is multiplied by while Flare tint is on (render.flareTint.color).", kTabFlare);
    propSetDouble(p, kOfxParamPropDefault, 0, 1.0);
    propSetDouble(p, kOfxParamPropDefault, 1, 1.0);
    propSetDouble(p, kOfxParamPropDefault, 2, 1.0);

    rigSections("Flare", kTabFlare);

    group(kTabContamination, "Contamination", "Sets the dust, scratches, smudge, haze, and drops of the front and rear elements.", nullptr, 0);
    p = defineParam(set, kOfxParamTypeChoice, kParamContaminationPreset, "Preset",
                    "Sets the dust, scratches, smudge, haze, and drops of the front and rear elements to a preset; custom matches none.", kTabContamination);
    for (int i = 0; i < kContaminationPresetCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kContaminationPresets[i].label);
    propSetString(p, kOfxParamPropChoiceOption, kContaminationPresetCount, kCustomPreset);
    propSetInt(p, kOfxParamPropDefault, 0, matchPreset(kContaminationPresets, kContaminationPresetCount, kContaminationPresetConditions, defaults));
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    rigSections("Contamination", kTabContamination);

    group(kTabSensor, "Sensor", "Sets the bloom, halation, noise, grain, highlights, filter and mosaic, and sensor dust.", nullptr, 0);
    rigSections("Sensor", kTabSensor);

    p = defineParam(set, kOfxParamTypeGroup, kParamFlicker, "Flicker", "Varies each source's brightness from frame to frame (the rig's flicker section).");
    propSetInt(p, kOfxParamPropGroupOpen, 0, 0);
    for (const PluginParam &f : kFlickerParams) {
        if (f.kind == 'b') {
            p = defineParam(set, kOfxParamTypeBoolean, f.name, f.label, f.hint, kParamFlicker);
            propSetInt(p, kOfxParamPropDefault, 0, (int)f.def);
        } else if (f.kind == 'i') {
            p = defineParam(set, kOfxParamTypeInteger, f.name, f.label, f.hint, kParamFlicker);
            propSetInt(p, kOfxParamPropDefault, 0, (int)f.def);
            propSetInt(p, kOfxParamPropMin, 0, (int)f.lo);
            propSetInt(p, kOfxParamPropMax, 0, (int)f.hi);
            propSetInt(p, kOfxParamPropDisplayMin, 0, (int)f.displayLo);
            propSetInt(p, kOfxParamPropDisplayMax, 0, (int)f.displayHi);
        } else if (f.kind == 'l') {
            p = defineParam(set, kOfxParamTypeChoice, f.name, f.label, f.hint, kParamFlicker);
            for (int i = 0; i < kFlickerLineCount; i++) propSetString(p, kOfxParamPropChoiceOption, i, kFlickerLineLabels[i]);
            propSetInt(p, kOfxParamPropDefault, 0, (int)f.def);
        } else {
            p = defineParam(set, kOfxParamTypeDouble, f.name, f.label, f.hint, kParamFlicker);
            doubleRange(p, f.def, f.lo, f.hi, f.displayLo, f.displayHi);
        }
    }

    // Hidden parameters a saved script may hold: the plate switch and light slots 2 to 16 take no part in a render.
    p = defineParam(set, kOfxParamTypeBoolean, kParamPlateSources, "Sources from the plate", "Takes no part in a render.");
    propSetInt(p, kOfxParamPropDefault, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);

    p = defineParam(set, kOfxParamTypeGroup, kParamMoreLights, "More lights", "Holds light slots 2 to 16, which take no part in a render.");
    propSetInt(p, kOfxParamPropGroupOpen, 0, 0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    for (int slot = 1; slot < kMaxLights; slot++) lightSlot(slot, kParamMoreLights);

    p = defineParam(set, kOfxParamTypeString, kParamLensRef, "Lens reference",
                    "Holds the lens reference of the rig file, which a render resolves when Rig file is not on this machine.");
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    // Autograph: the bundle's Resources folder as the default of a hidden string that is not saved, so a project holds no path of this machine and the Lensed panel reads the installed effect's.
    p = defineParam(set, kOfxParamTypeString, kParamResourcesDir, "Resources folder",
                    "Holds the folder of the effect's lens library and kernels, for the Lensed panel; read only.");
    propSetString(p, kOfxParamPropDefault, 0, gResources.c_str());
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropEnabled, 0, 0);
    propSetInt(p, kOfxParamPropPersistant, 0, 0);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    propSetInt(p, kOfxParamPropEvaluateOnChange, 0, 0);

    p = defineParam(set, kOfxParamTypeString, kParamDepthLayerHidden, "Depth layer hidden by the panel",
                    "Holds the layer the Lensed panel hid when it wired it to the Depth input; takes no part in a render.");
    propSetString(p, kOfxParamPropDefault, 0, "");
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);
    propSetInt(p, kOfxParamPropEvaluateOnChange, 0, 0);

    p = defineParam(set, kOfxParamTypeInteger, kParamRetiredGatherSamples, "Gather samples", "Takes no part in a render.");
    propSetInt(p, kOfxParamPropDefault, 0, 32);
    propSetInt(p, kOfxParamPropMin, 0, 16);
    propSetInt(p, kOfxParamPropMax, 0, 4096);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    propSetInt(p, kOfxParamPropAnimates, 0, 0);

    // The per frame f-number and zoom position, hidden: the Nuke Group drives them by expression while its f-number or Zoom knob animates.
    p = defineParam(set, kOfxParamTypeDouble, kParamFrameFNumber, "Frame f-number", "Sets the f-number at each frame over the rig's iris.fNumber; 0 keeps the rig's.");
    doubleRange(p, 0.0, 0.0, 1e6, 0.0, 64.0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    p = defineParam(set, kOfxParamTypeDouble, kParamFrameZoom, "Frame zoom", "Sets the zoom position at each frame over the rig's lens.zoom.position; below 0 keeps the rig's.");
    doubleRange(p, -1.0, -1.0, 1.0, -1.0, 1.0);
    propSetInt(p, kOfxParamPropSecret, 0, 1);
    return kOfxStatOK;
}

// The output changes from frame to frame over a still input (sensor noise and grain, the source tracker, and the flicker all take the frame), so a host must not reuse one frame's render for another.
OfxStatus clipPreferences(OfxPropertySetHandle outArgs) {
    propSetInt(outArgs, kOfxImageEffectFrameVarying, 0, 1);
    return kOfxStatOK;
}

// Sets parameters from the plugin itself: the instance changed actions those sets raise are ignored while it is in scope.
struct Syncing {
    Instance &inst;
    explicit Syncing(Instance &i) : inst(i) {
        inst.syncing++;
    }
    ~Syncing() {
        inst.syncing--;
    }
};

// Sets every rig field parameter, the Lens choice, the two preset choices, and the read only Squeeze to the rig the instance renders with: the rig file under the rig overrides, as the Nuke node's tabs follow them.
void syncRig(OfxImageEffectHandle effect, Instance &inst) {
    // The rig file of a project from another machine is found again through its lens reference (docs/PACKS.md, References).
    const std::string ref = stringParam(effect, kParamLensRef);
    {
        std::string probe, resolved, refError;
        if (!ref.empty() && !pendingChange(effect, inst, kParamRig) && !readFile(stringParam(effect, kParamRig), probe) && resolveLensRef(ref, resolved, refError)) {
            Syncing guard(inst);
            paramSet(param(effect, kParamRig), resolved.c_str());
        }
    }
    std::vector<std::string> values;
    const std::string text = rigText(effect);
    if (!fieldValues(text, stringParam(effect, kParamRigOverrides), values)) return;
    Syncing guard(inst);
    // The read only Squeeze shows the rig file's nominal squeeze.
    double squeeze = 0.0, shown = 0.0;
    if (lensed_lens_squeeze(text.c_str(), &squeeze) == LENSED_OK) {
        paramGet(param(effect, kParamLensSqueeze), &shown);
        if (shown != squeeze) paramSet(param(effect, kParamLensSqueeze), squeeze);
    }
    // Autograph: a parameter with a change of its own still to be reported is left for that report (pendingChange).
    for (int i = 0; i < kRigFieldCount; i++) {
        if (!pendingChange(effect, inst, kRigFields[i].name)) setFieldParam(effect, kRigFields[i], values[(size_t)gFieldQuery[(size_t)i]]);
    }
    // The Zoom parameter is enabled only for a lens with lens.zoom; the render ignores it for any other (merge_rig of lensed-session).
    for (int i = 0; i < kRigFieldCount; i++) {
        if (std::strcmp(kRigFields[i].path, kZoomPath) != 0) continue;
        OfxPropertySetHandle props = nullptr;
        OfxParamHandle zoom = param(effect, kRigFields[i].name);
        if (zoom && gParam->paramGetPropertySet(zoom, &props) == kOfxStatOK && props)
            propSetInt(props, kOfxParamPropEnabled, 0, values[(size_t)gZoomGapsQuery] == "null" ? 0 : 1);
    }
    const std::string rig = normalizedPath(stringParam(effect, kParamRig));
    int lens = (int)gLibrary.size();
    for (size_t i = 0; i < gLibrary.size(); i++) {
        if (normalizedPath(gLibrary[i].path) == rig) lens = (int)i;
    }
    if (intParam(effect, kParamLens) != lens && !pendingChange(effect, inst, kParamLens)) paramSet(param(effect, kParamLens), lens);
    // The lens reference follows the rig file: the reference of its lens in the Lens choice, none for a custom file, and the one it holds while its file is not on this machine.
    std::string held;
    const std::string wantRef = lens < (int)gLibrary.size() ? gLibrary[(size_t)lens].ref : (readFile(stringParam(effect, kParamRig), held) ? std::string() : ref);
    if (wantRef != ref && !pendingChange(effect, inst, kParamLensRef)) paramSet(param(effect, kParamLensRef), wantRef.c_str());
    const int barrel = matchPreset(kBarrelPresets, kBarrelPresetCount, kBarrelPresetConditions, values);
    if (intParam(effect, kParamBarrelPreset) != barrel && !pendingChange(effect, inst, kParamBarrelPreset)) paramSet(param(effect, kParamBarrelPreset), barrel);
    const int contamination = matchPreset(kContaminationPresets, kContaminationPresetCount, kContaminationPresetConditions, values);
    if (intParam(effect, kParamContaminationPreset) != contamination && !pendingChange(effect, inst, kParamContaminationPreset)) paramSet(param(effect, kParamContaminationPreset), contamination);
    // The rows whose switches are rig field parameters (sensor response, and contamination with its components) show the rig, once the rows are converted.
    // Autograph: in Autograph every row with a switch in the rig shows it, so Reset to lens or another rig leaves no row on that the rig has off, which Autograph's report of every parameter as a user's edit would switch back on; a row with a change still to be reported is left for it.
    std::vector<bool> on;
    if (intParam(effect, kParamRowsVersion) >= kRowsVersion && rowsOn(text, stringParam(effect, kParamRigOverrides), on)) {
        std::vector<std::string> keys = {"sensorResponse", "contamination"};
        if (gIsAutograph) keys = gViewRows;
        for (const std::string &key : keys) {
            const int k = rowIndex(key);
            const std::string enable = key + "Enable";
            if (k < 0 || !param(effect, enable.c_str()) || pendingChange(effect, inst, enable.c_str())) continue;
            const int want = on[(size_t)k] ? 1 : 0;
            if (intParam(effect, enable.c_str()) != want) paramSet(param(effect, enable.c_str()), want);
        }
    }
}

int rowIndex(const std::string &key) {
    for (int i = 0; i < kRowSwitchCount; i++)
        if (key == kRowSwitches[i].key) return i;
    return -1;
}

bool rowsOn(const std::string &rigText, const std::string &overrides, std::vector<bool> &out) {
    std::string text;
    if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_rig_rows_on(rigText.c_str(), overrides.c_str(), kRowsOnQuery, dst, cap, len); }, text)) return false;
    const std::vector<std::string> lines = splitLines(text);
    if (lines.size() != (size_t)kRowSwitchCount + 1) return false;
    out.clear();
    for (const std::string &l : lines) out.push_back(l == "true");
    return true;
}

// The words of a list of rig paths separated by spaces.
std::vector<std::string> pathsOf(const char *paths) {
    std::vector<std::string> out;
    std::istringstream in(paths);
    for (std::string p; in >> p;) out.push_back(p);
    return out;
}

std::vector<int> convertedRows(const std::vector<int> &enable, bool switchSections, const std::vector<bool> &on) {
    std::vector<int> out(gViewRows.size(), 0);
    for (size_t i = 0; i < gViewRows.size(); i++) {
        const std::string &name = gViewRows[i];
        const int k = rowIndex(name);
        const bool rig = k >= 0 && on[(size_t)k];
        const bool layer = std::find(gLayers.begin(), gLayers.end(), name) != gLayers.end();
        const bool onlyOff = std::find_if(std::begin(kOnlyOffRows), std::end(kOnlyOffRows), [&](const char *r) { return name == r; }) != std::end(kOnlyOffRows);
        // Switch sections off: a layer row gated the composite over the rig's section, and a row with no layer did nothing.
        // Switch sections on: a row set its section, except a row that only switched off what the rig had on.
        if (!switchSections) out[i] = layer ? (enable[i] && rig) : rig;
        else out[i] = onlyOff ? (enable[i] && rig) : enable[i];
    }
    return out;
}

// Merges a JSON merge patch of rig fields into the rig overrides (lensed_rig_overrides_merge); false when the patch does not merge.
bool mergeOverrides(OfxImageEffectHandle effect, Instance &inst, const std::string &patch) {
    const std::string rig = rigText(effect), overrides = stringParam(effect, kParamRigOverrides);
    std::string merged;
    if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_rig_overrides_merge(rig.c_str(), overrides.c_str(), patch.c_str(), dst, cap, len); }, merged)) return false;
    if (merged != overrides) {
        Syncing guard(inst);
        paramSet(param(effect, kParamRigOverrides), merged.c_str());
    }
    return true;
}

void setIntParam(OfxImageEffectHandle effect, Instance &inst, const char *name, int v) {
    if (intParam(effect, name) == v) return;
    Syncing guard(inst);
    paramSet(param(effect, name), v);
}

// Writes a row's effect on or off as rig overrides, as switchRow of core/switches.js writes it.
// On: the row's switches, its ROW_ON fields, the edge finish while the rig names none, and the wear level while no contamination component is on; a section the rig leaves out takes its defaults when the rig normalizes, and lensed_rig_overrides_merge gives a new depth of field section the quality it rendered with.
// Off: the row's switches that are on.
void switchRow(OfxImageEffectHandle effect, Instance &inst, const std::string &key, bool on) {
    const int k = rowIndex(key);
    if (k < 0) return;
    const std::string rig = rigText(effect), overrides = stringParam(effect, kParamRigOverrides);
    const std::vector<std::string> paths = pathsOf(kRowSwitches[k].paths);
    std::string query;
    for (const std::string &p : paths) query += p + "\n";
    for (int i = 0; i < kContaminationPathCount; i++) query += std::string(kContaminationPaths[i]) + (i + 1 < kContaminationPathCount ? "\n" : "");
    std::string text;
    if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_rig_field_values(rig.c_str(), overrides.c_str(), query.c_str(), dst, cap, len); }, text)) return;
    const std::vector<std::string> values = splitLines(text);
    if (values.size() != paths.size() + (size_t)kContaminationPathCount) return;
    if (!on) {
        for (size_t i = 0; i < paths.size(); i++)
            if (values[i] == "true" && !mergeOverrides(effect, inst, patchOf(paths[i], "false"))) return;
        return;
    }
    std::vector<bool> rows;
    const bool finish = rowsOn(rig, overrides, rows) && rows.back();
    const bool component = std::any_of(values.begin() + (std::ptrdiff_t)paths.size(), values.end(), [](const std::string &v) { return v == "true"; });
    for (const std::string &p : paths)
        if (!mergeOverrides(effect, inst, patchOf(p, "true"))) return;
    for (int i = 0; i < kRowOnFieldCount; i++)
        if (key == kRowOnFields[i].key && !mergeOverrides(effect, inst, patchOf(kRowOnFields[i].path, kRowOnFields[i].value))) return;
    if (key == "edgeScatter" && !finish) mergeOverrides(effect, inst, patchOf("lens.edgeFinish", kEdgeScatterFinish));
    if (key == "contamination" && !component) mergeOverrides(effect, inst, kContaminationWearPatch);
}

// Whether a coordinate read from the host is the default fraction `f`, also when the host holds the default at float precision (0.68f is 0.68000000715...).
bool isFraction(double v, double f) {
    return std::fabs(v - f) <= 1e-6;
}

// The canonical rectangle the default fractions are fractions of: the project's, else the source clip's region of definition at its first frame.
// False when the host gives neither, or gives an empty one.
bool fractionFrame(OfxImageEffectHandle effect, double origin[2], double size[2], const char *&from) {
    OfxPropertySetHandle props = nullptr;
    gEffect->getPropertySet(effect, &props);
    double s[2] = {0.0, 0.0}, o[2] = {0.0, 0.0};
    if (props && gProp->propGetDoubleN(props, kOfxImageEffectPropProjectSize, 2, s) == kOfxStatOK && s[0] > 0.0 && s[1] > 0.0) {
        if (gProp->propGetDoubleN(props, kOfxImageEffectPropProjectOffset, 2, o) != kOfxStatOK) o[0] = o[1] = 0.0;
        origin[0] = o[0], origin[1] = o[1], size[0] = s[0], size[1] = s[1];
        from = "project";
        return true;
    }
    OfxImageClipHandle source = nullptr;
    OfxPropertySetHandle clipProps = nullptr;
    if (gEffect->clipGetHandle(effect, kOfxImageEffectSimpleSourceClipName, &source, &clipProps) != kOfxStatOK || !source) return false;
    double range[2] = {0.0, 0.0};
    if (!clipProps || gProp->propGetDoubleN(clipProps, kOfxImageEffectPropFrameRange, 2, range) != kOfxStatOK || !std::isfinite(range[0])) range[0] = 0.0;
    OfxRectD rod{0.0, 0.0, 0.0, 0.0};
    if (gEffect->clipGetRegionOfDefinition(source, range[0], &rod) != kOfxStatOK || !(rod.x2 > rod.x1 && rod.y2 > rod.y1)) return false;
    origin[0] = rod.x1, origin[1] = rod.y1, size[0] = rod.x2 - rod.x1, size[1] = rod.y2 - rod.y1;
    from = "source region of definition";
    return true;
}

// Sets the positions whose default is a fraction of the frame (the manual source and Focus point) to canonical pixels, on a host that hands the default over unconverted.
// A position that holds anything but its fraction (a host that converts the default, such as Nuke, or a user's value) or that has keys stays as it is.
// The hidden Fractions placed marker is set once every position is placed or kept; without a frame size or after a failed set it stays unset, and the next create instance, instance changed, or sync private data tries again.
void placeFractionDefaults(OfxImageEffectHandle effect, Instance &inst) {
    OfxParamHandle marker = param(effect, kParamFractionsPlaced);
    if (!marker || intParam(effect, kParamFractionsPlaced) != 0) return;
    const struct {
        const char *name;
        const double *fraction;
    } positions[] = {{kParamLightPosition, kFirstLookManualFrame}, {kParamFocusPoint, kFocusPointDefault}};
    double origin[2] = {0.0, 0.0}, size[2] = {0.0, 0.0};
    const char *from = "";
    int haveFrame = -1;
    bool settled = true;
    for (const auto &at : positions) {
        OfxParamHandle h = param(effect, at.name);
        if (!h) continue;
        double x = 0.0, y = 0.0;
        if (paramGet(h, &x, &y) != kOfxStatOK) {
            settled = false;
            continue;
        }
        unsigned int keys = 0;
        if (gParam->paramGetNumKeys && gParam->paramGetNumKeys(h, &keys) == kOfxStatOK && keys > 0) {
            debugLog("kept %s, which has %u keys", at.name, keys);
            continue;
        }
        if (!isFraction(x, at.fraction[0]) || !isFraction(y, at.fraction[1])) {
            debugLog("kept %s at %.17g %.17g, not the default fraction %.17g %.17g", at.name, x, y, at.fraction[0], at.fraction[1]);
            continue;
        }
        if (haveFrame < 0) haveFrame = fractionFrame(effect, origin, size, from) ? 1 : 0;
        if (!haveFrame) {
            debugLog("no frame size to place %s at %.17g %.17g yet", at.name, x, y);
            settled = false;
            continue;
        }
        Syncing guard(inst);
        if (paramSet(h, origin[0] + at.fraction[0] * size[0], origin[1] + at.fraction[1] * size[1]) != kOfxStatOK) {
            debugLog("the host refused to place %s", at.name);
            settled = false;
            continue;
        }
        debugLog("placed %s, read as %.17g %.17g, at %g %g of a %s of %g by %g", at.name, x, y, at.fraction[0], at.fraction[1], from, size[0], size[1]);
    }
    if (!settled) return;
    Syncing guard(inst);
    if (paramSet(marker, 1) != kOfxStatOK) debugLog("the host refused to set %s", kParamFractionsPlaced);
}

void convertRows(OfxImageEffectHandle effect, Instance &inst, const char *keep) {
    if (intParam(effect, kParamRowsVersion) >= kRowsVersion) return;
    const std::string overrides = stringParam(effect, kParamRigOverrides);
    const bool switchSections = intParam(effect, kParamViewRows) != 0;
    // A new instance holds the first look's sources and no rig overrides; a saved project that holds the same is read as new.
    const bool fresh = !switchSections && overrides.empty() && intParam(effect, kParamSources) == (kFirstLookPlate ? kSourcesPlate : kSourcesManual) && intParam(effect, kParamLight) == kFirstLookManual;
    // A new instance on the default rig opens the first look's lens when the library holds it; its rows then start as that lens has its sections.
    const std::string startLens = lensesDir() + "/" + kFirstLookLens;
    std::string startText;
    if (fresh && normalizedPath(stringParam(effect, kParamRig)) == normalizedPath(lensesDir() + "/" + kDefaultRig) && readFile(startLens, startText)) {
        Syncing guard(inst);
        paramSet(param(effect, kParamRig), startLens.c_str());
    }
    const std::string rig = rigText(effect);
    std::vector<bool> on;
    if (!rowsOn(rig, overrides, on)) return;
    std::vector<int> enable;
    for (const std::string &name : gViewRows) enable.push_back(intParam(effect, (name + "Enable").c_str()));
    const std::vector<int> rows = convertedRows(enable, switchSections, on);
    debugLog("convert rows: switch sections %d, fresh %d", switchSections ? 1 : 0, fresh ? 1 : 0);
    for (size_t i = 0; i < gViewRows.size(); i++) {
        const std::string enableName = gViewRows[i] + "Enable";
        if (keep && enableName == keep) continue;
        setIntParam(effect, inst, enableName.c_str(), rows[i]);
        // A row whose switches are rig field parameters and that the conversion switches off writes them off.
        const int k = rowIndex(gViewRows[i]);
        if (!rows[i] && k >= 0 && on[(size_t)k] && (gViewRows[i] == "sensorResponse" || gViewRows[i] == "contamination")) switchRow(effect, inst, gViewRows[i], false);
    }
    setIntParam(effect, inst, kParamRowsVersion, kRowsVersion);
    if (!fresh) return;
    // The first look switches its rows on over the lens's own, writing what switching each on writes.
    // Autograph: except sensor response, which stays as the lens has it: its stage takes a quarter of a GB more at 1080p, which with a full resolution depth of field does not fit beside Autograph on an integrated GPU, and a camera sensor's mosaic and filter is seldom wanted on a plate this effect defocuses.
    for (int i = 0; i < kFirstLookRowsOnCount; i++) {
        const std::string key = kFirstLookRowsOn[i];
        if (key == "sensorResponse") continue;
        const int k = rowIndex(key);
        if (k >= 0 && !on[(size_t)k]) switchRow(effect, inst, key, true);
        if (param(effect, (key + "Enable").c_str())) setIntParam(effect, inst, (key + "Enable").c_str(), 1);
    }
}

// A rig field edited on its parameter becomes a rig override, as on the Nuke node's tabs; a value the rig already renders with changes nothing.
// Switching a contamination component on also switches the contamination section and its layer row on.
// Autograph: returns whether the edit changed the overrides, so the many instance changed actions Autograph sends for values the rig already has do not each sync every parameter.
bool fieldEdited(OfxImageEffectHandle effect, Instance &inst, const RigField &f) {
    const std::string value = fieldParamJson(effect, f);
    std::vector<std::string> values;
    const bool read = fieldValues(rigText(effect), stringParam(effect, kParamRigOverrides), values);
    const std::string rendered = read ? values[(size_t)gFieldQuery[(size_t)(&f - kRigFields)]] : std::string("(unread)");
    debugLog("field %s shows %s, the rig renders %s", f.path, value.c_str(), rendered.c_str());
    if (read && fieldParamShows(effect, f, rendered)) return false;
    // A lens without lens.zoom has no zoom position to override.
    if (std::strcmp(f.path, kZoomPath) == 0 && values.size() == gQueryPaths.size() && values[(size_t)gZoomGapsQuery] == "null") return false;
    std::string patch = patchOf(f.path, value);
    const bool component = f.kind == 'b' && value == "true" && std::strncmp(f.path, "contamination.", 14) == 0;
    if (component) patch = "{\"contamination\":{\"enabled\":true," + patch.substr(std::strlen("{\"contamination\":{"));
    if (!mergeOverrides(effect, inst, patch)) return false;
    debugLog("override %s = %s", f.path, value.c_str());
    if (component) setIntParam(effect, inst, "contaminationEnable", 1);
    // A row switch that is a rig field (depthOfField.enabled) switched on also writes the row's ROW_ON fields.
    if (value != "true") return true;
    for (int k = 0; k < kRowSwitchCount; k++) {
        const std::vector<std::string> paths = pathsOf(kRowSwitches[k].paths);
        if (std::find(paths.begin(), paths.end(), f.path) == paths.end()) continue;
        for (int i = 0; i < kRowOnFieldCount; i++)
            if (std::strcmp(kRowOnFields[i].key, kRowSwitches[k].key) == 0) mergeOverrides(effect, inst, patchOf(kRowOnFields[i].path, kRowOnFields[i].value));
    }
    return true;
}

// A preset chosen on a preset choice merges its patch into the rig overrides and sets its layer row; custom changes nothing.
// The barrel preset also sets lens.barrel.enabled, the switch of the Barrel row.
void presetChosen(OfxImageEffectHandle effect, Instance &inst, bool barrel) {
    const RigPreset *presets = barrel ? kBarrelPresets : kContaminationPresets;
    const int count = barrel ? kBarrelPresetCount : kContaminationPresetCount;
    const int i = intParam(effect, barrel ? kParamBarrelPreset : kParamContaminationPreset);
    if (i < 0 || i >= count) return;
    // Autograph: a preset the rig already matches is not merged again, since Autograph reports the choice as a user's edit each time it shows the panel.
    std::vector<std::string> values;
    if (fieldValues(rigText(effect), stringParam(effect, kParamRigOverrides), values) &&
        matchPreset(presets, count, barrel ? kBarrelPresetConditions : kContaminationPresetConditions, values) == i) return;
    std::string patch = presets[i].patch;
    if (barrel) {
        const std::string enabled = std::string("{\"lens\":{\"barrel\":{\"enabled\":") + (presets[i].enabled ? "true" : "false") + "}}}";
        if (!mergeOverrides(effect, inst, enabled)) return;
    }
    if (!mergeOverrides(effect, inst, patch)) return;
    setIntParam(effect, inst, barrel ? "barrelEnable" : "contaminationEnable", presets[i].enabled);
}

std::string paramText(OfxImageEffectHandle effect, const char *name) {
    const auto t = gParamTypes.find(name);
    if (t == gParamTypes.end()) return std::string();
    const std::string &type = t->second;
    OfxParamHandle h = param(effect, name);
    if (!h || type == kOfxParamTypePushButton || type == kOfxParamTypeGroup || type == kOfxParamTypePage) return std::string();
    if (type == kOfxParamTypeString) {
        char *v = nullptr;
        return paramGet(h, &v) == kOfxStatOK && v ? std::string(v) : std::string();
    }
    if (type == kOfxParamTypeInteger || type == kOfxParamTypeBoolean || type == kOfxParamTypeChoice) {
        int v = 0;
        return paramGet(h, &v) == kOfxStatOK ? std::to_string(v) : std::string();
    }
    double v[3] = {0.0, 0.0, 0.0};
    OfxStatus st = kOfxStatFailed;
    int n = 1;
    if (type == kOfxParamTypeDouble) st = paramGet(h, &v[0]);
    else if (type == kOfxParamTypeDouble2D) st = paramGet(h, &v[0], &v[1]), n = 2;
    else if (type == kOfxParamTypeDouble3D || type == kOfxParamTypeRGB) st = paramGet(h, &v[0], &v[1], &v[2]), n = 3;
    if (st != kOfxStatOK) return std::string();
    std::string out;
    for (int k = 0; k < n; k++) out += (k ? " " : "") + jsonDouble(v[k]);
    return out;
}

void holdAll(OfxImageEffectHandle effect, Instance &inst) {
    for (const ParamInfo &p : gParamInfo) {
        if (p.type == kOfxParamTypePushButton || p.type == kOfxParamTypeGroup || p.type == kOfxParamTypePage) continue;
        inst.held[p.name] = paramText(effect, p.name.c_str());
    }
}

// Autograph: a Build preset (written by the Lensed panel, as the Nuke node writes it) overrides the lens's whole surface list and its rim finish; those belong to the lens they were made for.
// When the rig file changes to another lens they are dropped, so the new lens renders its own prescription (condition_follow_lens of plugins/nuke/lensed_nuke_condition.py drops them too).
// A rim finish without a surface list (the Edge scatter row's) is not a Build preset's and stays.
void dropOtherLensSurfaces(OfxImageEffectHandle effect, Instance &inst) {
    const std::string overrides = stringParam(effect, kParamRigOverrides);
    if (overrides.find("surfaces") == std::string::npos) return;
    std::string held;
    if (!ffiText([&](char *dst, size_t cap, size_t *len) { return lensed_rig_field_values("", overrides.c_str(), "lens.surfaces", dst, cap, len); }, held)) return;
    while (!held.empty() && (held.back() == '\n' || held.back() == '\r' || held.back() == ' ')) held.pop_back();
    if (held.empty() || held == "null") return;
    if (mergeOverrides(effect, inst, "{\"lens\":{\"surfaces\":null,\"edgeFinish\":null}}")) debugLog("rig file changed: the Build preset's surface list and rim finish of the last lens dropped");
}

// What a change of a parameter does: a user's edit of a rig field becomes an override, and a change of the rig file, the overrides, or the lens sets every field to the rig; kOfxStatOK when it acted.
// Autograph: the body of the original's instanceChanged after the retrack button, without its sets of the plugin's own echoes, which instanceChanged now leaves out.
OfxStatus parameterChanged(OfxImageEffectHandle effect, Instance &inst, const char *name, bool user) {
    // An instance whose rows are not converted yet (a host that set no parameter on create instance) is converted before the change, keeping the user's own edit.
    convertRows(effect, inst, user ? name : nullptr);
    // Positions still at their default fractions are placed once the host gives a frame size.
    placeFractionDefaults(effect, inst);
    if (std::strcmp(name, kParamRig) == 0 || std::strcmp(name, kParamRigOverrides) == 0) {
        // Only another lens file drops a Build: the same file written another way (backslashes, the case of a drive letter) keeps it.
        if (std::strcmp(name, kParamRig) == 0 && !inst.heldBefore.empty() && normalizedPath(inst.heldBefore) != normalizedPath(stringParam(effect, kParamRig)))
            dropOtherLensSurfaces(effect, inst);
        syncRig(effect, inst);
        return kOfxStatOK;
    }
    if (std::strcmp(name, kParamLens) == 0) {
        // A library lens chosen sets the rig file; Custom rig file... keeps the rig file, and the sync points the choice back at its lens when it is the library's.
        const int i = intParam(effect, kParamLens);
        // Autograph: before the instance's first render, Autograph may put Lens back to its default over the plugin's own write and then report it; with the rig file changed since the plugin last knew it, that report is not the user's choice of the default lens, and the sync points Lens at the rig file.
        // Any other value, or the default once a frame was rendered, is a pick.
        const auto heldRig = inst.held.find(kParamRig);
        const bool rigMoved = heldRig != inst.held.end() && heldRig->second != stringParam(effect, kParamRig);
        const bool putBack = gIsAutograph && !inst.rendered && i == gLensDefault && rigMoved;
        if (user && !putBack && i >= 0 && i < (int)gLibrary.size()) {
            const std::string path = gLibrary[(size_t)i].path;
            if (normalizedPath(stringParam(effect, kParamRig)) != normalizedPath(path)) {
                {
                    Syncing guard(inst);
                    paramSet(param(effect, kParamRig), path.c_str());
                }
                dropOtherLensSurfaces(effect, inst);
            }
        }
        syncRig(effect, inst);
        return kOfxStatOK;
    }
    if (std::strcmp(name, kParamResetToLens) == 0) {
        {
            Syncing guard(inst);
            paramSet(param(effect, kParamRigOverrides), "");
        }
        syncRig(effect, inst);
        return kOfxStatOK;
    }
    if (!user) return kOfxStatReplyDefault;
    // A row's Enable is its effect's switch in the rig: switched on over a rig that has the effect off, it writes what switching the effect on writes; switched off, it writes its switches off.
    {
        const std::string n = name;
        const size_t suffix = n.size() > 6 ? n.size() - 6 : 0;
        if (suffix && n.compare(suffix, 6, "Enable") == 0 && rowIndex(n.substr(0, suffix)) >= 0) {
            const std::string key = n.substr(0, suffix);
            std::vector<bool> on;
            const bool want = intParam(effect, name) != 0;
            if (rowsOn(rigText(effect), stringParam(effect, kParamRigOverrides), on) && on[(size_t)rowIndex(key)] != want) switchRow(effect, inst, key, want);
            syncRig(effect, inst);
            return kOfxStatOK;
        }
    }
    // Sources set to Manual by the user switches the manual source on.
    if (std::strcmp(name, kParamSources) == 0) {
        if (intParam(effect, kParamSources) == kSourcesManual) setIntParam(effect, inst, kParamLight, 1);
        return kOfxStatOK;
    }
    if (std::strcmp(name, kParamBarrelPreset) == 0 || std::strcmp(name, kParamContaminationPreset) == 0) {
        presetChosen(effect, inst, std::strcmp(name, kParamBarrelPreset) == 0);
        syncRig(effect, inst);
        return kOfxStatOK;
    }
    for (int i = 0; i < kRigFieldCount; i++) {
        if (std::strcmp(name, kRigFields[i].name) != 0) continue;
        if (fieldEdited(effect, inst, kRigFields[i])) syncRig(effect, inst);
        return kOfxStatOK;
    }
    return kOfxStatReplyDefault;
}

// Retrack forgets the tracked frames and counts the press in the hidden epoch, which changes the render's inputs, so the host renders again and the frames are tracked from the start.
// The rig field parameters are a view of the rig file under the rig overrides: a user's edit of one becomes an override, and a change of the rig file, the overrides, or the lens sets them all to the rig (parameterChanged).
OfxStatus instanceChanged(OfxImageEffectHandle effect, OfxPropertySetHandle inArgs) {
    char *name = nullptr;
    gProp->propGetString(inArgs, kOfxPropName, 0, &name);
    // A changed parameter clears the error of the last render, which the next render posts again if it still fails.
    // Without this, a parameter set back to the value of a frame the host holds a render of is never rendered again, and the host keeps showing the error the node no longer has.
    // Autograph: in Autograph only a real change clears it (below), since it reports every parameter when it shows the panel, and the plugin's own writes late, without a render after them.
    if (!gIsAutograph) clearError(effect);
    if (!name) return kOfxStatReplyDefault;
    char *type = nullptr;
    if (gProp->propGetString(inArgs, kOfxPropType, 0, &type) == kOfxStatOK && type && std::strcmp(type, kOfxTypeParameter) != 0) return kOfxStatReplyDefault;
    char *reason = nullptr;
    gProp->propGetString(inArgs, kOfxPropChangeReason, 0, &reason);
    const bool user = reason && std::strcmp(reason, kOfxChangeUserEdited) == 0;
    // Autograph: Autograph sends instance changed for a saved project's parameters before create instance has made the instance; without an instance there is nothing to do, and create instance syncs the parameters then.
    InstancePtr inst = instanceOf(effect);
    if (!inst) return kOfxStatReplyDefault;
    // Autograph: the plugin's writes are held from here on (HoldScope).
    HoldScope hold(effect, *inst);
    if (std::strcmp(name, kParamRetrack) == 0) {
        // Autograph: the next render forgets the tracked frames (Instance::retrack), so this action never waits on a render for the instance's lock.
        inst->retrack = true;
        int epoch = 0;
        paramGet(param(effect, kParamTrackEpoch), &epoch);
        paramSet(param(effect, kParamTrackEpoch), epoch + 1);
        return kOfxStatOK;
    }
    if (inst->syncing) return kOfxStatOK;
    // Autograph: a parameter that still holds the value the plugin last knew (Instance::held) did not change: Autograph's report of every parameter when it shows the panel, or the late report of the plugin's own write.
    // It merges, writes, and clears nothing; a button has no value and always acts.
    const std::string now = paramText(effect, name);
    const auto held = inst->held.find(name);
    if (held != inst->held.end() && held->second == now) {
        // Positions still at their default fractions are placed once the host gives a frame size, also on a report that changes nothing (Autograph gives none at create instance).
        placeFractionDefaults(effect, *inst);
        return kOfxStatOK;
    }
    debugLog("changed %s, reason %s", name, reason ? reason : "none");
    // The reported value is held, and what the change writes is held as it is written (HoldScope); nothing else is read again, so a change Autograph has not reported yet is still taken when its report comes.
    inst->heldBefore = held != inst->held.end() ? held->second : std::string();
    inst->held[name] = now;
    if (gIsAutograph) clearError(effect);
    return parameterChanged(effect, *inst, name, user);
}

}  // namespace lensed_ofx
