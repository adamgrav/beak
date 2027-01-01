// Test-only event player. Linked only into instrumented local comparison builds.
// All events use the test app's own queue. Captures are restricted to its own window.
#import <AppKit/AppKit.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <libproc.h>
#include <sys/resource.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#import <QuartzCore/CABase.h>
#import <objc/runtime.h>
// Verify launch ownership on the main thread at the end of the run. The
// drawable hook itself can execute on a worker. Do not retain windows or
// layers across the measurement or inspect NSView from the worker.
static __weak CAMetalLayer *bootLayer;
static __weak NSWindow *bootKey, *bootVisible;
static double bootRequest;
static BOOL belongsTo(CALayer *layer, NSView *view) {
    for (CALayer *p = layer; p; p = p.superlayer)
        if (p == view.layer)
            return YES;
    for (NSView *child in view.subviews)
        if (belongsTo(layer, child))
            return YES;
    return NO;
}
static void checkLaunch(NSWindow *w) {
    CAMetalLayer *layer;
    double start;
    @synchronized([CAMetalLayer class]) {
        layer = bootLayer;
        start = bootRequest;
    }
    fprintf(stderr, "LAB owner %.9f %ld %d %d %d\n", start, w.windowNumber,
            (int)belongsTo(layer, w.contentView), (int)(bootKey == w), (int)(bootVisible == w));
}
static BOOL timing;
static void watchFrames(void) {
    if (timing || !getenv("LAB_TIMING"))
        return;
    timing = YES;
    Class cls = [CAMetalLayer class];
    SEL next = @selector(nextDrawable);
    Method method = class_getInstanceMethod(cls, next);
    id<CAMetalDrawable> (*get)(id, SEL) = (void *)method_getImplementation(method);
    IMP hook = imp_implementationWithBlock(^id<CAMetalDrawable>(CAMetalLayer *layer) {
        double requested = CACurrentMediaTime();
        id<CAMetalDrawable> d = get(layer, next);
        if (d && layer.drawableSize.width > 600) {
            double obtained = CACurrentMediaTime();
            [d addPresentedHandler:^(id<MTLDrawable> shown) {
                fprintf(stderr, "FRAME %.9f %.9f %.9f %.9f\n", requested, obtained,
                        shown.presentedTime, CACurrentMediaTime());
            }];
        }
        return d;
    });
    class_replaceMethod(cls, next, hook, method_getTypeEncoding(method));
    // Probe the same queue type as the test app to observe completed GPU submissions.
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    id<MTLCommandQueue> queue = [device newCommandQueue];
    id<MTLCommandBuffer> sample = [queue commandBuffer];
    cls = object_getClass(sample);
    SEL submit = @selector(commit);
    method = class_getInstanceMethod(cls, submit);
    void (*commit)(id, SEL) = (void *)method_getImplementation(method);
    hook = imp_implementationWithBlock(^(id<MTLCommandBuffer> buffer) {
        double before = CACurrentMediaTime();
        [buffer addCompletedHandler:^(id<MTLCommandBuffer> finished) {
            fprintf(stderr, "GPU %.9f %.9f %.9f\n", before, finished.GPUStartTime,
                    finished.GPUEndTime);
        }];
        commit(buffer, submit);
    });
    class_replaceMethod(cls, submit, hook, method_getTypeEncoding(method));
    fprintf(stderr, "LAB display %ld Hz power %d thermal %ld\n",
            NSScreen.mainScreen.maximumFramesPerSecond,
            NSProcessInfo.processInfo.lowPowerModeEnabled,
            (long)NSProcessInfo.processInfo.thermalState);
}

