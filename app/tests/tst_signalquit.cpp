// SignalQuit (task 016 D7, ledger row 30), on the test's private bus only
// (BusGuard.h):
// - in this process: a raised SIGTERM or SIGINT emits requested() once and
//   the process lives on; the self-pipe is close-on-exec and non-blocking;
//   the handlers are installed with SA_RESTART, a signal the parent set to
//   ignored stays ignored, and the old dispositions come back afterwards;
// - R-B1: starting the Qt WebEngine context (a profile and a page, as the
//   Chat tab does) leaves both handlers in place;
// - the real binary (a fixture build with --session-bus; the rows skip in a
//   release build, which would start the real helper): SIGTERM and SIGINT
//   end it with 0 and release the single-instance name, also with the
//   background on and the window shown (review-1 HIGH-1); with quit held
//   (fixture --hold-quit) the first SIGTERM runs the window's quit path and
//   the second kills it at once (WIFSIGNALED, SIGTERM).
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusReply>
#include <QFile>
#include <QGuiApplication>
#include <QProcess>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>
#include <QtWebEngineQuick/qtwebenginequickglobal.h>

#include <csignal>
#include <cstring>
#include <fcntl.h>
#include <memory>
#include <unistd.h>

#include "BusGuard.h"
#include "SignalQuit.h"

namespace {
const QString Name = QStringLiteral("io.github.flybytechprog.hearthwire.hyprland");

struct sigaction disposition(int signal)
{
    struct sigaction action;
    std::memset(&action, 0, sizeof action);
    sigaction(signal, nullptr, &action);
    return action;
}

void setDisposition(int signal, void (*handler)(int))
{
    struct sigaction action;
    std::memset(&action, 0, sizeof action);
    action.sa_handler = handler;
    sigemptyset(&action.sa_mask);
    sigaction(signal, &action, nullptr);
}

// Whether `signal` is pending for pid (process-wide or its main thread).
bool pending(qint64 pid, int signal)
{
    QFile status(QStringLiteral("/proc/%1/status").arg(pid));
    if (!status.open(QIODevice::ReadOnly))
        return false;
    const quint64 bit = quint64(1) << (signal - 1);
    for (const QByteArray &line : status.readAll().split('\n')) {
        if (line.startsWith("SigPnd:") || line.startsWith("ShdPnd:")) {
            bool ok = false;
            const quint64 mask = line.mid(7).trimmed().toULongLong(&ok, 16);
            if (ok && (mask & bit))
                return true;
        }
    }
    return false;
}
} // namespace

// A macro: QSKIP must run in the test function itself to end it.
#ifdef HW_APP_FIXTURES
#define HW_SKIP_WITHOUT_FIXTURES() \
    do {                           \
    } while (false)
#else
#define HW_SKIP_WITHOUT_FIXTURES() \
    QSKIP("the process rows need a fixture build (HW_FIXTURES=ON): a release first copy would start the helper")
#endif

class TestSignalQuit : public QObject
{
    Q_OBJECT

private:
    QTemporaryDir m_home;

    QString owner() const { return QDBusConnection::sessionBus().interface()->serviceOwner(Name).value(); }

