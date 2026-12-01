#include "IconSupport.h"

#include <QCoreApplication>
#include <QDir>
#include <QIcon>
#include <QPixmap>
#include <QQmlEngine>

QSet<QString> IconSupport::s_fromBundle;

QStringList IconSupport::bundledNames()
{
    QStringList names;
    const QStringList files =
        QDir(QString::fromLatin1(BundlePath)).entryList({QStringLiteral("*.svg")}, QDir::Files, QDir::Name);
    for (const QString &file : files)
        names.append(file.chopped(4));
    return names;
}

void IconSupport::install()
{
    const QString bundle = QString::fromLatin1(BundlePath);
    // The theme alone first (the bundle out of the search), then the bundle
    // as the last fallback.
    QStringList paths = QIcon::fallbackSearchPaths();
    paths.removeAll(bundle);
    QIcon::setFallbackSearchPaths(paths);
    QSet<QString> fromBundle;
    for (const QString &name : bundledNames()) {
        if (QIcon::fromTheme(name).pixmap(16, 16).isNull())
            fromBundle.insert(name);
    }
    s_fromBundle = fromBundle;
    paths.append(bundle);
    QIcon::setFallbackSearchPaths(paths);
}

bool IconSupport::usesBundle(const QString &name)
{
    return s_fromBundle.contains(name);
}

IconSupport *IconSupport::create(QQmlEngine *, QJSEngine *)
{
    static IconSupport *instance = nullptr;
    if (!instance)
        instance = new IconSupport(QCoreApplication::instance());
    QQmlEngine::setObjectOwnership(instance, QQmlEngine::CppOwnership);
    return instance;
}
