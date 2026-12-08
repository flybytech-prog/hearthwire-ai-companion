// hearthwire-askpass: the passphrase window of the app-mode vault (task 013
// P2). The contract and the hardening are described in Askpass.h; this is
// only the order they happen in.
#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QtQml/qqmlextensionplugin.h>

#include <cstdlib>
#include <memory>

#include <unistd.h>

#include "Askpass.h"
#include "ImportPaths.h"
#include "ThemeWatcher.h"
#include "UrlGuard.h"

Q_IMPORT_QML_PLUGIN(Hearthwire_AskpassPlugin)

int main(int argc, char *argv[])
{
    // Signals first: from here on SIGTERM/SIGINT/SIGHUP end it with 1.
    Askpass::installSignalHandlers();
    // The answer's own fd; fd 1 is /dev/null from here on, for every library.
    const int answer = Askpass::takeAnswerChannel();
    if (answer < 0) {
        Askpass::writeLine(Askpass::kHardenLine);
        return 2;
    }
    const qint64 parent = qint64(::getppid());
    if (!Askpass::harden()) {
        Askpass::writeLine(Askpass::kHardenLine);
        return 2;
    }
    // The parent died before PR_SET_PDEATHSIG: nobody waits for an answer.
    if (!Askpass::parentAlive(parent))
        return 1;
    qInstallMessageHandler(Askpass::messageHandler);

    // The raw argv, before anything of Qt reads it.
    const std::optional<Askpass::Request> request = Askpass::parseArguments(argc, argv);
    if (!request || hwRefusedArgument(argc, argv)) {
        Askpass::writeLine(Askpass::kUsageLine);
        return 2;
    }

    // Only a platform that shows a real window and opens nothing (no vnc).
    if (!Askpass::platformAllowed(::getenv("QT_QPA_PLATFORM"))) {
        Askpass::writeLine(Askpass::kNoWindowLine);
        return 2;
    }
    Askpass::dropEnvironment();
    QCoreApplication::setAttribute(Qt::AA_DisableShaderDiskCache);
    QGuiApplication::setApplicationName(QStringLiteral("hearthwire-askpass"));
    QGuiApplication::setDesktopFileName(QStringLiteral("hearthwire-askpass"));
    QQuickStyle::setStyle(QStringLiteral("Material"));

    // Qt sees no option at all.
    int qtArgc = 1;
    char *qtArgv[] = {argv[0], nullptr};
    QGuiApplication app(qtArgc, qtArgv);
    // Only finished() ends it: a closed window is a cancel (onClosing), never 0.
    app.setQuitOnLastWindowClosed(false);

    AskpassDialog dialog(*request, answer);
    dialog.useTheme(ThemeWatcher::defaultThemeDir());
    QObject::connect(&dialog, &AskpassDialog::finished, &app, [](int code) { QCoreApplication::exit(code); },
                     Qt::QueuedConnection);

    int code = 2;
    {
        // Made before the engine, so it outlives it.
        std::unique_ptr<UrlGuard> guard;
        QQmlApplicationEngine engine;
        // Only folders nobody but root or the user can change; a dropped Qt
        // folder means QtQuick can't load: no window, exit 2 (fail closed).
        guard = Askpass::prepareEngine(engine, HwImportOwners{{0}, ::getuid()});
        if (!dialog.load(engine)) {
            Askpass::writeLine(Askpass::kNoWindowLine);
            return 2;
        }
        app.exec();
        code = dialog.exitCode();
    }
    return code;
}