    // The fixture binary, started as the first copy; true once it owns the
    // single-instance name (its connection's pid is the process's).
    bool start(QProcess &process, const QStringList &extra,
               QProcess::ProcessChannelMode channels = QProcess::ForwardedErrorChannel)
    {
#ifndef HW_APP_FIXTURES
        // Never a release binary as a first copy (it would start the helper).
        Q_UNUSED(process);
        Q_UNUSED(extra);
        Q_UNUSED(channels);
        return false;
#endif
        if (!owner().isEmpty()) {
            qWarning("the app's name is already owned; not starting");
            return false;
        }
        QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
        env.insert(QStringLiteral("HOME"), m_home.path());
        env.insert(QStringLiteral("XDG_CONFIG_HOME"), m_home.filePath(QStringLiteral("config")));
        env.insert(QStringLiteral("XDG_STATE_HOME"), m_home.filePath(QStringLiteral("state")));
        env.insert(QStringLiteral("XDG_DATA_HOME"), m_home.filePath(QStringLiteral("data")));
        env.insert(QStringLiteral("XDG_CACHE_HOME"), m_home.filePath(QStringLiteral("cache")));
        env.remove(QStringLiteral("DISPLAY"));
        env.remove(QStringLiteral("WAYLAND_DISPLAY"));
        env.remove(QStringLiteral("XDG_ACTIVATION_TOKEN"));
        env.insert(QStringLiteral("QT_QPA_PLATFORM"), QStringLiteral("offscreen"));
        process.setProcessEnvironment(env);
        // Default dispositions in the child, whatever this process has.
        process.setUnixProcessParameters(QProcess::UnixProcessFlag::ResetSignalHandlers);
        process.setProcessChannelMode(channels);
        process.start(QStringLiteral(HW_APP_BINARY), QStringList{QStringLiteral("--session-bus")} + extra);
        if (!process.waitForStarted(5000))
            return false;
        QDBusConnectionInterface *bus = QDBusConnection::sessionBus().interface();
        for (int i = 0; i < 3000 && process.state() == QProcess::Running; ++i) {
            const QString unique = owner();
            if (!unique.isEmpty()) {
                const QDBusReply<uint> pid = bus->servicePid(unique);
                return pid.isValid() && qint64(pid.value()) == process.processId();
            }
            QTest::qWait(10);
        }
        return false;
    }

    static void stop(QProcess &process)
    {
        if (process.state() != QProcess::NotRunning) {
            process.kill();
            process.waitForFinished(5000);
        }
    }

    // Waits (on the event loop) until the process ends, at most `ms`.
    static bool ended(QProcess &process, int ms)
    {
        for (int i = 0; i < ms / 10 && process.state() != QProcess::NotRunning; ++i)
            QTest::qWait(10);
        return process.state() == QProcess::NotRunning;
    }

private Q_SLOTS:
    void initTestCase()
    {
        QVERIFY2(hwOnPrivateBus(), hwPrivateBusMessage());
        QVERIFY(m_home.isValid());
        QVERIFY(QDBusConnection::sessionBus().isConnected());
    }

    void init()
    {
        setDisposition(SIGTERM, SIG_DFL);
        setDisposition(SIGINT, SIG_DFL);
    }

    void cleanupTestCase()
    {
        setDisposition(SIGTERM, SIG_DFL);
        setDisposition(SIGINT, SIG_DFL);
    }

    void aRaisedSignalIsRequestedOnce_data()
    {
        QTest::addColumn<int>("signal");
        QTest::newRow("SIGTERM") << int(SIGTERM);
        QTest::newRow("SIGINT") << int(SIGINT);
    }

    void aRaisedSignalIsRequestedOnce()
    {
        QFETCH(int, signal);
        SignalQuit quit;
        QVERIFY(quit.isActive());
        QSignalSpy spy(&quit, &SignalQuit::requested);
        QCOMPARE(::raise(signal), 0);
        QTRY_COMPARE(spy.size(), 1);
        QCOMPARE(spy.first().first().toInt(), signal);
        QTest::qWait(200);
        QCOMPARE(spy.size(), 1);
    }

    void thePipeIsCloseOnExecAndNonBlocking()
    {
        SignalQuit quit;
        QVERIFY(quit.isActive());
        const auto fds = quit.pipeFds();
        for (int fd : fds) {
            QVERIFY(fd > 2);
            const int fdFlags = ::fcntl(fd, F_GETFD);
            QVERIFY(fdFlags >= 0);
            QVERIFY(fdFlags & FD_CLOEXEC);
            const int statusFlags = ::fcntl(fd, F_GETFL);
            QVERIFY(statusFlags >= 0);
            QVERIFY(statusFlags & O_NONBLOCK);
        }
    }

