#include "AppTools.h"

#include "AboutInfo.h"
#include "ConfigStore.h"
#include "OmarchyGrammar.h"
#include "PlasmoidHost.h"
#include "ProcessRunner.h"
#include "UrlGuard.h"

#include <QAction>
#include <QClipboard>
#include <QCoreApplication>
#include <QGuiApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QJsonDocument>
#include <QJsonObject>
#include <QKeyEvent>
#include <QMenu>
#include <QMetaMethod>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QScopedValueRollback>

#include <cstdio>
#include <sys/stat.h>

namespace {
AppTools *s_tools = nullptr;
}

int AppTools::s_warnings = 0;
int AppTools::s_qmlWarnings = 0;

AppTools::AppTools(PlasmoidHost *host, SingleInstance *instance, QObject *parent)
    : QObject(parent)
    , m_host(host)
    , m_instance(instance)
{
    if (ConfigStore *config = store()) {
        connect(config, &ConfigStore::appFlagsChanged, this, &AppTools::appFlagsChanged);
        connect(config, &ConfigStore::problemChanged, this, &AppTools::settingsProblemChanged);
    }
}

QString AppTools::settingsProblem() const
{
    ConfigStore *config = store();
    return config ? config->problemText() : QString();
}

void AppTools::setTray(Tray *tray)
{
    if (m_tray)
        disconnect(m_tray, nullptr, this, nullptr);
    m_tray = tray;
    if (m_tray)
        connect(m_tray, &Tray::quitRequested, this, &AppTools::requestQuit);
}

ConfigStore *AppTools::store() const
{
    return m_host ? qobject_cast<ConfigStore *>(m_host->configuration()) : nullptr;
}

bool AppTools::appFlag(const QString &name) const
{
    ConfigStore *config = store();
    return config && ConfigStore::appFlagNames().contains(name) && config->appFlag(name);
}

bool AppTools::setAppFlag(const QString &name, bool value)
{
    ConfigStore *config = store();
    return config && config->setAppFlag(name, value);
}

QVariantMap AppTools::agentsPanelProviders() const
{
    ConfigStore *config = store();
    return config ? config->agentsPanelProviders() : QVariantMap();
}

bool AppTools::setAgentsPanelProvider(const QString &id, bool on)
{
    ConfigStore *config = store();
    return config && config->setAgentsPanelProvider(id, on);
}

QString AppTools::keybind() const
{
    ConfigStore *config = store();
    return config ? config->keybind() : HwOmarchy::defaultKeybind();
}

bool AppTools::setKeybind(const QString &key)
{
    ConfigStore *config = store();
    return config && config->setKeybind(key);
}

bool AppTools::startsHidden(bool backgroundOption, SingleInstance::Claim claim)
{
    return backgroundOption && claim == SingleInstance::Claim::Claimed;
}

bool AppTools::closeHides(bool background, bool available)
{
    return background && available;
}

bool AppTools::hidesOnClose() const
{
    return closeHides(appFlag(QStringLiteral("background")), m_instance && m_instance->available());
}

QList<AppTools::Step> AppTools::presentSteps(bool hasToken, bool wasVisible, bool isWayland)
{
    QList<Step> steps;
    // Before show(): on Wayland, showing a hidden window activates it with
    // whatever token XDG_ACTIVATION_TOKEN holds then (AppTools.h).
    if (hasToken)
        steps << Step::SetToken;
    steps << Step::Show << Step::Raise;
    if (needsRequestActivate(wasVisible, isWayland))
        steps << Step::Activate;
    // Always: the token is never kept past this call.
    steps << Step::UnsetToken;
    return steps;
}

bool AppTools::needsRequestActivate(bool wasVisible, bool isWayland)
{
    return wasVisible || !isWayland;
}

bool AppTools::platformIsWayland()
{
    return QGuiApplication::platformName().startsWith(QLatin1String("wayland"));
}

void AppTools::present(QObject *window)
{
    auto *quick = qobject_cast<QQuickWindow *>(window);
    // Re-entered from a show handler: ignored (AppTools.h).
    if (!quick || m_presenting)
        return;
    const QScopedValueRollback<bool> presenting(m_presenting, true);
    ++m_presents;
    const bool wasVisible = quick->isVisible();
    const QString token = m_instance ? SingleInstance::filterToken(m_instance->takeToken()) : QString();
    // Only the steps' order matters here; presentSteps() has the rules
    // (qtbase 6.12.0 references in AppTools.h).
    const QList<Step> steps = presentSteps(!token.isEmpty(), wasVisible, platformIsWayland());
    for (const Step step : steps) {
        switch (step) {
        case Step::SetToken:
            qputenv("XDG_ACTIVATION_TOKEN", token.toLatin1());
            break;
        case Step::Show:
            quick->show();
            break;
        case Step::Raise:
            quick->raise();
            break;
        case Step::Activate:
            quick->requestActivate();
            break;
        case Step::UnsetToken:
            // On Wayland Qt has used and unset it; elsewhere it is still ours.
            qunsetenv("XDG_ACTIVATION_TOKEN");
            break;
        }
    }
}

