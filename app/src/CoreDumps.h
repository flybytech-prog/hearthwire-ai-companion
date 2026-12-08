// Task 017 H2a (security-h1 M1): no core dumps from the app. A core of the
// app's memory (Ollama conversations, prompt-library text, settings, the
// Chat tab's session cookies) would land outside the encrypted folder, in
// /var/lib/systemd/coredump or a core file. main() calls this first, before
// Qt WebEngine starts: RLIMIT_CORE 0, soft and hard, so neither the app nor
// the QtWebEngineProcess children (they inherit the limit) can raise it
// again; systemd-coredump honours the limit and stores no core.
// PR_SET_DUMPABLE stays as it is: turning it off makes /proc/self root-owned
// and stops ptrace by the same user, which Chromium's sandbox and zygote
// setup may rely on; it is not used until a lab VM run shows WebEngine
// works with it (hearthwire-askpass, which has no WebEngine, uses both).
#pragma once

#include <sys/resource.h>

// True when the limit is now 0/0.
inline bool hwDisableCoreDumps()
{
    const rlimit none {0, 0};
    return ::setrlimit(RLIMIT_CORE, &none) == 0;
}
