// Optional synthetic startup fixture. Only the test application's own window receives events.
// Only the first editor line and a small margin around it are recorded, as brightness samples.
#import <CoreVideo/CoreVideo.h>
#include <stdio.h>
#include <string.h>

static FILE *recording;
static __weak NSWindow *testWindow;
static int delay_ms;

static void sendFirstCharacter(NSWindow *w) {
    if (!w || !w.keyWindow || w != testWindow || !w.firstResponder) {
        fprintf(stderr, "KEY lost focus\n");
        return;
    }
    fprintf(stderr, "KEY sent %.9f %ld\n", CACurrentMediaTime(), w.windowNumber);
    double t = NSProcessInfo.processInfo.systemUptime;
    for (unsigned i = 0; i < 2; i++) {
        NSEvent *event = [NSEvent keyEventWithType:i ? NSEventTypeKeyUp : NSEventTypeKeyDown
                                        location:NSZeroPoint
                                   modifierFlags:0
                                       timestamp:t
                                    windowNumber:w.windowNumber
                                         context:nil
                                      characters:@"a"
                     charactersIgnoringModifiers:@"a"
                                       isARepeat:NO
                                         keyCode:0];
        [NSApp postEvent:event atStart:NO];
    }
}

static bool armKeyTest(void) {
    const char *delay = getenv("LAB_FIRST_KEY");
    const char *file = getenv("LAB_STRIPS");
    if (!delay || !file || !strstr(file, "/keystroke/") || !strstr(file, "/strips.dat"))
        return false;
    delay_ms = atoi(delay);
    if (delay_ms < -1 || delay_ms > 1250 || !(recording = fopen(file, "wx")))
        return false;
    [NSNotificationCenter.defaultCenter
        addObserverForName:NSWindowDidBecomeKeyNotification
                    object:nil
                     queue:nil
                usingBlock:^(NSNotification *note) {
                    NSWindow *w = note.object;
                    if (testWindow || w.level != NSNormalWindowLevel || w.frame.size.width < 600 ||
                        w.frame.size.height < 320)
                        return;
                    testWindow = w;
                    fprintf(stderr, "KEY focus %.9f %ld\n", CACurrentMediaTime(), w.windowNumber);
                    if (delay_ms < 0)
                        return;
                    if (delay_ms == 0) {
                        sendFirstCharacter(w);
                        return;
                    }
                    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, delay_ms * NSEC_PER_MSEC),
                                   dispatch_get_main_queue(), ^{
                                       sendFirstCharacter(w);
                                   });
                }];
    return true;
}

static void recordLine(CMSampleBufferRef sample, double display) {
    static unsigned samples = 0;
    CVPixelBufferRef buffer = CMSampleBufferGetImageBuffer(sample);
    if (!recording || ++samples > 200 ||
        CVPixelBufferGetPixelFormatType(buffer) != kCVPixelFormatType_32BGRA ||
        CVPixelBufferGetWidth(buffer) < 704 || CVPixelBufferGetHeight(buffer) < 136 ||
        CVPixelBufferLockBaseAddress(buffer, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        fprintf(stderr, "KEY missing strip\n");
        return;
    }
    uint8_t line[60][340];
    const uint8_t *base = CVPixelBufferGetBaseAddress(buffer);
    size_t stride = CVPixelBufferGetBytesPerRow(buffer);
    for (unsigned y = 0; y < 60; y++) {
        const uint8_t *px = base + (76 + y) * stride + 364 * 4;
        for (unsigned x = 0; x < 340; x++, px += 4)
            line[y][x] = MAX(px[0], MAX(px[1], px[2]));
    }
    CVPixelBufferUnlockBaseAddress(buffer, kCVPixelBufferLock_ReadOnly);
    if (fwrite(line, 1, sizeof(line), recording) != sizeof(line) || fflush(recording) != 0) {
        fprintf(stderr, "KEY write error\n");
        return;
    }
    fprintf(stderr, "KEY strip %.9f %u\n", display, samples);
}
