// hearthwire-hyprland: runs the plasmoid's main.qml, FullRepresentation and
// its Settings pages unchanged under the Hearthwire.Compat.* stand-ins
// (task 008 plan-v1 §2.1-2.2, task 012).
//
// Settings live in ConfigStore::defaultFile(). The helper runs through
// ProcessRunner (HEARTHWIRE_FRONTEND=app, Plasmoid.id 2147483648).
//
// A fixture build (CMake -DHW_FIXTURES=ON, tests only, never shipped) runs
// no helper at all, answers from the compiled-in fixture book, and takes:
//   --config-dir DIR   keep settings.json there (default: a new temp folder)
//   --shots DIR        save usage.png and one settings-<page>.png per settings
//                      page, then quit
//   --checks           run the app checks (SpikeChecks.qml), then quit
//   --session-bus      use the session bus (single instance, notifications);
//                      without it a fixture build never connects to a bus
//   --hold-quit        quit requests are only counted (App.holdQuit), so a
//                      test can send a second SIGTERM while the app runs
//   --text-scale F     use the text scaling factor F (0.5-3.0) instead of
//                      the desktop's (screenshots at a factor, task 026)
//
// Options (every build): --toggle, or --tab usage|chat|ollama (not both),
// or --background (task 015: the login start, autostart's Exec).
// One copy per session (SingleInstance.h): a later launch asks the running
// one to show itself (Show(tab, token)) or toggle (Toggle(token)) and ends
// with 0; 1 when the running copy did not answer; 2 for any usage error
// (an unknown option, a missing value, an extra argument, both options, a
// tab outside the three, --background with --toggle or --tab), before any
// bus use. --background starts with the window hidden when this copy owns
// the single-instance name (a later launch shows it), else shown; with a
// copy already running it ends with 0 and calls nothing.
// Without a session bus the app runs alone, without single instance.
//
// SIGTERM and SIGINT (task 016, SignalQuit.h) quit as the Quit action does
// (unapplied Settings changes dropped) and end with 0; a second one while
// quitting kills at once (143 / 130). SIGHUP is left as it is.
//
// The tray icon (task 016, Tray.h): opt-in (settings.json app.tray, only
// with app.background), made only while a StatusNotifierWatcher with a
// registered host is on the session bus and this copy owns the
// single-instance name. Hence QApplication (QSystemTrayIcon, QMenu).
//
// The look follows the Omarchy theme (ThemeWatcher.h) through the app's
// Qt Quick Controls style, Hearthwire.Style (Material behind it).
//
// The Chat tab runs in Qt WebEngine (task 013) with Chromium's sandbox on:
// Chromium switches on the command line end with exit 2, and every
// QTWEBENGINE* variable is dropped before QtWebEngineQuick::initialize(),
// which runs before QApplication (WebEngineEnv.h). The same step drops
// Qt's generic input plugin variables (tuiotouch would listen on UDP).
// -plugin and -platform on the command line, and a QT_QPA_PLATFORM outside
// QpaPolicy.h's list (vnc would serve the window over the network), end
// with exit 2 before QGuiApplication.
//
// Core dumps are off (RLIMIT_CORE 0/0, CoreDumps.h, task 017 H2a) from the
// first line of main(): a crash leaves no core of the app's memory.
//
// Task 026: the desktop's text scaling factor is read before QML loads and
// followed live, from the XDG Settings portal (TextScale.h). A fixture build
// reads it only with --session-bus.
#include <QCommandLineParser>
#include <QDBusConnection>
#include <QApplication>
#include <QDir>
#include <QIcon>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QStandardPaths>
#include <QStyleHints>
#include <QTemporaryDir>
#include <QtQml/qqmlextensionplugin.h>

#include <cstdio>
#include <cstdlib>
#include <memory>

#include "AppTools.h"
#include "ConfigStore.h"
#include "CoreDumps.h"
#include "IconProvider.h"
#include "IconSupport.h"
#include "ImportPaths.h"
#include "ImportTrust.h"
#include "KirigamiCompat.h"
#include "LocalizedContext.h"
#include "Notifier.h"
#include "PlasmoidHost.h"
#include "ProcessRunner.h"
#include "QpaPolicy.h"
#include "SignalQuit.h"
#include "SingleInstance.h"
#include "TextScale.h"
#include "ThemeWatcher.h"
#include "Tray.h"
#include "UrlGuard.h"
#include "WebEngineEnv.h"

