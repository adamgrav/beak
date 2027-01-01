// Compare incremental, reordered lists with an independent array model.
// Capture the host's notification arguments without posting anything
// to the system or needing an NSWindow or a running screen reader.
#import <Cocoa/Cocoa.h>
#include <assert.h>
#include <stdio.h>
static NSUInteger calls;
static void capture(id target, NSString *name, NSDictionary *info) {
    assert(target && [name isEqualToString:NSAccessibilityAnnouncementRequestedNotification]);
    assert([info[NSAccessibilityAnnouncementKey] isEqualToString:@"Merge in progress. 1 file has conflicts."]);
    assert([info[NSAccessibilityPriorityKey] integerValue] == NSAccessibilityPriorityMedium);
    ++calls;
}
#define NSAccessibilityPostNotificationWithUserInfo capture
#include "a11y_mac.m"
#undef NSAccessibilityPostNotificationWithUserInfo

@interface AnnouncementHost : NSObject
@end
@implementation AnnouncementHost
- (id)window { return self; }
@end

static void check_announcement(void) {
    const uint8_t message[] = "Merge in progress. 1 file has conflicts.";
    UiMacA11y *a = ui_mac_a11y_create(NULL, NULL, NULL);
    assert(!ui_mac_a11y_announce(a, message, sizeof(message) - 1, true));
    assert(!calls);
    AnnouncementHost *host = [[AnnouncementHost alloc] init];
    store_of(a).hostView = (NSView *)(id)host;
    assert(!ui_mac_a11y_announce(a, message, 0, true));
    assert(ui_mac_a11y_announce(a, message, sizeof(message) - 1, true));
    assert(calls == 1 && (id)store_of(a).hostView == host);
    ui_mac_a11y_destroy(a);
}

static const uint64_t base = 0xfe582034b0000000ULL;
enum { CAP = 64, BATCH = 48 };

static UiA11yNode item(uint64_t index, int position) {
    return (UiA11yNode){.id = base + index, .parent = index ? base : 0,
                        .role = index ? UI_A11Y_ROLE_BUTTON : UI_A11Y_ROLE_LIST,
                        .x = 1, .y = position, .w = 10, .h = 10};
}

int main(void) {
    @autoreleasepool {
        check_announcement();
        UiMacA11y *a = ui_mac_a11y_create(NULL, NULL, NULL);
        UiA11yStore *st = store_of(a);
        UiA11yNode parent = item(0, 0);
        assert(ui_mac_a11y_update(a, &parent, 1, NULL, 0, NULL, 0, 0, false));
        int order[CAP], expected_y[CAP + 1] = {0}, size = 0;
        srandom(12469453);
        for (int step = 0; step < 8192; ++step) @autoreleasepool {
            uint64_t removed[BATCH];
            bool absent[CAP + 1] = {0}, known[CAP + 1] = {0}, seen[CAP + 1] = {0};
            int deletes = random() % 16;
            for (int i = 0; i < deletes; i++) {
                int k = 1 + random() % CAP;
                absent[k] = true;
                removed[i] = base + k;
            }
            int old = size;
            size = 0;
            for (int i = 0; i < old; ++i) {
                int k = order[i];
                if (absent[k]) continue;
                order[size++] = k;
                known[k] = true;
            }
            UiA11yNode changes[BATCH];
            int updates = random() % BATCH;
            int seq[BATCH], count = 0;
            for (int i = 0; i < updates; ++i) {
                int k = 1 + random() % CAP;
                expected_y[k] = step * BATCH + i;
                changes[i] = item(k, expected_y[k]);
                if (!seen[k]) seq[count++] = k;
                seen[k] = true;
            }
            // Survivors that were omitted keep their relative slots. Fill the
            // other slots with the first sightings of surviving children.
            int at = 0;
            for (int i = 0; i < size; i++) if (seen[order[i]]) {
                while (at < count && !known[seq[at]]) ++at;
                assert(at < count);
                order[i] = seq[at++];
            }
            // Insert each new child to the left of its next sibling.
            for (int i = count - 1; i >= 0; --i) if (!known[seq[i]]) {
                int j = size;
                if (i + 1 < count) {
                    for (j = 0; j < size && order[j] != seq[i + 1]; j++) {}
                    assert(j < size);
                }
                assert(size < CAP);
                memmove(&order[j + 1], &order[j], sizeof(int) * (size - j));
                order[j] = seq[i];
                ++size;
            }
            uint64_t focus = size ? base + order[size / 2] : 0;
            assert(ui_mac_a11y_update(a, changes, updates, removed, deletes, NULL, 0, focus, true));
            assert(st.order.count == size + 1 && st.roots.count == 1 && st.focusId == focus);
            NSArray<UiA11yElement *> *list = st.roots[0].childList;
            assert(list.count == size);
            for (int j = 0; j < size; ++j) {
                UiA11yElement *e = list[j];
                assert(e.nodeId == base + order[j] && e.orderIndex == j + 1);
                assert(e.relY == expected_y[order[j]] && e == st.order[j + 1] && e == st.byId[@(e.nodeId)]);
            }
        }
        ui_mac_a11y_destroy(a);
        puts("Polite announcement and 8192 incremental accessibility updates passed");
    }
}
