// AppTools (task 012 R4): present()'s one activation per show and the
// token's order and lifetime (P2b), and the About page's values and copy
// (P2c). Offscreen only; no bus (the SingleInstance here is never on one).
// Task 015 B3: the app settings API (App.appFlag/setAppFlag for the four
// booleans only, the Agents-panel providers, the keybind), --background's
// start rule and the close rule.
#include <QClipboard>
#include <QCloseEvent>
#include <QDBusConnection>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QQuickWindow>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>
#include <QTimer>
#include <QWindow>

#include "AppTools.h"
#include "ConfigStore.h"
#include "PlasmoidHost.h"
#include "ProcessRunner.h"
#include "SingleInstance.h"

using Claim = SingleInstance::Claim;
Q_DECLARE_METATYPE(SingleInstance::Claim)
using Step = AppTools::Step;
using Steps = QList<AppTools::Step>;
Q_DECLARE_METATYPE(Steps)

// A window that refuses every close, as AppWindow does with the background on.
class RefusingWindow : public QWindow
{
public:
    int closeRequests = 0;

protected:
    void closeEvent(QCloseEvent *event) override
    {
        ++closeRequests;
        event->ignore();
    }
};

class TestAppTools : public QObject
{
    Q_OBJECT

private:
    // The environment's token as the window sees it while it is being shown.
    struct ShowProbe {
        QList<QByteArray> seen;
        bool hadToken = false;
    };

    static void watchShow(QQuickWindow &window, ShowProbe &probe)
    {
        QObject::connect(&window, &QWindow::visibleChanged, &window, [&probe](bool visible) {
            if (!visible)
                return;
            probe.hadToken = qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN");
            probe.seen.append(qgetenv("XDG_ACTIVATION_TOKEN"));
        }, Qt::DirectConnection);
    }

private Q_SLOTS:
    void init()
    {
        qunsetenv("XDG_ACTIVATION_TOKEN");
    }

    void needsRequestActivate_data()
    {
        QTest::addColumn<bool>("wasVisible");
        QTest::addColumn<bool>("wayland");
        QTest::addColumn<bool>("needed");
        // Wayland activates a hidden window on show (qtbase 6.12.0
        // qwaylandwindow.cpp:656): a second request would be a second activation.
        QTest::newRow("hidden, Wayland: show() activates, no request") << false << true << false;
        QTest::newRow("shown, Wayland: show() doesn't, request") << true << true << true;
        QTest::newRow("hidden, not Wayland: request") << false << false << true;
        QTest::newRow("shown, not Wayland: request") << true << false << true;
    }

    void needsRequestActivate()
    {
        QFETCH(bool, wasVisible);
        QFETCH(bool, wayland);
        QFETCH(bool, needed);
        QCOMPARE(AppTools::needsRequestActivate(wasVisible, wayland), needed);
    }

    void presentSteps_data()
    {
        QTest::addColumn<bool>("token");
        QTest::addColumn<bool>("wasVisible");
        QTest::addColumn<bool>("wayland");
        QTest::addColumn<Steps>("steps");
        const Step S = Step::SetToken, Sh = Step::Show, R = Step::Raise, A = Step::Activate, U = Step::UnsetToken;
        QTest::newRow("token, hidden, Wayland") << true << false << true << Steps{S, Sh, R, U};
        QTest::newRow("token, shown, Wayland") << true << true << true << Steps{S, Sh, R, A, U};
        QTest::newRow("token, hidden, X11") << true << false << false << Steps{S, Sh, R, A, U};
        QTest::newRow("token, shown, X11") << true << true << false << Steps{S, Sh, R, A, U};
        QTest::newRow("no token, hidden, Wayland") << false << false << true << Steps{Sh, R, U};
        QTest::newRow("no token, shown, Wayland") << false << true << true << Steps{Sh, R, A, U};
        QTest::newRow("no token, hidden, X11") << false << false << false << Steps{Sh, R, A, U};
        QTest::newRow("no token, shown, X11") << false << true << false << Steps{Sh, R, A, U};
    }

