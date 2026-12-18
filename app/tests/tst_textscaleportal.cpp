// TextScale (task 026, GH #22) and the XDG Settings portal, on the test's
// private bus only (BusGuard.h). A fake org.freedesktop.portal.Settings on
// its own connection and thread (TextScale's start-up read blocks, so the
// fake answers from another thread): ReadOne, version 1's Read, errors, a
// hang, and SettingChanged live, from the owner only. Without a portal
// answer the gsettings fallback runs: here only a fake the test writes
// (TextScale::setFallbackProgram), never the real gsettings. A portal that
// answers starts no program at all.
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusContext>
#include <QDBusMessage>
#include <QDBusVariant>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QGuiApplication>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>
#include <QThread>

#include <atomic>

#include "BusGuard.h"
#include "TextScale.h"

namespace {
const QString ServerName = QStringLiteral("hw-fake-portal");
const QString OtherName = QStringLiteral("hw-not-the-portal");
const QString Service = QString::fromLatin1(TextScale::PortalService);
const QString Path = QString::fromLatin1(TextScale::PortalPath);
const QString Interface = QString::fromLatin1(TextScale::PortalInterface);
const QString Namespace = QStringLiteral("org.gnome.desktop.interface");
const QString Key = QStringLiteral("text-scaling-factor");

enum class Mode { Value, Text, NotFound, VersionOne, Hang };

// The fake gsettings: marks that it ran, answers as the "mode" file says.
const char FakeGsettings[] = R"SH(#!/bin/sh
dir='@DIR@'
: > "$dir/started"
read -r mode < "$dir/mode"
case "$mode" in
value) echo 1.25 ;;
late) /usr/bin/sleep 1; echo 2.0 ;;
*) exit 1 ;;
esac
)SH";

class FakePortal : public QObject, protected QDBusContext
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.freedesktop.portal.Settings")

public:
    std::atomic<Mode> mode{Mode::Value};
    std::atomic<double> value{1.0};
    std::atomic<int> calls{0};
    // The last namespace and key asked (written in the fake's thread, read
    // after the blocking call returned).
    QString lastNamespace;
    QString lastKey;

public Q_SLOTS:
    QDBusVariant ReadOne(const QString &nameSpace, const QString &key)
    {
        ++calls;
        lastNamespace = nameSpace;
        lastKey = key;
        switch (mode.load()) {
        case Mode::Value:
            return QDBusVariant(value.load());
        case Mode::Text:
            return QDBusVariant(QStringLiteral("1.5"));
        case Mode::NotFound:
            sendErrorReply(QStringLiteral("org.freedesktop.portal.Error.NotFound"), QStringLiteral("no such key"));
            return {};
        case Mode::VersionOne:
            sendErrorReply(QDBusError::UnknownMethod, QStringLiteral("no ReadOne"));
            return {};
        case Mode::Hang:
            QThread::msleep(TextScale::ReadTimeoutMs + 1500);
            return QDBusVariant(2.0);
        }
        return {};
    }
    // Version 1: the value wrapped in one more variant.
    QDBusVariant Read(const QString &nameSpace, const QString &key)
    {
        ++calls;
        lastNamespace = nameSpace;
        lastKey = key;
        return QDBusVariant(QVariant::fromValue(QDBusVariant(value.load())));
    }
};
}

class TestTextScalePortal : public QObject
{
    Q_OBJECT

private:
    QDBusConnection server() const { return QDBusConnection(ServerName); }

    void ownPortal(bool own)
    {
        QDBusConnectionInterface *bus = server().interface();
        if (own)
            QCOMPARE(bus->registerService(Service, QDBusConnectionInterface::ReplaceExistingService,
                                          QDBusConnectionInterface::DontAllowReplacement)
                         .value(),
                     QDBusConnectionInterface::ServiceRegistered);
        else
            bus->unregisterService(Service);
    }
    void emitChanged(const QDBusConnection &connection, const QString &nameSpace, const QString &key, const QVariant &value)
    {
        QDBusMessage signal = QDBusMessage::createSignal(Path, Interface, QStringLiteral("SettingChanged"));
        signal << nameSpace << key << QVariant::fromValue(QDBusVariant(value));
        QVERIFY(connection.send(signal));
    }

    void setGsettings(const QByteArray &mode)
    {
        QFile file(QDir(m_gsettingsDir.path()).filePath(QStringLiteral("mode")));
        QVERIFY(file.open(QIODevice::WriteOnly | QIODevice::Truncate));
        file.write(mode + '\n');
    }
    bool gsettingsStarted() const { return QFile::exists(QDir(m_gsettingsDir.path()).filePath(QStringLiteral("started"))); }
    // The portal answered: no program was started, now or later.
    void noProgramStarted(const TextScale &scale)
    {
        QVERIFY(!scale.fallbackRunning());
        QTest::qWait(100);
        QVERIFY(!gsettingsStarted());
    }

