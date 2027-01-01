// Read the first six line numbers of this fixed 2x fixture only, after Metal
// confirms completion. Sampling just before the turn and return keeps this off
// the hot path for most frames. No app API or screen capture is required.
extern int lab_watching(void);
extern void lab_completed(const uint8_t *);
extern void lab_missed(void);
if (!completed) lab_missed();
else if (lab_watching()) {
    if (m->offscreen_tex.width != 2360 || m->offscreen_tex.height != 1520 ||
        m->offscreen_tex.pixelFormat != MTLPixelFormatBGRA8Unorm_sRGB) _exit(87);
    uint8_t strip[80 * 240 * 4];
    [m->offscreen_tex getBytes:strip bytesPerRow:80 * 4
        fromRegion:MTLRegionMake2D(700, 168, 80, 240) mipmapLevel:0];
    lab_completed(strip);
} else lab_completed(NULL);