    void presentSteps()
    {
        QFETCH(bool, token);
        QFETCH(bool, wasVisible);
        QFETCH(bool, wayland);
        QFETCH(Steps, steps);
        const Steps got = AppTools::presentSteps(token, wasVisible, wayland);
        QCOMPARE(got, steps);
        // The rules, independently of the rows: the token before show(), at
        // most one activation request, the environment always cleaned last.
        QCOMPARE(got.count(Step::Activate), AppTools::needsRequestActivate(wasVisible, wayland) ? 1 : 0);
        QCOMPARE(got.last(), Step::UnsetToken);
        if (token)
            QVERIFY(got.indexOf(Step::SetToken) < got.indexOf(Step::Show));
        else
            QVERIFY(!got.contains(Step::SetToken));
    }

    void offscreenIsNotWayland()
    {
        QCOMPARE(QGuiApplication::platformName(), QStringLiteral("offscreen"));
        QVERIFY(!AppTools::platformIsWayland());
    }

    // The real present(): while the window is being shown (where Qt's
    // Wayland plugin reads the variable), the token is already there; after
    // the call it is gone, and SingleInstance has given it up.
    void presentSetsTheTokenBeforeShow()
    {
        SingleInstance instance(QDBusConnection(QStringLiteral("hw-no-bus")));
        instance.Show(QString(), QStringLiteral("hw-test-token.1"));
        QVERIFY(instance.hasToken());
        AppTools tools(nullptr, &instance);
        QQuickWindow window;
        ShowProbe probe;
        watchShow(window, probe);
        tools.present(&window);
        QVERIFY(window.isVisible());
        QCOMPARE(probe.seen.size(), 1);
        QVERIFY(probe.hadToken);
        QCOMPARE(probe.seen.first(), QByteArray("hw-test-token.1"));
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
        QVERIFY(!instance.hasToken());
    }

    // A token the filter refuses never reaches the environment.
    void presentDropsARefusedToken()
    {
        SingleInstance instance(QDBusConnection(QStringLiteral("hw-no-bus")));
        instance.Show(QString(), QStringLiteral("bad token;"));
        AppTools tools(nullptr, &instance);
        QQuickWindow window;
        ShowProbe probe;
        watchShow(window, probe);
        tools.present(&window);
        QCOMPARE(probe.seen.size(), 1);
        QVERIFY(!probe.hadToken);
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
    }

    // Without a token of ours the variable is removed as well (whatever was
    // inherited is never kept past a present()).
    void presentAlwaysUnsets()
    {
        qputenv("XDG_ACTIVATION_TOKEN", "hw-inherited");
        AppTools tools(nullptr, nullptr);
        QQuickWindow window;
        tools.present(&window);
        QVERIFY(window.isVisible());
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
        // A shown window, with a token: still removed afterwards.
        SingleInstance instance(QDBusConnection(QStringLiteral("hw-no-bus")));
        AppTools again(nullptr, &instance);
        instance.Show(QString(), QStringLiteral("hw-test-token.2"));
        again.present(&window);
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
        QVERIFY(!instance.hasToken());
    }

    // review-7 L2: present() called again from a show handler is ignored.
    // The outer call's token is still there after the nested call returns
    // (where Qt's Wayland plugin would read it), the nested call takes no
    // token, and the variable is gone once the outer call ends.
    void presentIgnoresANestedCall()
    {
        SingleInstance instance(QDBusConnection(QStringLiteral("hw-no-bus")));
        instance.Show(QString(), QStringLiteral("hw-test-token.4"));
        AppTools tools(nullptr, &instance);
        QQuickWindow window;
        int nested = 0;
        QObject::connect(&window, &QWindow::visibleChanged, &window, [&](bool visible) {
            if (!visible)
                return;
            ++nested;
            // A second launch's token arrives while the window is shown.
            instance.Show(QString(), QStringLiteral("hw-test-token.5"));
            tools.present(&window);
        }, Qt::DirectConnection);
        ShowProbe probe;
        watchShow(window, probe);
        tools.present(&window);
        QCOMPARE(nested, 1);
        QCOMPARE(probe.seen.size(), 1);
        QVERIFY(probe.hadToken);
        QCOMPARE(probe.seen.first(), QByteArray("hw-test-token.4"));
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
        // The nested call left the newer token for the next present().
        QVERIFY(instance.hasToken());
        tools.present(&window);
        QVERIFY(!instance.hasToken());
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
    }

