// Tray (task 016 C+D), on the test's private bus only (BusGuard.h). A fake
// org.kde.StatusNotifierWatcher on its own connection (present, absent,
// host true/false, a new owner) and a fake platform icon behind the Tray's
// seam, which counts registrations (an icon shown = registered with the
// watcher). Qt's own D-Bus tray needs a real platform theme, which the
// offscreen platform does not have: the real registration with a watcher
// is a VM row (build-2.md, F V1-V8).
#include <QAction>
#include <QApplication>
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusMessage>
#include <QDBusVariant>
#include <QDBusVirtualObject>
#include <QImage>
#include <QMenu>
#include <QPainter>
#include <QSignalSpy>
#include <QTest>

#include <memory>

#include "BusGuard.h"
#include "Tray.h"

namespace {
const QString ServerName = QStringLiteral("hw-fake-watcher");
const QString OtherServerName = QStringLiteral("hw-fake-watcher-2");
const QString WatcherName = QString::fromLatin1(Tray::WatcherService);
const QString WatcherPath = QString::fromLatin1(Tray::WatcherPath);
const QByteArray Token("hw-test-token_1");
constexpr auto Exports = QDBusConnection::ExportAllSlots | QDBusConnection::ExportAllProperties | QDBusConnection::ExportAllSignals;

// What the fake platform icon saw.
struct IconLog {
    int made = 0;
    int shows = 0;
    int hides = 0;
    bool visible = false;
    QIcon icon;
    QString toolTip;
    QMenu *menu = nullptr;
};

class FakeIcon final : public Tray::Icon
{
public:
    explicit FakeIcon(IconLog *log) : m_log(log) {}
    void setVisible(bool visible) override
    {
        if (visible)
            ++m_log->shows;
        else
            ++m_log->hides;
        m_log->visible = visible;
    }
    void setIcon(const QIcon &icon) override { m_log->icon = icon; }
    void setToolTip(const QString &text) override { m_log->toolTip = text; }

private:
    IconLog *m_log;
};

Tray::IconFactory fakeFactory(IconLog *log)
{
    return [log](QMenu *menu, Tray *) -> std::unique_ptr<Tray::Icon> {
        ++log->made;
        log->menu = menu;
        return std::make_unique<FakeIcon>(log);
    };
}

int countColor(const QImage &image, const QColor &color)
{
    int found = 0;
    for (int y = 0; y < image.height(); ++y) {
        for (int x = 0; x < image.width(); ++x) {
            if (image.pixelColor(x, y).rgba() == color.rgba())
                ++found;
        }
    }
    return found;
}
} // namespace

class FakeWatcher : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.kde.StatusNotifierWatcher")
    Q_PROPERTY(bool IsStatusNotifierHostRegistered READ hostRegistered)
    Q_PROPERTY(int ProtocolVersion READ protocolVersion)

public:
    bool host = true;
    int reads = 0;
    QStringList registered;

    bool hostRegistered()
    {
        ++reads;
        return host;
    }
    int protocolVersion() const { return 0; }

public Q_SLOTS:
    void RegisterStatusNotifierItem(const QString &service) { registered.append(service); }

Q_SIGNALS:
    void StatusNotifierHostRegistered();
    void StatusNotifierHostUnregistered();
};

// The property with the wrong type: a string "true" is not a host.
class StringWatcher : public QObject
{
    Q_OBJECT
    Q_CLASSINFO("D-Bus Interface", "org.kde.StatusNotifierWatcher")
    Q_PROPERTY(QString IsStatusNotifierHostRegistered READ hostRegistered)

public:
    int reads = 0;
    QString hostRegistered()
    {
        ++reads;
        return QStringLiteral("true");
    }
};

// A watcher that can hold its answers (review-2 M1): every
// Properties.Get of IsStatusNotifierHostRegistered is kept while `hold` is
// on and answered later, in any order, with answer(); off, it answers at
// once with `host`.
class SlowWatcher : public QDBusVirtualObject
{
public:
    bool hold = true;
    bool host = true;
    int gets = 0;
    QList<QDBusMessage> held;
    QDBusConnection *connection = nullptr;

    bool handleMessage(const QDBusMessage &message, const QDBusConnection &bus) override
    {
        if (message.interface() != QLatin1String("org.freedesktop.DBus.Properties") || message.member() != QLatin1String("Get"))
            return false;
        ++gets;
        if (hold) {
            held.append(message);
            return true;
        }
        QDBusConnection(bus).send(message.createReply(QVariant::fromValue(QDBusVariant(host))));
        return true;
    }
    QString introspect(const QString &) const override { return QString(); }

