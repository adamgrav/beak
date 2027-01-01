// Linked into a disposable Beak build only. Exercise a single offscreen host.
// The app's own inbox is the only destination. No AppKit input or screen access.
#include <crt_externs.h>
#include <libproc.h>
#include <malloc/malloc.h>
#include <pthread.h>
#include <stdint.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/proc_info.h>
#include <sys/resource.h>
#include <time.h>
#include <unistd.h>

extern uint64_t blood_ui_post_event(uint64_t, uint64_t, uint64_t, int64_t, int64_t);

// First slot, first generation (ui_host_table.h). A stale handle fails the trial.
static void post(uint64_t kind, uint64_t mods, int64_t a, int64_t b) {
    if (!blood_ui_post_event((1ull << 32) | 1, kind, mods, a, b)) {
        fprintf(stderr, "Inbox refused event %llu\n", (unsigned long long)kind);
        _exit(80);
    }
}

static double now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e9; }

static void until(double at) {
    while (now() < at) {
        double seconds = at - now();
        if (seconds <= 0.) return;
        usleep(seconds > 0.1 ? 100000 : (useconds_t)(seconds * 1e6));
    }
}

// The disposable renderer calls these from the render thread, never the
// input thread. Store one bit per pixel. The parent compares the strips and
// verifies actual scroll and edit state from the window's saved snapshots.
static atomic_int watching, completed, missed;
static pthread_mutex_t gate = PTHREAD_MUTEX_INITIALIZER;
static uint8_t bits[80 * 240 / 8];
static int samples;

int lab_watching(void) { return atomic_load(&watching); }
void lab_missed(void) { atomic_fetch_add(&missed, 1); }

void lab_completed(const uint8_t *strip) {
    atomic_fetch_add(&completed, 1);
    if (!strip) return;
    pthread_mutex_lock(&gate);
    memset(bits, 0, sizeof(bits));
    for (size_t i = 0; i < 80 * 240; i++) {
        if (strip[i * 4 + 1] > 45) bits[i / 8] |= (128u >> (i % 8));
    }
    samples++;
    pthread_mutex_unlock(&gate);
}

static void sample(FILE *file, int cycle, int phase) {
    atomic_store(&watching, 0);
    pthread_mutex_lock(&gate);
    if (!samples || fwrite(bits, sizeof(bits), 1, file) != 1 || fflush(file)) _exit(89);
    fprintf(stderr, "GUTTER %d %d %.6f %d %d\n", cycle, phase, now(),
            atomic_load(&completed), samples);
    samples = 0;
    pthread_mutex_unlock(&gate);
}

static void mark(int step, int wheels) {
    struct proc_fdinfo info[1024];
    int n = proc_pidinfo(getpid(), PROC_PIDLISTFDS, 0, info, sizeof(info));
    if (n <= 0 || n >= (int)sizeof(info)) _exit(81);
    malloc_statistics_t s = {0};
    malloc_zone_statistics(NULL, &s);
    struct rusage_info_v6 r = {0};
    if (proc_pid_rusage(getpid(), RUSAGE_INFO_V6, (rusage_info_t *)&r)) _exit(82);
    fprintf(stderr, "METAL %d %d %d\n", step, atomic_load(&completed), atomic_load(&missed));
    fprintf(stderr, "OFFSCREEN %d %.6f %d %d %zu %u %llu %llu %llu\n", step, now(),
            wheels, n / (int)sizeof(info[0]), s.size_in_use, s.blocks_in_use,
            r.ri_phys_footprint, r.ri_lifetime_max_phys_footprint, r.ri_user_time + r.ri_system_time);
}

// The interactive exercise uses this same private host and driver. Each
// byte from its parent chooses one action. No input goes to the desktop.
static void *interact(void *arg) {
    char c;
    int count = 0;
    while (read(0, &c, 1) == 1) {
        switch (c) {
            case 'T':
                post(13, 0, 0, 0);
                post(11, 0, TERMINAL_COMMAND, 0);
                break;
            case 'P': post(11, 0, REVIEW_COMMAND, 0); break;
            case 'K':
                post(8, 0, 0, 'a');
                post(8, 0, 0, 0x03bb);
                post(8, 0, 0, 0x6c34);
                post(8, 0, 0, 0x1f331);
                post(7, 0, 0xf700, 0); // Up
                post(7, 0, 13, 0);     // Return
                break;
            case 'S': post(2, 0, 948 * 16, 680 * 16); break;
            case 'L': post(2, 0, 1180 * 16, 760 * 16); break;
            case 'X': post(8, 0, 0, 'x'); break;
            case 'Y': post(8, 0, 0, 'y'); break;
            case 'I': post(7, 8, 'c', 0); break;
            case 'C': post(7, 0, 27, 0); break; // Escape
            case 'Q': post(10, 1, 0, 0); break;
            default: _exit(86);
        }
        fprintf(stderr, "ACTION %d %c\n", ++count, c);
    }
    return NULL;
}

static void *play(void *arg) {
    int count = atoi(getenv("LAB_APP_SOAK")) / 10;
    if (count < 2 || count > 8640) _exit(83);
    int wheels = 0;
    int mixed = !getenv("LAB_EDITOR_ONLY");
    int edit = !getenv("LAB_OUTPUT_ONLY");
    FILE *strip = edit ? fopen(getenv("LAB_STRIP"), "wbx") : NULL;
    if (edit && !strip) _exit(88);
    double begin = now();
    until(begin + 1.65);
    post(13, 0, 0, 0); // focus within this scene
    if (mixed) post(11, 0, TERMINAL_COMMAND, 0);
    until(begin + 3.05);
    if (edit) {
        post(3, 0, 600 * 16, 207 * 16);
        post(4, 0, 600 * 16, 207 * 16);
        post(5, 0, 600 * 16, 207 * 16);
    }
    until(begin + 3.35);
    double start = now();
    mark(0, 0);
    for (int i = 0; i < count; ++i) {
        double t = start + i * 10.;
        if (edit) {
            post(8, 0, 0, 'a');
            for (int k = 0; k < 2; ++k) {
                for (int j = 0; j < 65; ++j) {
                    until(t + 0.32 + k * 3. + j * 0.02);
                    if (j == 60) atomic_store(&watching, 1);
                    post(3, 0, 600 * 16, 260 * 16);
                    post(6, 1u << 22, 0, (k ? 24 : -24) * 16);
                    wheels++;
                }
                until(t + 2.55 + k * 3.);
                sample(strip, i + 1, k);
            }
        }
        until(t + 10.);
        mark(i + 1, wheels);
    }
    if (strip) fclose(strip);
    until(start + count * 10. + 0.5);
    post(10, 1, 0, 0); // UI_QUIT_APP
    return NULL;
}

__attribute__((constructor)) static void trial(void) {
    int argc = *_NSGetArgc();
    char **argv = *_NSGetArgv();
    if (argc != 4 || strcmp(argv[2], "--headless-render") ||
        !getenv("BEAK_STATE") || !getenv("LAB_APP_SOAK") || (!getenv("LAB_TUI") && !getenv("LAB_STRIP"))) _exit(84);
    pthread_t thread;
    if (pthread_create(&thread, NULL, getenv("LAB_TUI") ? interact : play, NULL)) _exit(85);
    pthread_detach(thread);
}