    void presentIgnoresWhatIsNotAWindow()
    {
        SingleInstance instance(QDBusConnection(QStringLiteral("hw-no-bus")));
        instance.Show(QString(), QStringLiteral("hw-test-token.3"));
        AppTools tools(nullptr, &instance);
        QObject plain;
        tools.present(&plain);
        tools.present(nullptr);
        QVERIFY(!qEnvironmentVariableIsSet("XDG_ACTIVATION_TOKEN"));
    }

    // App.about: exactly plasmoid/metadata.json's values and the .desktop
    // file's Comment.
    void aboutMatchesMetadata()
    {
        QFile metadata(QStringLiteral(HW_METADATA));
        QVERIFY(metadata.open(QIODevice::ReadOnly));
        const QJsonObject plugin = QJsonDocument::fromJson(metadata.readAll()).object().value(QLatin1String("KPlugin")).toObject();
        QVERIFY(!plugin.isEmpty());
        QStringList authors;
        for (const QJsonValue &author : plugin.value(QLatin1String("Authors")).toArray())
            authors << author.toObject().value(QLatin1String("Name")).toString();
        QVERIFY(!authors.isEmpty());

        QFile desktop(QStringLiteral(HW_DESKTOP));
        QVERIFY(desktop.open(QIODevice::ReadOnly | QIODevice::Text));
        QStringList comments;
        for (const QByteArray &line : desktop.readAll().split('\n')) {
            if (line.startsWith("Comment="))
                comments << QString::fromUtf8(line.mid(8));
        }
        QCOMPARE(comments.size(), 1);

        const QVariantMap about = AppTools::about();
        QCOMPARE(about.value(QStringLiteral("name")).toString(), QStringLiteral("Hearthwire"));
        QCOMPARE(about.value(QStringLiteral("appId")).toString(), QStringLiteral("hearthwire-hyprland"));
        QCOMPARE(about.value(QStringLiteral("version")).toString(), QStringLiteral(HW_PROJECT_VERSION));
        QCOMPARE(about.value(QStringLiteral("website")).toString(), plugin.value(QLatin1String("Website")).toString());
        QCOMPARE(about.value(QStringLiteral("bugReportUrl")).toString(), plugin.value(QLatin1String("BugReportUrl")).toString());
        QCOMPARE(about.value(QStringLiteral("license")).toString(), plugin.value(QLatin1String("License")).toString());
        QCOMPARE(about.value(QStringLiteral("authors")).toString(), authors.join(QStringLiteral(", ")));
        QCOMPARE(about.value(QStringLiteral("authorCount")).metaType(), QMetaType::fromType<int>());
        QCOMPARE(about.value(QStringLiteral("authorCount")).toInt(), int(authors.size()));
        QCOMPARE(about.value(QStringLiteral("comment")).toString(), comments.first());
        QCOMPARE(about.value(QStringLiteral("icon")).toString(), QStringLiteral("hearthwire"));
        QCOMPARE(about.keys(), QStringList({QStringLiteral("appId"), QStringLiteral("authorCount"), QStringLiteral("authors"),
                                            QStringLiteral("bugReportUrl"),
                                            QStringLiteral("comment"), QStringLiteral("icon"), QStringLiteral("license"),
                                            QStringLiteral("name"), QStringLiteral("version"), QStringLiteral("website")}));
        for (const char *key : {"website", "bugReportUrl"})
            QVERIFY2(about.value(QLatin1String(key)).toString().startsWith(QLatin1String("https://")), key);
        // The QML property is the same map.
        AppTools tools(nullptr, nullptr);
        QCOMPARE(tools.property("about").toMap(), about);
    }

