// IconSupport (task 016, item 9; plan-v1 M-9 "bundled permissive icons"):
// the app's own fallback icons for every freedesktop icon name its QML uses
// (app/icons/*.svg, plus Hearthwire's own from assets/), compiled into the
// Kirigami stand-in module under :/hearthwire/icons. Stock Omarchy's icon
// theme lacks most of these names, which left the window's buttons blank.
//
// - install() (main.cpp, once the icon theme is chosen) notes which bundled
//   names the current icon theme can't draw, then adds the bundle as Qt's
//   fallback search path, so QIcon::fromTheme() and Qt Quick Controls'
//   icon.name find the bundled SVG only when the theme has no such icon. A
//   theme icon always wins.
// - usesBundle(name) tells the Kirigami.Icon stand-in that the bundled one
//   is drawn, so it tints it with the theme's text colour (Qt Quick
//   Controls' buttons tint their icons themselves). It follows the colour
//   live (a binding), so a theme change recolours it.
// - The bundled SVGs are single-colour strokes; nothing is read from disk
//   outside Qt's resources and nothing is written.
// The Plasma widget never loads this (the stand-ins are the app's only).
#pragma once

#include <QObject>
#include <QSet>
#include <QString>
#include <QStringList>
#include <QtQml/qqmlregistration.h>

class QQmlEngine;
class QJSEngine;

class IconSupport : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

public:
    static constexpr const char *BundlePath = ":/hearthwire/icons";

    // The bundled names (file names without .svg), sorted.
    static QStringList bundledNames();
    // See above; safe to call again (a new theme: the names are checked again).
    static void install();
    // A bundled name that the icon theme lacks (so the bundle draws it).
    Q_INVOKABLE static bool usesBundle(const QString &name);

    static IconSupport *create(QQmlEngine *, QJSEngine *);

private:
    explicit IconSupport(QObject *parent = nullptr) : QObject(parent) {}
    static QSet<QString> s_fromBundle;
};
