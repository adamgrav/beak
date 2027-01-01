// Record exactly one window in a test build, without a desktop, pointer, or audio track.
// No part of this source is linked into either review bundle.
#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <unistd.h>

@interface BeakMovie : NSObject <SCRecordingOutputDelegate, SCStreamDelegate>
@property(nonatomic, strong) SCStream *stream;
@property(nonatomic, strong) SCRecordingOutput *file;
@end

@implementation BeakMovie
- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error {
    fprintf(stderr, "MOVIE failed stream %ld\n", (long)error.code);
}
- (void)recordingOutput:(SCRecordingOutput *)recording didFailWithError:(NSError *)error {
    fprintf(stderr, "MOVIE failed recording %ld\n", (long)error.code);
}
- (void)recordingOutputDidStartRecording:(SCRecordingOutput *)output {
    fprintf(stderr, "MOVIE rolling\n");
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 12500 * NSEC_PER_MSEC),
                   dispatch_get_main_queue(), ^{
                       [self.stream stopCaptureWithCompletionHandler:^(NSError *problem) {
                           if (problem)
                               fprintf(stderr, "MOVIE failed stopping %ld\n", (long)problem.code);
                       }];
                   });
}
- (void)recordingOutputDidFinishRecording:(SCRecordingOutput *)output {
    fprintf(stderr, "MOVIE complete %.3f %ld\n", CMTimeGetSeconds(output.recordedDuration),
            (long)output.recordedFileSize);
}
@end

static BeakMovie *movie;

static void recordWindow(NSURL *url, unsigned attempts) {
    for (NSWindow *w in NSApp.windows) {
        if (w.level != NSNormalWindowLevel || !(w.occlusionState & NSWindowOcclusionStateVisible) ||
            w.frame.size.width != 1180 || w.frame.size.height != 760)
            continue;
        CGWindowID wanted = (CGWindowID)w.windowNumber;
        [SCShareableContent getCurrentProcessShareableContentWithCompletionHandler:^(
                                SCShareableContent *content, NSError *error) {
            for (SCWindow *item in content.windows) {
                if (item.windowID != wanted || item.owningApplication.processID != getpid() ||
                    item.frame.size.width != 1180 || item.frame.size.height != 760)
                    continue;
                SCStreamConfiguration *cfg = [SCStreamConfiguration new];
                cfg.showsCursor = NO;
                cfg.ignoreShadowsSingleWindow = YES;
                cfg.capturesAudio = NO;
                cfg.captureMicrophone = NO;
                cfg.width = 1180;
                cfg.height = 760;
                cfg.minimumFrameInterval = CMTimeMake(1, 30);
                SCContentFilter *filter =
                    [[SCContentFilter alloc] initWithDesktopIndependentWindow:item];
                movie = [BeakMovie new];
                movie.stream = [[SCStream alloc] initWithFilter:filter
                                                  configuration:cfg
                                                       delegate:movie];
                SCRecordingOutputConfiguration *settings = [SCRecordingOutputConfiguration new];
                settings.outputURL = url;
                settings.videoCodecType = AVVideoCodecTypeH264;
                settings.outputFileType = AVFileTypeMPEG4;
                movie.file = [[SCRecordingOutput alloc] initWithConfiguration:settings
                                                                     delegate:movie];
                NSError *err = nil;
                if (![movie.stream addRecordingOutput:movie.file error:&err]) {
                    fprintf(stderr, "MOVIE failed output %ld\n", (long)err.code);
                    return;
                }
                [movie.stream startCaptureWithCompletionHandler:^(NSError *problem) {
                    if (problem)
                        fprintf(stderr, "MOVIE failed starting %ld\n", (long)problem.code);
                }];
                return;
            }
            fprintf(stderr, "MOVIE failed to find matching test window %ld\n", (long)error.code);
        }];
        return;
    }
    if (attempts)
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 25 * NSEC_PER_MSEC),
                       dispatch_get_main_queue(), ^{
                           recordWindow(url, attempts - 1);
                       });
}

__attribute__((constructor)) static void start_demo(void) {
    if (!getenv("LAB_APP_MOVIE") || !getenv("LAB_SCRIPT") || !getenv("BEAK_STATE"))
        return;
    unsetenv("DYLD_INSERT_LIBRARIES");
    @autoreleasepool {
        NSString *name = NSProcessInfo.processInfo.arguments.firstObject.lastPathComponent;
        if (![@[ @"blood", @"rust", @"rust-tuned" ] containsObject:name])
            return;
        NSString *script = [NSString stringWithUTF8String:getenv("LAB_SCRIPT")];
        NSString *path = [script.stringByDeletingLastPathComponent
            stringByAppendingPathComponent:@"review.mp4"];
        if ([NSFileManager.defaultManager fileExistsAtPath:path])
            return;
        NSURL *url = [NSURL fileURLWithPath:path];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 650 * NSEC_PER_MSEC),
                       dispatch_get_main_queue(), ^{
                           recordWindow(url, 100);
                       });
    }
}
