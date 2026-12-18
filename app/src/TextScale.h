// TextScale (task 026, GH #22): the desktop's text scaling factor
// (org.gnome.desktop.interface text-scaling-factor), followed live.
//
// - start() reads it once, before QML loads, from the XDG Settings portal
//   (org.freedesktop.portal.Settings ReadOne, or Read on a version 1
//   portal) on the given bus, waiting at most ReadTimeoutMs. Then it
//   follows the portal's SettingChanged signal for that one key, only from
//   the portal's name owner, so the app changes live, without a restart.
//   No portal, no such key, an error or no answer in time: the gsettings
//   fallback below (a portal that starts later is still followed).
// - The gsettings fallback (task 026 decision-1 Q1, which amends task 012
//   decision-1 Q2): only when the portal gave no answer at start(), one
//   read of `/usr/bin/gsettings get org.gnome.desktop.interface
//   text-scaling-factor`. It never blocks: start() only starts it, and its
//   answer sets the factor when it comes (the fonts follow live). The
//   program is the fixed absolute path, the argv fixed, no shell, stdin
//   /dev/null, stderr dropped, no inherited descriptors, a minimal
//   environment (fallbackEnvironment()), at most MaxText bytes of output
//   (more: killed) and killed after FallbackTimeoutMs; it dies with the
//   app. Only exit 0 with a parseText() number counts; anything else is
//   1.0. It is read once: live changes come only from the portal, and once
//   the portal has spoken the fallback is stopped and its answer dropped.
//   This is the one program TextScale starts; check_no_opener.py allows
//   exactly this one start, only in TextScale.cpp.
// - The portal is a read of one setting, never a call that opens anything
//   (check_no_opener.py allows the portal's names only in this file and
//   TextScale.cpp, only the Settings interface).
// - Only a finite number in [MinFactor, MaxFactor] counts; anything else
//   (a missing key, text, NaN, out of range) is 1.0.
// - The factor scales the application font (QGuiApplication::setFont, the
//   font captured when the TextScale was made times the factor): Kirigami's
//   defaultFont, smallFont and fixedWidthFont (KirigamiCompat) and the
//   tray's menu follow it. The Qt Quick Controls style has its own size,
//   which the app's windows scale with scaledFont() (AppWindow.qml,
//   SettingsWindow.qml). Factor 1.0 leaves every font exactly as it is.
#pragma once

#include <QByteArrayView>
#include <QDBusConnection>
#include <QDBusVariant>
#include <QFont>
#include <QObject>
#include <QPointer>
#include <QProcessEnvironment>
#include <QString>
#include <QVariant>
#include <QtQml/qqmlregistration.h>

#include <optional>

class QJSEngine;
class QQmlEngine;

class TextScale : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
    Q_PROPERTY(double factor READ factor NOTIFY factorChanged)

public:
    static constexpr double MinFactor = 0.5;
    static constexpr double MaxFactor = 3.0;
    static constexpr int ReadTimeoutMs = 1500;
    static constexpr qsizetype MaxText = 64;
    static constexpr char PortalService[] = "org.freedesktop.portal.Desktop";
    static constexpr char PortalPath[] = "/org/freedesktop/portal/desktop";
    static constexpr char PortalInterface[] = "org.freedesktop.portal.Settings";
    static constexpr char Namespace[] = "org.gnome.desktop.interface";
    static constexpr char Key[] = "text-scaling-factor";
    // The fallback's one program (task 026 decision-1 Q1) and its time limit.
    static constexpr char GsettingsProgram[] = "/usr/bin/gsettings";
    static constexpr int FallbackTimeoutMs = 1500;

    // Where the factor came from: the portal (at start() or live), or the
    // gsettings fallback.
    enum class Source { None, Portal, Gsettings };

    // No default constructor on purpose: QML would make its own singleton
    // with it instead of calling create() (the app's one instance).
    explicit TextScale(QObject *parent);
    ~TextScale() override;

    // The app's one TextScale (made on first use).
    static TextScale *instance();
    static TextScale *create(QQmlEngine *, QJSEngine *);

    // A factor as text ("1.5", as gsettings prints it; the fixture build's
    // --text-scale): digits with an optional '.' and digits, blanks around;
    // anything else (a comma, a sign, an exponent, nan, more than MaxText
    // bytes) is nullopt. Locale independent.
    static std::optional<double> parseText(QByteArrayView text);
    // A portal value: only a double.
    static std::optional<double> fromVariant(const QVariant &value);
    // The factor in effect for a read value: itself if finite and in
    // [MinFactor, MaxFactor], else 1.0.
    static double accepted(std::optional<double> value);
    // base with its size times factor (point size if it has one, else
    // pixel size, rounded, at least 1); factor 1.0 returns base unchanged.
    static QFont scaled(const QFont &base, double factor);
    Q_INVOKABLE QFont scaledFont(const QFont &base, double factor) const { return scaled(base, factor); }

    double factor() const { return m_factor; }
    Source source() const { return m_source; }

    // The fallback's environment, from the app's: only HOME,
    // XDG_CONFIG_HOME, XDG_DATA_HOME, XDG_DATA_DIRS and XDG_RUNTIME_DIR
    // (where gsettings finds the user's settings and the schemas), plus
    // LC_ALL=C. Nothing that loads code (GIO_EXTRA_MODULES, LD_*, ...), no
    // GSETTINGS_BACKEND, no display, no PATH.
    static QProcessEnvironment fallbackEnvironment(const QProcessEnvironment &app);
#ifdef HW_TEST_SEAMS
    // Test seam, only in test builds (audit-1 M1): the fallback's program
    // for every TextScale from now on. Must be an absolute path to an
    // executable file, else nothing is started.
    static void setFallbackProgram(const QString &absolutePath);
    static QString fallbackProgram();
#endif

    // Reads the factor from the portal on bus and follows the portal on bus
    // from then on; without a portal answer it starts the gsettings fallback.
    // Once per TextScale.
    void start(const QDBusConnection &bus);
    // Whether the gsettings fallback still runs.
    bool fallbackRunning() const { return !m_fallback.isNull(); }
    // Sets the factor (accepted()) and the application font with it.
    void setFactor(double factor);

Q_SIGNALS:
    void factorChanged();

private Q_SLOTS:
    void portalChanged(const QString &nameSpace, const QString &key, const QDBusVariant &value);

private:
    // nullopt: no answer; else the portal's answer (itself maybe nullopt).
    std::optional<std::optional<double>> readPortal(const QDBusConnection &bus) const;
    void startFallback();
    void fallbackFinished(bool cleanExit);
    void stopFallback();

    QFont m_base;
    double m_factor = 1.0;
    Source m_source = Source::None;
    bool m_started = false;
    bool m_portalHeard = false;
    QPointer<QObject> m_fallback;   // the running gsettings read, if any
    QByteArray m_fallbackOut;
    std::optional<QDBusConnection> m_bus;
};
