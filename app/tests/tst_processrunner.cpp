// ProcessRunner: runs only the helper (here a fake python3 written by the
// test), as an argv list with HEARTHWIRE_FRONTEND=app in its environment,
// with output caps, a time limit and a stop on disconnect and on quit.
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QRegularExpression>
#include <QSet>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>

#include <algorithm>
#include <cerrno>
#include <csignal>
#include <fcntl.h>
#include <unistd.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <vector>

#include "HelperCommand.h"
#include "ProcessRunner.h"

namespace {
// The fake helper: prints its argv and environment, or misbehaves on purpose
// for the helper option given after -m hearthwire (it always gets -P -s -m
// hearthwire first, argvIsTheFixedPythonWithPSAndModule).
const char FakePython[] = R"SH(#!/bin/sh
dir="$HOME"
: > "$dir/started"
shift 4
case "$1" in
--sleep) echo $$ > "$dir/pid"; exec sleep 60 ;;
--sleep-undo|--omarchy-setup)
    [ "$1" = --omarchy-setup ] && [ "$2" != slowundo ] && break_out=1
    if [ -z "$break_out" ]; then
        echo $$ > "$dir/pid"; sleep 60 & s=$!
        trap 'kill $s; sleep 4; : > "$dir/undone"; exit 0' TERM
        wait
    fi ;;
--big) head -c 9000000 /dev/zero; exit 0 ;;
--noisy) head -c 100000 /dev/zero | tr '\0' 'e' >&2; printf 'last line' >&2; exit 0 ;;
--fail) echo out; echo 'the error' >&2; exit 3 ;;
esac
printf 'ARG %s\n' "$@"
printf 'FRONTEND=%s\n' "${HEARTHWIRE_FRONTEND-unset}"
printf 'AGENTS=%s\n' "${HEARTHWIRE_AGENTS_PANEL-unset}"
printf 'BAR=%s\n' "${HEARTHWIRE_OMARCHY_BAR-unset}"
printf 'HYPRLAND=%s\n' "${HYPRLAND_INSTANCE_SIGNATURE-unset}"
printf 'OMARCHY=%s\n' "${OMARCHY_PATH-unset}"
printf 'RUN=%s\n' "${HEARTHWIRE_RUN-unset}"
printf 'APPLET=%s\n' "${HEARTHWIRE_APPLET-unset}"
printf 'OTHER=%s\n' "${HEARTHWIRE_OTHER-unset}"
printf 'PYTHONPATH=%s\n' "${PYTHONPATH-unset}"
printf 'PYTHONSTARTUP=%s\n' "${PYTHONSTARTUP-unset}"
printf 'LD_PRELOAD=%s\n' "${LD_PRELOAD-unset}"
printf 'LD_LIBRARY_PATH=%s\n' "${LD_LIBRARY_PATH-unset}"
printf 'LD_AUDIT=%s\n' "${LD_AUDIT-unset}"
printf 'GCONV_PATH=%s\n' "${GCONV_PATH-unset}"
printf 'LOCPATH=%s\n' "${LOCPATH-unset}"
printf 'UNLISTED=%s\n' "${HW_TEST_UNLISTED-unset}"
printf 'GTK_MODULES=%s\n' "${GTK_MODULES-unset}"
printf 'GIO_EXTRA_MODULES=%s\n' "${GIO_EXTRA_MODULES-unset}"
printf 'WAYLAND_DISPLAY=%s\n' "${WAYLAND_DISPLAY-unset}"
printf 'XDG_RUNTIME_DIR=%s\n' "${XDG_RUNTIME_DIR-unset}"
printf 'LC_ALL=%s\n' "${LC_ALL-unset}"
printf 'DBUS=%s\n' "${DBUS_SESSION_BUS_ADDRESS-unset}"
printf 'CWD=%s\n' "$(pwd)"
printf 'STDIN=%s\n' "$(readlink /proc/$$/fd/0)"
printf 'FD9=%s\n' "$(test -e /proc/$$/fd/9 && echo open || echo closed)"
)SH";

bool alive(qint64 pid)
{
    return pid > 0 && ::kill(pid_t(pid), 0) == 0;
}

// Uses up every descriptor under a low limit; gives them and the limit back
// when it goes out of scope (also when a check fails).
struct NoDescriptorsLeft {
    rlimit old {};
    std::vector<int> fds;
    int lastErrno = 0;
    NoDescriptorsLeft()
    {
        ::getrlimit(RLIMIT_NOFILE, &old);
        rlimit low = old;
        low.rlim_cur = std::min<rlim_t>(old.rlim_cur, 256);
        ::setrlimit(RLIMIT_NOFILE, &low);
        for (;;) {
            const int fd = ::open("/dev/null", O_RDONLY | O_CLOEXEC);
            if (fd < 0) {
                lastErrno = errno;
                break;
            }
            fds.push_back(fd);
        }
    }
    ~NoDescriptorsLeft()
    {
        for (int fd : fds)
            ::close(fd);
        ::setrlimit(RLIMIT_NOFILE, &old);
    }
    NoDescriptorsLeft(const NoDescriptorsLeft &) = delete;
    NoDescriptorsLeft &operator=(const NoDescriptorsLeft &) = delete;
};
}

class TestProcessRunner : public QObject
{
    Q_OBJECT

    QTemporaryDir m_dir;
    QString m_fake;

    QString path(const QString &name) const { return QDir(m_dir.path()).filePath(name); }

    qint64 waitForPid()
    {
        for (int i = 0; i < 100 && !QFile::exists(path("pid")); ++i)
            QTest::qWait(50);
        QFile file(path("pid"));
        if (!file.open(QIODevice::ReadOnly))
            return -1;
        return file.readAll().trimmed().toLongLong();
    }