    void theHandlersAreInstalledAndRestored()
    {
        QVERIFY(disposition(SIGTERM).sa_handler == SIG_DFL);
        // SIGHUP is whatever this process was given (the gate's is not the
        // default): it must stay exactly that.
        const auto hangup = disposition(SIGHUP).sa_handler;
        {
            SignalQuit quit;
            QVERIFY(quit.isActive());
            QVERIFY(SignalQuit::handlersInstalled());
            for (int signal : {SIGTERM, SIGINT}) {
                const struct sigaction action = disposition(signal);
                QVERIFY(action.sa_handler != SIG_DFL && action.sa_handler != SIG_IGN);
                QVERIFY(action.sa_flags & SA_RESTART);
                // Both are blocked while the handler runs.
                QVERIFY(sigismember(&action.sa_mask, SIGTERM));
                QVERIFY(sigismember(&action.sa_mask, SIGINT));
            }
            // SIGHUP stays as it was.
            QVERIFY(disposition(SIGHUP).sa_handler == hangup);
            // One at a time: a second one is not active and changes nothing.
            SignalQuit second;
            QVERIFY(!second.isActive());
        }
        QVERIFY(!SignalQuit::handlersInstalled());
        QVERIFY(disposition(SIGTERM).sa_handler == SIG_DFL);
        QVERIFY(disposition(SIGINT).sa_handler == SIG_DFL);
        // A new one works again after the first is gone.
        SignalQuit again;
        QVERIFY(again.isActive());
        QSignalSpy spy(&again, &SignalQuit::requested);
        QCOMPARE(::raise(SIGTERM), 0);
        QTRY_COMPARE(spy.size(), 1);
    }

    // A signal the parent set to ignored (nohup, a shell's background job)
    // stays ignored.
    void anIgnoredSignalStaysIgnored()
    {
        setDisposition(SIGINT, SIG_IGN);
        {
            SignalQuit quit;
            QVERIFY(quit.isActive());
            QVERIFY(disposition(SIGINT).sa_handler == SIG_IGN);
            QVERIFY(disposition(SIGTERM).sa_handler != SIG_DFL);
            QSignalSpy spy(&quit, &SignalQuit::requested);
            QCOMPARE(::raise(SIGINT), 0);
            QTest::qWait(200);
            QCOMPARE(spy.size(), 0);
        }
        QVERIFY(disposition(SIGINT).sa_handler == SIG_IGN);
    }

