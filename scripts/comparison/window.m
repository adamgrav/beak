// Optional observer for the three test programs on a virtual display.
// Send only timing metadata to stderr. Never retain a frame or inspect another window.
#import <AppKit/AppKit.h>
#import <CoreMedia/CoreMedia.h>
#import <QuartzCore/CABase.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <mach/mach_time.h>
#include <unistd.h>
#ifdef BEAK_FIRST_KEY
#include "first_key.h"
#endif

@interface BeakWindowReceipts : NSObject <SCStreamOutput, SCStreamDelegate>
@property(nonatomic, strong) SCStream *stream;
@end

@implementation BeakWindowReceipts
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    fprintf(stderr, "OBS stopped %ld\n", (long)error.code);
}
- (void)stream:(SCStream *)stream
    didOutputSampleBuffer:(CMSampleBufferRef)sample
                   ofType:(SCStreamOutputType)type {
    if (type != SCStreamOutputTypeScreen || !CMSampleBufferIsValid(sample) ||
        !CMSampleBufferGetImageBuffer(sample))
        return;
    CFArrayRef a = CMSampleBufferGetSampleAttachmentsArray(sample, false);
    if (!a || CFArrayGetCount(a) != 1)
        return;
    NSDictionary *frame = (__bridge NSDictionary *)CFArrayGetValueAtIndex(a, 0);
    NSNumber *status = frame[SCStreamFrameInfoStatus];
    NSNumber *ticks = frame[SCStreamFrameInfoDisplayTime];
    if (!status || status.integerValue != SCFrameStatusComplete || !ticks.unsignedLongLongValue)
        return;
    mach_timebase_info_data_t timebase;
    if (mach_timebase_info(&timebase) != KERN_SUCCESS)
        return;
    double display = ticks.unsignedLongLongValue * (1e-9 * timebase.numer / timebase.denom);
#ifdef BEAK_FIRST_KEY
    recordLine(sample, display, CACurrentMediaTime());
#else
    fprintf(stderr, "COMPOSITOR %.9f %.9f\n", display, CACurrentMediaTime());
#endif
}
@end

static BeakWindowReceipts *observer;
static void attach(NSWindow *w, unsigned attempts) {
    CGWindowID wanted = (CGWindowID)w.windowNumber;
    [SCShareableContent getCurrentProcessShareableContentWithCompletionHandler:^(
                            SCShareableContent *content, NSError *error) {
        for (SCWindow *item in content.windows) {
            if (item.windowID != wanted || item.owningApplication.processID != getpid())
                continue;
            SCStreamConfiguration *cfg = [SCStreamConfiguration new];
            cfg.showsCursor = NO;
#ifdef BEAK_FIRST_KEY
            cfg.pixelFormat = kCVPixelFormatType_32BGRA;
            // SCWindow can still report an intermediate size during the
            // opening animation. Sample the restored fixture at its fixed
            // 1x geometry so the letter controls and trials have one scale.
            cfg.width = 1180;
            cfg.height = 760;
#else
            cfg.width = (size_t)round(item.frame.size.width);
            cfg.height = (size_t)round(item.frame.size.height);
#endif
            cfg.ignoreShadowsSingleWindow = YES;
            cfg.capturesAudio = NO;
            cfg.minimumFrameInterval = CMTimeMake(1, 120);
            cfg.queueDepth = 4;
            SCContentFilter *filter =
                [[SCContentFilter alloc] initWithDesktopIndependentWindow:item];
            SCStream *stream = [[SCStream alloc] initWithFilter:filter
                                                  configuration:cfg
                                                       delegate:observer];
            observer.stream = stream;
            dispatch_queue_t q =
                dispatch_queue_create("beak.measure.own-window", DISPATCH_QUEUE_SERIAL);
            NSError *err = nil;
            if (![stream addStreamOutput:observer
                                    type:SCStreamOutputTypeScreen
                      sampleHandlerQueue:q
                                   error:&err]) {
                fprintf(stderr, "OBS output %ld\n", (long)err.code);
                return;
            }
            fprintf(stderr, "OBS request %.9f %zu %zu %u\n", CACurrentMediaTime(), cfg.width,
                    cfg.height, (unsigned)wanted);
            [stream startCaptureWithCompletionHandler:^(NSError *problem) {
                fprintf(stderr, "OBS start %.9f %ld\n", CACurrentMediaTime(), (long)problem.code);
            }];
            return;
        }
        if (attempts > 0) {
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 10000000), dispatch_get_main_queue(), ^{
                attach(w, attempts - 1);
            });
        } else {
            fprintf(stderr, "OBS no test window %ld\n", (long)error.code);
        }
    }];
}

__attribute__((constructor)) static void start_window_observer(void) {
    if (!getenv("LAB_WINDOW_SAMPLES") || !getenv("LAB_SCRIPT") || !getenv("BEAK_STATE"))
        return;
    unsetenv("DYLD_INSERT_LIBRARIES");
    @autoreleasepool {
        NSString *name = NSProcessInfo.processInfo.arguments.firstObject.lastPathComponent;
        if (![@[ @"blood", @"rust", @"rust-tuned", @"blood-next" ] containsObject:name])
            return;
#ifdef BEAK_FIRST_KEY
        if (!armKeyTest())
            return;
#endif
        [NSNotificationCenter.defaultCenter
            addObserverForName:NSWindowDidChangeOcclusionStateNotification
                        object:nil
                         queue:nil
                    usingBlock:^(NSNotification *note) {
                        NSWindow *w = note.object;
                        if (observer || !(w.occlusionState & NSWindowOcclusionStateVisible) ||
                            w.level != NSNormalWindowLevel || w.frame.size.width < 600 ||
                            w.frame.size.height < 320)
                            return;
                        fprintf(stderr, "OBS visible %.9f\n", CACurrentMediaTime());
                        observer = [BeakWindowReceipts new];
                        attach(w, 12);
                    }];
    }
}
