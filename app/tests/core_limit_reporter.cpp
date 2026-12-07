// Test-only (tst_coredumps, never installed): preloaded into
// hearthwire-hyprland, it writes the process's core file limit to fd 2 when
// the process ends, as /proc/self/limits shows it then:
//   HW-CORE-LIMIT <soft> <hard>
// ("unlimited" as the kernel spells it). Nothing else.
#include <fcntl.h>
#include <string.h>
#include <unistd.h>

namespace {

__attribute__((destructor)) void reportCoreLimit()
{
    char buffer[8192];
    const int fd = open("/proc/self/limits", O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return;
    ssize_t size = read(fd, buffer, sizeof(buffer) - 1);
    close(fd);
    if (size <= 0)
        return;
    buffer[size] = '\0';
    // "Max core file size        0                    0                    bytes"
    const char *line = strstr(buffer, "Max core file size");
    if (!line)
        return;
    line += strlen("Max core file size");
    char out[128] = "HW-CORE-LIMIT";
    size_t at = strlen(out);
    for (int field = 0; field < 2; ++field) {
        while (*line == ' ')
            ++line;
        out[at++] = ' ';
        while (*line && *line != ' ' && *line != '\n' && at < sizeof(out) - 2)
            out[at++] = *line++;
    }
    out[at++] = '\n';
    const ssize_t written = write(STDERR_FILENO, out, at);
    (void)written;
}

}
