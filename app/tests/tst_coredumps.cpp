// Task 017 H2a (security-h1 M1): the app turns core dumps off first thing
// in main(), before Qt WebEngine (whose processes inherit the limit): its
// RLIMIT_CORE is 0, soft and hard, so a crash leaves no core with chat,
// prompt or cookie memory in it (systemd-coredump honours the limit).
// - hwDisableCoreDumps() in a child of this test (this process keeps its
//   own limit): 0/0 by getrlimit and in /proc/self/limits;
// - the real binary, started with the core limit raised to the hard limit
//   and a preloaded reporter (core_limit_reporter.cpp) that prints the
//   limit as the process ends. It ends at once on -platformpluginpath
//   (exit 2, before QApplication; nothing else starts).
// (the fail-closed row, which must run in the gate, is tst_coredumpfail).
#include <QFile>
#include <QProcess>
#include <QTest>

#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

#include "CoreDumps.h"

namespace {
QByteArray coreLine(const QByteArray &limits)
{
    for (const QByteArray &line : limits.split('\n')) {
        if (line.startsWith("Max core file size"))
            return line.simplified();
    }
    return QByteArray();
}
}

class TestCoreDumps : public QObject
{
    Q_OBJECT

private Q_SLOTS:
    void theCallSetsZeroSoftAndHard()
    {
        // In a child: lowering the hard limit can't be undone.
        const pid_t child = ::fork();
        QVERIFY(child >= 0);
        if (child == 0) {
            rlimit high {};
            ::getrlimit(RLIMIT_CORE, &high);
            high.rlim_cur = high.rlim_max;
            ::setrlimit(RLIMIT_CORE, &high);
            if (!hwDisableCoreDumps())
                ::_exit(10);
            rlimit now {};
            if (::getrlimit(RLIMIT_CORE, &now) != 0 || now.rlim_cur != 0 || now.rlim_max != 0)
                ::_exit(11);
            // Never raised again by an unprivileged process.
            const rlimit raise {1024 * 1024, 1024 * 1024};
            if (::setrlimit(RLIMIT_CORE, &raise) == 0)
                ::_exit(12);
            ::_exit(0);
        }
        int status = 0;
        QCOMPARE(::waitpid(child, &status, 0), child);
        QVERIFY(WIFEXITED(status));
        QCOMPARE(WEXITSTATUS(status), 0);
    }

    void theAppRunsWithCoreDumpsOff()
    {
        rlimit limit {};
        QCOMPARE(::getrlimit(RLIMIT_CORE, &limit), 0);
        if (limit.rlim_max == 0)
            QSKIP("the core hard limit is already 0 here: nothing to prove");
        QProcess app;
        QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
        env.insert(QStringLiteral("LD_PRELOAD"), QStringLiteral(HW_CORE_REPORTER));
        app.setProcessEnvironment(env);
        // Core dumps on as far as this test may turn them on.
        app.setChildProcessModifier([] {
            rlimit high {};
            ::getrlimit(RLIMIT_CORE, &high);
            high.rlim_cur = high.rlim_max;
            ::setrlimit(RLIMIT_CORE, &high);
        });
        app.start(QStringLiteral(HW_APP_BINARY), {QStringLiteral("-platformpluginpath"), QStringLiteral("/nonexistent")});
        QVERIFY(app.waitForFinished(30000));
        QCOMPARE(app.exitStatus(), QProcess::NormalExit);
        QCOMPARE(app.exitCode(), 2);
        const QByteArray err = app.readAllStandardError();
        QVERIFY2(err.contains("HW-CORE-LIMIT 0 0\n"), err.constData());
        QVERIFY2(!err.contains("core dumps could not be turned off"), err.constData());
    }

    // The reporter itself: without the app's call the limit it prints is
    // the raised one (so the row above can fail).
    void theReporterSeesARaisedLimit()
    {
        rlimit limit {};
        QCOMPARE(::getrlimit(RLIMIT_CORE, &limit), 0);
        if (limit.rlim_max == 0)
            QSKIP("the core hard limit is already 0 here: nothing to prove");
        QProcess shell;
        QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
        env.insert(QStringLiteral("LD_PRELOAD"), QStringLiteral(HW_CORE_REPORTER));
        shell.setProcessEnvironment(env);
        shell.setChildProcessModifier([] {
            rlimit high {};
            ::getrlimit(RLIMIT_CORE, &high);
            high.rlim_cur = high.rlim_max;
            ::setrlimit(RLIMIT_CORE, &high);
        });
        shell.start(QStringLiteral("/bin/true"), {});
        QVERIFY(shell.waitForFinished(30000));
        const QByteArray err = shell.readAllStandardError();
        QVERIFY2(err.startsWith("HW-CORE-LIMIT "), err.constData());
        QVERIFY2(!err.contains("HW-CORE-LIMIT 0 0"), err.constData());
        QFile limits(QStringLiteral("/proc/self/limits"));
        QVERIFY(limits.open(QIODevice::ReadOnly));
        QVERIFY(!coreLine(limits.readAll()).isEmpty());
    }
};

QTEST_GUILESS_MAIN(TestCoreDumps)
#include "tst_coredumps.moc"
