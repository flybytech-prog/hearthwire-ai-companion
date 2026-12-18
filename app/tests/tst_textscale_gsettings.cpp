// TextScale's gsettings fallback (task 026 decision-1 Q1), without any bus:
// start() on a connection that is not connected gets no portal answer, so
// the fallback runs. Only a fake gsettings the test writes into a temp
// folder runs (TextScale::setFallbackProgram, set before anything else);
// never the real /usr/bin/gsettings and never a bus. The fake records its
// argv, environment, stdin, an inherited descriptor and its working folder,
// then answers as the "mode" file says. The portal-answers-no-process rows
// are in tst_textscaleportal.cpp (private bus).
#include <QDBusConnection>
#include <QDBusVariant>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QGuiApplication>
#include <QRegularExpression>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>

#include <csignal>
#include <fcntl.h>
#include <unistd.h>

#include "TextScale.h"

namespace {
// @DIR@ and @FD@ are filled in by the test. Absolute tools only: the fake
// gets no PATH.
const char FakeGsettings[] = R"SH(#!/bin/sh
dir='@DIR@'
echo $$ > "$dir/pid"
{
printf 'ARG %s\n' "$@"
/usr/bin/tr '\0' '\n' < /proc/$$/environ | /usr/bin/sed 's/^/ENV /'
printf 'CWD=%s\n' "$(/usr/bin/pwd)"
printf 'STDIN=%s\n' "$(/usr/bin/readlink /proc/$$/fd/0)"
printf 'STDERR=%s\n' "$(/usr/bin/readlink /proc/$$/fd/2)"
printf 'FD=%s\n' "$(test -e /proc/$$/fd/@FD@ && echo open || echo closed)"
} > "$dir/seen.tmp"
/usr/bin/mv "$dir/seen.tmp" "$dir/seen"
read -r mode < "$dir/mode"
case "$mode" in
value) echo 1.5 ;;
value125) echo 1.25 ;;
one) echo 1.0 ;;
range) echo 7.0 ;;
garbage) echo 'uint32 2' ;;
comma) echo 1,5 ;;
empty) ;;
fail) echo 1.5; exit 1 ;;
crash) echo 1.5; kill -KILL $$ ;;
big) /usr/bin/head -c 1000000 /dev/zero | /usr/bin/tr '\0' '1'; exec /usr/bin/sleep 60 ;;
long) printf '1.5%070d\n' 0 ;;
hang) exec /usr/bin/sleep 60 ;;
stubborn) trap '' TERM HUP INT; exec /usr/bin/sleep 60 ;;
esac
exit 0
)SH";

QDBusConnection noBus()
{
    return QDBusConnection(QStringLiteral("hw-no-such-connection"));
}

bool alive(qint64 pid)
{
    return pid > 0 && ::kill(pid_t(pid), 0) == 0;
}
}

class TestTextScaleGsettings : public QObject
{
    Q_OBJECT

    QTemporaryDir m_dir;
    QString m_fake;
    QFont m_appFont;
    int m_openFd = -1;

    QString path(const QString &name) const { return QDir(m_dir.path()).filePath(name); }

    void setMode(const QByteArray &mode)
    {
        QFile file(path(QStringLiteral("mode")));
        QVERIFY(file.open(QIODevice::WriteOnly | QIODevice::Truncate));
        file.write(mode + '\n');
    }

    QString seen()
    {
        QFile file(path(QStringLiteral("seen")));
        if (!file.open(QIODevice::ReadOnly))
            return QString();
        return QString::fromUtf8(file.readAll());
    }

    qint64 pid()
    {
        QFile file(path(QStringLiteral("pid")));
        if (!file.open(QIODevice::ReadOnly))
            return -1;
        return file.readAll().trimmed().toLongLong();
    }