    ProcessRunner *runner(QObject *parent)
    {
        auto *r = new ProcessRunner(parent);
        r->setProperty("engine", QStringLiteral("executable"));
        return r;
    }

    void reset()
    {
        QFile::remove(path("started"));
        QFile::remove(path("pid"));
    }

private Q_SLOTS:
    void initTestCase()
    {
        QVERIFY(m_dir.isValid());
        m_fake = path("python3");
        QFile file(m_fake);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write(FakePython);
        file.close();
        QVERIFY(QFile::setPermissions(m_fake, QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner));
        ProcessRunner::setHelperProgram(m_fake);
        // An inheritable descriptor of the app's that the helper must not get.
        const int fd = ::open(QFile::encodeName(m_fake).constData(), O_RDONLY);
        QVERIFY(fd >= 0 && ::dup2(fd, 9) == 9);
        QVERIFY(!(::fcntl(9, F_GETFD) & FD_CLOEXEC));
                // Inherited values the child must never see.
        qputenv("HEARTHWIRE_FRONTEND", "plasma");
        qputenv("HEARTHWIRE_AGENTS_PANEL", "1");
        qputenv("HEARTHWIRE_OMARCHY_BAR", "1");
        // Task 015: Hyprland's IPC and Omarchy's folder reach the helper.
        qputenv("HYPRLAND_INSTANCE_SIGNATURE", "hw-sig_1");
        qputenv("OMARCHY_PATH", "/usr/share/omarchy");
        qputenv("HEARTHWIRE_OTHER", "x");
        // Ways into python3 or the loader that the helper must never inherit.
        qputenv("PYTHONPATH", QFile::encodeName(m_dir.path()));
        qputenv("PYTHONSTARTUP", QFile::encodeName(path("startup.py")));
        qputenv("LD_PRELOAD", "/nonexistent/libhw-test-preload.so");
        qputenv("LD_LIBRARY_PATH", QFile::encodeName(m_dir.path()));
        qputenv("LD_AUDIT", "/nonexistent/libhw-test-audit.so");
        qputenv("GCONV_PATH", QFile::encodeName(m_dir.path()));
        qputenv("LOCPATH", QFile::encodeName(m_dir.path()));
        // Not on the allow-list: dropped. On it: kept.
        qputenv("HW_TEST_UNLISTED", "x");
        qputenv("GTK_MODULES", "hwplanted");
        qputenv("GIO_EXTRA_MODULES", QFile::encodeName(m_dir.path()));
        qputenv("WAYLAND_DISPLAY", "wayland-hw");
        qputenv("XDG_RUNTIME_DIR", QFile::encodeName(m_dir.path()));
        qputenv("LC_ALL", "C.UTF-8");
        qputenv("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/hw-bus");
        qputenv("HOME", QFile::encodeName(m_dir.path()));
    }

    void init()
    {
        reset();
        ProcessRunner::useFixtures(QString());
        ProcessRunner::setTimeoutOverride(0);
        ProcessRunner::setHelperProgram(m_fake);
        ProcessRunner::setOmarchyFlags(false, {}, false);
    }

    void cleanupTestCase()
    {
        ProcessRunner::setOmarchyFlags(false, {}, false);
    }

