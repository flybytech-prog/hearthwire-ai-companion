#include "SignalQuit.h"

#include <QSocketNotifier>

#include <atomic>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <unistd.h>

namespace {
static_assert(std::atomic<int>::is_always_lock_free, "the handler needs a lock-free atomic");

// The write end, or -1; and how many signals the handler has taken.
std::atomic<int> s_writeFd{-1};
std::atomic<int> s_signals{0};
// One SignalQuit at a time.
std::atomic<bool> s_taken{false};

void hwSignalQuitHandler(int signal)
{
    const int saved = errno;
    if (s_signals.fetch_add(1) == 0) {
        const int fd = s_writeFd.load();
        const unsigned char byte = static_cast<unsigned char>(signal);
        if (fd >= 0) {
            const ssize_t ignored = ::write(fd, &byte, 1);
            (void)ignored;
        }
    } else {
        // Already quitting: the default action, at once. The signal is
        // blocked while this handler runs, so it is delivered on return.
        struct sigaction action;
        std::memset(&action, 0, sizeof action);
        action.sa_handler = SIG_DFL;
        sigemptyset(&action.sa_mask);
        ::sigaction(signal, &action, nullptr);
        ::raise(signal);
    }
    errno = saved;
}

bool ours(int signal)
{
    struct sigaction action;
    std::memset(&action, 0, sizeof action);
    return ::sigaction(signal, nullptr, &action) == 0 && action.sa_handler == &hwSignalQuitHandler;
}
} // namespace

SignalQuit::SignalQuit(QObject *parent)
    : QObject(parent)
{
    bool expected = false;
    if (!s_taken.compare_exchange_strong(expected, true))
        return;
    int fds[2] = {-1, -1};
    if (::pipe2(fds, O_CLOEXEC | O_NONBLOCK) != 0) {
        s_taken.store(false);
        return;
    }
    m_fds = {fds[0], fds[1]};
    s_signals.store(0);
    s_writeFd.store(fds[1]);

    struct sigaction action;
    std::memset(&action, 0, sizeof action);
    action.sa_handler = &hwSignalQuitHandler;
    action.sa_flags = SA_RESTART;
    sigemptyset(&action.sa_mask);
    sigaddset(&action.sa_mask, SIGTERM);
    sigaddset(&action.sa_mask, SIGINT);
    for (const int signal : {SIGTERM, SIGINT}) {
        struct sigaction &old = signal == SIGTERM ? m_oldTerm : m_oldInt;
        ::sigaction(signal, nullptr, &old);
        if (old.sa_handler == SIG_IGN)
            continue;
        ::sigaction(signal, &action, nullptr);
    }

    m_notifier = new QSocketNotifier(qintptr(fds[0]), QSocketNotifier::Read, this);
    connect(m_notifier, &QSocketNotifier::activated, this, &SignalQuit::readPipe);
    m_active = true;
}

SignalQuit::~SignalQuit()
{
    if (!m_active)
        return;
    ::sigaction(SIGTERM, &m_oldTerm, nullptr);
    ::sigaction(SIGINT, &m_oldInt, nullptr);
    s_writeFd.store(-1);
    delete m_notifier;
    m_notifier = nullptr;
    ::close(m_fds[0]);
    ::close(m_fds[1]);
    s_signals.store(0);
    s_taken.store(false);
}

bool SignalQuit::handlersInstalled()
{
    struct sigaction action;
    std::memset(&action, 0, sizeof action);
    if (!ours(SIGTERM))
        return false;
    // SIGINT may have been left ignored.
    if (::sigaction(SIGINT, nullptr, &action) != 0)
        return false;
    return action.sa_handler == SIG_IGN || ours(SIGINT);
}

void SignalQuit::readPipe()
{
    unsigned char bytes[16];
    int signal = 0;
    for (;;) {
        const ssize_t got = ::read(m_fds[0], bytes, sizeof bytes);
        if (got > 0) {
            signal = bytes[got - 1];
            continue;
        }
        if (got < 0 && errno == EINTR)
            continue;
        break;
    }
    if (signal == 0 || m_emitted)
        return;
    m_emitted = true;
    Q_EMIT requested(signal);
}