    // Answers the held call `index` with `value`.
    bool answer(int index, bool value)
    {
        if (!connection || index >= held.size())
            return false;
        return connection->send(held.at(index).createReply(QVariant::fromValue(QDBusVariant(value))));
    }
    // The watcher's StatusNotifierHostRegistered signal.
    bool signalHost()
    {
        return connection->send(QDBusMessage::createSignal(WatcherPath, QString::fromLatin1(Tray::WatcherInterface),
                                                           QStringLiteral("StatusNotifierHostRegistered")));
    }
};

// A second watcher on its own connection. The destructor gives the name
// up and closes the connection, also when a check failed first (so one
// failing row can't leave the name taken for the next).
class OtherWatcher
{
public:
    OtherWatcher(const QString &connectionName, QObject *object)
        : m_name(connectionName)
        , m_connection(QDBusConnection::connectToBus(QDBusConnection::SessionBus, connectionName))
    {
        m_exported = m_connection.registerObject(WatcherPath, object, Exports);
    }
    OtherWatcher(const QString &connectionName, SlowWatcher *object)
        : m_name(connectionName)
        , m_connection(QDBusConnection::connectToBus(QDBusConnection::SessionBus, connectionName))
    {
        m_exported = m_connection.registerVirtualObject(WatcherPath, object);
        object->connection = &m_connection;
    }
    ~OtherWatcher()
    {
        m_connection.interface()->unregisterService(WatcherName);
        m_connection.unregisterObject(WatcherPath);
        QDBusConnection::disconnectFromBus(m_name);
    }
    OtherWatcher(const OtherWatcher &) = delete;
    OtherWatcher &operator=(const OtherWatcher &) = delete;
    bool exported() const { return m_exported; }
    QDBusConnection &connection() { return m_connection; }

private:
    QString m_name;
    QDBusConnection m_connection;
    bool m_exported = false;
};

class TestTray : public QObject
{
    Q_OBJECT

private:
    FakeWatcher m_fake;
    std::unique_ptr<QDBusConnection> m_server;

    static bool own(QDBusConnection &connection, bool on,
                    QDBusConnectionInterface::ServiceReplacementOptions replace = QDBusConnectionInterface::DontAllowReplacement,
                    QDBusConnectionInterface::ServiceQueueOptions queue = QDBusConnectionInterface::DontQueueService)
    {
        QDBusConnectionInterface *bus = connection.interface();
        if (on)
            return bus->registerService(WatcherName, queue, replace).value()
                   == QDBusConnectionInterface::ServiceRegistered;
        return bus->unregisterService(WatcherName).value();
    }

    // A Tray with every flag on and the name claimed.
    static std::unique_ptr<Tray> makeTray(IconLog *log)
    {
        auto tray = std::make_unique<Tray>(QDBusConnection::sessionBus(), fakeFactory(log));
        tray->setFlags(true, true);
        tray->setClaimed(true);
        return tray;
    }

    // Lets every call of the Tray reach the fake and come back.
    static void settle() { QTest::qWait(300); }

    static QAction *action(Tray &tray, const char *name)
    {
        const QList<QAction *> actions = tray.menu()->actions();
        for (QAction *found : actions) {
            if (found->objectName() == QLatin1String(name))
                return found;
        }
        return nullptr;
    }

private Q_SLOTS:
    void initTestCase()
    {
        QVERIFY2(hwOnPrivateBus(), hwPrivateBusMessage());
        m_server = std::make_unique<QDBusConnection>(QDBusConnection::connectToBus(QDBusConnection::SessionBus, ServerName));
        QVERIFY(m_server->isConnected());
        QVERIFY(QDBusConnection::sessionBus().isConnected());
        QVERIFY(m_server->registerObject(WatcherPath, &m_fake, Exports));
    }

    void init()
    {
        m_fake.host = true;
        m_fake.reads = 0;
        m_fake.registered.clear();
        qunsetenv("XDG_ACTIVATION_TOKEN");
    }

    void cleanup()
    {
        if (m_server->interface()->isServiceRegistered(WatcherName).value())
            own(*m_server, false);
        QTRY_VERIFY_WITH_TIMEOUT(!QDBusConnection::sessionBus().interface()->isServiceRegistered(WatcherName).value(), 2000);
    }

    void cleanupTestCase()
    {
        m_server->unregisterObject(WatcherPath);
        QDBusConnection::disconnectFromBus(ServerName);
    }