    // --- Task 015 B3
    void appSettingsApi()
    {
        QTemporaryDir dir;
        ConfigStore store;
        QVERIFY(store.loadSchema(QStringLiteral(HW_MAIN_XML)));
        QVERIFY(store.open(dir.filePath(QStringLiteral("hearthwire-hyprland/settings.json"))));
        PlasmoidHost host;
        host.setConfiguration(&store);
        AppTools tools(&host, nullptr);
        QSignalSpy changed(&tools, &AppTools::appFlagsChanged);
        for (const char *name : {"background", "agentsPanel", "tray", "omarchyBar"}) {
            QVERIFY2(!tools.appFlag(QLatin1String(name)), name);
            QVERIFY2(tools.setAppFlag(QLatin1String(name), true), name);
            QVERIFY2(tools.appFlag(QLatin1String(name)), name);
            QVERIFY2(store.appFlag(QLatin1String(name)), name);
        }
        QCOMPARE(changed.count(), 4);
        for (const char *name : {"keybind", "agentsPanelProviders", "Background", "", "reemitCount"})
            QVERIFY2(!tools.setAppFlag(QLatin1String(name), true) && !tools.appFlag(QLatin1String(name)), name);
        QCOMPARE(changed.count(), 4);
        QVERIFY(tools.agentsPanelProviders().isEmpty());
        QVERIFY(tools.setAgentsPanelProvider(QStringLiteral("devin"), true));
        QVERIFY(tools.setAgentsPanelProvider(QStringLiteral("claude"), false));
        QVERIFY(!tools.setAgentsPanelProvider(QStringLiteral("agy"), true));
        QCOMPARE(tools.agentsPanelProviders(), (QVariantMap{{QStringLiteral("claude"), false}, {QStringLiteral("devin"), true}}));
        QCOMPARE(tools.keybind(), QStringLiteral("SUPER+CTRL+ALT+U"));
        QVERIFY(!tools.setKeybind(QStringLiteral("SUPER+U\") os.execute(\"x")));
        QVERIFY(!tools.setKeybind(QStringLiteral("CTRL+ALT+F2")));
        QCOMPARE(tools.keybind(), QStringLiteral("SUPER+CTRL+ALT+U"));
        QVERIFY(tools.setKeybind(QStringLiteral("SUPER+CTRL+U")));
        QCOMPARE(tools.keybind(), QStringLiteral("SUPER+CTRL+U"));
        QCOMPARE(changed.count(), 7);
        // Saved at once.
        QFile file(dir.filePath(QStringLiteral("hearthwire-hyprland/settings.json")));
        QVERIFY(file.open(QIODevice::ReadOnly));
        const QJsonObject app = QJsonDocument::fromJson(file.readAll()).object().value(QLatin1String("app")).toObject();
        QCOMPARE(app.value(QLatin1String("keybind")).toString(), QStringLiteral("SUPER+CTRL+U"));
        QCOMPARE(app.value(QLatin1String("omarchyBar")).toBool(), true);
    }

    // Task 017 H2a (review-h1 L3): App.settingsProblem is the store's text,
    // and follows it.
    void settingsProblemFollowsTheStore()
    {
        QTemporaryDir dir;
        const QString folder = dir.filePath(QStringLiteral("hearthwire-hyprland"));
        ConfigStore store;
        QVERIFY(store.loadSchema(QStringLiteral(HW_MAIN_XML)));
        QVERIFY(store.open(folder + QStringLiteral("/settings.json")));
        PlasmoidHost host;
        host.setConfiguration(&store);
        AppTools tools(&host, nullptr);
        QSignalSpy changed(&tools, &AppTools::settingsProblemChanged);
        QCOMPARE(tools.property("settingsProblem").toString(), QString());
        QVERIFY(QDir().mkpath(folder));
        QVERIFY(QFile::setPermissions(folder, QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner
                                                  | QFileDevice::ReadOther | QFileDevice::ExeOther));
        QVERIFY(!tools.setAppFlag(QStringLiteral("background"), true));
        QCOMPARE(changed.count(), 1);
        QCOMPARE(tools.property("settingsProblem").toString(), store.problemText());
        QVERIFY(tools.property("settingsProblem").toString().startsWith(QStringLiteral("Settings can't be saved: the folder ")));
        QVERIFY(QFile::setPermissions(folder, QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner));
        QVERIFY(tools.setAppFlag(QStringLiteral("background"), true));
        QCOMPARE(changed.count(), 2);
        QCOMPARE(tools.property("settingsProblem").toString(), QString());
    }

