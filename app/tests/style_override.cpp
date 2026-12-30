// Test-only (tst_controls, never installed): preloaded into
// hearthwire-hyprland, it does what a Qt platform theme plugin may do
// (Omarchy's qtengine, Plasma's): it sets another Qt Quick Controls style
// and fallback from inside the application object's constructor. When the
// process ends (by exit(), so the application object is still there) it
// writes to fd 2 the style and fallback then in effect, what the platform
// theme says about hover and what the app made of it (task 061: a theme that
// doesn't name it, as the offscreen platform's and qtengine, means "off"),
// and the user's own hover variable as the app leaves it:
//   HW-STYLE <name>
//   HW-FALLBACK <name|unknown>
//   HW-HOVER theme <0|1> app <0|1>
//   HW-HOVER-VARIABLE <value|unset>
#include <QGuiApplication>
#include <QQuickStyle>
#include <QStyleHints>

#include <cstdio>
#include <cstdlib>

#include <dlfcn.h>

namespace {

bool s_themeHover = false;

// Qt has no public call for it: QQuickStylePrivate::fallbackStyle(), looked
// up by name so that nothing here needs Qt's private headers.
QString fallbackStyle()
{
    using Read = QString (*)();
    const auto read = reinterpret_cast<Read>(dlsym(RTLD_DEFAULT, "_ZN18QQuickStylePrivate13fallbackStyleEv"));
    return read ? read() : QStringLiteral("unknown");
}

void reportStyle()
{
    std::fprintf(stderr, "HW-HOVER theme %d app %d\n", int(s_themeHover), int(QGuiApplication::styleHints()->useHoverEffects()));
    const char *variable = std::getenv("QT_QUICK_CONTROLS_HOVER_ENABLED");
    std::fprintf(stderr, "HW-HOVER-VARIABLE %s\n", variable ? variable : "unset");
    std::fprintf(stderr, "HW-FALLBACK %s\n", qPrintable(fallbackStyle()));
    std::fprintf(stderr, "HW-STYLE %s\n", qPrintable(QQuickStyle::name()));
}

void setAnotherStyle()
{
    QQuickStyle::setStyle(QStringLiteral("Fusion"));
    QQuickStyle::setFallbackStyle(QStringLiteral("Fusion"));
    s_themeHover = QGuiApplication::styleHints()->useHoverEffects();
    // Registered after the style's own statics, so it runs before they go.
    std::atexit(reportStyle);
}

}

Q_COREAPP_STARTUP_FUNCTION(setAnotherStyle)