    QThread m_thread;
    FakePortal *m_fake = nullptr;
    QFont m_appFont;
    QTemporaryDir m_gsettingsDir;

private Q_SLOTS:
    void initTestCase()
    {
        // Before any TextScale starts: never the real gsettings.
        TextScale::setFallbackProgram(QStringLiteral("/nonexistent/gsettings"));
        QVERIFY2(hwOnPrivateBus(), hwPrivateBusMessage());
        QVERIFY(m_gsettingsDir.isValid());
        const QString fake = QDir(m_gsettingsDir.path()).filePath(QStringLiteral("gsettings"));
        QFile script(fake);
        QVERIFY(script.open(QIODevice::WriteOnly));
        script.write(QByteArray(FakeGsettings).replace("@DIR@", m_gsettingsDir.path().toUtf8()));
        script.close();
        QVERIFY(script.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner));
        TextScale::setFallbackProgram(fake);
        m_appFont = QGuiApplication::font();
        QVERIFY(m_appFont.pointSizeF() > 0);
        QDBusConnection connection = QDBusConnection::connectToBus(QDBusConnection::SessionBus, ServerName);
        QVERIFY(connection.isConnected());
        QVERIFY(QDBusConnection::connectToBus(QDBusConnection::SessionBus, OtherName).isConnected());
        m_fake = new FakePortal;
        m_fake->moveToThread(&m_thread);
        connect(&m_thread, &QThread::finished, m_fake, &QObject::deleteLater);
        m_thread.start();
        QVERIFY(connection.registerObject(Path, m_fake, QDBusConnection::ExportAllSlots));
    }

    void cleanupTestCase()
    {
        server().unregisterObject(Path);
        ownPortal(false);
        m_thread.quit();
        m_thread.wait();
        QDBusConnection::disconnectFromBus(ServerName);
        QDBusConnection::disconnectFromBus(OtherName);
    }

    void init()
    {
        QGuiApplication::setFont(m_appFont);
        m_fake->mode = Mode::Value;
        m_fake->value = 1.0;
        m_fake->calls = 0;
        ownPortal(true);
        setGsettings("none");
        QFile::remove(QDir(m_gsettingsDir.path()).filePath(QStringLiteral("started")));
    }

    // --- start(): one read from the portal.
    void portalRead()
    {
        m_fake->value = 1.5;
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QCOMPARE(scale.factor(), 1.5);
        QCOMPARE(scale.source(), TextScale::Source::Portal);
        QCOMPARE(m_fake->calls.load(), 1);
        QCOMPARE(m_fake->lastNamespace, Namespace);
        QCOMPARE(m_fake->lastKey, Key);
        QCOMPARE(QGuiApplication::font().pointSizeF(), m_appFont.pointSizeF() * 1.5);
        noProgramStarted(scale);
    }
    void portalOneLeavesFont()
    {
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(scale.source(), TextScale::Source::Portal);
        QCOMPARE(QGuiApplication::font(), m_appFont);
        QCOMPARE(QGuiApplication::font().resolveMask(), m_appFont.resolveMask());
        noProgramStarted(scale);
    }
    void portalAnswerOutOfRangeIsOne()
    {
        m_fake->value = 7.0;
        setGsettings("value");   // would be 1.25: must not run
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(scale.source(), TextScale::Source::Portal);
        QCOMPARE(QGuiApplication::font(), m_appFont);
        noProgramStarted(scale);
        QCOMPARE(scale.factor(), 1.0);
    }
    void portalTextIsOne()
    {
        m_fake->mode = Mode::Text;
        setGsettings("value");
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(scale.source(), TextScale::Source::Portal);
        noProgramStarted(scale);
    }
    void portalVersionOne()
    {
        m_fake->mode = Mode::VersionOne;
        m_fake->value = 1.25;
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QCOMPARE(scale.factor(), 1.25);
        QCOMPARE(scale.source(), TextScale::Source::Portal);
        QCOMPARE(m_fake->calls.load(), 2);   // ReadOne, then Read
        noProgramStarted(scale);
    }
    // --- No portal answer: the gsettings fallback (here the fake).
    void portalWithoutTheKeyUsesFallback()
    {
        m_fake->mode = Mode::NotFound;
        setGsettings("value");
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QVERIFY(scale.fallbackRunning());
        QTRY_VERIFY(!scale.fallbackRunning());
        QVERIFY(gsettingsStarted());
        QCOMPARE(scale.factor(), 1.25);
        QCOMPARE(scale.source(), TextScale::Source::Gsettings);
    }
    void portalWithoutTheKeyFallbackFailsIsOne()
    {
        m_fake->mode = Mode::NotFound;
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QTRY_VERIFY(!scale.fallbackRunning());
        QVERIFY(gsettingsStarted());
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(scale.source(), TextScale::Source::None);
        QCOMPARE(QGuiApplication::font(), m_appFont);
    }
    void noPortalUsesFallback()
    {
        ownPortal(false);
        setGsettings("value");
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QTRY_VERIFY(!scale.fallbackRunning());
        QVERIFY(gsettingsStarted());
        QCOMPARE(scale.factor(), 1.25);
        QCOMPARE(scale.source(), TextScale::Source::Gsettings);
    }
    // The portal speaks while the fallback still runs: the portal wins, the
    // fallback is stopped and its answer (2.0) never counts.
    void portalBeatsFallback()
    {
        ownPortal(false);
        setGsettings("late");
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QVERIFY(scale.fallbackRunning());
        ownPortal(true);
        QTest::qWait(100);
        emitChanged(server(), Namespace, Key, 1.5);
        QTRY_COMPARE(scale.factor(), 1.5);
        QVERIFY(!scale.fallbackRunning());
        QCOMPARE(scale.source(), TextScale::Source::Portal);
        QTest::qWait(1500);
        QCOMPARE(scale.factor(), 1.5);
    }
    void portalTimesOut()
    {
        m_fake->mode = Mode::Hang;
        TextScale scale(nullptr);
        QElapsedTimer timer;
        timer.start();
        scale.start(QDBusConnection::sessionBus());
        QVERIFY2(timer.elapsed() < TextScale::ReadTimeoutMs + 1000, qPrintable(QString::number(timer.elapsed())));
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(scale.source(), TextScale::Source::None);
        QTest::qWait(TextScale::ReadTimeoutMs + 1500);   // the fake's late answer (2.0) is dropped
        QCOMPARE(scale.factor(), 1.0);
        QVERIFY(gsettingsStarted());   // the fallback ran (it failed: 1.0)
    }

    // --- Live: the portal's SettingChanged.
    void liveSettingChanged()
    {
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QCOMPARE(scale.factor(), 1.0);
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        emitChanged(server(), Namespace, Key, 1.5);
        QTRY_COMPARE(scale.factor(), 1.5);
        QCOMPARE(changed.count(), 1);
        QCOMPARE(QGuiApplication::font().pointSizeF(), m_appFont.pointSizeF() * 1.5);
        // Other keys and namespaces change nothing.
        emitChanged(server(), Namespace, QStringLiteral("cursor-size"), 2.0);
        emitChanged(server(), QStringLiteral("org.freedesktop.appearance"), Key, 2.0);
        emitChanged(server(), Namespace, Key, 2.0);   // a marker: this one counts
        QTRY_COMPARE(scale.factor(), 2.0);
        QCOMPARE(changed.count(), 2);
        // A bad value is 1.0, exactly today's font.
        emitChanged(server(), Namespace, Key, QStringLiteral("1.5"));
        QTRY_COMPARE(scale.factor(), 1.0);
        QCOMPARE(QGuiApplication::font(), m_appFont);
        emitChanged(server(), Namespace, Key, 9.0);
        emitChanged(server(), Namespace, Key, 0.75);
        QTRY_COMPARE(scale.factor(), 0.75);
        QCOMPARE(QGuiApplication::font().pointSizeF(), m_appFont.pointSizeF() * 0.75);
    }
    // Only the portal's name owner is heard.
    void liveIgnoresOtherSenders()
    {
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        emitChanged(QDBusConnection(OtherName), Namespace, Key, 2.5);
        emitChanged(server(), Namespace, Key, 1.25);   // a marker after it
        QTRY_COMPARE(scale.factor(), 1.25);
        QTest::qWait(100);
        QCOMPARE(scale.factor(), 1.25);
        QCOMPARE(changed.count(), 1);
    }
    // A portal that starts after the app is followed too.
    void livePortalStartsLater()
    {
        ownPortal(false);
        TextScale scale(nullptr);
        scale.start(QDBusConnection::sessionBus());
        ownPortal(true);
        QTest::qWait(200);
        emitChanged(server(), Namespace, Key, 1.5);
        QTRY_COMPARE(scale.factor(), 1.5);
    }
    // Without start() nothing is followed.
    void notStartedHearsNothing()
    {
        TextScale scale(nullptr);
        emitChanged(server(), Namespace, Key, 1.5);
        QTest::qWait(200);
        QCOMPARE(scale.factor(), 1.0);
    }
};

QTEST_MAIN(TestTextScalePortal)
#include "tst_textscaleportal.moc"
