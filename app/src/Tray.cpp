#include "Tray.h"

#include <QAction>
#include <QDBusMessage>
#include <QDBusPendingCall>
#include <QDBusPendingCallWatcher>
#include <QDBusServiceWatcher>
#include <QDBusVariant>
#include <QImage>
#include <QMenu>
#include <QPainter>
#include <QPixmap>
#include <QStringList>
#include <QTimer>

namespace {
// QSystemTrayIcon behind the seam. Made only while hostPresent (Tray.h).
class SystemTrayIcon final : public Tray::Icon
{
public:
    SystemTrayIcon(QMenu *menu, Tray *tray)
    {
        m_icon.setContextMenu(menu);
        QObject::connect(&m_icon, &QSystemTrayIcon::activated, tray, &Tray::activate);
    }
    void setVisible(bool visible) override { m_icon.setVisible(visible); }
    void setIcon(const QIcon &icon) override { m_icon.setIcon(icon); }
    void setToolTip(const QString &text) override { m_icon.setToolTip(text); }

private:
    QSystemTrayIcon m_icon;
};

QString showHideText(bool windowShown)
{
    return windowShown ? QStringLiteral("Hide Hearthwire") : QStringLiteral("Show Hearthwire");
}
} // namespace

Tray::IconFactory Tray::systemIcon()
{
    return [](QMenu *menu, Tray *tray) -> std::unique_ptr<Icon> { return std::make_unique<SystemTrayIcon>(menu, tray); };
}

Tray::Tray(const QDBusConnection &bus, IconFactory factory, QObject *parent)
    : QObject(parent)
    , m_bus(bus)
    , m_factory(std::move(factory))
    , m_menu(std::make_unique<QMenu>())
{
    m_showHide = m_menu->addAction(showHideText(false));
    m_showHide->setObjectName(QStringLiteral("trayShowHide"));
    connect(m_showHide, &QAction::triggered, this, &Tray::showHide);
    QAction *refresh = m_menu->addAction(QStringLiteral("Refresh"));
    refresh->setObjectName(QStringLiteral("trayRefresh"));
    connect(refresh, &QAction::triggered, this, [this] {
        dropToken();
        Q_EMIT refreshRequested();
    });
    QAction *settings = m_menu->addAction(QStringLiteral("Settings…"));
    settings->setObjectName(QStringLiteral("traySettings"));
    connect(settings, &QAction::triggered, this, [this] {
        dropToken();
        Q_EMIT settingsRequested();
    });
    m_menu->addSeparator();
    QAction *quit = m_menu->addAction(QStringLiteral("Quit Hearthwire"));
    quit->setObjectName(QStringLiteral("trayQuit"));
    connect(quit, &QAction::triggered, this, [this] {
        dropToken();
        Q_EMIT quitRequested();
    });

    if (!m_bus.isConnected())
        return;
    // Owner changes from now on, then the owner now (only if no change came
    // first: m_ownerGeneration).
    m_watcher = new QDBusServiceWatcher(QLatin1String(WatcherService), m_bus, QDBusServiceWatcher::WatchForOwnerChange, this);
    connect(m_watcher, &QDBusServiceWatcher::serviceOwnerChanged, this,
            [this](const QString &, const QString &, const QString &owner) { ownerChanged(owner); });
    // A host can register (or go) while the watcher stays.
    m_bus.connect(QLatin1String(WatcherService), QLatin1String(WatcherPath), QLatin1String(WatcherInterface),
                  QStringLiteral("StatusNotifierHostRegistered"), this, SLOT(hostSignal()));
    m_bus.connect(QLatin1String(WatcherService), QLatin1String(WatcherPath), QLatin1String(WatcherInterface),
                  QStringLiteral("StatusNotifierHostUnregistered"), this, SLOT(hostSignal()));
    QDBusMessage ask = QDBusMessage::createMethodCall(QStringLiteral("org.freedesktop.DBus"), QStringLiteral("/org/freedesktop/DBus"),
                                                      QStringLiteral("org.freedesktop.DBus"), QStringLiteral("GetNameOwner"));
    ask << QString::fromLatin1(WatcherService);
    const quint64 generation = m_ownerGeneration;
    auto *watch = new QDBusPendingCallWatcher(m_bus.asyncCall(ask, CallTimeoutMs), this);
    connect(watch, &QDBusPendingCallWatcher::finished, this, [this, watch, generation] {
        watch->deleteLater();
        if (generation != m_ownerGeneration)
            return;
        const QDBusMessage reply = watch->reply();
        // NameHasNoOwner (an error) is "no watcher".
        if (reply.type() == QDBusMessage::ReplyMessage && reply.arguments().size() == 1
            && reply.arguments().at(0).metaType().id() == QMetaType::QString)
            ownerChanged(reply.arguments().at(0).toString());
    });
}

