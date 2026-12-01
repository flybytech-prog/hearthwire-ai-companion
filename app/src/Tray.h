// Tray (task 016 C+D): the opt-in tray icon of hearthwire-hyprland, a
// QSystemTrayIcon (StatusNotifierItem + DBusMenu on the session bus) with a
// QMenu: Show/Hide, Refresh, Settings…, Quit.
//
// - When an icon exists (plan D2): effective() = app.tray && app.background
//   && this copy owns the single-instance name && hostPresent. Nothing is
//   made or exported on the bus before that is true; afterwards the icon is
//   only hidden (unregistered) and shown again.
// - hostPresent = org.kde.StatusNotifierWatcher has an owner AND its
//   IsStatusNotifierHostRegistered property is a boolean true. Followed
//   live (QDBusServiceWatcher, the watcher's StatusNotifierHostRegistered /
//   Unregistered signals); every call is asynchronous with a time limit
//   (CallTimeoutMs), and only the newest answer of the current owner counts.
//   A Get that times out or fails sets it false and is asked once more
//   after RetryDelayMs (one retry, no polling); after that only a new owner
//   or a host signal asks again. A new owner
//   (Omarchy's shell restarted) sets it false until that owner answers, so
//   a shown icon is hidden and shown again: it registers with the new
//   watcher exactly once. No bus connection: never present.
//   The QSystemTrayIcon is made only while hostPresent is true, so Qt's
//   choice between its D-Bus tray and none is made with the watcher up;
//   proved by VM row V8 (build-3-vm.md: started with no watcher, the icon
//   appears once the watcher does).
// - setUsage(level, text): level none|normal|warning|critical (anything
//   else is none) paints a corner dot in the warning or critical colour on
//   the hearthwire icon (pixmaps only; no file is written). The text is the
//   tooltip: QML builds it from catalog names, metric titles and
//   percentages (TrayLogic.js); here every <, > and & is dropped (Omarchy's
//   tray re-parses escaped text, as Notifier::plainBody notes), control
//   characters too, and it is cut to MaxLines lines of MaxLineLength
//   characters.
// - The activation token: Qt's tray takes one from the host
//   (ProvideXdgActivationToken) into XDG_ACTIVATION_TOKEN. Show uses it
//   once (AppWindow.qml -> App.present(), which removes it); after every
//   other action and every click it is removed here, so it never lingers
//   in the environment.
// - The icon behind the Tray is a seam (Icon): QSystemTrayIcon in the app
//   (systemIcon()), a fake in tst_tray. A null factory makes no icon at all
//   (no session bus).
#pragma once

#include <QColor>
#include <QDBusConnection>
#include <QIcon>
#include <QObject>
#include <QString>
#include <QSystemTrayIcon>
#include <QtQml/qqmlregistration.h>

#include <functional>
#include <memory>

class QAction;
class QDBusServiceWatcher;
class QMenu;

class Tray : public QObject
{
    Q_OBJECT
    QML_ANONYMOUS
    Q_PROPERTY(bool hostPresent READ hostPresent NOTIFY hostPresentChanged)
    Q_PROPERTY(bool shown READ shown NOTIFY shownChanged)

public:
    static constexpr const char *WatcherService = "org.kde.StatusNotifierWatcher";
    static constexpr const char *WatcherPath = "/StatusNotifierWatcher";
    static constexpr const char *WatcherInterface = "org.kde.StatusNotifierWatcher";
    static constexpr int CallTimeoutMs = 5000;
    static constexpr int RetryDelayMs = 3000;
    static constexpr int MaxLines = 8;
    static constexpr int MaxLineLength = 160;

    // The platform icon (the seam).
    class Icon
    {
    public:
        virtual ~Icon() = default;
        // Shown = registered with the watcher; hidden = unregistered.
        virtual void setVisible(bool visible) = 0;
        virtual void setIcon(const QIcon &icon) = 0;
        virtual void setToolTip(const QString &text) = 0;
    };
    // Makes the icon, with the Tray's menu; its clicks go to Tray::activate().
    using IconFactory = std::function<std::unique_ptr<Icon>(QMenu *menu, Tray *tray)>;
    // QSystemTrayIcon.
    static IconFactory systemIcon();

