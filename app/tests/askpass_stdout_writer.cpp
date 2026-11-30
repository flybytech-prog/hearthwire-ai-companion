// Test-only (tst_askpass, never installed): preloaded into hearthwire-askpass,
// it writes a line to fd 1 from a thread at 1, 1.5 and 2 s, as a library
// that prints to stdout while the window is up would (review-4-security
// Low-2). The binary must have moved its answer stream off fd 1 by then.
#include <pthread.h>
#include <time.h>
#include <unistd.h>

namespace {

void *writeToStdout(void *)
{
    const struct timespec first = {1, 0};
    const struct timespec next = {0, 500000000};
    nanosleep(&first, nullptr);
    static const char line[] = "hw-junk-from-a-library\n";
    for (int i = 0; i < 3; ++i) {
        const ssize_t written = write(STDOUT_FILENO, line, sizeof(line) - 1);
        (void)written;
        nanosleep(&next, nullptr);
    }
    return nullptr;
}

__attribute__((constructor)) void startWriter()
{
    pthread_t thread;
    if (pthread_create(&thread, nullptr, writeToStdout, nullptr) == 0)
        pthread_detach(thread);
}

} // namespace