// Task 026 audit-1 M1: the test seams (a changeable helper or gsettings
// program) exist only in test targets; the app never builds with them.
#ifdef HW_TEST_SEAMS
#error "test seams are for test targets only (app/tests/CMakeLists.txt)"
#endif

Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_KirigamiPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_PlasmaComponentsPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_PlasmaExtrasPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_PlasmaCorePlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_PlasmoidPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_Plasma5SupportPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_KCMUtilsPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_NotificationPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_ConfigurationPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_PlasmoidPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_StylePlugin)

namespace {
void countMessages(QtMsgType type, const QMessageLogContext &context, const QString &message)
{
    if (type == QtWarningMsg || type == QtCriticalMsg || type == QtFatalMsg) {
        ++AppTools::s_warnings;
        const QByteArray category(context.category ? context.category : "");
        if (category.startsWith("qml") || category.startsWith("js") || message.contains(QLatin1String("qrc:/"))
            || message.contains(QLatin1String(".qml")))
            ++AppTools::s_qmlWarnings;
    }
    std::fprintf(stderr, "%s\n", qPrintable(qFormatLogMessage(type, context, message)));
}
}

int main(int argc, char *argv[])
{
    // First of all, before Qt WebEngine (its processes inherit the limit):
    // no core dumps (CoreDumps.h, task 017 H2a). Fail closed: if the limit
    // can't be set, one fixed line and exit 1 (check_core_dumps_first.py
    // pins this as main()'s first statement).
    if (!hwDisableCoreDumps()) {
        std::fprintf(stderr, "hearthwire-hyprland: core dumps could not be turned off\n");
        return 1;
    }
    qInstallMessageHandler(countMessages);
    if (hwRefusedArgument(argc, argv)) {
        std::fprintf(stderr, "hearthwire-hyprland: -platformpluginpath is not accepted; Qt's plugins come only from Qt's own folder\n");
        return 2;
    }
    if (hwRefusedChromiumArgument(argc, argv)) {
        std::fprintf(stderr, "hearthwire-hyprland: Chromium switches are not accepted; Qt WebEngine always runs with its sandbox on\n");
        return 2;
    }
    // Qt's own -plugin and -platform options, then the platform itself
    // (QpaPolicy.h: no vnc, eglfs, minimal, ...). The value is not changed:
    // the helper gets it as it is.
    if (hwRefusedQtOption(argc, argv, "plugin")) {
        std::fprintf(stderr, "hearthwire-hyprland: -plugin is not accepted; Qt loads no input plugin from the command line\n");
        return 2;
    }
    if (hwRefusedQtOption(argc, argv, "platform")) {
        std::fprintf(stderr, "hearthwire-hyprland: -platform is not accepted; the platform comes from QT_QPA_PLATFORM\n");
        return 2;
    }
    if (!hwPlatformAllowed(std::getenv("QT_QPA_PLATFORM"))) {
        std::fprintf(stderr, "hearthwire-hyprland: QT_QPA_PLATFORM names a platform the app does not run on; not starting\n");
        return 2;
    }
    hwDropEnvironmentImportPaths();
    hwDropEnvironmentPluginPaths();
    hwDropEnvironmentModulePaths();
    QGuiApplication::setApplicationName(QStringLiteral("hearthwire-hyprland"));
    QGuiApplication::setApplicationVersion(QStringLiteral(HW_VERSION));
    QGuiApplication::setDesktopFileName(QStringLiteral("hearthwire-hyprland"));
    // Desktop sizes, not touch sizes, unless the user chose otherwise.
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_MATERIAL_VARIANT"))
        qputenv("QT_QUICK_CONTROLS_MATERIAL_VARIANT", "Dense");
    // Qt WebEngine: its variables (and Qt's input plugin ones) dropped,
    // then initialize(), before QGuiApplication exists (no WebEngine
    // process starts here; the first profile, made by the Chat tab, starts
    // them).
    hwStartWebEngine();
    QApplication app(argc, argv);
    // Right after the application object: from here on SIGTERM/SIGINT are
    // parked in the pipe and handled in app.exec(), when AppTools exists
    // (every earlier return destroys SignalQuit first).
    SignalQuit signalQuit;
    QObject::connect(&signalQuit, &SignalQuit::requested, &app, [] {
        if (AppTools *tools = AppTools::current())
            tools->requestQuit();
    });
    // Material, through the app's own style module (qml/Hearthwire/Style).
    // Material is also named the fallback, so it reads its settings (the
    // Dense variant above) as when it is the style itself. After the
    // application object: a platform theme plugin (Omarchy's qtengine,
    // Plasma's) may set its own style while that is made, and the last one
    // set before any QML loads is the one in effect.
    QQuickStyle::setStyle(QStringLiteral("Hearthwire.Style"));
    QQuickStyle::setFallbackStyle(QStringLiteral("Material"));
    // Hover in Qt Quick Controls (tooltips, highlights): Qt asks the platform
    // theme, and one that doesn't name it (Omarchy's qtengine) means "off".
    // QT_QUICK_CONTROLS_HOVER_ENABLED, if the user set it, still wins.
    QGuiApplication::styleHints()->setUseHoverEffects(true);
    // Some platforms (offscreen, a bare Wayland session) give no icon
    // folders; add the XDG ones so theme icons resolve.
    QStringList iconPaths = QIcon::themeSearchPaths();
    const QStringList dataIcons = QStandardPaths::locateAll(QStandardPaths::GenericDataLocation, QStringLiteral("icons"),
                                                            QStandardPaths::LocateDirectory);
    for (const QString &path : dataIcons) {
        if (!iconPaths.contains(path))
            iconPaths.append(path);
    }
    QIcon::setThemeSearchPaths(iconPaths);
    if (QIcon::themeName().isEmpty() || QIcon::themeName() == QLatin1String("hicolor"))
        QIcon::setThemeName(QStringLiteral("breeze"));
    QIcon::setFallbackThemeName(QStringLiteral("hicolor"));
    // Task 016 item 9: the bundled icons, only for names the theme lacks.
    IconSupport::install();

    QCommandLineParser parser;
    parser.addHelpOption();
    parser.addVersionOption();
#ifdef HW_FIXTURES
    parser.addOption({QStringLiteral("config-dir"), QStringLiteral("Settings folder."), QStringLiteral("dir")});
    parser.addOption({QStringLiteral("shots"), QStringLiteral("Save screenshots there, then quit."), QStringLiteral("dir")});
    parser.addOption({QStringLiteral("checks"), QStringLiteral("Run the config dialog checks, then quit.")});
    parser.addOption({QStringLiteral("session-bus"), QStringLiteral("Use the session bus (tests on a private bus only).")});
    parser.addOption({QStringLiteral("hold-quit"), QStringLiteral("Only count quit requests (tests only).")});
    parser.addOption({QStringLiteral("text-scale"), QStringLiteral("Text scaling factor, 0.5 to 3.0 (tests only)."),
                      QStringLiteral("factor")});
#endif
    parser.addOption({QStringLiteral("toggle"), QStringLiteral("Show the window, or hide it when it is shown and active.")});
    parser.addOption({QStringLiteral("tab"), QStringLiteral("Show the window on this tab: usage, chat or ollama."), QStringLiteral("tab")});
    parser.addOption({QStringLiteral("background"),
                      QStringLiteral("Start with the window hidden (as at login); a later launch shows it.")});
    // parse(), not process(): process() ends a bad command line with 1, the
    // code for "another copy did not answer". Every usage error is 2.
    if (!parser.parse(app.arguments())) {
        std::fprintf(stderr, "hearthwire-hyprland: unknown option or missing value; see --help\n");
        return 2;
    }
    if (parser.isSet(QStringLiteral("help")) || parser.isSet(QStringLiteral("help-all")))
        parser.showHelp(0);
    if (parser.isSet(QStringLiteral("version")))
        parser.showVersion();
    if (!parser.positionalArguments().isEmpty()) {
        std::fprintf(stderr, "hearthwire-hyprland: unexpected argument; see --help\n");
        return 2;
    }

    // Checked before any bus use.
    const bool toggle = parser.isSet(QStringLiteral("toggle"));
    const QString tab = parser.value(QStringLiteral("tab"));
    if ((toggle && parser.isSet(QStringLiteral("tab")))
        || (parser.isSet(QStringLiteral("tab")) && (tab.isEmpty() || !SingleInstance::validTab(tab)))) {
        std::fprintf(stderr, "hearthwire-hyprland: use --toggle or --tab usage|chat|ollama, not both\n");
        return 2;
    }
    const bool background = parser.isSet(QStringLiteral("background"));
    if (background && (toggle || parser.isSet(QStringLiteral("tab")))) {
        std::fprintf(stderr, "hearthwire-hyprland: --background can't be used with --toggle or --tab\n");
        return 2;
    }

    // Single instance, before any settings, theme, helper or QML.
#ifdef HW_FIXTURES
    const bool useBus = parser.isSet(QStringLiteral("session-bus"));
#else
    const bool useBus = true;
#endif
    const QDBusConnection bus = useBus ? QDBusConnection::sessionBus() : QDBusConnection(QStringLiteral("hearthwire-no-bus"));
    auto *instance = new SingleInstance(bus, &app);
    SingleInstance::Claim claim = SingleInstance::Claim::NoBus;
    if (useBus) {
        claim = instance->claim();
        // The login start never shows (or toggles) a copy that already runs.
        if (claim == SingleInstance::Claim::Taken && background)
            return 0;
        if (claim == SingleInstance::Claim::Taken) {
            // forward() filters it (the same rule as the receiving side).
            const QString token = qEnvironmentVariable("XDG_ACTIVATION_TOKEN");
            const SingleInstance::Forward forwarded = SingleInstance::forward(bus, toggle, tab, token);
            if (forwarded == SingleInstance::Forward::Done)
                return 0;
            if (forwarded == SingleInstance::Forward::NoOwner)
                claim = instance->claim();
            if (claim != SingleInstance::Claim::Claimed) {
                std::fprintf(stderr, "hearthwire-hyprland: another copy is running but did not answer\n");
                return 1;
            }
        }
        if (claim == SingleInstance::Claim::NoBus)
            std::fprintf(stderr, "hearthwire-hyprland: no session bus; running without single instance\n");
        else
            Notifier::setDefaultMode(Notifier::Mode::Bus);
    }

    QString settingsFile = ConfigStore::defaultFile();
#ifdef HW_FIXTURES
    QTemporaryDir temp;
    const QString configDir = parser.isSet(QStringLiteral("config-dir")) ? parser.value(QStringLiteral("config-dir")) : temp.path();
    settingsFile = QDir(configDir).filePath(QStringLiteral("settings.json"));
    if (!ProcessRunner::useFixtures(QStringLiteral(":/hearthwire/fixtures/replies.json"))) {
        std::fprintf(stderr, "hearthwire-hyprland: the fixture book is broken\n");
        return 2;
    }
#endif

    auto *store = new ConfigStore(&app);
    if (!store->loadSchema(QStringLiteral(":/qt/qml/Hearthwire/Plasmoid/main.xml"))) {
        std::fprintf(stderr, "hearthwire-hyprland: the settings schema is missing\n");
        return 2;
    }
    // Never the file's content or path details beyond what the user knows.
    if (!store->open(settingsFile)) {
        std::fprintf(stderr, store->status() == ConfigStore::Status::Damaged
                                 ? "hearthwire-hyprland: settings.json is damaged; using defaults (it is kept as settings.json.damaged)\n"
                                 : "hearthwire-hyprland: settings.json can't be read safely; using defaults and not saving\n");
    }

    // Task 026: the text scaling factor, before any QML (TextScale.h).
#ifdef HW_FIXTURES
    if (parser.isSet(QStringLiteral("text-scale"))) {
        const std::optional<double> factor = TextScale::parseText(parser.value(QStringLiteral("text-scale")).toLatin1());
        if (!factor || TextScale::accepted(*factor) != *factor) {
            std::fprintf(stderr, "hearthwire-hyprland: --text-scale takes a number from 0.5 to 3.0\n");
            return 2;
        }
        TextScale::instance()->setFactor(*factor);
    } else if (useBus) {
        TextScale::instance()->start(bus);
    }
#else
    TextScale::instance()->start(bus);
#endif

    // The Omarchy theme, followed live; the built-in palette without one.
    auto *theme = new ThemeWatcher(ThemeWatcher::defaultThemeDir(), &app);
    QObject::connect(theme, &ThemeWatcher::changed, &app, [theme] { ThemePalette::instance()->setTheme(theme->source()); });
    theme->start();
    ThemePalette::instance()->setTheme(theme->source());

    // Task 015: the usage run's two Omarchy variables follow the app flags.
    const auto passFlags = [store] {
        ProcessRunner::setOmarchyFlags(store->appFlag(QStringLiteral("agentsPanel")), store->agentsPanelOn(),
                                       store->appFlag(QStringLiteral("omarchyBar")));
    };
    passFlags();
    QObject::connect(store, &ConfigStore::appFlagsChanged, &app, passFlags);

    // Task 015 B4: the app's wording (app/wording/hyprland.json, compiled in).
    if (!LocalizedContext::loadWording(QStringLiteral(":/hearthwire/wording/hyprland.json")))
        std::fprintf(stderr, "hearthwire-hyprland: the wording catalog is broken; using the shared wording\n");

    auto *host = new PlasmoidHost(&app);
    host->setConfiguration(store);
    PlasmoidHost::setInstance(host);

    // Task 016: the tray. No QSystemTrayIcon without a session bus (a
    // fixture build without --session-bus never makes one either).
    // Owned here, after `app`: its QMenu and QSystemTrayIcon (widgets) go
    // after the engine and before ~QApplication (review-2 L5).
    const auto trayOwner =
        std::make_unique<Tray>(bus, bus.isConnected() ? Tray::systemIcon() : Tray::IconFactory());
    Tray *tray = trayOwner.get();
    tray->setBaseIcon(QIcon(QStringLiteral(":/qt/qml/Hearthwire/images/hearthwire.svg")));
    const auto passTray = [store, tray] {
        tray->setFlags(store->appFlag(QStringLiteral("tray")), store->appFlag(QStringLiteral("background")));
    };
    passTray();
    QObject::connect(store, &ConfigStore::appFlagsChanged, tray, passTray);
    tray->setClaimed(instance->available());
    QObject::connect(instance, &SingleInstance::availableChanged, tray, [tray, instance] { tray->setClaimed(instance->available()); });

    auto *tools = new AppTools(host, instance, &app);
    tools->setTray(tray);
    tools->setStartHidden(AppTools::startsHidden(background, claim));
#ifdef HW_FIXTURES
    tools->shotsDir = parser.value(QStringLiteral("shots"));
    tools->checks = parser.isSet(QStringLiteral("checks"));
    tools->file = settingsFile;
#endif
    AppTools::setInstance(tools);
#ifdef HW_FIXTURES
    if (parser.isSet(QStringLiteral("hold-quit")))
        tools->holdQuit(true);
#endif

    int code = 0;
    {
        // Made before the engine, so it outlives it.
        std::unique_ptr<UrlGuard> guard;
        QQmlApplicationEngine engine;
        // Only folders nobody but root or the user can change (ImportTrust.h).
        engine.setImportPathList(hwTrustedImportPaths(hwImportPaths(engine.importPathList())));
        guard = std::make_unique<UrlGuard>(engine.importPathList());
        engine.addUrlInterceptor(guard.get());
        engine.addImageProvider(QStringLiteral("icon"), new IconProvider);
        engine.rootContext()->setContextObject(new LocalizedContext(&engine));
        QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed, &app, [] { QCoreApplication::exit(3); },
                         Qt::QueuedConnection);
        engine.loadFromModule("Hearthwire.App", "AppWindow");
        // --tab on the first copy: that tab (as a later launch would ask).
        if (!tab.isEmpty())
            QMetaObject::invokeMethod(instance, [instance, tab] { instance->Show(tab, QString()); }, Qt::QueuedConnection);
        code = app.exec();
        // The engine (and every DataSource, which stops its helpers) goes first.
    }
    if (AppTools::fixtures())
        std::fprintf(stderr, "hearthwire-hyprland: exit %d, warnings %d (QML %d)\n", code, AppTools::s_warnings,
                     AppTools::s_qmlWarnings);
    return code;
}