void AppTools::dropToken()
{
    if (m_instance)
        m_instance->takeToken();
}

void AppTools::quit()
{
    if (fixtures() && m_holdQuit) {
        ++m_quitRequests;
        return;
    }
    // exit(), not quit(): QGuiApplication's quit() asks every shown window
    // to close and is cancelled if one refuses, and AppWindow's onClosing
    // refuses with the background on (review-1 HIGH-1). The windows go
    // with the engine in main.cpp.
    QCoreApplication::exit(0);
}

void AppTools::requestQuit()
{
    if (isSignalConnected(QMetaMethod::fromSignal(&AppTools::quitRequested))) {
        Q_EMIT quitRequested();
        return;
    }
    // Queued: also right if this runs before the event loop does.
    QMetaObject::invokeMethod(
        QCoreApplication::instance(), [] { QCoreApplication::exit(0); }, Qt::QueuedConnection);
}

QVariantMap AppTools::about()
{
    return QVariantMap{
        {QStringLiteral("name"), QStringLiteral("Hearthwire")},
        {QStringLiteral("appId"), QStringLiteral("hearthwire-hyprland")},
        {QStringLiteral("version"), QStringLiteral(HW_ABOUT_VERSION)},
        {QStringLiteral("comment"), QStringLiteral(HW_ABOUT_COMMENT)},
        {QStringLiteral("license"), QStringLiteral(HW_ABOUT_LICENSE)},
        {QStringLiteral("authors"), QStringLiteral(HW_ABOUT_AUTHORS)},
        {QStringLiteral("authorCount"), int(HW_ABOUT_AUTHOR_COUNT)},
        {QStringLiteral("website"), QStringLiteral(HW_ABOUT_WEBSITE)},
        {QStringLiteral("bugReportUrl"), QStringLiteral(HW_ABOUT_BUG_REPORT_URL)},
        {QStringLiteral("icon"), QStringLiteral("hearthwire")},
    };
}

bool AppTools::copyAbout(const QString &key) const
{
    if (key != QLatin1String("website") && key != QLatin1String("bugReportUrl"))
        return false;
    QClipboard *clipboard = QGuiApplication::clipboard();
    if (!clipboard)
        return false;
    clipboard->setText(about().value(key).toString());
    return true;
}

AppTools *AppTools::create(QQmlEngine *, QJSEngine *)
{
    QQmlEngine::setObjectOwnership(s_tools, QQmlEngine::CppOwnership);
    return s_tools;
}

AppTools *AppTools::current()
{
    return s_tools;
}

void AppTools::setInstance(AppTools *tools)
{
    s_tools = tools;
}

bool AppTools::fixtures()
{
#ifdef HW_FIXTURES
    return true;
#else
    return false;
#endif
}

QString AppTools::shots() const
{
    return fixtures() ? shotsDir : QString();
}

bool AppTools::runChecks() const
{
    return fixtures() && checks;
}

bool AppTools::grab(QObject *window, const QString &name) const
{
    auto *quick = qobject_cast<QQuickWindow *>(window);
    if (!fixtures() || !quick || shotsDir.isEmpty() || name.contains(QLatin1Char('/')))
        return false;
    return quick->grabWindow().save(QDir(shotsDir).filePath(name));
}

int AppTools::qmlWarnings() const
{
    return s_qmlWarnings;
}

int AppTools::commandsAnswered() const
{
    return ProcessRunner::answered();
}

QString AppTools::settingsFile() const
{
    return fixtures() ? file : QString();
}

int AppTools::fileMode() const
{
    struct stat info {};
    if (!fixtures() || ::lstat(QFile::encodeName(file).constData(), &info) != 0)
        return -1;
    return int(info.st_mode & 07777);
}

bool AppTools::setSettingsFolderMode(int mode) const
{
    if (!fixtures() || file.isEmpty() || mode < 0 || mode > 0777)
        return false;
    const QByteArray folder = QFile::encodeName(QFileInfo(file).absolutePath());
    return ::chmod(folder.constData(), mode_t(mode)) == 0;
}

