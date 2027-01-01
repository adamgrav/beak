// Open the terminal once from the test program's own menu. Count only our own handles.
#import <AppKit/AppKit.h>
#import <libproc.h>
#include <pthread.h>
#include <malloc/malloc.h>
#include <unistd.h>

static void report(void) {
    struct proc_fdinfo items[4096];
    int bytes = proc_pidinfo(getpid(), PROC_PIDLISTFDS, 0, items, sizeof(items));
    fprintf(stderr, "SOAK handles %.3f %d\n", NSProcessInfo.processInfo.systemUptime,
            bytes > 0 && bytes < (int)sizeof(items) ? (int)(bytes / sizeof(items[0])) : -1);
    static unsigned samples;
    if (samples++ % 6 == 0) {
        malloc_statistics_t stats = {0};
        malloc_zone_statistics(NULL, &stats);
        fprintf(stderr, "SOAK heap %.3f %zu %zu %u\n", NSProcessInfo.processInfo.systemUptime,
                stats.size_in_use, stats.size_allocated, stats.blocks_in_use);
    }
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 5000 * NSEC_PER_MSEC),
                   dispatch_get_main_queue(), ^{
                       report();
                   });
}

__attribute__((constructor)) static void start_soak(void) {
    if (!getenv("LAB_APP_SOAK") || !getenv("LAB_SCRIPT") || !getenv("BEAK_STATE"))
        return;
    unsetenv("DYLD_INSERT_LIBRARIES");
    @autoreleasepool {
        NSString *name = NSProcessInfo.processInfo.arguments.firstObject.lastPathComponent;
        if (![@[ @"blood", @"blood-next", @"rust", @"rust-tuned" ] containsObject:name])
            return;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 2300 * NSEC_PER_MSEC),
                       dispatch_get_main_queue(), ^{
                           if (getenv("LAB_EDITOR_ONLY")) {
                               report();
                               return;
                           }
                           for (NSWindow *w in NSApp.orderedWindows) {
                               if (!w.visible || w.frame.size.width != 1180 ||
                                   w.frame.size.height != 760 || w.level != NSNormalWindowLevel)
                                   continue;
                               NSEvent *event = [NSEvent
                                   keyEventWithType:NSEventTypeKeyDown
                                           location:NSZeroPoint
                                      modifierFlags:NSEventModifierFlagCommand
                                          timestamp:NSProcessInfo.processInfo.systemUptime
                                       windowNumber:w.windowNumber
                                            context:nil
                                         characters:@"j"
                        charactersIgnoringModifiers:@"j"
                                          isARepeat:NO
                                            keyCode:38];
                               BOOL opened = [NSApp.mainMenu performKeyEquivalent:event];
                               fprintf(stderr, "SOAK menu %d\n", opened);
                               report();
                               break;
                           }
                       });
    }
}
