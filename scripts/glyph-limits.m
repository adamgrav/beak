// Included only in the temporary instrumented renderer. Account for the
// actual arrays, independently of the size recorded by each cache entry.
uint64_t beak_flat_bytes(UiMetal *m) {
    size_t total = 0;
    for (size_t s = 0; s < LABEL_SETS; ++s) {
        for (size_t i = 0; i < LABEL_WAYS; ++i) {
            Label *l = &m->labels[s][i];
            FlatLine *lines[] = { l->line_flat, l->trunc_flat };
            for (size_t j = 0; j < 2; ++j) {
                FlatLine *f = lines[j];
                if (!f) continue;
                size_t bytes = sizeof(*f) + f->run_count * sizeof(FlatRun);
                for (uint32_t r = 0; r < f->run_count; ++r)
                    bytes += f->runs[r].count * sizeof(FlatGlyph);
                if (f->others) bytes += EXTRA_POSITIONS * sizeof(FlatView);
                for (size_t k = 0; k <= (f->others ? EXTRA_POSITIONS : 0); ++k) {
                    const FlatView *v = k ? &f->others[k-1] : &f->primary;
                    if (v->glyphs) {
                        if (!f->simple || !v->count || v->count > f->runs[0].count) abort();
                        bytes += f->runs[0].count * sizeof(GlyphInst);
                    }
                }
                if (bytes != f->bytes) abort();
                total += bytes;
            }
        }
    }
    if (total != m->flat_bytes || total > FLAT_CACHE_MAX_BYTES) abort();
    return total;
}

void beak_skip_flats(UiMetal *m) { m->test_skip_flats = true; }
uint64_t beak_flat_refusals(UiMetal *m) { return m->test_refusals; }

// Evict even the most recently used face. Rebuilds must use retained
// fonts and never confuse a stale font id with its replacement.
bool beak_cycle_faces(UiMetal *m) {
    for (uint32_t i = 0; i < FONT_ID_CAP + 32; ++i) {
        CTFontRef f = CTFontCreateWithName(CFSTR("Menlo"), 9 + i / 32.0, NULL);
        if (!f) return false;
        uint32_t got = font_id_for_ctfont(m, f);
        CFRelease(f);
        if (!got) return false;
    }
    return m->font_id_count == FONT_ID_CAP && m->next_font_id > FONT_ID_CAP;
}