    void runsTheHelperWithTheAppEnvironment()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        const QString source = QStringLiteral("env HEARTHWIRE_RUN=7 HEARTHWIRE_APPLET=2147483648 python3 -P -m hearthwire --port-owner 80 --address '[::1]'");
        r->connectSource(source);
        QCOMPARE(spy.count(), 0);  // never inside connectSource
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 10000);
        QCOMPARE(spy.at(0).at(0).toString(), source);
        const QVariantMap data = spy.at(0).at(1).toMap();
        QCOMPARE(data.value("exit code").toInt(), 0);
        QCOMPARE(data.value("exit status").toInt(), 0);
        QCOMPARE(data.value("stderr").toString(), QString());
        const QStringList lines = data.value("stdout").toString().split(QLatin1Char('\n'), Qt::SkipEmptyParts);
        QCOMPARE(lines, (QStringList{
            "ARG --port-owner", "ARG 80", "ARG --address", "ARG [::1]",
            "FRONTEND=app", "AGENTS=unset", "BAR=unset", "HYPRLAND=hw-sig_1", "OMARCHY=/usr/share/omarchy", "RUN=7", "APPLET=2147483648", "OTHER=unset",
            "PYTHONPATH=unset", "PYTHONSTARTUP=unset", "LD_PRELOAD=unset", "LD_LIBRARY_PATH=unset", "LD_AUDIT=unset",
            "GCONV_PATH=unset", "LOCPATH=unset",
            "UNLISTED=unset", "GTK_MODULES=unset", "GIO_EXTRA_MODULES=unset", "WAYLAND_DISPLAY=wayland-hw",
            "XDG_RUNTIME_DIR=" + m_dir.path(), "LC_ALL=C.UTF-8", "DBUS=unix:path=/nonexistent/hw-bus",
            "CWD=" + QDir(m_dir.path()).canonicalPath(), "STDIN=/dev/null", "FD9=closed"}));
        QCOMPARE(ProcessRunner::running(), 0);
    }

    // Task 017 H2a (security-h1 I1): the app's helper always runs with -s
    // (no user site-packages: an old script install in ~/.local can't shadow
    // the packaged helper), whether the command has it or not; never twice.
    // The fake drops -P -s -m hearthwire with `shift 4`; check them here.
    void argvIsTheFixedPythonWithPSAndModule_data()
    {
        QTest::addColumn<QString>("source");
        QTest::addColumn<QString>("argv");
        QTest::newRow("with -s") << "python3 -P -s -m hearthwire --install-info" << "-P -s -m hearthwire --install-info\n";
        QTest::newRow("without -s") << "python3 -P -m hearthwire --install-info" << "-P -s -m hearthwire --install-info\n";
        QTest::newRow("usage run") << "env HEARTHWIRE_RUN=3 python3 -P -m hearthwire --json --providers=claude"
                                   << "-P -s -m hearthwire --json --providers=claude\n";
        QTest::newRow("-s as a helper value") << "python3 -P -m hearthwire --address -s"
                                              << "-P -s -m hearthwire --address -s\n";
    }

    void argvIsTheFixedPythonWithPSAndModule()
    {
        QFETCH(QString, source);
        QFETCH(QString, argv);
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        ProcessRunner::setHelperProgram(QStringLiteral("/bin/echo"));
        r->connectSource(source);
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 10000);
        QCOMPARE(spy.at(0).at(1).toMap().value("stdout").toString(), argv);
    }

    // The same at the interface: what a parsed command runs with.
    void helperArgumentsAlwaysHaveS()
    {
        QCOMPARE(ProcessRunner::helperArguments(HelperCommand::parse(QStringLiteral("python3 -P -m hearthwire --detect"))),
                 (QStringList{"-P", "-s", "-m", "hearthwire", "--detect"}));
        QCOMPARE(ProcessRunner::helperArguments(HelperCommand::parse(QStringLiteral("python3 -P -s -m hearthwire --detect"))),
                 (QStringList{"-P", "-s", "-m", "hearthwire", "--detect"}));
        // A refused command gives nothing to run.
        QCOMPARE(ProcessRunner::helperArguments(HelperCommand::parse(QStringLiteral("python3 -m hearthwire --detect"))),
                 QStringList());
        QCOMPARE(ProcessRunner::helperArguments(HelperCommand::parse(QStringLiteral("python3 -s -P -m hearthwire --detect"))),
                 QStringList());
    }

    void refusedCommandsStartNothing_data()
    {
        QTest::addColumn<QString>("source");
        QTest::newRow("shell") << "sh -c id";
        QTest::newRow("chained") << "python3 -P -m hearthwire --json; id";
        QTest::newRow("front end word") << "env HEARTHWIRE_FRONTEND=plasma python3 -P -m hearthwire --json";
        QTest::newRow("substitution") << "python3 -P -m hearthwire --json $(id)";
    }

    void refusedCommandsStartNothing()
    {
        QFETCH(QString, source);
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(source);
        QCOMPARE(spy.count(), 0);
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 5000);
        const QVariantMap data = spy.at(0).at(1).toMap();
        QCOMPARE(data.value("exit code").toInt(), ProcessRunner::ExitRefused);
        QCOMPARE(data.value("stdout").toString(), QString());
        QCOMPARE(data.value("stderr").toString(), QString());
        QTest::qWait(200);
        QVERIFY(!QFile::exists(path("started")));
    }

    void missingOrRelativeProgramIsRefused()
    {
        for (const QString &program : {path("nothing-here"), QStringLiteral("python3"), m_dir.path()}) {
            ProcessRunner::setHelperProgram(program);
            QObject owner;
            ProcessRunner *r = runner(&owner);
            QSignalSpy spy(r, &ProcessRunner::newData);
            r->connectSource(QStringLiteral("python3 -P -m hearthwire --json"));
            QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 5000);
            QCOMPARE(spy.at(0).at(1).toMap().value("exit code").toInt(), ProcessRunner::ExitRefused);
        }
        QVERIFY(!QFile::exists(path("started")));
    }

    void otherEnginesRunNothing()
    {
        QObject owner;
        auto *r = new ProcessRunner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --json"));
        QTest::qWait(300);
        QCOMPARE(spy.count(), 0);
        QVERIFY(!QFile::exists(path("started")));
    }

    void exitCodeAndStderrArePassedOn()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --fail"));
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 10000);
        const QVariantMap data = spy.at(0).at(1).toMap();
        QCOMPARE(data.value("exit code").toInt(), 3);
        QCOMPARE(data.value("stdout").toString(), QStringLiteral("out\n"));
        QCOMPARE(data.value("stderr").toString(), QStringLiteral("the error\n"));
    }

    void stdoutOverTheCapStopsTheHelper()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --big"));
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 15000);
        const QVariantMap data = spy.at(0).at(1).toMap();
        QCOMPARE(data.value("exit code").toInt(), ProcessRunner::ExitStopped);
        QCOMPARE(data.value("exit status").toInt(), 1);
        QCOMPARE(data.value("stdout").toString(), QString());
        QCOMPARE(data.value("stderr").toString(), QString());
    }

    void stderrKeepsOnlyTheLastPart()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --noisy"));
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 10000);
        const QString err = spy.at(0).at(1).toMap().value("stderr").toString();
        QCOMPARE(err.size(), int(ProcessRunner::MaxStderr));
        QVERIFY(err.endsWith(QStringLiteral("last line")));
    }

    void timeLimitStopsTheHelper()
    {
        ProcessRunner::setTimeoutOverride(500);
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --sleep"));
        const qint64 pid = waitForPid();
        QVERIFY(alive(pid));
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 10000);
        const QVariantMap data = spy.at(0).at(1).toMap();
        QCOMPARE(data.value("exit code").toInt(), ProcessRunner::ExitTimedOut);
        QCOMPARE(data.value("stdout").toString(), QString());
        QTRY_VERIFY_WITH_TIMEOUT(!alive(pid), 5000);
    }

    void timeLimits()
    {
        HelperCommand vault = HelperCommand::parse(QStringLiteral("python3 -P -m hearthwire --vault unlock"));
        HelperCommand vaultS = HelperCommand::parse(QStringLiteral("env HEARTHWIRE_RUN=3 python3 -P -s -m hearthwire --vault status"));
        HelperCommand usage = HelperCommand::parse(QStringLiteral("python3 -P -m hearthwire --json --providers=claude"));
        // "--vault" as a value, not the helper option: the normal limit.
        HelperCommand value = HelperCommand::parse(QStringLiteral("python3 -P -m hearthwire --port-owner 80 --address '--vault'"));
        HelperCommand later = HelperCommand::parse(QStringLiteral("python3 -P -m hearthwire --json --vault"));
        QVERIFY(vault.ok && vaultS.ok && usage.ok && value.ok && later.ok);
        QCOMPARE(ProcessRunner::timeoutFor(vault), ProcessRunner::VaultTimeoutMs);
        QCOMPARE(ProcessRunner::timeoutFor(vaultS), ProcessRunner::VaultTimeoutMs);
        QCOMPARE(ProcessRunner::timeoutFor(usage), ProcessRunner::DefaultTimeoutMs);
        QCOMPARE(ProcessRunner::timeoutFor(value), ProcessRunner::DefaultTimeoutMs);
        QCOMPARE(ProcessRunner::timeoutFor(later), ProcessRunner::DefaultTimeoutMs);
    }

    void killGraceIsPerCall()
    {
        auto grace = [](const char *source) { return ProcessRunner::graceFor(HelperCommand::parse(QString::fromLatin1(source))); };
        QCOMPARE(grace("python3 -P -m hearthwire --omarchy-setup status"), 6000);
        QCOMPARE(grace("env HEARTHWIRE_RUN=3 python3 -P -s -m hearthwire --omarchy-setup add --bar"), 6000);
        QCOMPARE(grace("python3 -P -m hearthwire --json --providers=claude"), 3000);
        QCOMPARE(grace("python3 -P -m hearthwire --vault unlock"), 3000);
        QCOMPARE(grace("python3 -P -m hearthwire --agents-panel clear"), 3000);
        // "--omarchy-setup" as a value, not the helper option.
        QCOMPARE(grace("python3 -P -m hearthwire --port-owner 80 --address '--omarchy-setup'"), 3000);
        QCOMPARE(grace("python3 -P -m hearthwire --json --omarchy-setup"), 3000);
        QCOMPARE(grace("python3 -P -m hearthwire --omarchy-setup status; id"), 3000);  // refused command
    }

    // A setup call that needs 4 s to undo after SIGTERM finishes its undo when
    // stopped; the same helper behaviour in any other call is killed at 3 s.
    void aStoppedSetupCallGetsTimeToUndo()
    {
        QFile::remove(m_dir.path() + QStringLiteral("/undone"));
        QObject owner;
        ProcessRunner *r = runner(&owner);
        const QString source = QStringLiteral("python3 -P -m hearthwire --omarchy-setup slowundo");
        r->connectSource(source);
        const qint64 pid = waitForPid();
        QVERIFY(alive(pid));
        r->disconnectSource(source);
        QTest::qWait(3600);
        QVERIFY(alive(pid));  // past the ordinary 3 s grace
        QTRY_VERIFY_WITH_TIMEOUT(!alive(pid), 5000);
        QVERIFY(QFile::exists(m_dir.path() + QStringLiteral("/undone")));
    }

    void anOtherCallIsKilledAfterTheOrdinaryGrace()
    {
        QFile::remove(m_dir.path() + QStringLiteral("/undone"));
        QObject owner;
        ProcessRunner *r = runner(&owner);
        const QString source = QStringLiteral("python3 -P -m hearthwire --sleep-undo");
        r->connectSource(source);
        const qint64 pid = waitForPid();
        r->disconnectSource(source);
        QTRY_VERIFY_WITH_TIMEOUT(!alive(pid), 4500);
        QTest::qWait(1500);
        QVERIFY(!QFile::exists(m_dir.path() + QStringLiteral("/undone")));
    }

    void quittingWaitsForASetupCallsUndo()
    {
        QFile::remove(m_dir.path() + QStringLiteral("/undone"));
        auto *owner = new QObject;
        ProcessRunner *r = runner(owner);
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --omarchy-setup slowundo"));
        const qint64 pid = waitForPid();
        QVERIFY(alive(pid));
        QElapsedTimer waited;
        waited.start();
        delete owner;
        QVERIFY2(waited.elapsed() >= 3500 && waited.elapsed() < 7500, qPrintable(QString::number(waited.elapsed())));
        QVERIFY(QFile::exists(m_dir.path() + QStringLiteral("/undone")));
        QVERIFY(!alive(pid));
    }

    void inheritedVariablesTheHelperNeverGets_data()
    {
        QTest::addColumn<QString>("name");
        QTest::addColumn<bool>("stripped");
        for (const char *name : {"HEARTHWIRE_FRONTEND", "HEARTHWIRE_AGENTS_PANEL", "HEARTHWIRE_OMARCHY_BAR", "HEARTHWIRE_", "PYTHONPATH", "PYTHONHOME",
                                 "PYTHONSTARTUP", "PYTHONSAFEPATH", "PYTHONUSERBASE", "PYTHONINSPECT", "PYTHON",
                                 "LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT", "GCONV_PATH", "LOCPATH"})
            QTest::newRow(name) << QString::fromLatin1(name) << true;
        // Not on the allow-list (review-4 LOW-1): module and plugin
        // folders of GTK, GIO and Qt, and anything unknown.
        for (const char *name : {"GTK_PATH", "GTK_MODULES", "GTK3_MODULES", "GTK_EXE_PREFIX", "GTK_IM_MODULE_FILE",
                                 "GIO_EXTRA_MODULES", "GIO_MODULE_DIR", "GDK_PIXBUF_MODULE_FILE", "GDK_PIXBUF_MODULEDIR",
                                 "QT_PLUGIN_PATH", "QT_QPA_PLATFORM_PLUGIN_PATH", "QML_IMPORT_PATH", "QML2_IMPORT_PATH",
                                 "QML_XHR_ALLOW_FILE_READ", "QT_QUICK_CONTROLS_STYLE_PATH", "LD_BIND_NOW", "MYPYTHONPATH",
                                 "hearthwire_x", "MYGCONV_PATH", "HW_TEST_DIR", "XDG", "LC", "SSH_AUTH_SOCK", "PATHX",
                                 "XDG_ACTIVATION_TOKEN",
                                 // Task 015: exactly two names were added; their neighbours stay out.
                                 "HYPRLAND_INSTANCE_SIGNATUREX", "HYPRLAND_INSTANCE", "HYPRLAND_CMD", "HYPRLAND_TRACE",
                                 "HYPRLAND_NO_RT", "OMARCHY_PATHS", "OMARCHY", "OMARCHY_BAR", "omarchy_path",
                                 "hyprland_instance_signature"})
            QTest::newRow(name) << QString::fromLatin1(name) << true;
        for (const char *name : {"PATH", "HOME", "USER", "LOGNAME", "SHELL", "TERM", "LANG", "LANGUAGE", "LC_ALL",
                                 "LC_MESSAGES", "TZ", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
                                 "XDG_CACHE_HOME", "XDG_DATA_DIRS", "DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY",
                                 "DISPLAY", "XAUTHORITY", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "https_proxy",
                                 "HTTPS_PROXY", "NO_PROXY", "SSL_CERT_FILE", "QT_QPA_PLATFORM", "QT_QPA_PLATFORMTHEME",
                                 "QT_SCALE_FACTOR", "XCURSOR_SIZE", "HYPRLAND_INSTANCE_SIGNATURE", "OMARCHY_PATH"})
            QTest::newRow(name) << QString::fromLatin1(name) << false;
    }

    void inheritedVariablesTheHelperNeverGets()
    {
        QFETCH(QString, name);
        QFETCH(bool, stripped);
        QCOMPARE(ProcessRunner::passedToHelper(name), !stripped);
    }

    // --- Task 015 B2: HEARTHWIRE_AGENTS_PANEL and HEARTHWIRE_OMARCHY_BAR come
    // only from the app's own flags, only on the exact usage command shape.
    void agentsPanelList_data()
    {
        QTest::addColumn<QStringList>("providers");
        QTest::addColumn<QString>("value");
        QTest::newRow("none on") << QStringList{} << QStringLiteral("none");
        QTest::newRow("one") << QStringList{"claude"} << QStringLiteral("claude");
        QTest::newRow("catalog order") << QStringList{"grok", "claude", "antigravity"} << QStringLiteral("claude,antigravity,grok");
        QTest::newRow("all seven") << QStringList{"devin", "copilot", "grok", "codex", "cursor", "antigravity", "claude"}
                                   << QStringLiteral("claude,codex,cursor,antigravity,copilot,devin,grok");
        QTest::newRow("duplicates once") << QStringList{"codex", "codex", "claude", "codex"} << QStringLiteral("claude,codex");
        QTest::newRow("unknown ids dropped") << QStringList{"agy", "claude", "Claude", "", "none", "claude,codex", "x;id"}
                                             << QStringLiteral("claude");
        QTest::newRow("only unknown ids") << QStringList{"agy", "ollama", "CLAUDE"} << QStringLiteral("none");
    }

    void agentsPanelList()
    {
        QFETCH(QStringList, providers);
        QFETCH(QString, value);
        QCOMPARE(ProcessRunner::agentsPanelList(providers), value);
        // The helper's grammar: none, or catalog ids, no duplicates.
        static const QRegularExpression grammar(QStringLiteral(
            "^(none|(claude|codex|cursor|antigravity|copilot|devin|grok)(,(claude|codex|cursor|antigravity|copilot|devin|grok))*)$"));
        QVERIFY(grammar.match(value).hasMatch());
        const QStringList ids = value.split(QLatin1Char(','));
        QCOMPARE(QSet<QString>(ids.cbegin(), ids.cend()).size(), ids.size());
    }

    void omarchyVariablesOnlyForTheUsageShape_data()
    {
        QTest::addColumn<QString>("source");
        QTest::addColumn<bool>("usage");
        // Task 017 H2a (review-h1 L4): the variables go only to the main
        // refresh run, RefreshGate.js usageCommand(): exactly one env word,
        // HEARTHWIRE_RUN. The Settings "check providers" run
        // (configUsage.qml, no env word) is a usage command but gets neither:
        // it would rewrite the bar file with only the providers it checks.
        QTest::addColumn<bool>("refresh");
        QTest::newRow("RefreshGate shape") << "env HEARTHWIRE_RUN=12 python3 -P -m hearthwire --json --providers=claude,codex" << true
                                           << true;
        QTest::newRow("-s") << "env HEARTHWIRE_RUN=1 python3 -P -s -m hearthwire --json --providers=claude" << true << true;
        QTest::newRow("no providers yet") << "env HEARTHWIRE_RUN=0 python3 -P -m hearthwire --json --providers=" << true << true;
        QTest::newRow("Settings check (configUsage.qml)") << "python3 -P -m hearthwire --json --providers=claude,codex" << true
                                                          << false;
        QTest::newRow("no env word") << "python3 -P -m hearthwire --json --providers=grok" << true << false;
        QTest::newRow("applet word") << "env HEARTHWIRE_RUN=1 HEARTHWIRE_APPLET=2147483648 python3 -P -m hearthwire --json --providers=claude"
                                     << true << false;
        QTest::newRow("applet word first") << "env HEARTHWIRE_APPLET=2147483648 HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=claude"
                                           << true << false;
        QTest::newRow("applet word only") << "env HEARTHWIRE_APPLET=1 python3 -P -m hearthwire --json --providers=claude" << true
                                          << false;
        QTest::newRow("a quoted value") << "python3 -P -m hearthwire --json '--providers=claude'" << true << false;
        QTest::newRow("a quoted value, refresh") << "env HEARTHWIRE_RUN=2 python3 -P -m hearthwire --json '--providers=claude'"
                                                 << true << true;

        QTest::newRow("no --providers") << "env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json" << false << false;
        QTest::newRow("no --json") << "env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --providers=claude" << false << false;
        QTest::newRow("swapped") << "env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --providers=claude --json" << false << false;
        QTest::newRow("an extra option") << "env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=claude --verbose" << false
                                         << false;
        QTest::newRow("an option before") << "env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --debug --json --providers=claude" << false
                                          << false;
        QTest::newRow("--providers as two words") << "python3 -P -m hearthwire --json --providers claude" << false << false;
        QTest::newRow("--json twice") << "python3 -P -m hearthwire --json --json --providers=claude" << false << false;
        QTest::newRow("--providers twice") << "python3 -P -m hearthwire --json --providers=claude --providers=codex" << false << false;
        QTest::newRow("upper-case id") << "python3 -P -m hearthwire --json --providers=Claude" << false << false;
        QTest::newRow("a stray comma") << "python3 -P -m hearthwire --json --providers=claude," << false << false;
        QTest::newRow("setup") << "python3 -P -m hearthwire --omarchy-setup status" << false << false;
        QTest::newRow("setup, run word") << "env HEARTHWIRE_RUN=4 python3 -P -m hearthwire --omarchy-setup status" << false << false;
        QTest::newRow("agents-panel clear") << "python3 -P -m hearthwire --agents-panel clear" << false << false;
        QTest::newRow("vault") << "env HEARTHWIRE_RUN=3 HEARTHWIRE_APPLET=2147483648 python3 -P -m hearthwire --vault status" << false
                               << false;
        QTest::newRow("install info") << "python3 -P -s -m hearthwire --install-info" << false << false;
        QTest::newRow("refused command") << "env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=claude; id" << false
                                         << false;
    }

    void omarchyVariablesOnlyForTheUsageShape()
    {
        QFETCH(QString, source);
        QFETCH(bool, usage);
        QFETCH(bool, refresh);
        const HelperCommand command = HelperCommand::parse(source);
        QCOMPARE(ProcessRunner::isUsageCommand(command), usage);
        using Env = QList<QPair<QString, QString>>;
        const Env both{{QStringLiteral("HEARTHWIRE_AGENTS_PANEL"), QStringLiteral("claude,grok")},
                       {QStringLiteral("HEARTHWIRE_OMARCHY_BAR"), QStringLiteral("1")}};
        ProcessRunner::setOmarchyFlags(true, {"grok", "claude"}, true);
        QCOMPARE(ProcessRunner::omarchyEnvironment(command), refresh ? both : Env());
        // Each flag alone adds only its own variable.
        ProcessRunner::setOmarchyFlags(true, {}, false);
        const Env panel{{QStringLiteral("HEARTHWIRE_AGENTS_PANEL"), QStringLiteral("none")}};
        QCOMPARE(ProcessRunner::omarchyEnvironment(command), refresh ? panel : Env());
        ProcessRunner::setOmarchyFlags(false, {"claude"}, true);
        const Env bar{{QStringLiteral("HEARTHWIRE_OMARCHY_BAR"), QStringLiteral("1")}};
        QCOMPARE(ProcessRunner::omarchyEnvironment(command), refresh ? bar : Env());
        // Both flags off: nothing, whatever the provider list says.
        ProcessRunner::setOmarchyFlags(false, {"claude", "codex"}, false);
        QCOMPARE(ProcessRunner::omarchyEnvironment(command), Env());
    }

    // A run of a subset still passes the FULL panel list (the helper keeps
    // the records of the providers that run doesn't ask for).
    void aSubsetRunStillPassesTheFullList()
    {
        using Env = QList<QPair<QString, QString>>;
        ProcessRunner::setOmarchyFlags(true, {"claude", "codex", "grok"}, false);
        auto listed = [](const char *source) {
            const Env env = ProcessRunner::omarchyEnvironment(HelperCommand::parse(QString::fromLatin1(source)));
            return env.isEmpty() ? QStringLiteral("<no variable>") : env.first().second;
        };
        QCOMPARE(listed("env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=codex"), QStringLiteral("claude,codex,grok"));
        QCOMPARE(listed("env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=devin"), QStringLiteral("claude,codex,grok"));
        QCOMPARE(listed("env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers="), QStringLiteral("claude,codex,grok"));
        QCOMPARE(listed("env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=claude,codex,grok"),
                 QStringLiteral("claude,codex,grok"));
        QCOMPARE(listed("env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=codex --verbose"),
                 QStringLiteral("<no variable>"));
        // The Settings check of a subset: no variable at all.
        QCOMPARE(listed("python3 -P -m hearthwire --json --providers=codex"), QStringLiteral("<no variable>"));
        ProcessRunner::setOmarchyFlags(false, {}, false);
    }

    // End to end through the fake helper: the flags reach exactly the usage
    // run; the inherited HEARTHWIRE_AGENTS_PANEL=1 / HEARTHWIRE_OMARCHY_BAR=1
    // (initTestCase) never do, flags on or off.
    void omarchyVariablesReachOnlyTheUsageRun_data()
    {
        QTest::addColumn<QString>("source");
        QTest::addColumn<bool>("agentsPanel");
        QTest::addColumn<QStringList>("providers");
        QTest::addColumn<bool>("bar");
        QTest::addColumn<QString>("agents");
        QTest::addColumn<QString>("barValue");
        const QString usage = QStringLiteral("env HEARTHWIRE_RUN=5 python3 -P -m hearthwire --json --providers=claude,codex");
        const QString setup = QStringLiteral("python3 -P -m hearthwire --omarchy-setup status");
        QTest::newRow("usage, both on") << usage << true << QStringList{"codex", "claude"} << true << "claude,codex" << "1";
        QTest::newRow("usage, panel on, no provider") << usage << true << QStringList{} << false << "none" << "unset";
        QTest::newRow("usage, both off") << usage << false << QStringList{"claude"} << false << "unset" << "unset";
        QTest::newRow("setup, both on") << setup << true << QStringList{"claude"} << true << "unset" << "unset";
        QTest::newRow("extra option, both on") << usage + QStringLiteral(" --verbose") << true << QStringList{"claude"} << true
                                               << "unset" << "unset";
        // Task 017 H2a (review-h1 L4): configUsage.qml's check, flags on.
        QTest::newRow("Settings check, both on") << QStringLiteral("python3 -P -m hearthwire --json --providers=claude,codex") << true
                                                 << QStringList{"claude"} << true << "unset" << "unset";
    }

    void omarchyVariablesReachOnlyTheUsageRun()
    {
        QFETCH(QString, source);
        QFETCH(bool, agentsPanel);
        QFETCH(QStringList, providers);
        QFETCH(bool, bar);
        QFETCH(QString, agents);
        QFETCH(QString, barValue);
        ProcessRunner::setOmarchyFlags(agentsPanel, providers, bar);
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(source);
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 10000);
        ProcessRunner::setOmarchyFlags(false, {}, false);
        const QStringList lines = spy.at(0).at(1).toMap().value("stdout").toString().split(QLatin1Char('\n'));
        QVERIFY(lines.contains(QStringLiteral("FRONTEND=app")));
        QVERIFY2(lines.contains(QStringLiteral("AGENTS=") + agents), qPrintable(lines.join(QLatin1Char('|'))));
        QVERIFY2(lines.contains(QStringLiteral("BAR=") + barValue), qPrintable(lines.join(QLatin1Char('|'))));
        QVERIFY(lines.contains(QStringLiteral("HYPRLAND=hw-sig_1")));
        QVERIFY(lines.contains(QStringLiteral("OMARCHY=/usr/share/omarchy")));
        QVERIFY(lines.contains(QStringLiteral("OTHER=unset")));
    }

    // A command can never name them itself (HelperCommand's env words).
    void aCommandCannotSetThem_data()
    {
        QTest::addColumn<QString>("source");
        QTest::newRow("agents panel word") << "env HEARTHWIRE_AGENTS_PANEL=1 python3 -P -m hearthwire --json --providers=claude";
        QTest::newRow("bar word") << "env HEARTHWIRE_OMARCHY_BAR=1 python3 -P -m hearthwire --json --providers=claude";
        QTest::newRow("both after RUN") << "env HEARTHWIRE_RUN=1 HEARTHWIRE_OMARCHY_BAR=1 python3 -P -m hearthwire --json --providers=claude";
        QTest::newRow("signature word") << "env HYPRLAND_INSTANCE_SIGNATURE=x python3 -P -m hearthwire --omarchy-setup status";
        QTest::newRow("omarchy word") << "env OMARCHY_PATH=/tmp python3 -P -m hearthwire --omarchy-setup status";
    }

    void aCommandCannotSetThem()
    {
        QFETCH(QString, source);
        QVERIFY(!HelperCommand::parse(source).ok);
    }

    // QProcess reports a start that fails for want of descriptors from
    // inside start() (review-1 #1): the reply must still come on a later
    // turn, exactly once, and nothing may touch the freed job.
    void aStartFailureRepliesOnALaterTurn()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        {
            NoDescriptorsLeft exhausted;
            QVERIFY(exhausted.lastErrno == EMFILE || exhausted.lastErrno == ENFILE);
            r->connectSource(QStringLiteral("python3 -P -m hearthwire --json"));
            QCOMPARE(spy.count(), 0);  // never inside connectSource
            QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 5000);
            QCOMPARE(spy.at(0).at(1).toMap().value("exit code").toInt(), ProcessRunner::ExitRefused);
            QCOMPARE(ProcessRunner::running(), 0);
        }
        QTest::qWait(200);
        QCOMPARE(spy.count(), 1);
        QVERIFY(!QFile::exists(path("started")));
        // The runner still works once descriptors are back.
        r->disconnectSource(QStringLiteral("python3 -P -m hearthwire --json"));
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --json"));
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 2, 10000);
        QCOMPARE(spy.at(1).at(1).toMap().value("exit code").toInt(), 0);
    }

    void disconnectStopsTheHelperWithoutAReply()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        const QString source = QStringLiteral("python3 -P -m hearthwire --sleep");
        r->connectSource(source);
        const qint64 pid = waitForPid();
        QVERIFY(alive(pid));
        r->disconnectSource(source);
        QVERIFY(r->connectedSources().isEmpty());
        QTRY_VERIFY_WITH_TIMEOUT(!alive(pid), 5000);
        QTest::qWait(200);
        QCOMPARE(spy.count(), 0);
        QTRY_COMPARE_WITH_TIMEOUT(ProcessRunner::running(), 0, 5000);
    }

    void destroyingTheSourceStopsItsHelpers()
    {
        auto *owner = new QObject;
        ProcessRunner *r = runner(owner);
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --sleep"));
        const qint64 pid = waitForPid();
        QVERIFY(alive(pid));
        delete owner;
        QTRY_VERIFY_WITH_TIMEOUT(!alive(pid), 5000);
        QCOMPARE(ProcessRunner::running(), 0);
    }

    void atMostMaxRunning()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        for (int i = 0; i < ProcessRunner::MaxRunning; ++i)
            r->connectSource(QStringLiteral("env HEARTHWIRE_RUN=%1 python3 -P -m hearthwire --sleep").arg(i));
        QCOMPARE(ProcessRunner::running(), ProcessRunner::MaxRunning);
        r->connectSource(QStringLiteral("env HEARTHWIRE_RUN=99 python3 -P -m hearthwire --json"));
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 1, 5000);
        QCOMPARE(spy.at(0).at(1).toMap().value("exit code").toInt(), ProcessRunner::ExitStopped);
        r->setConnectedSources({});
        QTRY_COMPARE_WITH_TIMEOUT(ProcessRunner::running(), 0, 10000);
    }

    void fixturesNeverRunAnything()
    {
        QFile book(path("book.json"));
        QVERIFY(book.open(QIODevice::WriteOnly));
        book.write(R"([{"match": "--json --providers=", "exitCode": 0, "stdoutFile": "snap.json"},
                       {"match": "--detect", "exitCode": 2, "stdout": "x", "stderr": "y"}])");
        book.close();
        QFile snap(path("snap.json"));
        QVERIFY(snap.open(QIODevice::WriteOnly));
        snap.write("{\"providers\":[]}");
        snap.close();
        QVERIFY(ProcessRunner::useFixtures(path("book.json")));
        QVERIFY(ProcessRunner::fixtures());

        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        r->connectSource(QStringLiteral("env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --json --providers=claude"));
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --detect"));
        r->connectSource(QStringLiteral("python3 -P -m hearthwire --prompts list"));
        // A non-helper command is refused even when the book would match it.
        r->connectSource(QStringLiteral("sh -c '--json --providers='"));
        QTRY_COMPARE_WITH_TIMEOUT(spy.count(), 4, 5000);
        QCOMPARE(spy.at(0).at(1).toMap().value("stdout").toString(), QStringLiteral("{\"providers\":[]}"));
        QCOMPARE(spy.at(1).at(1).toMap().value("exit code").toInt(), 2);
        QCOMPARE(spy.at(1).at(1).toMap().value("stderr").toString(), QStringLiteral("y"));
        QCOMPARE(spy.at(2).at(1).toMap().value("exit code").toInt(), ProcessRunner::ExitRefused);
        QCOMPARE(spy.at(3).at(1).toMap().value("exit code").toInt(), ProcessRunner::ExitRefused);
        QVERIFY(!QFile::exists(path("started")));
        QCOMPARE(ProcessRunner::running(), 0);
    }

    // 028 M-1 app row: a fixture book's "phase" rules match only while
    // that phase is set (the --checks' unlocked vault); rules without one
    // always. No book: refused, nothing changes. useFixtures() clears it.
    void fixturePhases()
    {
        QVERIFY(!ProcessRunner::setFixturePhase(QStringLiteral("vault")));
        QFile book(path("phases.json"));
        QVERIFY(book.open(QIODevice::WriteOnly));
        book.write(R"([{"phase": "vault", "match": "--vault status$", "exitCode": 0, "stdout": "unlocked"},
                       {"phase": "other", "match": "--vault", "exitCode": 0, "stdout": "other"},
                       {"match": "--vault status$", "exitCode": 0, "stdout": "unavailable"}])");
        book.close();
        QVERIFY(ProcessRunner::useFixtures(path("phases.json")));
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        const auto ask = [&](int run) {
            const QString source = QStringLiteral("env HEARTHWIRE_RUN=%1 python3 -P -m hearthwire --vault status").arg(run);
            const int before = spy.count();
            r->connectSource(source);
            if (!QTest::qWaitFor([&] { return spy.count() > before; }, 5000))
                return QStringLiteral("(no reply)");
            return spy.last().at(1).toMap().value("stdout").toString();
        };
        QCOMPARE(ask(1), QStringLiteral("unavailable"));
        QVERIFY(ProcessRunner::setFixturePhase(QStringLiteral("vault")));
        QCOMPARE(ask(2), QStringLiteral("unlocked"));
        QVERIFY(ProcessRunner::setFixturePhase(QString()));
        QCOMPARE(ask(3), QStringLiteral("unavailable"));
        QVERIFY(ProcessRunner::setFixturePhase(QStringLiteral("vault")));
        QVERIFY(ProcessRunner::useFixtures(path("phases.json")));
        QCOMPARE(ask(4), QStringLiteral("unavailable"));
        QVERIFY(ProcessRunner::useFixtures(QString()));
        QVERIFY(!ProcessRunner::setFixturePhase(QStringLiteral("vault")));
        QVERIFY(!QFile::exists(path("started")));
    }

    void replyOnlyWhileConnected()
    {
        QObject owner;
        ProcessRunner *r = runner(&owner);
        QSignalSpy spy(r, &ProcessRunner::newData);
        const QString source = QStringLiteral("python3 -P -m hearthwire --json");
        r->connectSource(source);
        r->disconnectSource(source);
        QTest::qWait(500);
        QCOMPARE(spy.count(), 0);
    }
};

QTEST_GUILESS_MAIN(TestProcessRunner)
#include "tst_processrunner.moc"
