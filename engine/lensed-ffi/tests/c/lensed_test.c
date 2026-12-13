/*
 * C test of the lensed ABI: renders the Double Gauss with one emitter and compares the beauty sum with a reference sum.
 * Usage: lensed_test <rig.json> <reference beauty sum>
 * plugins/ofx/test.ps1 builds it with cl.exe, writes the rig with the reference example, and takes the reference from lensed render --stats.
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "lensed.h"

/* Relative tolerance of the beauty sum, that of the engine equivalence gate. */
#define TOLERANCE 1e-4

static int failures = 0;

static void expect(int ok, const char *what) {
    if (!ok) {
        fprintf(stderr, "FAIL %s: %s\n", what, lensed_last_error());
        failures++;
    }
}

static char *read_file(const char *path) {
    FILE *f = fopen(path, "rb");
    if (!f) return NULL;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    char *text = (char *)malloc((size_t)n + 1);
    size_t got = fread(text, 1, (size_t)n, f);
    text[got] = 0;
    fclose(f);
    return text;
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: lensed_test <rig.json> <reference beauty sum>\n");
        return 2;
    }
    char *rig = read_file(argv[1]);
    double reference = atof(argv[2]);
    if (!rig) {
        fprintf(stderr, "cannot read %s\n", argv[1]);
        return 2;
    }
    printf("%s, ABI %u\n", lensed_version(), lensed_abi_version());
    expect(lensed_abi_version() == LENSED_ABI_VERSION, "abi version");
    expect(lensed_abi_check(sizeof(LensedEngineOptions), sizeof(LensedEmitter), sizeof(LensedLayerGain), sizeof(LensedView)) == LENSED_OK, "abi check");

    LensedEngine *engine = lensed_engine_create(NULL);
    if (!engine) {
        fprintf(stderr, "lensed_engine_create: %s\n", lensed_last_error());
        return 1;
    }
    printf("engine: %s\n", lensed_engine_info(engine));

    /* Errors come back as statuses with a message. */
    expect(lensed_scene_set_rig_json(engine, "{broken") == LENSED_INVALID_ARGUMENT, "broken rig is rejected");
    expect(strlen(lensed_last_error()) > 0, "error message");
    expect(lensed_render(engine, NULL) == LENSED_ERROR, "render without a rig fails");

    /* The test emitter of tools/gatescenes.mjs: 6 by 4 degrees, radius 0.3 degrees, radiance 24, at 1e9 mm. */
    const double deg = 3.14159265358979323846 / 180.0;
    double tx = tan(6.0 * deg), ty = tan(4.0 * deg);
    double l = sqrt(tx * tx + ty * ty + 1.0);
    LensedEmitter e = {{tx / l, ty / l, -1.0 / l}, 1e9, {24.0, 24.0, 24.0}, 0.3 * deg};

    expect(lensed_scene_set_rig_json(engine, rig) == LENSED_OK, "set rig");
    expect(lensed_scene_set_emitters(engine, &e, 1) == LENSED_OK, "set emitters");
    expect(lensed_scene_set_frame(engine, 3) == LENSED_OK, "set frame");
    expect(lensed_render(engine, NULL) == LENSED_OK, "render");

    uint32_t w = 0, h = 0, c = 0;
    expect(lensed_layer_get(engine, "beauty", &w, &h, &c, NULL, 0) == LENSED_OK, "beauty size");
    size_t count = (size_t)w * h * c;
    float *beauty = (float *)malloc(count * sizeof(float));
    expect(lensed_layer_get(engine, "beauty", &w, &h, &c, beauty, count - 1) == LENSED_BUFFER_TOO_SMALL, "short buffer is rejected");
    expect(lensed_layer_get(engine, "beauty", &w, &h, &c, beauty, count) == LENSED_OK, "beauty");
    double sum = 0.0;
    for (size_t i = 0; i < count; i++) sum += beauty[i];
    double rel = fabs(sum - reference) / fabs(reference);
    printf("beauty %ux%u sum %.6f, reference %.6f, relative difference %.3e\n", w, h, sum, reference, rel);
    expect(rel <= TOLERANCE, "beauty sum matches lensed render");

    expect(lensed_layer_get(engine, "no such layer", &w, &h, &c, NULL, 0) == LENSED_NOT_FOUND, "unknown layer");
    size_t len = 0;
    expect(lensed_layer_names(engine, NULL, 0, &len) == LENSED_OK, "layer names length");
    char *names = (char *)malloc(len + 1);
    expect(lensed_layer_names(engine, names, len + 1, &len) == LENSED_OK, "layer names");
    for (uint32_t i = 0; i < lensed_registry_layer_count(); i++) {
        const char *n = lensed_registry_layer_name(i);
        /* No plate is set, and the gate scene has no walls and no rim or wall finish, so it draws no barrel or edgeScatter layer. */
        if (strcmp(n, "plate") == 0 || strcmp(n, "barrel") == 0 || strcmp(n, "edgeScatter") == 0) continue;
        expect(strstr(names, n) != NULL, n);
    }

    free(names);
    free(beauty);
    lensed_engine_destroy(engine);
    free(rig);
    printf(failures ? "C test: %d failures\n" : "C test: ok\n", failures);
    return failures ? 1 : 0;
}
