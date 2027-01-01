// Linked into a disposable Beak build only. Exercise a single offscreen host.
// The app's own inbox is the only destination. No AppKit input or screen access.
#include <crt_externs.h>
#include <libproc.h>
#include <malloc/malloc.h>
#include <pthread.h>
#include <stdint.h>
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

static void mark(int step, int wheels) {
    struct proc_fdinfo info[1024];
    int n = proc_pidinfo(getpid(), PROC_PIDLISTFDS, 0, info, sizeof(info));
    if (n <= 0 || n >= (int)sizeof(info)) _exit(81);
    malloc_statistics_t s = {0};
    malloc_zone_statistics(NULL, &s);
    struct rusage_info_v6 r = {0};
    if (proc_pid_rusage(getpid(), RUSAGE_INFO_V6, (rusage_info_t *)&r)) _exit(82);
    fprintf(stderr, "OFFSCREEN %d %.6f %d %d %zu %u %llu %llu %llu\n", step, now(),
            wheels, n / (int)sizeof(info[0]), s.size_in_use, s.blocks_in_use,
            r.ri_phys_footprint, r.ri_lifetime_max_phys_footprint, r.ri_user_time + r.ri_system_time);
}

static void *play(void *arg) {
    int count = atoi(getenv("LAB_APP_SOAK")) / 10;
    if (count < 2 || count > 8640) _exit(83);
    int wheels = 0;
    int mixed = !getenv("LAB_EDITOR_ONLY");
    int edit = !getenv("LAB_OUTPUT_ONLY");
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
                    post(3, 0, 600 * 16, 260 * 16);
                    post(6, 1u << 22, 0, (k ? 24 : -24) * 16);
                    wheels++;
                }
            }
        }
        until(t + 10.);
        mark(i + 1, wheels);
    }
    until(start + count * 10. + 0.5);
    post(10, 1, 0, 0); // UI_QUIT_APP
    return NULL;
}

__attribute__((constructor)) static void trial(void) {
    int argc = *_NSGetArgc();
    char **argv = *_NSGetArgv();
    if (argc != 4 || strcmp(argv[2], "--headless-render") ||
        !getenv("BEAK_STATE") || !getenv("LAB_APP_SOAK")) _exit(84);
    pthread_t thread;
    if (pthread_create(&thread, NULL, play, NULL)) _exit(85);
    pthread_detach(thread);
}
