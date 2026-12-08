// SignalQuit (task 016 D7, ledger row 30): SIGTERM and SIGINT end the app
// the way Quit does, with exit 0 (logout, `kill`, systemd stopping the
// autostart unit, Ctrl+C in a terminal).
//
// - A self-pipe: pipe2(O_CLOEXEC | O_NONBLOCK), so no started program
//   inherits it and the handler never blocks.
// - sigaction() for SIGTERM and SIGINT, SA_RESTART, both blocked while the
//   handler runs. The handler does only async-signal-safe work: one atomic
//   exchange, then
//   - the first signal: write() of one byte (the signal number) to the pipe;
//     a QSocketNotifier on the read end emits requested(signal) once, on
//     the main thread;
//   - any later signal (the app is already quitting): sigaction(SIG_DFL)
//     and raise(), so it is killed at once (exit status 143 / 130).
//   errno is kept.
// - A signal the parent set to ignored (nohup, a shell's background job)
//   stays ignored. SIGHUP and every other signal stay as they are.
// - One active at a time (the handler reaches it through static state); a
//   second instance is not active and changes nothing. The destructor puts
//   back the dispositions it found and closes the pipe.
// - R-B1 (build-1.md): Qt WebEngine's Chromium start-up (the Chat tab's
//   first profile) leaves these handlers in place; tst_signalquit checks it.
#pragma once

#include <QObject>

#include <array>
#include <csignal>

class QSocketNotifier;

class SignalQuit : public QObject
{
    Q_OBJECT

public:
    explicit SignalQuit(QObject *parent = nullptr);
    ~SignalQuit() override;

    SignalQuit(const SignalQuit &) = delete;
    SignalQuit &operator=(const SignalQuit &) = delete;

    // The pipe is open and the handlers are installed.
    bool isActive() const { return m_active; }
    // {read end, write end}, -1 when not active (tests).
    std::array<int, 2> pipeFds() const { return m_fds; }
    // Whether SIGTERM's (and SIGINT's, unless it is ignored) disposition is
    // this class's handler right now.
    static bool handlersInstalled();

Q_SIGNALS:
    // The first SIGTERM or SIGINT; emitted once.
    void requested(int signal);

private:
    void readPipe();

    bool m_active = false;
    std::array<int, 2> m_fds{-1, -1};
    QSocketNotifier *m_notifier = nullptr;
    struct sigaction m_oldTerm {};
    struct sigaction m_oldInt {};
    bool m_emitted = false;
};