#import <objc/runtime.h>
#import <mach/mach_time.h>
// CGEvent-based wheels have no associated NSWindow. Give just these test events
// the same local coordinates and destination that AppKit supplies to a real one.
static char wheelWindow, wheelPoint;
static void routeWheel(NSEvent *event, NSWindow *w, NSPoint p) {
    static Class routed;
    if (!routed) {
        Class original = object_getClass(event);
        routed = objc_allocateClassPair(original, "BeakTestWheel", 0);
        class_addMethod(routed, @selector(window),
                        imp_implementationWithBlock(^NSWindow *(NSEvent *e) {
                            return objc_getAssociatedObject(e, &wheelWindow);
                        }),
                        "@@:");
        class_addMethod(routed, @selector(windowNumber),
                        imp_implementationWithBlock(^NSInteger(NSEvent *e) {
                            return [e window].windowNumber;
                        }),
                        "q@:");
        class_addMethod(routed, @selector(locationInWindow),
                        imp_implementationWithBlock(^NSPoint(NSEvent *e) {
                            return [objc_getAssociatedObject(e, &wheelPoint) pointValue];
                        }),
                        "{CGPoint=dd}@:");
        objc_registerClassPair(routed);
    }
    objc_setAssociatedObject(event, &wheelWindow, w, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    objc_setAssociatedObject(event, &wheelPoint, [NSValue valueWithPoint:p],
                             OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    object_setClass(event, routed);
}
// NSApp recreates scroll events when posting, losing a synthetic window. Send
// markers instead and deliver the corresponding wheel during test dequeue.
static NSMutableDictionary<NSNumber *, NSEvent *> *wheels;
static int wheelsDelivered;
static void prepareWheels(void) {
    if (wheels)
        return;
    wheels = [NSMutableDictionary new];
    const BOOL respond = getenv("LAB_RESPONDER") != NULL;
    const BOOL consume = respond && getenv("LAB_CONSUME") != NULL;
    SEL sel = @selector(nextEventMatchingMask:untilDate:inMode:dequeue:);
    Class app = object_getClass(NSApp);
    Method method = class_getInstanceMethod(app, sel);
    NSEvent *(*nextEvent)(id, SEL, NSEventMask, NSDate *, NSString *, BOOL) =
        (void *)method_getImplementation(method);
    IMP playback = imp_implementationWithBlock(
        ^NSEvent *(id self, NSEventMask mask, NSDate *end, NSString *mode, BOOL remove) {
            NSEvent *e = nextEvent(self, sel, mask, end, mode, remove);
            if (e.type == NSEventTypeApplicationDefined && e.subtype == 15218) {
                NSEvent *wheel = wheels[@(e.data1)];
                if (wheel) {
                    if (remove) {
                        wheelsDelivered++;
                        [wheels removeObjectForKey:@(e.data1)];
                    }
                    static int n;
                    if (++n == 1)
                        fprintf(stderr, "LAB dequeued %d window %ld at %.1f,%.1f dy %.1f\n", n,
                                wheel.window.windowNumber, wheel.locationInWindow.x,
                                wheel.locationInWindow.y, wheel.scrollingDeltaY);
                    if (n == 1)
                        fprintf(stderr, "LAB wheel-route %s\n",
                                consume ? "consume" : respond ? "marker" : "native");
                    if (respond) {
                        NSView *surface = [wheel.window.contentView hitTest:wheel.locationInWindow];
                        if (n == 1)
                            fprintf(stderr, "LAB responder %s\n",
                                    NSStringFromClass(surface.class).UTF8String);
                        if (remove)
                            [surface scrollWheel:wheel];
                        // Sensitivity control. Suppress the extra marker that
                        // normally returns to the Rust host after delivery.
                        if (remove && consume)
                            return nil;
                        return e;
                    }
                    return wheel;
                }
            }
            return e;
        });
    class_replaceMethod(app, sel, playback, method_getTypeEncoding(method));
}
#include <stdatomic.h>
static _Atomic int captures;
static double firstCapture;
static void snapshot(NSWindow *w, NSString *name) {
    if (atomic_load(&captures) > 0) {
        fprintf(stderr, "LAB skipped busy capture\n");
        return;
    }
    atomic_fetch_add(&captures, 1);
    firstCapture = CACurrentMediaTime();
    CGWindowID wanted = (CGWindowID)w.windowNumber;
    CGFloat scale = w.backingScaleFactor;
    [SCShareableContent getCurrentProcessShareableContentWithCompletionHandler:^(
                            SCShareableContent *content, NSError *error) {
        for (SCWindow *s in content.windows) {
            if (s.windowID != wanted || s.owningApplication.processID != getpid())
                continue;
            SCStreamConfiguration *cfg = [SCStreamConfiguration new];
            cfg.width = round(s.frame.size.width * scale);
            cfg.height = round(s.frame.size.height * scale);
            cfg.showsCursor = NO;
            cfg.ignoreShadowsSingleWindow = YES;
            SCContentFilter *f = [[SCContentFilter alloc] initWithDesktopIndependentWindow:s];
            [SCScreenshotManager
                captureImageWithFilter:f
                         configuration:cfg
                     completionHandler:^(CGImageRef img, NSError *err) {
                         @autoreleasepool {
                             @try {
                                 if (!img) {
                                     fprintf(stderr, "LAB capture error %s\n",
                                             err.localizedDescription.UTF8String);
                                     return;
                                 }
                                 NSBitmapImageRep *bitmap =
                                     [[NSBitmapImageRep alloc] initWithCGImage:img];
                                 NSData *data =
                                     [bitmap representationUsingType:NSBitmapImageFileTypePNG
                                                          properties:@{}];
                                 BOOL ok = [data writeToFile:name atomically:YES];
                                 fprintf(stderr, "LAB captured %s %d\n",
                                         name.lastPathComponent.UTF8String, ok);
                             } @finally {
                                 atomic_fetch_sub(&captures, 1);
                             }
                         }
                     }];
            return;
        }
        atomic_fetch_sub(&captures, 1);
        fprintf(stderr, "LAB no matching window %s\n", error.localizedDescription.UTF8String);
    }];
}
static NSArray<NSString *> *steps;
static int indexOfStep;
static double next;
static int attempts;
static int repeatStep, cycle, cycleLimit;
static double firstCycle;
static double now(void) { return CACurrentMediaTime(); }
static NSWindow *target(void) {
    for (NSWindow *w in NSApp.orderedWindows)
        if (w.visible && w.frame.size.width > 410 && w.frame.size.height > 260 &&
            w.level == NSNormalWindowLevel)
            return w;
    return nil;
}
static void mark(NSString *label, NSWindow *w) {
    struct rusage_info_v6 u = {0};
    int status = proc_pid_rusage(getpid(), RUSAGE_INFO_V6, (rusage_info_t *)&u);
    if (status)
        proc_pid_rusage(getpid(), RUSAGE_INFO_V4, (rusage_info_t *)&u);
    struct rusage ru = {0};
    getrusage(RUSAGE_SELF, &ru);
    long long cpu = (long long)(ru.ru_utime.tv_sec + ru.ru_stime.tv_sec) * 1000000 +
                    ru.ru_utime.tv_usec + ru.ru_stime.tv_usec;
    fprintf(stderr, "LAB cpu %s %d %lld %llu %llu %llu %llu %llu %llu %llu %llu\n",
            label.UTF8String, status, cpu, u.ri_user_ptime, u.ri_system_ptime, u.ri_pinstructions,
            u.ri_pcycles, u.ri_energy_nj, u.ri_penergy_nj, u.ri_child_user_time,
            u.ri_child_system_time);
    fprintf(stderr, "LAB meter %s %d %lu %llu %llu %llu %llu\n", label.UTF8String, wheelsDelivered,
            (unsigned long)wheels.count, u.ri_pkg_idle_wkups, u.ri_interrupt_wkups,
            u.ri_diskio_bytesread, u.ri_diskio_byteswritten);
    fprintf(stderr, "LAB mark %s %.9f %llu %llu %llu %llu %llu %llu %llu %d %d %d %.1f\n",
            label.UTF8String, now(), u.ri_instructions, u.ri_cycles, u.ri_user_time,
            u.ri_system_time, u.ri_phys_footprint, u.ri_lifetime_max_phys_footprint,
            u.ri_billed_energy, (int)!!(w.occlusionState & NSWindowOcclusionStateVisible),
            (int)w.frame.size.width, (int)w.frame.size.height, w.backingScaleFactor);
}
static void post(NSEvent *event) {
    if (event)
        [NSApp postEvent:event atStart:NO];
}
static void tick(void);
static void later(double delay) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(delay * 1.e9)),
                   dispatch_get_main_queue(), ^{
                       tick();
                   });
}
static void tick(void) {
    @autoreleasepool {
        if (indexOfStep >= steps.count)
            return;
        static __weak NSWindow *parked, *pinnedWindow;

        NSWindow *w = parked ?: pinnedWindow ?: target();
        if (!w) {
            if (++attempts < 500)
                later(.025);
            else
                fprintf(stderr, "LAB no test window\n");
            return;
        }
        if (next == 0) {
            // Install before posting the first wheel, including when a wait is
            // already inside the original nextEvent implementation.
            for (NSString *s in steps)
                if ([s hasPrefix:@"scroll "]) {
                    prepareWheels();
                    break;
                }

            watchFrames();
            next = now();
        }
        // ScreenCaptureKit and PNG encoding finish asynchronously. Do not
        // change the window or quit until the requested capture is stored.
        if (atomic_load(&captures) && ![steps[indexOfStep] hasPrefix:@"wait "]) {
            if (now() - firstCapture < 5.0) {
                later(.025);
                return;
            }
            if (firstCapture > 0)
                fprintf(stderr, "LAB capture timeout\n");
            firstCapture = 0;
        }
        NSString *line = steps[indexOfStep++];
        NSArray<NSString *> *args = [line componentsSeparatedByString:@" "];
        NSString *op = args[0];
        double delay = 0;
        double t = NSProcessInfo.processInfo.systemUptime;
        if (timing && ([op isEqual:@"key"] || [op isEqual:@"scroll"] || [op isEqual:@"click"]))
            fprintf(stderr, "INPUT %s %.9f %.9f\n", op.UTF8String, next, now());
        if ([op isEqual:@"wait"]) {
            delay = args[1].doubleValue / 1000.;
            next = now();
        } else if ([op isEqual:@"pace"]) {
            delay = args[1].doubleValue / 1000.;
        } else if ([op isEqual:@"mark"]) {
            // Single-window performance traces. Re-enumerating every
            // NSWindow twice per input distorts both CPU and wake counts.
            if ([args[1] isEqual:@"start"])
                pinnedWindow = w;
            mark(args[1], w);
            if ([args[1] isEqual:@"finish"])
                pinnedWindow = nil;
        } else if ([op isEqual:@"size"]) {
            NSRect frame = w.frame;
            frame.size = NSMakeSize(args[1].doubleValue, args[2].doubleValue);
            [w setFrame:frame display:YES animate:NO];
            [w center];
        } else if ([op isEqual:@"park"]) {
            parked = w;
            [w orderOut:nil];
        } else if ([op isEqual:@"unpark"]) {
            [w orderFrontRegardless];
            parked = nil;
        } else if ([op isEqual:@"show"]) {
            [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
            [NSApp deactivate];
            [w orderFrontRegardless];
        } else if ([op isEqual:@"corner"]) {
            NSRect frame = w.screen.visibleFrame;
            [w setFrameTopLeftPoint:NSMakePoint(NSMaxX(frame) - w.frame.size.width, NSMaxY(frame))];
            [w orderFrontRegardless];
        } else if ([op isEqual:@"front"]) {
            [w orderFrontRegardless];
        } else if ([op isEqual:@"shot"])
            snapshot(w, [[NSString stringWithUTF8String:getenv("LAB_SCRIPT")]
                                .stringByDeletingLastPathComponent
                            stringByAppendingPathComponent:@"end.png"]);
        else if ([op isEqual:@"key"]) {
            if (![line isEqualToString:@"key 0 a"])
                abort();
            NSString *str = @"a", *unmodified = str;
            NSUInteger flags = 0;
            for (int i = 0; i < 2; i++)
                post([NSEvent keyEventWithType:i ? NSEventTypeKeyUp : NSEventTypeKeyDown
                                       location:NSZeroPoint
                                  modifierFlags:flags
                                      timestamp:t
                                   windowNumber:w.windowNumber
                                        context:nil
                                     characters:str
                    charactersIgnoringModifiers:unmodified
                                      isARepeat:NO
                                        keyCode:args[1].intValue]);
        } else if ([op isEqual:@"click"] || [op isEqual:@"move"] || [op isEqual:@"down"] ||
                   [op isEqual:@"drag"] || [op isEqual:@"up"] || [op isEqual:@"scroll"]) {
            NSPoint p = NSMakePoint(args[1].doubleValue, w.frame.size.height - args[2].doubleValue);
            if ([op isEqual:@"scroll"]) {
                BOOL across = args.count == 5 && [args[4] isEqual:@"across"];
                CGEventRef e = across ? CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitPixel,
                                                                      2, 0, -args[3].intValue)
                                      : CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitPixel,
                                                                      1, -args[3].intValue);
                NSPoint screen = [w convertPointToScreen:p];
                screen.y = NSScreen.screens.firstObject.frame.size.height - screen.y;
                CGEventSetLocation(e, screen);
                if (args.count >= 5) {
                    if ([args[4] isEqual:@"cmd"])
                        CGEventSetFlags(e, kCGEventFlagMaskCommand);
                    if ([args[4] isEqual:@"ctrl"])
                        CGEventSetFlags(e, kCGEventFlagMaskControl);
                }
                CGEventSetIntegerValueField(e, kCGMouseEventWindowUnderMousePointer,
                                            w.windowNumber);
                CGEventSetIntegerValueField(
                    e, kCGMouseEventWindowUnderMousePointerThatCanHandleThisEvent, w.windowNumber);
                NSEvent *event = [NSEvent eventWithCGEvent:e];
                routeWheel(event, w, p);
                static BOOL told;
                if (!told) {
                    fprintf(stderr, "LAB scroll %ld target %ld delta %.3f precise %d\n",
                            event.windowNumber, w.windowNumber, event.scrollingDeltaY,
                            event.hasPreciseScrollingDeltas);
                    told = YES;
                }
                prepareWheels();
                wheels[@(indexOfStep)] = event;
                post([NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                        location:p
                                   modifierFlags:0
                                       timestamp:t
                                    windowNumber:w.windowNumber
                                         context:nil
                                         subtype:15218
                                           data1:indexOfStep
                                           data2:0]);
                CFRelease(e);
            } else {
                NSEventType kind = [op isEqual:@"move"]   ? NSEventTypeMouseMoved
                                   : [op isEqual:@"up"]   ? NSEventTypeLeftMouseUp
                                   : [op isEqual:@"drag"] ? NSEventTypeLeftMouseDragged
                                                          : NSEventTypeLeftMouseDown;
                int clicks =
                    ([op isEqual:@"click"] && args.count > 3 && [args[3] isEqual:@"twice"]) ? 2 : 1;
                NSUInteger flags =
                    args.count > 3 && [args[3] isEqual:@"alt"] ? NSEventModifierFlagOption : 0;
                for (int click = 1; click <= clicks; click++)
                    for (int i = 0; i < ([op isEqual:@"click"] ? 2 : 1); i++)
                        post([NSEvent mouseEventWithType:i ? NSEventTypeLeftMouseUp : kind
                                                location:p
                                           modifierFlags:flags
                                               timestamp:t
                                            windowNumber:w.windowNumber
                                                 context:nil
                                             eventNumber:indexOfStep
                                              clickCount:click
                                                pressure:1]);
            }
        } else if ([op isEqual:@"cycles"]) {
            // Keep the live script the same size for a minute and for a full day.
            // Reuse a wheel identifier only after the previous cycle has drained.
            cycleLimit = args[1].intValue;
            const char *seconds = getenv("LAB_APP_SOAK");
            if (!seconds || cycleLimit < 2 || cycleLimit > 8640 ||
                atoi(seconds) != 10 * cycleLimit || repeatStep)
                abort();
            repeatStep = indexOfStep;
            firstCycle = now();
        } else if ([op isEqual:@"cycle"]) {
            if (!repeatStep || cycle >= cycleLimit || wheels.count) {
                fprintf(stderr, "LAB incomplete cycle %d\n", cycle + 1);
                return;
            }
            mark([NSString stringWithFormat:@"cycle%d", ++cycle], w);
            if (cycle < cycleLimit)
                indexOfStep = repeatStep;
            // Relative dispatch delays compound over thousands of edits. Allow
            // the rest interval, never the number of events, to absorb drift.
            next = firstCycle + 10.0 * cycle;
        } else if ([op isEqual:@"quit"]) {
            if (getenv("LAB_BOOT"))
                checkLaunch(w);
            mark(@"end", w);
            [NSApp terminate:nil];
            return;
        }
        // Combine the input and its pacing directive in one dispatch.
        if (pinnedWindow && delay == 0 && indexOfStep < steps.count &&
            [steps[indexOfStep] hasPrefix:@"pace "]) {
            delay = [steps[indexOfStep++] substringFromIndex:5].doubleValue / 1000.;
        }
        next += delay;
        if (next < now() - .15)
            next = now();
        later(fmax(0, next - now()));
    }
}
__attribute__((constructor)) static void install_test_driver(void) {
    if (!getenv("LAB_SCRIPT") || !getenv("BEAK_STATE"))
        return;
    if (getenv("LAB_BOOT")) {
        @autoreleasepool {
            fprintf(stderr, "BOOT constructor %.9f\n", now());
            Class cls = [CAMetalLayer class];
            SEL sel = @selector(nextDrawable);
            Method meth = class_getInstanceMethod(cls, sel);
            id<CAMetalDrawable> (*get)(id, SEL) = (void *)method_getImplementation(meth);
            IMP imp = imp_implementationWithBlock(^id<CAMetalDrawable>(CAMetalLayer *layer) {
                double start = now();
                id<CAMetalDrawable> d = get(layer, sel);
                if (d && layer.drawableSize.width > 600) {
                    double end = now();
                    @synchronized([CAMetalLayer class]) {
                        if (!bootRequest || start < bootRequest) {
                            bootLayer = layer;
                            bootRequest = start;
                        }
                    }
                    [d addPresentedHandler:^(id<MTLDrawable> s) {
                        fprintf(stderr, "BOOT drawable %.9f %.9f %.9f %.9f\n", start, end,
                                s.presentedTime, now());
                    }];
                }
                return d;
            });
            class_replaceMethod(cls, sel, imp, method_getTypeEncoding(meth));
            for (NSString *n in @[
                     NSApplicationWillFinishLaunchingNotification,
                     NSApplicationDidFinishLaunchingNotification, NSWindowDidBecomeKeyNotification,
                     NSWindowDidChangeOcclusionStateNotification
                 ]) {
                [[NSNotificationCenter defaultCenter]
                    addObserverForName:n
                                object:nil
                                 queue:nil
                            usingBlock:^(NSNotification *note) {
                                if ([note.object isKindOfClass:NSWindow.class]) {
                                    NSWindow *window = note.object;
                                    if (window.frame.size.width > 410 &&
                                        window.frame.size.height > 260) {
                                        if ([note.name isEqual:NSWindowDidBecomeKeyNotification] &&
                                            !bootKey)
                                            bootKey = window;
                                        if ([note.name isEqual:NSWindowDidChangeOcclusionStateNotification] &&
                                            !bootVisible && (window.occlusionState & NSWindowOcclusionStateVisible))
                                            bootVisible = window;
                                        fprintf(stderr, "BOOT %s %.9f %d\n", note.name.UTF8String,
                                                now(),
                                                (int)!!(window.occlusionState &
                                                        NSWindowOcclusionStateVisible));
                                    }
                                } else
                                    fprintf(stderr, "BOOT %s %.9f 0\n", note.name.UTF8String,
                                            now());
                            }];
            }
        }
    }
    @autoreleasepool {
        NSString *path = [NSString stringWithUTF8String:getenv("LAB_SCRIPT")];
        NSString *script = [NSString stringWithContentsOfFile:path
                                                     encoding:NSUTF8StringEncoding
                                                        error:nil];
        steps = [script componentsSeparatedByString:@"\n"];
        later(.1);
    }
}