bool AppTools::reopenSettings(const QStringList &keys) const
{
    ConfigStore *config = store();
    if (!fixtures() || !config || file.isEmpty())
        return false;
    for (const QString &key : keys) {
        if (!config->contains(key) || key.endsWith(QLatin1String("Default")))
            return false;
        config->insert(key, config->defaultValue(key));
    }
    config->open(file);
    // Refused while unreadable; re-emits every key, so the widget sees them.
    config->writeConfig();
    return true;
}

bool AppTools::setFixturePhase(const QString &phase) const
{
    return fixtures() && ProcessRunner::setFixturePhase(phase);
}

QVariant AppTools::storedValue(const QString &key) const
{
    if (!fixtures())
        return QVariant();
    QFile f(file);
    if (!f.open(QIODevice::ReadOnly))
        return QVariant();
    const QJsonObject root = QJsonDocument::fromJson(f.read(1024 * 1024)).object();
    return root.value(QLatin1String("settings")).toObject().value(key).toVariant();
}

QVariant AppTools::storedAppValue(const QString &key) const
{
    if (!fixtures())
        return QVariant();
    QFile f(file);
    if (!f.open(QIODevice::ReadOnly))
        return QVariant();
    const QJsonObject root = QJsonDocument::fromJson(f.read(1024 * 1024)).object();
    return root.value(QLatin1String("app")).toObject().value(key).toVariant();
}

void AppTools::finish(int code) const
{
    if (!fixtures())
        return;
    std::fprintf(stderr, "hearthwire-hyprland fixtures: warnings %d (QML %d), replies %d\n", s_warnings,
                 s_qmlWarnings, ProcessRunner::answered());
    QCoreApplication::exit(code);
}

int AppTools::guardRefusals() const
{
    return fixtures() ? UrlGuard::refusals() : -1;
}

void AppTools::simulateInstance(bool available)
{
#ifdef HW_FIXTURES
    if (m_instance)
        m_instance->simulateAvailable(available);
#else
    Q_UNUSED(available)
#endif
}

void AppTools::simulateShow(const QString &tab, const QString &token)
{
    if (fixtures() && m_instance)
        m_instance->Show(tab, token);
}

void AppTools::simulateToggle(const QString &token)
{
    if (fixtures() && m_instance)
        m_instance->Toggle(token);
}

int AppTools::presents() const
{
    return fixtures() ? m_presents : -1;
}

bool AppTools::tokenPending() const
{
    return fixtures() && m_instance && m_instance->hasToken();
}

void AppTools::holdQuit(bool hold)
{
    if (!fixtures())
        return;
    m_holdQuit = hold;
    // Held, the last window closing doesn't end the checks either.
    QGuiApplication::setQuitOnLastWindowClosed(!hold);
}

int AppTools::quitRequests() const
{
    return fixtures() ? m_quitRequests : -1;
}

QString AppTools::clipboardText() const
{
    QClipboard *clipboard = QGuiApplication::clipboard();
    return fixtures() && clipboard ? clipboard->text() : QString();
}

bool AppTools::sendKey(QObject *window, int key) const
{
    auto *quick = qobject_cast<QQuickWindow *>(window);
    if (!fixtures() || !quick)
        return false;
    QKeyEvent press(QEvent::KeyPress, key, Qt::NoModifier);
    QKeyEvent release(QEvent::KeyRelease, key, Qt::NoModifier);
    QCoreApplication::sendEvent(quick, &press);
    QCoreApplication::sendEvent(quick, &release);
    return true;
}

void AppTools::simulateTrayHost(bool present)
{
#ifdef HW_FIXTURES
    if (m_tray)
        m_tray->simulateHost(present);
#else
    Q_UNUSED(present)
#endif
}

QVariantMap AppTools::trayState() const
{
    if (!fixtures() || !m_tray)
        return QVariantMap();
    QStringList labels;
    const QList<QAction *> actions = m_tray->menu()->actions();
    for (const QAction *action : actions) {
        if (!action->isSeparator())
            labels.append(action->text());
    }
    return QVariantMap{
        {QStringLiteral("shown"), m_tray->shown()},
        {QStringLiteral("hostPresent"), m_tray->hostPresent()},
        {QStringLiteral("level"), m_tray->level()},
        {QStringLiteral("text"), m_tray->toolTip()},
        {QStringLiteral("menu"), labels},
    };
}

bool AppTools::simulateTrayAction(const QString &name)
{
    if (!fixtures() || !m_tray)
        return false;
    if (name == QLatin1String("activate")) {
        m_tray->activate(QSystemTrayIcon::Trigger);
        return true;
    }
    const QList<QAction *> actions = m_tray->menu()->actions();
    for (QAction *action : actions) {
        if (!action->isSeparator() && action->objectName() == name) {
            action->trigger();
            return true;
        }
    }
    return false;
}
