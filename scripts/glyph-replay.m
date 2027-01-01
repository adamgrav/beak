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
    return ok;
}