    // (1) No watcher: no host, no icon made.
    void noWatcherNoHost()
    {
        IconLog log;
        const auto tray = makeTray(&log);
        settle();
        QVERIFY(!tray->hostPresent());
        QVERIFY(!tray->shown());
        QCOMPARE(log.made, 0);
    }

    // No session bus at all: never a host, nothing asked.
    void noBusNoHost()
    {
        IconLog log;
        Tray tray(QDBusConnection(QStringLiteral("hw-tray-no-bus")), fakeFactory(&log));
        tray.setFlags(true, true);
        tray.setClaimed(true);
        settle();
        QVERIFY(!tray.hostPresent());
        QCOMPARE(log.made, 0);
    }

    // (2) A watcher without a registered host is not a tray.
    void watcherWithoutHost()
    {
        m_fake.host = false;
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(m_fake.reads >= 1);
        settle();
        QVERIFY(!tray->hostPresent());
        QVERIFY(!tray->shown());
        QCOMPARE(log.made, 0);
    }

    // The property's type is checked: a string "true" is not a host.
    void hostPropertyMustBeABoolean()
    {
        StringWatcher liar;
        OtherWatcher other(QStringLiteral("hw-string-watcher"), &liar);
        QVERIFY(other.exported());
        QVERIFY(own(other.connection(), true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(liar.reads >= 1);
        settle();
        QVERIFY(!tray->hostPresent());
        QCOMPARE(log.made, 0);
    }

    // (3) A host and both flags: shown, one registration.
    void hostAndFlagsShowTheIcon()
    {
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(tray->hostPresent());
        QVERIFY(tray->shown());
        QCOMPARE(log.made, 1);
        QCOMPARE(log.shows, 1);
        QVERIFY(log.visible);
        QVERIFY(!log.icon.isNull());
    }

    // (3) Either flag off, or the name not ours: no icon is ever made
    // (nothing on the bus), whatever the host says. Mutation target: the
    // tray && background && claimed terms of Tray::effective().
    void flagRule_data()
    {
        QTest::addColumn<bool>("trayFlag");
        QTest::addColumn<bool>("background");
        QTest::addColumn<bool>("claimed");
        QTest::newRow("tray off") << false << true << true;
        QTest::newRow("background off") << true << false << true;
        QTest::newRow("both off") << false << false << true;
        QTest::newRow("name not ours") << true << true << false;
    }

    void flagRule()
    {
        QFETCH(bool, trayFlag);
        QFETCH(bool, background);
        QFETCH(bool, claimed);
        QVERIFY(!Tray::effective(trayFlag, background, claimed, true));
        QVERIFY(own(*m_server, true));
        IconLog log;
        Tray tray(QDBusConnection::sessionBus(), fakeFactory(&log));
        tray.setFlags(trayFlag, background);
        tray.setClaimed(claimed);
        QTRY_VERIFY(tray.hostPresent());
        settle();
        QVERIFY(!tray.shown());
        QCOMPARE(log.made, 0);
        QCOMPARE(log.shows, 0);
        QVERIFY(m_fake.registered.isEmpty());
    }

    // Background turned off while shown: hidden (unregistered) at once.
    void backgroundOffHides()
    {
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(tray->shown());
        QSignalSpy shownSpy(tray.get(), &Tray::shownChanged);
        tray->setFlags(true, false);
        QVERIFY(!tray->shown());
        QVERIFY(!log.visible);
        QCOMPARE(log.hides, 1);
        QCOMPARE(shownSpy.size(), 1);
        tray->setFlags(true, true);
        QVERIFY(tray->shown());
        QCOMPARE(log.made, 1);
        QCOMPARE(log.shows, 2);
    }

    void effectiveTruthTable()
    {
        for (int bits = 0; bits < 16; ++bits) {
            const bool expected = bits == 15;
            QCOMPARE(Tray::effective(bits & 1, bits & 2, bits & 4, bits & 8), expected);
        }
    }

    // (4) The watcher comes up after the app (the login race).
    void watcherAppearsLater()
    {
        IconLog log;
        const auto tray = makeTray(&log);
        QSignalSpy hostSpy(tray.get(), &Tray::hostPresentChanged);
        settle();
        QVERIFY(!tray->hostPresent());
        QVERIFY(own(*m_server, true));
        QTRY_VERIFY(tray->hostPresent());
        QVERIFY(tray->shown());
        QCOMPARE(hostSpy.size(), 1);
        QCOMPARE(log.shows, 1);
    }

    // A host registers with a watcher that was already there.
    void hostRegistersLater()
    {
        m_fake.host = false;
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(m_fake.reads >= 1);
        settle();
        QVERIFY(!tray->hostPresent());
        m_fake.host = true;
        Q_EMIT m_fake.StatusNotifierHostRegistered();
        QTRY_VERIFY(tray->hostPresent());
        QCOMPARE(log.shows, 1);
        m_fake.host = false;
        Q_EMIT m_fake.StatusNotifierHostUnregistered();
        QTRY_VERIFY(!tray->hostPresent());
        QVERIFY(!log.visible);
    }

    // (5) The watcher goes: no host, the icon hidden. A new owner (the shell
    // restarted): exactly one new registration.
    void watcherGoneThenNewOwner()
    {
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(tray->shown());
        QCOMPARE(log.shows, 1);
        QVERIFY(own(*m_server, false));
        QTRY_VERIFY(!tray->hostPresent());
        QVERIFY(!tray->shown());
        QVERIFY(!log.visible);

        FakeWatcher second;
        OtherWatcher other(OtherServerName, &second);
        QVERIFY(other.exported());
        QVERIFY(own(other.connection(), true));
        QTRY_VERIFY(tray->hostPresent());
        settle();
        QVERIFY(tray->shown());
        QCOMPARE(log.shows, 2);
        QCOMPARE(log.made, 1);
        QVERIFY(second.reads >= 1);
    }

    // (5) The owner changes in one step (replaced, no gap): hidden and shown
    // again, exactly one new registration.
    void ownerReplacedInOneStep()
    {
        QVERIFY(own(*m_server, true, QDBusConnectionInterface::AllowReplacement));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(tray->shown());
        QCOMPARE(log.shows, 1);

        FakeWatcher second;
        OtherWatcher other(OtherServerName, &second);
        QVERIFY(other.exported());
        QVERIFY(own(other.connection(), true, QDBusConnectionInterface::DontAllowReplacement,
                    QDBusConnectionInterface::ReplaceExistingService));
        QTRY_VERIFY(second.reads >= 1);
        QTRY_VERIFY(tray->shown());
        settle();
        QCOMPARE(log.hides, 1);
        QCOMPARE(log.shows, 2);
    }

    // --- review-2 M1/L1: late, overlapping and missing answers.

    // The real limits (the rows below shorten them on their own Tray).
    void timingsAreTheContract()
    {
        IconLog log;
        Tray tray(QDBusConnection(QStringLiteral("hw-tray-no-bus")), fakeFactory(&log));
        QCOMPARE(tray.callTimeout(), 5000);
        QCOMPARE(tray.retryDelay(), 3000);
    }

    // Owner A is slow; the name moves to owner B, which says false; then A's
    // late "true" arrives. It must not win (mutation target: newest wins).
    void anOldOwnersLateAnswerIsIgnored()
    {
        SlowWatcher slow;
        OtherWatcher first(QStringLiteral("hw-slow-watcher"), &slow);
        QVERIFY(first.exported());
        QVERIFY(own(first.connection(), true, QDBusConnectionInterface::AllowReplacement));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_COMPARE(slow.held.size(), 1);
        m_fake.host = false;
        QVERIFY(own(*m_server, true, QDBusConnectionInterface::DontAllowReplacement,
                    QDBusConnectionInterface::ReplaceExistingService));
        QTRY_VERIFY(m_fake.reads >= 1);
        settle();
        QVERIFY(!tray->hostPresent());
        QVERIFY(slow.answer(0, true));
        settle();
        QVERIFY(!tray->hostPresent());
        QCOMPARE(log.shows, 0);
    }

    // Two calls to one owner overlap; the older one answers last with
    // "true": the newer "false" stands (mutation target: newest wins).
    void anOlderCallsAnswerIsIgnored()
    {
        SlowWatcher slow;
        OtherWatcher watcher(QStringLiteral("hw-slow-watcher"), &slow);
        QVERIFY(watcher.exported());
        QVERIFY(own(watcher.connection(), true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_COMPARE(slow.held.size(), 1);
        QVERIFY(slow.signalHost());
        QTRY_COMPARE(slow.held.size(), 2);
        QVERIFY(slow.answer(1, false));
        settle();
        QVERIFY(!tray->hostPresent());
        QVERIFY(slow.answer(0, true));
        settle();
        QVERIFY(!tray->hostPresent());
        QCOMPARE(log.shows, 0);
    }

    // An unanswered Get ends false at the time limit (mutation target: the
    // limit); a shown icon is hidden.
    void anUnansweredCallEndsFalseAtTheLimit()
    {
        SlowWatcher slow;
        slow.hold = false;
        OtherWatcher watcher(QStringLiteral("hw-slow-watcher"), &slow);
        QVERIFY(watcher.exported());
        QVERIFY(own(watcher.connection(), true));
        IconLog log;
        const auto tray = makeTray(&log);
        tray->setTimings(400, 60000);
        QTRY_VERIFY(tray->shown());
        slow.hold = true;
        QVERIFY(slow.signalHost());
        QTRY_COMPARE(slow.held.size(), 1);
        QVERIFY(tray->hostPresent());
        // False within the 400 ms limit (plus slack), not Qt's 25 s default.
        QTRY_VERIFY_WITH_TIMEOUT(!tray->hostPresent(), 2000);
        QVERIFY(!log.visible);
    }

    // L1: after a timeout the Get is asked exactly once more; that answer
    // counts; then nothing polls.
    void aTimeoutIsRetriedOnce()
    {
        SlowWatcher slow;
        OtherWatcher watcher(QStringLiteral("hw-slow-watcher"), &slow);
        QVERIFY(watcher.exported());
        QVERIFY(own(watcher.connection(), true));
        IconLog log;
        const auto tray = makeTray(&log);
        tray->setTimings(300, 300);
        QTRY_COMPARE(slow.gets, 1);
        // The first call times out (held), the retry comes once.
        QTRY_VERIFY_WITH_TIMEOUT(slow.gets == 2, 3000);
        slow.hold = false;
        QVERIFY(slow.answer(1, true));
        QTRY_VERIFY(tray->hostPresent());
        QVERIFY(tray->shown());
        // Both held and unanswered forever: still exactly one retry per round.
        slow.hold = true;
        slow.held.clear();
        slow.gets = 0;
        QVERIFY(slow.signalHost());
        QTRY_VERIFY_WITH_TIMEOUT(!tray->hostPresent(), 2000);
        QTest::qWait(2000);
        QCOMPARE(slow.gets, 2);
    }

    // The production icon (QSystemTrayIcon) behind the same rule: made and
    // shown with a host and the flags, hidden again without them. Offscreen
    // has no D-Bus tray, so its registration is a VM row.
    void systemIconFollowsTheRule()
    {
        QVERIFY(own(*m_server, true));
        Tray tray(QDBusConnection::sessionBus(), Tray::systemIcon());
        tray.setFlags(true, true);
        tray.setClaimed(true);
        QTRY_VERIFY(tray.shown());
        tray.setUsage(QStringLiteral("critical"), QStringLiteral("Hearthwire"));
        tray.setFlags(false, true);
        QVERIFY(!tray.shown());
    }

    // (6) The tooltip: <, > and & dropped (mutation target), control
    // characters dropped, at most 8 lines of 160 characters.
    void sanitize_data()
    {
        QTest::addColumn<QString>("input");
        QTest::addColumn<QString>("expected");
        QTest::newRow("plain") << QStringLiteral("Hearthwire\nClaude: Session 42% used")
                               << QStringLiteral("Hearthwire\nClaude: Session 42% used");
        QTest::newRow("markup") << QStringLiteral("<b>Claude</b> & <i>Codex</i>") << QStringLiteral("bClaude/b  iCodex/i");
        QTest::newRow("entities") << QStringLiteral("a &lt;b&gt; &amp;") << QStringLiteral("a lt;bgt; amp;");
        QTest::newRow("only markup") << QStringLiteral("<>&") << QString();
        QTest::newRow("controls") << QStringLiteral("a\tb\rc\u0007d") << QStringLiteral("abcd");
        QTest::newRow("unicode kept") << QStringLiteral("Grok: Monat 5 % übrig, 日本 😀")
                                      << QStringLiteral("Grok: Monat 5 % übrig, 日本 😀");
        QTest::newRow("nine lines") << QStringLiteral("1\n2\n3\n4\n5\n6\n7\n8\n9") << QStringLiteral("1\n2\n3\n4\n5\n6\n7\n8");
        QTest::newRow("long line") << QString(200, QLatin1Char('x')) << QString(160, QLatin1Char('x'));
        QTest::newRow("long after strip") << (QString(10, QLatin1Char('<')) + QString(165, QLatin1Char('y')))
                                          << QString(160, QLatin1Char('y'));
        QString emoji;
        for (int i = 0; i < 170; ++i)
            emoji += QStringLiteral("😀");
        QString emoji160;
        for (int i = 0; i < 160; ++i)
            emoji160 += QStringLiteral("😀");
        QTest::newRow("long emoji line, whole characters") << emoji << emoji160;
    }

    void sanitize()
    {
        QFETCH(QString, input);
        QFETCH(QString, expected);
        QCOMPARE(Tray::sanitize(input), expected);
    }

    // What setUsage() hands the icon is the sanitised text.
    void toolTipReachesTheIconSanitised()
    {
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        tray->setUsage(QStringLiteral("normal"), QStringLiteral("Hearthwire\n<a href=x>Claude</a>: 5% & more"));
        QTRY_VERIFY(tray->shown());
        QCOMPARE(log.toolTip, QStringLiteral("Hearthwire\na href=xClaude/a: 5%  more"));
        tray->setUsage(QStringLiteral("normal"), QStringLiteral("Hearthwire\nLoading…"));
        QCOMPARE(log.toolTip, QStringLiteral("Hearthwire\nLoading…"));
        QCOMPARE(tray->toolTip(), QStringLiteral("Hearthwire\nLoading…"));
    }

    // (6) Levels: the four names, anything else none.
    void level_data()
    {
        QTest::addColumn<QString>("input");
        QTest::addColumn<QString>("expected");
        QTest::newRow("none") << QStringLiteral("none") << QStringLiteral("none");
        QTest::newRow("normal") << QStringLiteral("normal") << QStringLiteral("normal");
        QTest::newRow("warning") << QStringLiteral("warning") << QStringLiteral("warning");
        QTest::newRow("critical") << QStringLiteral("critical") << QStringLiteral("critical");
        QTest::newRow("empty") << QString() << QStringLiteral("none");
        QTest::newRow("case") << QStringLiteral("Critical") << QStringLiteral("none");
        QTest::newRow("unknown") << QStringLiteral("error") << QStringLiteral("none");
        QTest::newRow("padded") << QStringLiteral(" warning") << QStringLiteral("none");
    }

    void level()
    {
        QFETCH(QString, input);
        QFETCH(QString, expected);
        QCOMPARE(Tray::normalizeLevel(input), expected);
        IconLog log;
        Tray tray(QDBusConnection(QStringLiteral("hw-tray-no-bus")), fakeFactory(&log));
        tray.setUsage(input, QStringLiteral("Hearthwire"));
        QCOMPARE(tray.level(), expected);
    }

    // The dot: warning and critical paint it in their colour, normal and
    // none don't; every size is there.
    void iconDot()
    {
        const QColor warning(0x11, 0xaa, 0x22);
        const QColor critical(0xcc, 0x10, 0x30);
        for (const int size : {16, 22, 24, 32, 48}) {
            const QIcon base;
            const QImage none = Tray::paintIcon(base, QStringLiteral("none"), warning, critical).pixmap(size, size).toImage();
            const QImage normal = Tray::paintIcon(base, QStringLiteral("normal"), warning, critical).pixmap(size, size).toImage();
            const QImage warn = Tray::paintIcon(base, QStringLiteral("warning"), warning, critical).pixmap(size, size).toImage();
            const QImage crit = Tray::paintIcon(base, QStringLiteral("critical"), warning, critical).pixmap(size, size).toImage();
            QCOMPARE(warn.size(), QSize(size, size));
            QCOMPARE(countColor(none, warning) + countColor(none, critical), 0);
            QCOMPARE(countColor(normal, warning) + countColor(normal, critical), 0);
            QVERIFY2(countColor(warn, warning) > 0, qPrintable(QString::number(size)));
            QCOMPARE(countColor(warn, critical), 0);
            QVERIFY2(countColor(crit, critical) > 0, qPrintable(QString::number(size)));
            QCOMPARE(countColor(crit, warning), 0);
            QVERIFY(none != warn);
        }
    }

    // Round 2: the symbol is drawn in the bar's foreground colour (opaque
    // pixels tinted, alpha kept), so it reads on dark and light themes; the
    // dot stays in its own colour on top.
    void iconForeground()
    {
        // A dark, two-tone base (as the hearthwire SVG renders without a
        // colour): opaque left half, transparent right half.
        QPixmap basePixmap(32, 32);
        basePixmap.fill(Qt::transparent);
        {
            QPainter painter(&basePixmap);
            painter.fillRect(QRect(0, 0, 16, 32), QColor(0x10, 0x10, 0x10));
            painter.fillRect(QRect(0, 0, 4, 4), QColor(0x50, 0x20, 0x20));
        }
        const QIcon base(basePixmap);
        const QColor foreground(0xee, 0xee, 0xe0);
        const QColor warning(0x11, 0xaa, 0x22);
        const QColor critical(0xcc, 0x10, 0x30);
        const QImage none = Tray::paintIcon(base, QStringLiteral("none"), warning, critical, foreground).pixmap(32, 32).toImage();
        // Every opaque pixel is the foreground; transparent ones stay transparent.
        QCOMPARE(none.pixelColor(2, 2).rgba(), foreground.rgba());
        QCOMPARE(none.pixelColor(10, 20).rgba(), foreground.rgba());
        QCOMPARE(none.pixelColor(24, 8).alpha(), 0);
        QCOMPARE(countColor(none, QColor(0x10, 0x10, 0x10)), 0);
        // The dot keeps its colour over the tinted symbol.
        const QImage crit = Tray::paintIcon(base, QStringLiteral("critical"), warning, critical, foreground).pixmap(32, 32).toImage();
        QVERIFY(countColor(crit, critical) > 0);
        QCOMPARE(crit.pixelColor(2, 2).rgba(), foreground.rgba());
        // Without a foreground (not known yet) the base is drawn as it is.
        const QImage plain = Tray::paintIcon(base, QStringLiteral("none"), warning, critical, QColor()).pixmap(32, 32).toImage();
        QCOMPARE(plain.pixelColor(10, 20).rgba(), QColor(0x10, 0x10, 0x10).rgba());
        // No base icon: the fallback shape is in the foreground too.
        const QImage fallback = Tray::paintIcon(QIcon(), QStringLiteral("none"), warning, critical, foreground).pixmap(32, 32).toImage();
        QCOMPARE(fallback.pixelColor(16, 16).rgba(), foreground.rgba());
    }

    // A theme change (a new foreground) repaints the shown icon.
    void foregroundChangeRepaints()
    {
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QPixmap basePixmap(32, 32);
        basePixmap.fill(QColor(0x10, 0x10, 0x10));
        tray->setBaseIcon(QIcon(basePixmap));
        QTRY_VERIFY(tray->shown());
        const QColor warning(0x11, 0xaa, 0x22);
        const QColor critical(0xcc, 0x10, 0x30);
        const QColor light(0xf0, 0xf0, 0xf0);
        const QColor dark(0x20, 0x20, 0x28);
        tray->setColors(warning, critical, light);
        QCOMPARE(log.icon.pixmap(32, 32).toImage().pixelColor(4, 4).rgba(), light.rgba());
        tray->setColors(warning, critical, dark);
        QCOMPARE(log.icon.pixmap(32, 32).toImage().pixelColor(4, 4).rgba(), dark.rgba());
        // Two arguments (the dot colours only) keep the foreground.
        tray->setColors(warning, critical);
        QCOMPARE(log.icon.pixmap(32, 32).toImage().pixelColor(4, 4).rgba(), dark.rgba());
    }

    // The level and colours reach the shown icon.
    void levelRepaintsTheIcon()
    {
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(tray->shown());
        const QColor warning(0x11, 0xaa, 0x22);
        const QColor critical(0xcc, 0x10, 0x30);
        tray->setColors(warning, critical);
        tray->setUsage(QStringLiteral("warning"), QStringLiteral("Hearthwire"));
        QVERIFY(countColor(log.icon.pixmap(32, 32).toImage(), warning) > 0);
        tray->setUsage(QStringLiteral("critical"), QStringLiteral("Hearthwire"));
        QVERIFY(countColor(log.icon.pixmap(32, 32).toImage(), critical) > 0);
        tray->setUsage(QStringLiteral("normal"), QStringLiteral("Hearthwire"));
        QCOMPARE(countColor(log.icon.pixmap(32, 32).toImage(), warning) + countColor(log.icon.pixmap(32, 32).toImage(), critical),
                 0);
    }

    // (7) The menu: Show/Hide, Refresh, Settings…, a separator, Quit; each
    // emits its one signal; the Show/Hide label follows setWindowShown().
    void menuActions()
    {
        IconLog log;
        Tray tray(QDBusConnection(QStringLiteral("hw-tray-no-bus")), fakeFactory(&log));
        const QList<QAction *> actions = tray.menu()->actions();
        QCOMPARE(actions.size(), 5);
        QCOMPARE(actions.at(0)->text(), QStringLiteral("Show Hearthwire"));
        QCOMPARE(actions.at(1)->text(), QStringLiteral("Refresh"));
        QCOMPARE(actions.at(2)->text(), QStringLiteral("Settings…"));
        QVERIFY(actions.at(3)->isSeparator());
        QCOMPARE(actions.at(4)->text(), QStringLiteral("Quit Hearthwire"));
        tray.setWindowShown(true);
        QCOMPARE(actions.at(0)->text(), QStringLiteral("Hide Hearthwire"));
        tray.setWindowShown(false);
        QCOMPARE(actions.at(0)->text(), QStringLiteral("Show Hearthwire"));

        QSignalSpy showHide(&tray, &Tray::showHideRequested);
        QSignalSpy refresh(&tray, &Tray::refreshRequested);
        QSignalSpy settings(&tray, &Tray::settingsRequested);
        QSignalSpy quit(&tray, &Tray::quitRequested);
        const auto counts = [&] { return QList<int>{int(showHide.size()), int(refresh.size()), int(settings.size()), int(quit.size())}; };
        action(tray, "trayShowHide")->trigger();
        QCOMPARE(counts(), QList<int>({1, 0, 0, 0}));
        action(tray, "trayRefresh")->trigger();
        QCOMPARE(counts(), QList<int>({1, 1, 0, 0}));
        action(tray, "traySettings")->trigger();
        QCOMPARE(counts(), QList<int>({1, 1, 1, 0}));
        action(tray, "trayQuit")->trigger();
        QCOMPARE(counts(), QList<int>({1, 1, 1, 1}));
        // Left click is Show/Hide; middle click, the menu click, a double
        // click do nothing.
        tray.activate(QSystemTrayIcon::Trigger);
        QCOMPARE(counts(), QList<int>({2, 1, 1, 1}));
        tray.activate(QSystemTrayIcon::MiddleClick);
        tray.activate(QSystemTrayIcon::Context);
        tray.activate(QSystemTrayIcon::DoubleClick);
        tray.activate(QSystemTrayIcon::Unknown);
        QCOMPARE(counts(), QList<int>({2, 1, 1, 1}));
    }

    // The menu given to the icon is the Tray's own.
    void iconGetsTheMenu()
    {
        QVERIFY(own(*m_server, true));
        IconLog log;
        const auto tray = makeTray(&log);
        QTRY_VERIFY(tray->shown());
        QCOMPARE(log.menu, tray->menu());
    }

    // The activation token Qt's tray put into the environment is gone after
    // every action and click (mutation target: the unset). Show/Hide still
    // sees it while its handler runs (App.present() uses it once).
    void tokenUnset_data()
    {
        QTest::addColumn<QString>("what");
        QTest::newRow("refresh") << QStringLiteral("trayRefresh");
        QTest::newRow("settings") << QStringLiteral("traySettings");
        QTest::newRow("quit") << QStringLiteral("trayQuit");
        QTest::newRow("show/hide") << QStringLiteral("trayShowHide");
        QTest::newRow("left click") << QStringLiteral("Trigger");
        QTest::newRow("middle click") << QStringLiteral("MiddleClick");
        QTest::newRow("context") << QStringLiteral("Context");
        QTest::newRow("double click") << QStringLiteral("DoubleClick");
    }

    void tokenUnset()
    {
        QFETCH(QString, what);
        IconLog log;
        Tray tray(QDBusConnection(QStringLiteral("hw-tray-no-bus")), fakeFactory(&log));
        QByteArray seenByShowHide = "not called";
        connect(&tray, &Tray::showHideRequested, this, [&] { seenByShowHide = qgetenv("XDG_ACTIVATION_TOKEN"); });
        QByteArray seenByOthers = "not called";
        for (auto signal : {&Tray::refreshRequested, &Tray::settingsRequested, &Tray::quitRequested})
            connect(&tray, signal, this, [&] { seenByOthers = qgetenv("XDG_ACTIVATION_TOKEN"); });
        qputenv("XDG_ACTIVATION_TOKEN", Token);
        if (what == QLatin1String("Trigger"))
            tray.activate(QSystemTrayIcon::Trigger);
        else if (what == QLatin1String("MiddleClick"))
            tray.activate(QSystemTrayIcon::MiddleClick);
        else if (what == QLatin1String("Context"))
            tray.activate(QSystemTrayIcon::Context);
        else if (what == QLatin1String("DoubleClick"))
            tray.activate(QSystemTrayIcon::DoubleClick);
        else
            action(tray, what.toLatin1().constData())->trigger();
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
        if (what == QLatin1String("trayShowHide") || what == QLatin1String("Trigger"))
            QCOMPARE(seenByShowHide, Token);
        if (what == QLatin1String("trayRefresh") || what == QLatin1String("traySettings") || what == QLatin1String("trayQuit"))
            QCOMPARE(seenByOthers, QByteArray());
    }
};

QTEST_MAIN(TestTray)
#include "tst_tray.moc"
