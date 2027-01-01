// Exercise the actual macOS text input client without a desktop window,
// a keyboard, an input source or a change to the user's focus.
#include "shell_mac.m"

static bool check_ranges(void) {
    const char title[] = "ime-anchor";
    uint64_t h = blood_ui_open(200, 150, (const uint8_t *)title, sizeof(title) - 1,
        UI_WINDOW_STANDARD | UI_WINDOW_HEADLESS_DAEMON | UI_WINDOW_SCALE_1X);
    if (!h) return false;
    UiMetalView *view = [[UiMetalView alloc] initWithFrame:NSMakeRect(0, 0, 200, 150)];
    view.shellHandle = h;
    UiImeCursor cursor = { .active = 1u, .w = 1, .h = 16, .sel_start = 5, .sel_end = 8 };
    bool ok = blood_ui_set_ime_cursor(h, &cursor, 1u) != 0u;
    NSRange none = NSMakeRange(NSNotFound, 0);
    ok = ok && NSEqualRanges(view.selectedRange, NSMakeRange(5, 3)) &&
        NSEqualRanges(view.markedRange, none);
    [view setMarkedText:@"に🌱水" selectedRange:NSMakeRange(1, 2) replacementRange:none];
    NSRange actual = none;
    NSAttributedString *part = [view attributedSubstringForProposedRange:NSMakeRange(6, 2) actualRange:&actual];
    ok = ok && NSEqualRanges(view.markedRange, NSMakeRange(5, 4)) &&
        NSEqualRanges(view.selectedRange, NSMakeRange(6, 2)) &&
        NSEqualRanges(actual, NSMakeRange(6, 2)) && [part.string isEqualToString:@"🌱"];
    cursor = (UiImeCursor){0};
    ok = ok && blood_ui_set_ime_cursor(h, &cursor, 1u) != 0u &&
        !view.hasMarkedText && NSEqualRanges(view.markedRange, none) &&
        NSEqualRanges(view.selectedRange, none);
    view.shellHandle = 0;
    blood_ui_close(h);
    return ok;
}

int main(void) {
    @autoreleasepool {
        if (!check_ranges()) { fputs("IME selection and range check failed\n", stderr); return 1; }
        if (!ime_accept_and_continue()) return 1;
        puts("Headless AppKit selection, marked range, cancellation and commit order passed");
        return 0;
    }
}