Tray::~Tray() = default;

bool Tray::effective(bool tray, bool background, bool claimed, bool hostPresent)
{
    return tray && background && claimed && hostPresent;
}

QString Tray::normalizeLevel(const QString &level)
{
    if (level == QLatin1String("normal") || level == QLatin1String("warning") || level == QLatin1String("critical"))
        return level;
    return QStringLiteral("none");
}

QString Tray::sanitize(const QString &text)
{
    QStringList lines;
    const QStringList input = text.split(QLatin1Char('\n'));
    for (const QString &line : input) {
        if (lines.size() == MaxLines)
            break;
        QList<char32_t> kept;
        for (const char32_t c : line.toUcs4()) {
            if (c == U'<' || c == U'>' || c == U'&')
                continue;
            // Control characters (\r, \t, ...) and unpaired surrogates.
            if (!QChar::isPrint(c))
                continue;
            if (kept.size() == MaxLineLength)
                break;
            kept.append(c);
        }
        lines.append(QString::fromUcs4(kept.constData(), kept.size()));
    }
    return lines.join(QLatin1Char('\n'));
}

QIcon Tray::paintIcon(const QIcon &base, const QString &level, const QColor &warning, const QColor &critical,
                      const QColor &foreground)
{
    const QString shownLevel = normalizeLevel(level);
    const bool dot = shownLevel == QLatin1String("warning") || shownLevel == QLatin1String("critical");
    const QColor color = shownLevel == QLatin1String("critical") ? critical : warning;
    QIcon icon;
    for (const int size : {16, 22, 24, 32, 48}) {
        QImage image(size, size, QImage::Format_ARGB32_Premultiplied);
        image.fill(Qt::transparent);
        QPainter painter(&image);
        painter.setRenderHint(QPainter::Antialiasing);
        const QPixmap pixmap = base.isNull() ? QPixmap() : base.pixmap(QSize(size, size), 1.0);
        if (!pixmap.isNull()) {
            painter.drawPixmap(QRect(0, 0, size, size), pixmap);
        } else {
            // No hearthwire icon: a plain shape, never an empty icon.
            painter.setPen(Qt::NoPen);
            painter.setBrush(QColor(0x7f, 0x8c, 0x8d));
            painter.drawRoundedRect(QRectF(size * 0.1, size * 0.1, size * 0.8, size * 0.8), size * 0.2, size * 0.2);
        }
        if (foreground.isValid()) {
            // A single-colour symbol: the colour of every drawn pixel, its
            // alpha kept (SourceIn).
            painter.setCompositionMode(QPainter::CompositionMode_SourceIn);
            painter.fillRect(QRect(0, 0, size, size), QColor(foreground.red(), foreground.green(), foreground.blue()));
            painter.setCompositionMode(QPainter::CompositionMode_SourceOver);
        }
        if (dot) {
            // The bottom-right corner, half the icon wide, with a dark rim
            // so it reads on light and dark bars.
            const qreal diameter = size * 0.5;
            const qreal rim = qMax<qreal>(1.0, size / 16.0);
            const QRectF area(size - diameter, size - diameter, diameter, diameter);
            painter.setPen(QPen(QColor(0, 0, 0, 170), rim));
            painter.setBrush(color);
            painter.drawEllipse(area.adjusted(rim / 2, rim / 2, -rim / 2, -rim / 2));
        }
        painter.end();
        icon.addPixmap(QPixmap::fromImage(image));
    }
    return icon;
}

QIcon Tray::icon() const
{
    return paintIcon(m_base, m_level, m_warning, m_critical, m_foreground);
}

void Tray::setFlags(bool tray, bool background)
{
    m_tray = tray;
    m_background = background;
    update();
}

void Tray::setClaimed(bool claimed)
{
    m_claimed = claimed;
    update();
}

void Tray::setBaseIcon(const QIcon &icon)
{
    m_base = icon;
    refreshIcon();
}

void Tray::setUsage(const QString &level, const QString &text)
{
    const QString shownLevel = normalizeLevel(level);
    const QString tip = sanitize(text);
    const bool levelChanged = shownLevel != m_level;
    const bool tipChanged = tip != m_toolTip;
    m_level = shownLevel;
    m_toolTip = tip;
    if (levelChanged)
        refreshIcon();
    if (tipChanged && m_icon)
        m_icon->setToolTip(m_toolTip);
}