    // Starts a TextScale without a portal and waits for its fallback to end.
    void runFallback(TextScale &scale, int waitMs = TextScale::FallbackTimeoutMs + 3000)
    {
        scale.start(noBus());
        QVERIFY(scale.fallbackRunning());
        QTRY_VERIFY_WITH_TIMEOUT(!scale.fallbackRunning(), waitMs);
    }

private Q_SLOTS:
    void initTestCase()
    {
        // Before any TextScale starts: never the real gsettings.
        TextScale::setFallbackProgram(QStringLiteral("/nonexistent/gsettings"));
        QVERIFY(m_dir.isValid());
        m_appFont = QGuiApplication::font();
        QVERIFY(m_appFont.pointSizeF() > 0);
        // A descriptor without close-on-exec: the fake must not get it.
        m_openFd = ::open("/dev/null", O_RDONLY);
        QVERIFY(m_openFd > 2);
        m_fake = path(QStringLiteral("gsettings"));
        QByteArray script(FakeGsettings);
        script.replace("@DIR@", m_dir.path().toUtf8());
        script.replace("@FD@", QByteArray::number(m_openFd));
        QFile file(m_fake);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write(script);
        file.close();
        QVERIFY(file.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner));
        // Variables the fake must not see.
        qputenv("HW_TEST_UNLISTED", "x");
        qputenv("GIO_EXTRA_MODULES", "/nonexistent/gio");
        qputenv("GSETTINGS_BACKEND", "memory");
        qputenv("DISPLAY", ":99");
        qputenv("LD_LIBRARY_PATH", "/nonexistent/lib");
        qputenv("XDG_CONFIG_HOME", path(QStringLiteral("config")).toUtf8());
    }

    void cleanupTestCase()
    {
        if (m_openFd >= 0)
            ::close(m_openFd);
        TextScale::setFallbackProgram(QString::fromLatin1(TextScale::GsettingsProgram));
    }

    void init()
    {
        QGuiApplication::setFont(m_appFont);
        TextScale::setFallbackProgram(m_fake);
        QFile::remove(path(QStringLiteral("seen")));
        QFile::remove(path(QStringLiteral("pid")));
    }

    // The production program is the fixed absolute path.
    void programIsFixed()
    {
        QCOMPARE(QByteArray(TextScale::GsettingsProgram), QByteArray("/usr/bin/gsettings"));
        QCOMPARE(TextScale::FallbackTimeoutMs, 1500);
        QCOMPARE(TextScale::MaxText, 64);
    }

    // --- start() without a bus (and no fallback program): 1.0, today's font
    // (moved from tst_textscale, which has no seam).
    void startWithoutBus()
    {
        TextScale::setFallbackProgram(QStringLiteral("/nonexistent/gsettings"));
        TextScale scale(nullptr);
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        scale.start(noBus());
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(scale.source(), TextScale::Source::None);
        QCOMPARE(changed.count(), 0);
        QCOMPARE(QGuiApplication::font(), m_appFont);
        QCOMPARE(QGuiApplication::font().resolveMask(), m_appFont.resolveMask());
    }
    // A factor set before start() (the fixture build's --text-scale) stays.
    void startKeepsAFactorWithoutBus()
    {
        TextScale::setFallbackProgram(QStringLiteral("/nonexistent/gsettings"));
        TextScale scale(nullptr);
        scale.setFactor(1.5);
        scale.start(noBus());
        QCOMPARE(scale.factor(), 1.5);
    }

    // --- A number: the factor, from gsettings.
    void fallbackValue()
    {
        setMode("value");
        TextScale scale(nullptr);
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        runFallback(scale);
        QCOMPARE(scale.factor(), 1.5);
        QCOMPARE(scale.source(), TextScale::Source::Gsettings);
        QCOMPARE(changed.count(), 1);
        QCOMPARE(QGuiApplication::font().pointSizeF(), m_appFont.pointSizeF() * 1.5);
    }
    void fallbackOneLeavesFont()
    {
        setMode("one");
        TextScale scale(nullptr);
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        runFallback(scale);
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(changed.count(), 0);
        QCOMPARE(QGuiApplication::font(), m_appFont);
    }

    // start() returns at once: the read never blocks the caller.
    void fallbackDoesNotBlock()
    {
        setMode("hang");
        TextScale scale(nullptr);
        QElapsedTimer timer;
        timer.start();
        scale.start(noBus());
        QVERIFY2(timer.elapsed() < 500, qPrintable(QString::number(timer.elapsed())));
        QVERIFY(scale.fallbackRunning());
        QCOMPARE(scale.factor(), 1.0);
    }

    // --- The hardening: fixed argv, clean environment, stdin /dev/null,
    // stderr dropped, no inherited descriptor, working folder /.
    void fallbackHardening()
    {
        setMode("value");
        TextScale scale(nullptr);
        runFallback(scale);
        const QString text = seen();
        QVERIFY2(!text.isEmpty(), "the fake did not run");
        const QStringList lines = text.split(QLatin1Char('\n'), Qt::SkipEmptyParts);
        const QStringList args = lines.filter(QRegularExpression(QStringLiteral("^ARG ")));
        QCOMPARE(args, (QStringList{QStringLiteral("ARG get"), QStringLiteral("ARG org.gnome.desktop.interface"),
                                    QStringLiteral("ARG text-scaling-factor")}));
        // Exactly the allow-list (the ones the test process has) and LC_ALL=C:
        // no PATH, bus, display, GIO modules, backend, loader or other variable.
        QStringList env = lines.filter(QRegularExpression(QStringLiteral("^ENV ")));
        env.sort();
        QStringList expected;
        for (const char *name : {"HOME", "XDG_CONFIG_HOME", "XDG_DATA_DIRS", "XDG_DATA_HOME", "XDG_RUNTIME_DIR"}) {
            if (qEnvironmentVariableIsSet(name))
                expected.append(QStringLiteral("ENV ") + QString::fromLatin1(name) + QLatin1Char('=') + qEnvironmentVariable(name));
        }
        expected.append(QStringLiteral("ENV LC_ALL=C"));
        expected.sort();
        QCOMPARE(env, expected);
        QVERIFY(expected.contains(QStringLiteral("ENV XDG_CONFIG_HOME=") + path(QStringLiteral("config"))));
        QVERIFY(lines.contains(QStringLiteral("CWD=/")));
        QVERIFY(lines.contains(QStringLiteral("STDIN=/dev/null")));
        QVERIFY(lines.contains(QStringLiteral("STDERR=/dev/null")));
        QVERIFY(lines.contains(QStringLiteral("FD=closed")));
    }
    void environmentAllowList()
    {
        QProcessEnvironment app;
        app.insert(QStringLiteral("HOME"), QStringLiteral("/h"));
        app.insert(QStringLiteral("XDG_DATA_DIRS"), QStringLiteral("/d"));
        app.insert(QStringLiteral("XDG_DATA_HOME"), QStringLiteral("/dh"));
        app.insert(QStringLiteral("PATH"), QStringLiteral("/bin"));
        app.insert(QStringLiteral("LD_PRELOAD"), QStringLiteral("/x.so"));
        app.insert(QStringLiteral("GIO_MODULE_DIR"), QStringLiteral("/m"));
        app.insert(QStringLiteral("DCONF_PROFILE"), QStringLiteral("/p"));
        app.insert(QStringLiteral("LC_ALL"), QStringLiteral("de_DE.UTF-8"));
        const QProcessEnvironment env = TextScale::fallbackEnvironment(app);
        QStringList keys = env.keys();
        keys.sort();
        QCOMPARE(keys, (QStringList{QStringLiteral("HOME"), QStringLiteral("LC_ALL"), QStringLiteral("XDG_DATA_DIRS"),
                                    QStringLiteral("XDG_DATA_HOME")}));
        QCOMPARE(env.value(QStringLiteral("LC_ALL")), QStringLiteral("C"));
        // Never empty, even from an empty one (empty would mean "inherit").
        QCOMPARE(TextScale::fallbackEnvironment(QProcessEnvironment()).keys(), QStringList{QStringLiteral("LC_ALL")});
    }

    // --- Anything but a clean exit with a number in range: 1.0.
    void fallbackRejects_data()
    {
        QTest::addColumn<QByteArray>("mode");
        QTest::newRow("out of range") << QByteArray("range");
        QTest::newRow("garbage") << QByteArray("garbage");
        QTest::newRow("decimal comma") << QByteArray("comma");
        QTest::newRow("no output") << QByteArray("empty");
        QTest::newRow("non-zero exit") << QByteArray("fail");
        QTest::newRow("killed by a signal") << QByteArray("crash");
        QTest::newRow("over 64 bytes") << QByteArray("long");
    }
    void fallbackRejects()
    {
        QFETCH(QByteArray, mode);
        setMode(mode);
        TextScale scale(nullptr);
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        runFallback(scale);
        QVERIFY2(!seen().isEmpty(), "the fake did not run");
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(changed.count(), 0);
        QCOMPARE(QGuiApplication::font(), m_appFont);
        // An answer out of range is still gsettings' answer (as the portal's).
        QCOMPARE(scale.source(), mode == "range" ? TextScale::Source::Gsettings : TextScale::Source::None);
    }
    // No answer in time: killed at FallbackTimeoutMs, 1.0.
    void fallbackTimeoutKills()
    {
        setMode("hang");
        TextScale scale(nullptr);
        QElapsedTimer timer;
        timer.start();
        runFallback(scale);
        QVERIFY2(timer.elapsed() >= TextScale::FallbackTimeoutMs - 100, qPrintable(QString::number(timer.elapsed())));
        QVERIFY2(timer.elapsed() < TextScale::FallbackTimeoutMs + 1500, qPrintable(QString::number(timer.elapsed())));
        QCOMPARE(scale.factor(), 1.0);
        QTRY_VERIFY(pid() > 0);
        QTRY_VERIFY(!alive(pid()));   // reaped, no zombie left
    }
    // Too much output: killed at once (not at the timeout), 1.0.
    void fallbackOversizeKills()
    {
        setMode("big");
        TextScale scale(nullptr);
        QElapsedTimer timer;
        timer.start();
        runFallback(scale);
        QVERIFY2(timer.elapsed() < TextScale::FallbackTimeoutMs - 200, qPrintable(QString::number(timer.elapsed())));
        QCOMPARE(scale.factor(), 1.0);
        QTRY_VERIFY(pid() > 0);
        QTRY_VERIFY(!alive(pid()));   // reaped, no zombie left
    }
    // A TextScale going away kills its fallback.
    void destructorKills()
    {
        setMode("hang");
        {
            TextScale scale(nullptr);
            scale.start(noBus());
            QVERIFY(scale.fallbackRunning());
            QTRY_VERIFY(pid() > 0);
        }
        QTRY_VERIFY(!alive(pid()));   // reaped, no zombie left
    }

    // --- Stopping never waits on the GUI thread (audit-1 L2): the portal's
    // SettingChanged (the slot the bus calls) and a TextScale going away
    // return at once, even for a child that ignores SIGTERM; the child is
    // killed and reaped later from the event loop, no zombie.
    void portalStopDoesNotWait()
    {
        setMode("stubborn");
        TextScale scale(nullptr);
        scale.start(noBus());
        QVERIFY(scale.fallbackRunning());
        QTRY_VERIFY(pid() > 0);
        const qint64 child = pid();
        QElapsedTimer timer;
        timer.start();
        QVERIFY(QMetaObject::invokeMethod(&scale, "portalChanged", Qt::DirectConnection,
                                          Q_ARG(QString, QStringLiteral("org.gnome.desktop.interface")),
                                          Q_ARG(QString, QStringLiteral("text-scaling-factor")),
                                          Q_ARG(QDBusVariant, QDBusVariant(QVariant(1.25)))));
        QVERIFY2(timer.elapsed() < 200, qPrintable(QString::number(timer.elapsed())));
        QVERIFY(!scale.fallbackRunning());
        QCOMPARE(scale.factor(), 1.25);
        QCOMPARE(scale.source(), TextScale::Source::Portal);
        QTRY_VERIFY(!alive(child));
    }
    void destructorDoesNotWait()
    {
        setMode("stubborn");
        QElapsedTimer timer;
        qint64 child = -1;
        {
            TextScale scale(nullptr);
            scale.start(noBus());
            QVERIFY(scale.fallbackRunning());
            QTRY_VERIFY(pid() > 0);
            child = pid();
            timer.start();
        }
        QVERIFY2(timer.elapsed() < 200, qPrintable(QString::number(timer.elapsed())));
        QTRY_VERIFY(!alive(child));
    }

    // --- Only an absolute, executable program; else nothing starts.
    void programRefused_data()
    {
        QTest::addColumn<QString>("program");
        QTest::newRow("relative") << QStringLiteral("gsettings");
        QTest::newRow("empty") << QString();
        QTest::newRow("missing") << QStringLiteral("/nonexistent/gsettings");
        QTest::newRow("a folder") << QStringLiteral("/");
    }
    void programRefused()
    {
        QFETCH(QString, program);
        TextScale::setFallbackProgram(program);
        TextScale scale(nullptr);
        scale.start(noBus());
        QVERIFY(!scale.fallbackRunning());
        QCOMPARE(scale.factor(), 1.0);
        QTest::qWait(100);
        QVERIFY(seen().isEmpty());
    }
    void notExecutableRefused()
    {
        const QString plain = path(QStringLiteral("plain"));
        QFile file(plain);
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("#!/bin/sh\necho 1.5\n");
        file.close();
        TextScale::setFallbackProgram(plain);
        TextScale scale(nullptr);
        scale.start(noBus());
        QVERIFY(!scale.fallbackRunning());
        QCOMPARE(scale.factor(), 1.0);
    }

    // Once per TextScale: a second start() starts nothing.
    void onlyOnce()
    {
        setMode("value125");
        TextScale scale(nullptr);
        runFallback(scale);
        QCOMPARE(scale.factor(), 1.25);
        QFile::remove(path(QStringLiteral("seen")));
        scale.start(noBus());
        QVERIFY(!scale.fallbackRunning());
        QTest::qWait(100);
        QVERIFY(seen().isEmpty());
    }
};

QTEST_MAIN(TestTextScaleGsettings)
#include "tst_textscale_gsettings.moc"