    // `bus`: the session bus (one that is not connected: no tray ever).
    Tray(const QDBusConnection &bus, IconFactory factory, QObject *parent = nullptr);
    ~Tray() override;

    bool hostPresent() const { return m_hostPresent; }
    // The Get time limit and the retry delay (CallTimeoutMs, RetryDelayMs;
    // tst_tray shortens them so a timeout row runs in a second).
    int callTimeout() const { return m_callTimeoutMs; }
    int retryDelay() const { return m_retryDelayMs; }
    void setTimings(int callTimeoutMs, int retryDelayMs);
    bool shown() const { return m_shown; }

    // settings.json app.tray and app.background (main.cpp follows the store).
    void setFlags(bool tray, bool background);
    // Whether this copy owns the single-instance name.
    void setClaimed(bool claimed);
    // The hearthwire icon the level dot is painted on.
    void setBaseIcon(const QIcon &icon);

    // The rule (plan D2).
    static bool effective(bool tray, bool background, bool claimed, bool hostPresent);
    // none|normal|warning|critical, anything else none.
    static QString normalizeLevel(const QString &level);
    // The tooltip as sent (see above).
    static QString sanitize(const QString &text);
    // The icon for a level: sizes 16, 22, 24, 32, 48. With a valid
    // `foreground` (the bar's text colour) every opaque pixel of the symbol
    // is drawn in it, alpha kept, so it reads on a dark or light bar (the
    // item has no IconName the shell could recolour); then a dot for warning
    // and critical in its own colour.
    static QIcon paintIcon(const QIcon &base, const QString &level, const QColor &warning, const QColor &critical,
                           const QColor &foreground = QColor());

    Q_INVOKABLE void setUsage(const QString &level, const QString &text);
    Q_INVOKABLE void setWindowShown(bool shown);
    // main.qml's warning and critical usage colours and the theme's text
    // colour for the symbol (invalid ones are ignored); a change repaints.
    Q_INVOKABLE void setColors(const QColor &warning, const QColor &critical, const QColor &foreground = QColor());

    QString level() const { return m_level; }
    QString toolTip() const { return m_toolTip; }
    QIcon icon() const;
    QMenu *menu() const { return m_menu.get(); }

#ifdef HW_FIXTURES
    // Fixture checks only (compiled out of a release build).
    void simulateHost(bool present) { setHostPresent(present); }
#endif

public Q_SLOTS:
    // The icon was clicked: Trigger (left click, Activate) is Show/Hide;
    // every other reason does nothing but drop the token.
    void activate(QSystemTrayIcon::ActivationReason reason);

Q_SIGNALS:
    void hostPresentChanged();
    void shownChanged();
    void showHideRequested();
    void refreshRequested();
    void settingsRequested();
    void quitRequested();

private Q_SLOTS:
    void hostSignal();

private:
    void ownerChanged(const QString &owner);
    void queryHost(bool retry = false);
    void setHostPresent(bool present);
    void update();
    void showHide();
    void refreshIcon();
    static void dropToken();

    QDBusConnection m_bus;
    IconFactory m_factory;
    QDBusServiceWatcher *m_watcher = nullptr;
    QString m_owner;
    quint64 m_ownerGeneration = 0;
    quint64 m_query = 0;
    int m_callTimeoutMs = CallTimeoutMs;
    int m_retryDelayMs = RetryDelayMs;
    // The one retry of this round of asking was used.
    bool m_retried = false;
    bool m_hostPresent = false;
    bool m_tray = false;
    bool m_background = false;
    bool m_claimed = false;
    bool m_shown = false;
    bool m_windowShown = false;
    QString m_level = QStringLiteral("none");
    QString m_toolTip;
    QIcon m_base;
    QColor m_warning = QColor(0xf6, 0x74, 0x00);
    QColor m_critical = QColor(0xda, 0x44, 0x53);
    // Invalid until the QML sets it: the base is drawn as it is.
    QColor m_foreground;
    // The menu outlives the icon (members go in reverse order).
    std::unique_ptr<QMenu> m_menu;
    QAction *m_showHide = nullptr;
    std::unique_ptr<Icon> m_icon;
};
