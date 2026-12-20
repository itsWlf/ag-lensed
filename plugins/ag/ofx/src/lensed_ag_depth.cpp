// The reading of the Depth input of the Lensed effect for Autograph: a value of its first channel becomes a depth in mm along the optical axis, sampled onto Source's pixels.
// It has no counterpart in plugins/ofx, whose depth layer clips must match their colour clips pixel for pixel; Autograph hands over a Depth image of its own size and place, such as a composition sized 3D render beside a layer sized plate.

#include "lensed_ag.h"

namespace lensed_ofx {

double depthMmOf(double value, const DepthReading &r) {
    if (!std::isfinite(value)) return INFINITY;
    double units = value;
    switch (r.encoding) {
    case kDepthInverse:
        // A value of 0 or below is no distance: infinity.
        units = value > 0.0 ? 1.0 / value : INFINITY;
        break;
    case kDepthNormalizedNear0:
        units = r.nearUnits + value * (r.farUnits - r.nearUnits);
        break;
    case kDepthNormalizedNear1:
        units = r.farUnits + value * (r.nearUnits - r.farUnits);
        break;
    default:
        break;
    }
    const double mm = units * r.unitMm;
    return std::isfinite(mm) && mm > 0.0 && mm < kDepthInfinityMm ? mm : INFINITY;
}

DepthReading depthReadingAt(OfxImageEffectHandle effect, OfxTime time) {
    int depthUnit = 2, encoding = kDepthDistance, kind = 0, fit = 0;
    double sceneScale = 1.0, nearUnits = 1.0, farUnits = 100.0;
    paramGetAt(param(effect, kParamDepthUnit), time, &depthUnit);
    paramGetAt(param(effect, kParamDepthSceneScale), time, &sceneScale);
    paramGetAt(param(effect, kParamDepthEncoding), time, &encoding);
    paramGetAt(param(effect, kParamDepthNear), time, &nearUnits);
    paramGetAt(param(effect, kParamDepthFar), time, &farUnits);
    paramGetAt(param(effect, kParamDepthKind), time, &kind);
    paramGetAt(param(effect, kParamDepthFit), time, &fit);
    depthUnit = std::min(kDepthUnitCount - 1, std::max(0, depthUnit));
    DepthReading reading;
    reading.unitMm = depthUnit == kDepthUnit3D ? std::max(1e-9, sceneScale) * 1000.0 : kDepthUnitMm[depthUnit];
    reading.unit = depthUnit;
    reading.encoding = std::min(kDepthEncodingCount - 1, std::max(0, encoding));
    reading.nearUnits = nearUnits;
    reading.farUnits = farUnits;
    reading.stretch = fit == 1;
    reading.radial = kind == 1;
    return reading;
}

double focalPxOfFov(double fovDeg, double widthPx) {
    if (!(fovDeg > 0.0 && fovDeg < 180.0) || !(widthPx > 0.0)) return 0.0;
    return 0.5 * widthPx / std::tan(0.5 * fovDeg * 3.14159265358979323846 / 180.0);
}

// Each pixel of the picture reads the Depth image's pixel under its center: by position, the pixel of the same canonical coordinates (both images are at the render's scale), else the pixel at the same share of each image's bounds.
// A pixel outside the Depth image reads its nearest edge pixel, so an image a little smaller than Source does not put a rim of infinity around the frame; DepthStats counts them for a warning.
// Nearest sampling never makes up a depth between a foreground and a background at an edge, which a filter would give a ring of pixels blurred at a depth that is in the picture nowhere.
// A distance from the camera is turned into the distance along the axis at the Depth image's own pixel, about the point the camera's axis meets: the center of its bounds unless the reading names one.
void readDepth(const PixelView &depth, const OfxRectI &picture, const DepthReading &r, std::vector<float> &mm, DepthStats &stats) {
    const int w = picture.x2 - picture.x1, h = picture.y2 - picture.y1;
    const int dw = depth.bounds.x2 - depth.bounds.x1, dh = depth.bounds.y2 - depth.bounds.y1;
    stats = DepthStats();
    mm.assign((size_t)std::max(0, w) * std::max(0, h), INFINITY);
    if (w <= 0 || h <= 0 || dw <= 0 || dh <= 0 || !depth.data || depth.channels <= 0) return;
    const double cx = std::isfinite(r.centerX) ? r.centerX : 0.5 * (depth.bounds.x1 + depth.bounds.x2);
    const double cy = std::isfinite(r.centerY) ? r.centerY : 0.5 * (depth.bounds.y1 + depth.bounds.y2);
    const double f2 = r.radial && r.focalPx > 0.0 ? r.focalPx * r.focalPx : 0.0;
    std::vector<int> column((size_t)w);
    std::vector<bool> columnOutside((size_t)w);
    for (int x = 0; x < w; x++) {
        int dx = r.stretch ? depth.bounds.x1 + (int)std::floor((x + 0.5) * dw / w) : picture.x1 + x;
        columnOutside[(size_t)x] = dx < depth.bounds.x1 || dx >= depth.bounds.x2;
        column[(size_t)x] = std::min(depth.bounds.x2 - 1, std::max(depth.bounds.x1, dx));
    }
    for (int row = 0; row < h; row++) {
        // Engine rows run top first, OpenFX rows bottom first.
        const int y = picture.y2 - 1 - row;
        int dy = r.stretch ? depth.bounds.y1 + (int)std::floor((y - picture.y1 + 0.5) * dh / h) : y;
        const bool rowOutside = dy < depth.bounds.y1 || dy >= depth.bounds.y2;
        dy = std::min(depth.bounds.y2 - 1, std::max(depth.bounds.y1, dy));
        const float *src = depth.row(dy);
        const double py = dy + 0.5 - cy;
        float *dst = &mm[(size_t)row * w];
        for (int x = 0; x < w; x++) {
            const int dx = column[(size_t)x];
            double z = depthMmOf((double)src[(size_t)(dx - depth.bounds.x1) * depth.channels], r);
            if (f2 > 0.0 && std::isfinite(z)) {
                const double px = dx + 0.5 - cx;
                z /= std::sqrt(1.0 + (px * px + py * py) / f2);
            }
            dst[x] = (float)z;
            if (rowOutside || columnOutside[(size_t)x]) stats.outside++;
            if (std::isfinite(z)) {
                stats.nearestMm = std::min(stats.nearestMm, z);
                stats.farthestMm = std::max(stats.farthestMm, z);
            } else {
                stats.infinite++;
            }
        }
    }
    stats.total = mm.size();
}

size_t clampNearDepth(std::vector<float> &mm, double minMm) {
    size_t n = 0;
    const float lo = (float)minMm;
    for (float &z : mm) {
        if (std::isfinite(z) && z < lo) {
            z = lo;
            n++;
        }
    }
    return n;
}

}  // namespace lensed_ofx
