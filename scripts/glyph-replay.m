// Included in the temporary upstream Metal smoke test only. The first
// label selects a face. The second can reuse a previous glyph array when
// only its vertical position changes. Compare all vertices with ordinary
// emission in check-ui.py, and check which paths actually ran here.
extern uint64_t beak_full_labels(UiMetal *);

static bool check_label(UiMetal *m, TextRun t, bool expect) {
    const uint8_t bytes[] = "Xbeacon";
    TextRun pair[] = { run(20, 2, 200, 30, 0, 1, 16, 4), t };
    const uint64_t before = beak_full_labels(m);
    if (!ui_metal_render(m, NULL, 0, pair, 2, bytes, sizeof(bytes) - 1,
                         NULL, 0, NULL, 0, false, 0)) return false;
    return beak_full_labels(m) == before + (expect ? 1u : 0u);
}

extern uint64_t beak_flat_bytes(UiMetal *);
extern uint64_t beak_flat_refusals(UiMetal *);
extern void beak_skip_flats(UiMetal *);
extern bool beak_cycle_faces(UiMetal *);

static bool compare_labels(UiMetal *m, UiMetal *ref, TextRun *runs, size_t count,
                           const uint8_t *text, size_t len, unsigned scale) {
    size_t n = 256 * 96 * 4 * scale * scale;
    uint8_t *a = malloc(n), *b = malloc(n);
    bool ok = a && b &&
        ui_metal_render(m, NULL, 0, runs, count, text, len, NULL, 0, NULL, 0, false, 0) &&
        ui_metal_render(ref, NULL, 0, runs, count, text, len, NULL, 0, NULL, 0, false, 0) &&
        ui_metal_read_pixels(m, a, n) == n && ui_metal_read_pixels(ref, b, n) == n &&
        !memcmp(a, b, n) && !beak_flat_bytes(ref);
    (void)beak_flat_bytes(m);
    if (!ok) fprintf(stderr, "label comparison failed at %ux, %zu runs, %zu bytes\n", scale, count, len);
    free(a);
    free(b);
    return ok;
}

// More live origins than slots, a fallback run, a long run, ellipsis
// recuts, font-id turnover, phase changes and backing-scale resets.
static bool label_transitions(UiMetal *m, UiMetal *ref) {
    const uint8_t word[] = "beacon";
    const uint8_t mixed[] = "abc水🌱 אבג";
    const uint8_t longer[] = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOP";
    for (unsigned phase = 0; phase < 3; ++phase) {
        unsigned scale = phase == 1 ? 2 : 1;
        ui_metal_resize(m, 256, 96, scale);
        ui_metal_resize(ref, 256, 96, scale);
        if (!compare_labels(m, ref, NULL, 0, NULL, 0, scale) || beak_flat_bytes(m)) return false;
        TextRun runs[24];
        for (unsigned round = 0; round < 7; ++round) {
            for (unsigned i = 0; i < 24; ++i) {
                unsigned k = round & 1 ? 23-i : i;
                runs[i] = run(8.25f + k * 7.375f, 4 + k % 3 * 28, 62, 26, 0, sizeof(word)-1, 16, 4);
                if (round == 2) runs[i].shift[0] = 0.75f;
                if (round == 3) runs[i].loose = 1;
            }
            if (!compare_labels(m, ref, runs, 24, word, sizeof(word)-1, scale)) return false;
        }
        if (!beak_flat_bytes(m) || !beak_cycle_faces(m)) return false;
        if (!compare_labels(m, ref, runs, 24, word, sizeof(word)-1, scale)) return false;
        TextRun t = run(8, 24, 230, 30, 0, sizeof(mixed)-1, 16, 4);
        for (unsigned frame = 0; frame < 3; ++frame) {
            t.rect[1] += 1.125f;
            if (!compare_labels(m, ref, &t, 1, mixed, sizeof(mixed)-1, scale)) return false;
        }
        // Grow the glyph texture with the first label still cached.
        // Its old UVs must not be used in the enlarged atlas.
        if (scale == 2) {
            uint32_t initial = ui_metal_test_atlas_size(m);
            const uint8_t capitals[] = "ABCDEFGHIJKLMNPQRSTUVWX";
            for (unsigned pt = 39; pt < 60 && ui_metal_test_atlas_size(m) == initial; ++pt) {
                TextRun big = run(6, 2, 1300, 88, 0, sizeof(capitals)-1, pt, 4);
                if (!compare_labels(m, ref, &big, 1, capitals, sizeof(capitals)-1, scale)) return false;
            }
            if (ui_metal_test_atlas_size(m) <= initial ||
                !compare_labels(m, ref, runs, 24, word, sizeof(word)-1, scale)) return false;
        }
        t.byte_len = sizeof(longer)-1;
        t.rect[2] = 580;
        if (!compare_labels(m, ref, &t, 1, longer, sizeof(longer)-1, scale)) return false;
        uint64_t cuts = ui_metal_test_label_trunc_builds(m);
        for (unsigned frame = 0; frame < 6; ++frame) {
            t.rect[2] = frame < 3 ? 140 : 76;
            t.rect[1] += 1.125f;
            if (!compare_labels(m, ref, &t, 1, longer, sizeof(longer)-1, scale)) return false;
            if (ui_metal_test_label_trunc_builds(m) != cuts + 1 + frame / 3) return false;
        }
    }
    return true;
}