    void appSettingsApiWithoutAStore()
    {
        QCOMPARE(AppTools(nullptr, nullptr).property("settingsProblem").toString(), QString());
        AppTools tools(nullptr, nullptr);
        QVERIFY(!tools.setAppFlag(QStringLiteral("background"), true));
        QVERIFY(!tools.appFlag(QStringLiteral("background")));
        QVERIFY(!tools.setAgentsPanelProvider(QStringLiteral("claude"), true));
        QVERIFY(tools.agentsPanelProviders().isEmpty());
        QVERIFY(!tools.setKeybind(QStringLiteral("SUPER+U")));
        QCOMPARE(tools.keybind(), QStringLiteral("SUPER+CTRL+ALT+U"));
        // Not a fixture build: the stored "app" object isn't read back for QML.
        QCOMPARE(tools.storedAppValue(QStringLiteral("background")), QVariant());
        // Nor can QML change the settings folder's mode.
        QTemporaryDir dir;
        QVERIFY(QFile::setPermissions(dir.path(), QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner));
        tools.file = dir.filePath(QStringLiteral("settings.json"));
        QVERIFY(!tools.setSettingsFolderMode(0755));
        QCOMPARE(QFile::permissions(dir.path()), QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner
                                                     | QFileDevice::ReadUser | QFileDevice::WriteUser | QFileDevice::ExeUser);
    }

    // 028 audit-lows-2 Info-2: the fixture checks' reopenSettings is refused
    // in a release build even with a store: false, no key reset, the store
    // not opened again, nothing saved.
    void reopenSettingsIsFixtureOnly()
    {
        QTemporaryDir dir;
        const QString file = dir.filePath(QStringLiteral("hearthwire-hyprland/settings.json"));
        ConfigStore store;
        QVERIFY(store.loadSchema(QStringLiteral(HW_MAIN_XML)));
        QVERIFY(store.open(file));
        store.insert(QStringLiteral("usageMode"), QStringLiteral("used"));
        store.insert(QStringLiteral("refreshInterval"), 900);
        QVERIFY(store.save());
        QFile saved(file);
        QVERIFY(saved.open(QIODevice::ReadOnly));
        const QByteArray before = saved.readAll();
        saved.close();
        store.insert(QStringLiteral("refreshInterval"), 60);
        PlasmoidHost host;
        host.setConfiguration(&store);
        AppTools tools(&host, nullptr);
        tools.file = file;
        QSignalSpy reemitted(&store, &ConfigStore::reemitted);
        QVERIFY(!tools.reopenSettings({QStringLiteral("usageMode")}));
        QVERIFY(!tools.reopenSettings({}));
        // Nor can it switch the fixture book's phase (028 M-1 app row), even
        // with a book in use (only a fixture build's main() loads one).
        QFile book(dir.filePath(QStringLiteral("book.json")));
        QVERIFY(book.open(QIODevice::WriteOnly));
        book.write("[]");
        book.close();
        QVERIFY(ProcessRunner::useFixtures(book.fileName()));
        const bool phaseSet = tools.setFixturePhase(QStringLiteral("vault"));
        QVERIFY(ProcessRunner::useFixtures(QString()));
        QVERIFY(!phaseSet);
        QCOMPARE(store.value("usageMode"), QVariant(QStringLiteral("used")));
        // Not read again from the file (900) either.
        QCOMPARE(store.value("refreshInterval"), QVariant(60));
        QCOMPARE(reemitted.count(), 0);
        QVERIFY(saved.open(QIODevice::ReadOnly));
        QCOMPARE(saved.readAll(), before);
    }

    // --background starts hidden only as the one copy others can reach.
    void startsHidden_data()
    {
        QTest::addColumn<bool>("background");
        QTest::addColumn<SingleInstance::Claim>("claim");
        QTest::addColumn<bool>("hidden");
        QTest::newRow("--background, name claimed") << true << Claim::Claimed << true;
        QTest::newRow("--background, no bus: shown") << true << Claim::NoBus << false;
        QTest::newRow("--background, taken (never gets here)") << true << Claim::Taken << false;
        QTest::newRow("no option, claimed") << false << Claim::Claimed << false;
        QTest::newRow("no option, no bus") << false << Claim::NoBus << false;
    }

    void startsHidden()
    {
        QFETCH(bool, background);
        QFETCH(SingleInstance::Claim, claim);
        QFETCH(bool, hidden);
        QCOMPARE(AppTools::startsHidden(background, claim), hidden);
    }

    void startHiddenProperty()
    {
        AppTools tools(nullptr, nullptr);
        QCOMPARE(tools.property("startHidden").toBool(), false);
        tools.setStartHidden(true);
        QCOMPARE(tools.property("startHidden").toBool(), true);
    }

