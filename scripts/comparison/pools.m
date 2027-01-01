// No visible window, activation, screen capture or input. Only this process is measured.
#import <AppKit/AppKit.h>
#import <malloc/malloc.h>

@interface UiMetalView : NSView
@property (nonatomic, assign) uint64_t shellHandle;
@end

static NSWindow *win;
static UiMetalView *view;
void beak_probe_setup(void) {
    @autoreleasepool {
        if (![NSApplication sharedApplication]) _exit(10);
        if (NSApp.activationPolicy != NSApplicationActivationPolicyProhibited) {
            [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
            if (NSApp.activationPolicy != NSApplicationActivationPolicyProhibited) _exit(11);
        }
        NSRect rect = NSMakeRect(0, 0, 320, 240);
        win = [[NSWindow alloc] initWithContentRect:rect
                                          styleMask:NSWindowStyleMaskBorderless
                                            backing:NSBackingStoreBuffered
                                              defer:YES];
        view = [[UiMetalView alloc] initWithFrame:rect];
        [win.contentView addSubview:view];
        view.shellHandle = 7;
        if (!win) _exit(12);
        if (!view) _exit(13);
        if (win.visible || win.isKeyWindow) _exit(14);
    }
}

void beak_probe_sample(uint64_t which, uint64_t iter) {
    static malloc_statistics_t prev;
    malloc_statistics_t sample;
    if (win.visible || win.isKeyWindow) _exit(15);
    malloc_zone_statistics(NULL, &sample);
    if (iter)
        fprintf(stderr, "POOL %llu %llu %ld %lld\n", (unsigned long long)which,
                (unsigned long long)iter, (long)sample.blocks_in_use - prev.blocks_in_use,
                (long long)sample.size_in_use - prev.size_in_use);
    prev = sample;
}
