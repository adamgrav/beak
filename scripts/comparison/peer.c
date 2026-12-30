// Inert shell stand-in for an isolated Beak terminal. No command parser or child processes.
// Write 120 numbered ANSI rows per second in six batches, on a fixed monotonic clock.
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

static double now(void) {
    return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1e9;
}

int main(void) {
    struct termios t;
    const char *home = getenv("HOME");
    const char *count = getenv("LAB_APP_SOAK");
    if (!home || !strstr(home, "/endurance/") || !isatty(0) || !isatty(1) ||
        tcgetattr(0, &t) != 0 || !count)
        return 2;
    cfmakeraw(&t);
    if (tcsetattr(0, TCSANOW, &t))
        return 3;
    int seconds = atoi(count);
    if (seconds < 10 || seconds > 3600)
        return 4;
    char path[4096], buf[4096];
    int n = snprintf(path, sizeof path, "%s/peer.log", home);
    if (n <= 0 || (size_t)n >= sizeof path)
        return 5;
    int fd = open(path, O_WRONLY | O_EXCL | O_CREAT, 0600);
    if (fd < 0)
        return 6;
    long long total = 0;
    int line = 0;
    double start = now();
    for (int step = 0; step < seconds * 6; ++step) {
        double remaining = start + step / 6.0 - now();
        if (remaining > 0)
            usleep((useconds_t)(remaining * 1e6));
        size_t used = 0;
        for (int i = 0; i < 20; ++i) {
            n = snprintf(buf + used, sizeof(buf) - used,
                         "\x1b[3%dm%06d\x1b[0m  %s  \x1b[1m%s\x1b[0m   chart %04d   水   ✓\r\n",
                         2 + i % 5, ++line, i % 3 ? "captured" : "verified",
                         i % 2 ? "port     " : "starboard", step);
            if (n <= 0 || (size_t)n >= sizeof(buf) - used)
                return 7;
            used += (size_t)n;
        }
        size_t sent = 0;
        while (sent < used) {
            ssize_t wrote = write(STDOUT_FILENO, buf + sent, used - sent);
            if (wrote < 1)
                return 8;
            sent += (size_t)wrote;
            total += wrote;
        }
        if (step % 60 == 0)
            dprintf(fd, "progress %d %lld %.3f\n", line, total, now() - start);
    }
    dprintf(STDOUT_FILENO, "\x1b[1;32mEnd of log   %d rows\x1b[0m\r\n", line);
    dprintf(fd, "complete %d %lld %.3f\n", line, total, now() - start);
    close(fd);
    char c;
    while (read(0, &c, 1) > 0) {}
    return 0;
}