    // Close hides only with "Keep running in the background" on and the
    // single-instance name owned; otherwise it quits.
    void closeHides_data()
    {
        QTest::addColumn<bool>("background");
        QTest::addColumn<bool>("available");
        QTest::addColumn<bool>("hides");
        QTest::newRow("background, reachable") << true << true << true;
        QTest::newRow("background, no single instance") << true << false << false;
        QTest::newRow("no background, reachable") << false << true << false;
        QTest::newRow("neither") << false << false << false;
    }

    void closeHides()
    {
        QFETCH(bool, background);
        QFETCH(bool, available);
        QFETCH(bool, hides);
        QCOMPARE(AppTools::closeHides(background, available), hides);
        // Through the object: the stored flag and the instance's state.
        QTemporaryDir dir;
        ConfigStore store;
        QVERIFY(store.loadSchema(QStringLiteral(HW_MAIN_XML)));
        QVERIFY(store.open(dir.filePath(QStringLiteral("hearthwire-hyprland/settings.json"))));
        PlasmoidHost host;
        host.setConfiguration(&store);
        SingleInstance instance(QDBusConnection(QStringLiteral("hw-no-bus")));
        AppTools tools(&host, &instance);
        QVERIFY(tools.setAppFlag(QStringLiteral("background"), background));
        QCOMPARE(tools.hidesOnClose(), false);
#ifdef HW_FIXTURES
        instance.simulateAvailable(available);
        QCOMPARE(tools.hidesOnClose(), hides);
#endif
    }

    // Task 016: a signal's quit goes to the window when it listens (one
    // quitRequested); without a listener nothing is emitted and the event
    // loop is asked to end with 0.
    void requestQuitGoesToTheWindow()
    {
        AppTools tools(nullptr, nullptr);
        QSignalSpy spy(&tools, &AppTools::quitRequested);
        tools.requestQuit();
        QCOMPARE(spy.size(), 1);
    }

    void requestQuitWithoutAWindowEndsTheLoopWithZero()
    {
        AppTools tools(nullptr, nullptr);
        // The application's own loop (exec() clears an earlier exit's
        // quitNow; a nested QEventLoop would return -1 after one).
        QTimer::singleShot(5000, &tools, [] { QCoreApplication::exit(7); });
        tools.requestQuit();
        QCOMPARE(QCoreApplication::exec(), 0);
    }

    // review-1 HIGH-1: the app's quit is not a request a window can refuse.
    // With "Keep running in the background" on, AppWindow's onClosing
    // refuses a close (it hides instead); QCoreApplication::quit() would
    // ask the shown windows to close and be cancelled. quit() ends the
    // loop with 0 anyway.
    void quitEndsTheLoopEvenWhenAWindowRefusesToClose()
    {
        RefusingWindow window;
        window.resize(100, 100);
        window.show();
        QVERIFY(QTest::qWaitForWindowExposed(&window));
        AppTools tools(nullptr, nullptr);
        QTimer::singleShot(5000, &tools, [] { QCoreApplication::exit(7); });
        QTimer::singleShot(0, &tools, [&tools] { tools.quit(); });
        QCOMPARE(QCoreApplication::exec(), 0);
        // The window was never asked (it would have refused).
        QCOMPARE(window.closeRequests, 0);
        QVERIFY(window.isVisible());
    }

    void copyAboutCopiesOnlyTheLinks()
    {
        AppTools tools(nullptr, nullptr);
        QClipboard *clipboard = QGuiApplication::clipboard();
        QVERIFY(clipboard);
        clipboard->setText(QStringLiteral("hw-before"));
        for (const char *key : {"comment", "name", "authors", "", "Website", "website "})
            QVERIFY2(!tools.copyAbout(QLatin1String(key)), key);
        QCOMPARE(clipboard->text(), QStringLiteral("hw-before"));
        QVERIFY(tools.copyAbout(QStringLiteral("website")));
        QCOMPARE(clipboard->text(), AppTools::about().value(QStringLiteral("website")).toString());
        QVERIFY(tools.copyAbout(QStringLiteral("bugReportUrl")));
        QCOMPARE(clipboard->text(), AppTools::about().value(QStringLiteral("bugReportUrl")).toString());
        // Not a fixture build: the clipboard isn't read back for QML.
        QCOMPARE(tools.clipboardText(), QString());
    }
};

QTEST_MAIN(TestAppTools)
#include "tst_apptools.moc"
