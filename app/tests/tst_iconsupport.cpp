// IconSupport (task 016 item 9): the bundled fallback icons. A private icon
// theme in a temp folder holds exactly one name (edit-copy, in red); the
// system's icon folders are out of the search. Then every bundled name draws
// (from the bundle), the theme's own icon wins over the bundle, and the
// Kirigami.Icon stand-in tints only the names the bundle draws.
#include <QDir>
#include <QFile>
#include <QIcon>
#include <QImage>
#include <QPixmap>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QTemporaryDir>
#include <QTest>
#include <QtQml/qqmlextensionplugin.h>

#include <memory>

#include "IconSupport.h"

Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_KirigamiPlugin)

namespace {
const QColor ThemeRed(0xff, 0x00, 0x00);

int opaquePixels(const QImage &image)
{
    int found = 0;
    for (int y = 0; y < image.height(); ++y) {
        for (int x = 0; x < image.width(); ++x) {
            if (image.pixelColor(x, y).alpha() > 0)
                ++found;
        }
    }
    return found;
}
} // namespace

class TestIconSupport : public QObject
{
    Q_OBJECT

private:
    QTemporaryDir m_themes;

private Q_SLOTS:
    void initTestCase()
    {
        QVERIFY(m_themes.isValid());
        QDir root(m_themes.path());
        QVERIFY(root.mkpath(QStringLiteral("hwtest/16x16/actions")));
        QFile index(root.filePath(QStringLiteral("hwtest/index.theme")));
        QVERIFY(index.open(QIODevice::WriteOnly));
        index.write("[Icon Theme]\nName=hwtest\nDirectories=16x16/actions\n\n"
                    "[16x16/actions]\nSize=16\nContext=Actions\nType=Fixed\n");
        index.close();
        QImage red(16, 16, QImage::Format_ARGB32);
        red.fill(ThemeRed);
        QVERIFY(red.save(root.filePath(QStringLiteral("hwtest/16x16/actions/edit-copy.png"))));
        // Only this theme: no system folder, no hicolor.
        QIcon::setThemeSearchPaths({m_themes.path()});
        QIcon::setFallbackSearchPaths({});
        QIcon::setThemeName(QStringLiteral("hwtest"));
        QIcon::setFallbackThemeName(QStringLiteral("hwtest"));
        IconSupport::install();
    }

    // The bundle holds the names the QML uses (check_icons.py keeps the
    // full list honest); a few literal ones here.
    void bundleHoldsTheNames()
    {
        const QStringList names = IconSupport::bundledNames();
        for (const char *name : {"configure", "window-minimize", "dialog-messages", "speedometer", "view-refresh",
                                 "edit-copy", "hearthwire", "hearthwire-settings-general", "hearthwire-settings-chat",
                                 "hearthwire-settings-ai"})
            QVERIFY2(names.contains(QLatin1String(name)), name);
        QVERIFY(names.size() >= 57);
    }

    // Every bundled name draws something when the theme lacks it.
    void everyBundledNameDraws()
    {
        for (const QString &name : IconSupport::bundledNames()) {
            const QPixmap pixmap = QIcon::fromTheme(name).pixmap(24, 24);
            QVERIFY2(!pixmap.isNull(), qPrintable(name));
            QVERIFY2(opaquePixels(pixmap.toImage()) > 0, qPrintable(name));
            if (name != QLatin1String("edit-copy"))
                QVERIFY2(IconSupport::usesBundle(name), qPrintable(name));
        }
    }

    // A theme icon wins: edit-copy is the theme's red square, not the bundle.
    void aThemeIconWins()
    {
        QVERIFY(!IconSupport::usesBundle(QStringLiteral("edit-copy")));
        const QImage image = QIcon::fromTheme(QStringLiteral("edit-copy")).pixmap(16, 16).toImage();
        QCOMPARE(image.pixelColor(8, 8).rgb(), ThemeRed.rgb());
        QVERIFY(!IconSupport::usesBundle(QStringLiteral("not-a-bundled-name")));
        QVERIFY(QIcon::fromTheme(QStringLiteral("not-a-bundled-name")).pixmap(16, 16).isNull());
    }

    // The Kirigami.Icon stand-in tints a bundled name with the theme's text
    // colour, and leaves a theme icon and a URL as they are.
    void kirigamiIconTintsBundledNames()
    {
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData(R"(import QtQuick
import Hearthwire.Compat.Kirigami as Kirigami
Item {
    property alias bundled: bundled
    property alias themed: themed
    property alias url: url
    Kirigami.Icon { id: bundled; source: "configure" }
    Kirigami.Icon { id: themed; source: "edit-copy" }
    Kirigami.Icon { id: url; source: "qrc:/hearthwire/icons/configure.svg" }
})",
                          QUrl("qrc:/icon-test.qml"));
        std::unique_ptr<QObject> root(component.create());
        QVERIFY2(root, qPrintable(component.errorString()));
        auto *bundled = root->property("bundled").value<QObject *>();
        auto *themed = root->property("themed").value<QObject *>();
        auto *url = root->property("url").value<QObject *>();
        QCOMPARE(bundled->property("bundled").toBool(), true);
        QCOMPARE(bundled->property("tinted").toBool(), true);
        QCOMPARE(themed->property("bundled").toBool(), false);
        QCOMPARE(themed->property("tinted").toBool(), false);
        QCOMPARE(url->property("bundled").toBool(), false);
    }

    // Qt Quick Controls' icon.name (the window's tab and tool buttons) finds
    // the bundled icon too: drawn pixels with it, none without a match.
    void quickControlsFindTheBundle()
    {
        const auto drawn = [](const QString &name) -> int {
            QQmlEngine engine;
            QQmlComponent component(&engine);
            component.setData(QStringLiteral(R"(import QtQuick
import QtQuick.Controls.Basic
Window {
    width: 48; height: 48; visible: true; color: "white"
    ToolButton {
        anchors.fill: parent
        display: AbstractButton.IconOnly
        icon.name: "%1"
        icon.color: "black"
        icon.width: 24; icon.height: 24
        background: null
    }
})").arg(name).toUtf8(),
                              QUrl("qrc:/button-test.qml"));
            std::unique_ptr<QObject> root(component.create());
            auto *window = qobject_cast<QQuickWindow *>(root.get());
            if (!window)
                return -1;
            if (!QTest::qWaitForWindowExposed(window))
                return -2;
            const QImage image = window->grabWindow();
            int dark = 0;
            for (int y = 0; y < image.height(); ++y) {
                for (int x = 0; x < image.width(); ++x) {
                    if (qGray(image.pixel(x, y)) < 128)
                        ++dark;
                }
            }
            return dark;
        };
        QVERIFY(drawn(QStringLiteral("configure")) > 10);
        QVERIFY(drawn(QStringLiteral("window-minimize")) > 5);
        QCOMPARE(drawn(QStringLiteral("not-a-bundled-name")), 0);
    }
};

QTEST_MAIN(TestIconSupport)
#include "tst_iconsupport.moc"
