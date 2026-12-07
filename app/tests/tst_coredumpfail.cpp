// Task 017 H2 round 2 (security-h2 L1): the core dump switch-off fails
// closed. The real binary with a preloaded setrlimit that refuses
// RLIMIT_CORE (core_limit_failer.cpp) prints the one fixed line and exits 1,
// before anything else starts. Needs no core limit, so it runs in the gate
// (unlike tst_coredumps, whose rows skip where the hard limit is 0).
#include <QProcess>
#include <QTest>

class TestCoreDumpFail : public QObject
{
    Q_OBJECT

private Q_SLOTS:
    void aRefusedLimitStopsTheApp()
    {
        QProcess app;
        QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
        env.insert(QStringLiteral("LD_PRELOAD"), QStringLiteral(HW_CORE_FAILER));
        app.setProcessEnvironment(env);
        app.start(QStringLiteral(HW_APP_BINARY), {});
        QVERIFY(app.waitForFinished(30000));
        QCOMPARE(app.exitStatus(), QProcess::NormalExit);
        QCOMPARE(app.exitCode(), 1);
        const QByteArray err = app.readAllStandardError();
        QCOMPARE(err, QByteArrayLiteral("hearthwire-hyprland: core dumps could not be turned off\n"));
    }
};

QTEST_GUILESS_MAIN(TestCoreDumpFail)
#include "tst_coredumpfail.moc"