void Tray::setWindowShown(bool shown)
{
    m_windowShown = shown;
    m_showHide->setText(showHideText(shown));
}

void Tray::setColors(const QColor &warning, const QColor &critical, const QColor &foreground)
{
    bool changed = false;
    if (foreground.isValid() && foreground != m_foreground) {
        m_foreground = foreground;
        changed = true;
    }
    if (warning.isValid() && warning != m_warning) {
        m_warning = warning;
        changed = true;
    }
    if (critical.isValid() && critical != m_critical) {
        m_critical = critical;
        changed = true;
    }
    if (changed)
        refreshIcon();
}

void Tray::refreshIcon()
{
    if (m_icon)
        m_icon->setIcon(icon());
}

void Tray::activate(QSystemTrayIcon::ActivationReason reason)
{
    if (reason == QSystemTrayIcon::Trigger) {
        showHide();
        return;
    }
    dropToken();
}

void Tray::showHide()
{
    // Show presents the window synchronously (App.present() uses the token
    // once and removes it); Hide doesn't use it: removed afterwards either way.
    Q_EMIT showHideRequested();
    dropToken();
}

void Tray::dropToken()
{
    qunsetenv("XDG_ACTIVATION_TOKEN");
}

void Tray::hostSignal()
{
    if (!m_owner.isEmpty())
        queryHost();
}

void Tray::ownerChanged(const QString &owner)
{
    ++m_ownerGeneration;
    m_owner = owner;
    // Until this owner says a host is registered (a shown icon is hidden,
    // then registers with the new watcher once).
    setHostPresent(false);
    if (!m_owner.isEmpty())
        queryHost();
}

void Tray::setTimings(int callTimeoutMs, int retryDelayMs)
{
    m_callTimeoutMs = qMax(1, callTimeoutMs);
    m_retryDelayMs = qMax(0, retryDelayMs);
}

void Tray::queryHost(bool retry)
{
    if (!retry)
        m_retried = false;
    const quint64 query = ++m_query;
    const QString owner = m_owner;
    QDBusMessage get = QDBusMessage::createMethodCall(owner, QLatin1String(WatcherPath), QStringLiteral("org.freedesktop.DBus.Properties"),
                                                      QStringLiteral("Get"));
    get << QString::fromLatin1(WatcherInterface) << QStringLiteral("IsStatusNotifierHostRegistered");
    auto *watch = new QDBusPendingCallWatcher(m_bus.asyncCall(get, m_callTimeoutMs), this);
    connect(watch, &QDBusPendingCallWatcher::finished, this, [this, watch, query, owner] {
        watch->deleteLater();
        // Newest wins: an older call's answer, or one from an owner that
        // has gone, is ignored.
        if (query != m_query || owner != m_owner)
            return;
        const QDBusMessage reply = watch->reply();
        if (reply.type() != QDBusMessage::ReplyMessage) {
            // Timed out or failed (a watcher busy at login): false now, and
            // asked once more later if nothing newer was asked meanwhile.
            setHostPresent(false);
            if (!m_retried) {
                m_retried = true;
                QTimer::singleShot(m_retryDelayMs, this, [this, query, owner] {
                    if (query == m_query && owner == m_owner)
                        queryHost(true);
                });
            }
            return;
        }
        bool present = false;
        // Untrusted: exactly one variant holding a boolean.
        if (reply.type() == QDBusMessage::ReplyMessage && reply.arguments().size() == 1
            && reply.arguments().at(0).metaType() == QMetaType::fromType<QDBusVariant>()) {
            const QVariant value = qvariant_cast<QDBusVariant>(reply.arguments().at(0)).variant();
            present = value.metaType().id() == QMetaType::Bool && value.toBool();
        }
        setHostPresent(present);
    });
}

void Tray::setHostPresent(bool present)
{
    if (present == m_hostPresent)
        return;
    m_hostPresent = present;
    update();
    Q_EMIT hostPresentChanged();
}

void Tray::update()
{
    const bool want = effective(m_tray, m_background, m_claimed, m_hostPresent);
    if (want == m_shown)
        return;
    if (want) {
        if (!m_icon && m_factory)
            m_icon = m_factory(m_menu.get(), this);
        if (m_icon) {
            m_icon->setIcon(icon());
            m_icon->setToolTip(m_toolTip);
            m_icon->setVisible(true);
        }
    } else if (m_icon) {
        m_icon->setVisible(false);
    }
    m_shown = want;
    Q_EMIT shownChanged();
}