    // R-B1: the Qt WebEngine context starts lazily, with the Chat tab's
    // first profile. Chromium's own start-up must not take SIGTERM/SIGINT
    // back (measured with Qt WebEngine 6.14 in build-1.md: it only sets
    // SIGPIPE to ignored). Same objects as ChatWebView.qml: an
    // off-the-record profile, a view on it, one loaded page.
    void theWebEngineContextKeepsTheHandlers()
    {
        SignalQuit quit;
        QVERIFY(quit.isActive());
        // Default here, so the SIG_IGN below shows Chromium's start-up ran.
        setDisposition(SIGPIPE, SIG_DFL);
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(
import QtQuick
import QtWebEngine
Item {
    property var profile: null
    property var view: null
    property bool loaded: false
    Component { id: profileComponent; WebEngineProfile { offTheRecord: true } }
    Component { id: viewComponent; WebEngineView { width: 200; height: 200 } }
    function begin() {
        profile = profileComponent.createObject(this)
        var agent = profile.httpUserAgent
        view = viewComponent.createObject(this, {profile: profile})
        view.loadingChanged.connect(function (info) {
            if (info.status === WebEngineLoadingInfo.LoadSucceededStatus) loaded = true
        })
        view.url = "data:text/html,hw"
        return agent.length > 0
    }
}
)",
                          QUrl());
        std::unique_ptr<QObject> root(component.create());
        QVERIFY2(root, qPrintable(component.errorString()));
        QVariant started;
        QVERIFY(QMetaObject::invokeMethod(root.get(), "begin", Q_RETURN_ARG(QVariant, started)));
        QVERIFY(started.toBool());
        QTRY_VERIFY_WITH_TIMEOUT(root->property("loaded").toBool(), 60000);
        // The context did start (Chromium ignores SIGPIPE at start-up).
        QVERIFY(disposition(SIGPIPE).sa_handler == SIG_IGN);
        QVERIFY(SignalQuit::handlersInstalled());
        sigset_t blocked;
        sigemptyset(&blocked);
        QCOMPARE(pthread_sigmask(SIG_BLOCK, nullptr, &blocked), 0);
        QVERIFY(!sigismember(&blocked, SIGTERM));
        QSignalSpy spy(&quit, &SignalQuit::requested);
        QCOMPARE(::raise(SIGTERM), 0);
        QTRY_COMPARE(spy.size(), 1);
        root.reset();
    }

    void theAppQuitsWithZero_data()
    {
        QTest::addColumn<int>("signal");
        QTest::newRow("SIGTERM") << int(SIGTERM);
        QTest::newRow("SIGINT") << int(SIGINT);
    }

    void theAppQuitsWithZero()
    {
        HW_SKIP_WITHOUT_FIXTURES();
        QFETCH(int, signal);
        QProcess process;
        QVERIFY(start(process, {}));
        QCOMPARE(::kill(pid_t(process.processId()), signal), 0);
        const bool done = ended(process, 10000);
        stop(process);
        QVERIFY2(done, "still running 10 s after the signal");
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 0);
        QTRY_VERIFY(owner().isEmpty());
    }

    // An end-to-end check (review-2 L3, R1d): "Keep running in the
    // background" on (settings.json app.background), the name claimed and
    // the window shown, so closing the window would only hide it: SIGTERM
    // still ends the app with 0 within 10 s and the name is released. On
    // Qt 6.12.0 it passes with either QCoreApplication::quit() or exit() in
    // AppTools::quit(), so it is not the proof of review-1 HIGH-1; that is
    // tst_apptools quitEndsTheLoopEvenWhenAWindowRefusesToClose (red on
    // quit(), green on exit()). Precondition: the settings file was read
    // (no "damaged" / "can't be read" line), so background really was on.
    void theAppQuitsWithZeroWhenItWouldHideOnClose()
    {
        HW_SKIP_WITHOUT_FIXTURES();
        QTemporaryDir config;
        QVERIFY(config.isValid());
        QVERIFY(QFile::setPermissions(config.path(), QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner));
        QFile file(config.filePath(QStringLiteral("settings.json")));
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write(R"({"format":"hearthwire-app-settings","version":1,"settings":{},"app":{"background":true}})");
        file.close();
        QVERIFY(file.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner));
        QProcess process;
        QVERIFY(start(process, {QStringLiteral("--config-dir"), config.path()}, QProcess::MergedChannels));
        // Let the window come up (shown, not --background).
        QTest::qWait(1500);
        QByteArray output = process.readAll();
        QCOMPARE(process.state(), QProcess::Running);
        QCOMPARE(::kill(pid_t(process.processId()), SIGTERM), 0);
        const bool done = ended(process, 10000);
        stop(process);
        output += process.readAll();
        QVERIFY2(!output.contains("settings.json is damaged") && !output.contains("can't be read safely"),
                 "the settings file was not read, so the background was not on");
        QVERIFY2(done, "still running 10 s after SIGTERM (the quit was refused by the window)");
        QCOMPARE(process.exitStatus(), QProcess::NormalExit);
        QCOMPARE(process.exitCode(), 0);
        QTRY_VERIFY(owner().isEmpty());
    }

    // Quit held (fixture --hold-quit): the first SIGTERM goes through the
    // window's quit path (counted, the app keeps running), the second
    // kills it at once with SIGTERM.
    void aSecondSignalKills()
    {
        HW_SKIP_WITHOUT_FIXTURES();
        QProcess process;
        QVERIFY(start(process, {QStringLiteral("--hold-quit")}));
        const pid_t pid = pid_t(process.processId());
        QCOMPARE(::kill(pid, SIGTERM), 0);
        // Delivered (no longer pending) and handled, the process still runs.
        for (int i = 0; i < 500 && pending(pid, SIGTERM); ++i)
            QTest::qWait(10);
        QVERIFY(!pending(pid, SIGTERM));
        QTest::qWait(1000);
        QCOMPARE(process.state(), QProcess::Running);
        QCOMPARE(::kill(pid, SIGTERM), 0);
        const bool done = ended(process, 10000);
        stop(process);
        QVERIFY2(done, "still running 10 s after the second signal");
        QCOMPARE(process.exitStatus(), QProcess::CrashExit);
        QCOMPARE(process.exitCode(), int(SIGTERM));
        QTRY_VERIFY(owner().isEmpty());
    }
};

// QTEST_MAIN, with Qt WebEngine started first (as main.cpp does).
int main(int argc, char **argv)
{
    QtWebEngineQuick::initialize();
    QGuiApplication app(argc, argv);
    TestSignalQuit test;
    QTEST_SET_MAIN_SOURCE_PATH
    return QTest::qExec(&test, argc, argv);
}

#include "tst_signalquit.moc"