static bool label_pressure(UiMetal *m, UiMetal *ref) {
    enum { COUNT = 128, LENGTH = 20 };
    TextRun runs[COUNT];
    uint8_t text[COUNT * LENGTH + 1];
    uint64_t start = ui_metal_test_label_builds(m);
    for (unsigned batch = 0; batch <= 48; ++batch) {
        for (unsigned i = 0; i < COUNT; ++i) {
            unsigned serial = (batch == 48 ? 0 : batch) * COUNT + i;
            if (snprintf((char *)text + i * LENGTH, LENGTH + 1, "unique-label-%07u", serial) != LENGTH) return false;
            runs[i] = run(8, 4 + (i % 3) * 28, 220, 26, i * LENGTH, LENGTH, 16, 4);
        }
        for (unsigned tick = 0; tick < 3; ++tick) {
            for (unsigned i = 0; i < COUNT; ++i) runs[i].rect[1] += 0.75f;
            if (!compare_labels(m, ref, runs, COUNT, text, sizeof(text)-1, 1)) return false;
        }
    }
    return ui_metal_test_label_builds(m) - start > 48 * COUNT && beak_flat_refusals(m) > 0;
}

static bool check_label_limits(void) {
    UiMetal *m = ui_metal_create(NULL, 256, 96, 1, true);
    UiMetal *ref = ui_metal_create(NULL, 256, 96, 1, true);
    bool ok = false;
    if (m && ref) {
        const uint8_t features[] = "-liga";
        beak_skip_flats(ref);
        ok = ui_metal_set_face_features(m, 4, features, sizeof(features)-1) &&
             ui_metal_set_face_features(ref, 4, features, sizeof(features)-1) &&
             label_transitions(m, ref) && label_pressure(m, ref);
        if (!ok) fprintf(stderr, "label cache check failed: bytes=%llu limit misses=%llu\n",
                         (unsigned long long)beak_flat_bytes(m), (unsigned long long)beak_flat_refusals(m));
    }
    if (m) ui_metal_destroy(m);
    if (ref) ui_metal_destroy(ref);
    return ok;
}

static bool check_label_replay(void) {
    UiMetal *m = ui_metal_create(NULL, 256, 96, 1, true);
    if (!m) return false;
    const uint8_t features[] = "-liga";
    TextRun t = run(20, 32, 200, 30, 1, 6, 16, 4);
    bool ok = ui_metal_set_face_features(m, 4, features, sizeof(features) - 1)
        && check_label(m, t, false) && check_label(m, t, false);
    t.rect[1] += 13.25f;
    ok = ok && check_label(m, t, true);
    TextRun c = t;
    c.clip = (blood_f32x4){ 46, 32, 60, 30 };
    ok = ok && check_label(m, c, false);
    c = t;
    c.rect[2] = 24;
    ok = ok && check_label(m, c, false);
    c = t;
    c.shift[0] = 1.0f;
    ok = ok && check_label(m, c, false);
    c = t;
    c.rgba[0] = 254;
    ok = ok && check_label(m, c, false);
    c = t;
    c.align |= 0x04u; // UI_RUN_TRIM_CAP uses a different outline weight.
    ok = ok && check_label(m, c, false) && check_label(m, t, false)
        && check_label(m, t, true);
    // Moving runs have fractional positions in both dimensions.
    // They must change phase without inheriting snapped positions.
    c = t;
    c.rect[0] += 0.36f;
    c.loose = 1.0f;
    ok = ok && check_label(m, c, false);
    for (unsigned i = 0; ok && i < 32; ++i) {
        c.rect[1] = 15.375f + (float)i * (1.0f / 7.0f);
        ok = check_label(m, c, true);
    }
    c.loose = 0.5f;
    ok = ok && check_label(m, c, false);
    c.loose = 0.0f;
    ok = ok && check_label(m, c, false) && check_label(m, c, true);
    c.loose = 1.0f;
    ok = ok && check_label(m, c, false) && check_label(m, c, true);
    c.clip = (blood_f32x4){ 46.5f, 15, 60, 30 };
    ok = ok && check_label(m, c, false);
    // One word can appear in several columns. Its Core Text layout
    // stays the same, but the raster bin and fractional x can differ.
    const uint8_t bytes[] = "Xbeacon";
    TextRun columns[] = { run(20, 2, 200, 30, 0, 1, 16, 4), t, t };
    columns[1].rect[2] = columns[2].rect[2] = 100;
    columns[1].rect[0] = 12.0f;
    columns[2].rect[0] = 134.25f;
    columns[1].loose = columns[2].loose = 1.0f;
    for (unsigned i = 0; ok && i < 12; ++i) {
        uint64_t before = beak_full_labels(m);
        columns[1].rect[1] = columns[2].rect[1] = 30 + (float)i * (1.0f / 7.0f);
        ok = ui_metal_render(m, NULL, 0, columns, 3, bytes, sizeof(bytes) - 1,
                             NULL, 0, NULL, 0, false, 0);
        if (i > 2) ok = ok && beak_full_labels(m) == before + 2;
    }
    ui_metal_destroy(m);
    return ok && check_label_limits();
}
