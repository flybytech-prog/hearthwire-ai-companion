// Test-only (tst_coredumps, never installed): preloaded into
// hearthwire-hyprland, it makes setrlimit(RLIMIT_CORE, ...) fail (EPERM), as
// a refused limit change would. Every other limit goes to the kernel as asked.
#include <errno.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <unistd.h>

extern "C" int setrlimit(int resource, const struct rlimit *limit)
{
    if (resource == RLIMIT_CORE) {
        errno = EPERM;
        return -1;
    }
    return static_cast<int>(::syscall(SYS_prlimit64, 0, resource, limit, nullptr));
}
