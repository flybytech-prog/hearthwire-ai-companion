// TextScale (task 026, GH #22) without any bus: the parser and range, the
// fonts at 1.0 (unchanged) and 1.5, the application font, and the Kirigami
// stand-in's Theme fonts, gridUnit and the QML singleton (the app's one
// instance) live. The portal rows are in tst_textscaleportal.cpp (private
// bus), start() without a bus in tst_textscale_gsettings.cpp.
#include <QFontDatabase>
#include <QFontMetricsF>
#include <QGuiApplication>
#include <QLocale>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QSignalSpy>
#include <QTest>
#include <QtQml/qqmlextensionplugin.h>

#include <cmath>
#include <limits>
#include <memory>

#include "TextScale.h"

Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_KirigamiPlugin)

namespace {
QFont fontWithPoints(double points)
{
    QFont font(QStringLiteral("Sans Serif"));
    font.setPointSizeF(points);
    return font;
}
}

class TestTextScale : public QObject
{
    Q_OBJECT

private:
    QFont m_appFont;

private Q_SLOTS:
    void initTestCase()
    {
        // Nothing here calls start(): without a portal answer it would start
        // the gsettings fallback, and this test uses the app's own library
        // (no seam to change the program). start() rows are in
        // tst_textscaleportal and tst_textscale_gsettings.
        m_appFont = QGuiApplication::font();
        QVERIFY(m_appFont.pointSizeF() > 0);
    }

    void init()
    {
        QGuiApplication::setFont(m_appFont);
    }

    // --- The parser (the number format gsettings prints; --text-scale) and the range.
    void parseText_data()
    {
        QTest::addColumn<QByteArray>("text");
        QTest::addColumn<double>("expected");   // NaN: nullopt
        const double none = std::numeric_limits<double>::quiet_NaN();
        QTest::newRow("1.5 newline") << QByteArray("1.5\n") << 1.5;
        QTest::newRow("1.0") << QByteArray("1.0") << 1.0;
        QTest::newRow("integer") << QByteArray("2") << 2.0;
        QTest::newRow("blanks") << QByteArray("  1.25 \n") << 1.25;
        QTest::newRow("many digits") << QByteArray("1.2500000000000002") << 1.2500000000000002;
        QTest::newRow("empty (missing)") << QByteArray("") << none;
        QTest::newRow("blank only") << QByteArray(" \n") << none;
        QTest::newRow("decimal comma") << QByteArray("1,5") << none;
        QTest::newRow("word") << QByteArray("abc") << none;
        QTest::newRow("typed text") << QByteArray("@d 1.5") << none;
        QTest::newRow("negative") << QByteArray("-1.5") << none;
        QTest::newRow("plus") << QByteArray("+1.5") << none;
        QTest::newRow("exponent") << QByteArray("1e1") << none;
        QTest::newRow("nan") << QByteArray("nan") << none;
        QTest::newRow("inf") << QByteArray("inf") << none;
        QTest::newRow("leading dot") << QByteArray(".5") << none;
        QTest::newRow("trailing dot") << QByteArray("1.") << none;
        QTest::newRow("two numbers") << QByteArray("1.5\n2.0") << none;
        QTest::newRow("nul") << QByteArray("1.5\0", 4) << none;
        QTest::newRow("too long") << (QByteArray(TextScale::MaxText, ' ') + "1.5") << none;
    }
    void parseText()
    {
        QFETCH(QByteArray, text);
        QFETCH(double, expected);
        const std::optional<double> value = TextScale::parseText(text);
        if (std::isnan(expected)) {
            QVERIFY2(!value, qPrintable(QStringLiteral("parsed as %1").arg(value.value_or(0))));
        } else {
            QVERIFY(value);
            QCOMPARE(*value, expected);
        }
    }

    // A decimal-comma locale changes nothing: "1.5" is 1.5, "1,5" is refused.
    void parseTextIgnoresLocale()
    {
        const QLocale before;
        QLocale::setDefault(QLocale(QLocale::German, QLocale::Germany));
        const std::optional<double> dot = TextScale::parseText("1.5");
        const std::optional<double> comma = TextScale::parseText("1,5");
        QLocale::setDefault(before);
        QVERIFY(dot);
        QCOMPARE(*dot, 1.5);
        QVERIFY(!comma);
    }

    void accepted_data()
    {
        QTest::addColumn<double>("value");
        QTest::addColumn<double>("expected");
        QTest::newRow("1.5") << 1.5 << 1.5;
        QTest::newRow("low end") << 0.5 << 0.5;
        QTest::newRow("high end") << 3.0 << 3.0;
        QTest::newRow("below") << 0.49 << 1.0;
        QTest::newRow("above") << 3.01 << 1.0;
        QTest::newRow("zero") << 0.0 << 1.0;
        QTest::newRow("negative") << -1.5 << 1.0;
        QTest::newRow("nan") << std::numeric_limits<double>::quiet_NaN() << 1.0;
        QTest::newRow("inf") << std::numeric_limits<double>::infinity() << 1.0;
    }
    void accepted()
    {
        QFETCH(double, value);
        QFETCH(double, expected);
        QCOMPARE(TextScale::accepted(value), expected);
    }
    void acceptedMissing() { QCOMPARE(TextScale::accepted(std::nullopt), 1.0); }

    void fromVariant()
    {
        QCOMPARE(TextScale::fromVariant(QVariant(1.5)).value_or(0), 1.5);
        QVERIFY(!TextScale::fromVariant(QVariant(QStringLiteral("1.5"))));
        QVERIFY(!TextScale::fromVariant(QVariant(2)));
        QVERIFY(!TextScale::fromVariant(QVariant()));
    }

    // --- Scaling: 1.0 is the same font, 1.5 is half again as large.
    void scaledOneIsIdentical()
    {
        const QFont points = fontWithPoints(9);
        const QFont same = TextScale::scaled(points, 1.0);
        QCOMPARE(same, points);
        QCOMPARE(same.resolveMask(), points.resolveMask());
        QFont pixels;
        pixels.setPixelSize(13);
        QCOMPARE(TextScale::scaled(pixels, 1.0), pixels);
        QCOMPARE(TextScale::scaled(pixels, 1.0).resolveMask(), pixels.resolveMask());
    }
    void scaledOneAndHalf()
    {
        QCOMPARE(TextScale::scaled(fontWithPoints(9), 1.5).pointSizeF(), 13.5);
        QCOMPARE(TextScale::scaled(fontWithPoints(10), 0.5).pointSizeF(), 5.0);
        QFont pixels;
        pixels.setPixelSize(13);
        QCOMPARE(TextScale::scaled(pixels, 1.5).pixelSize(), 20);
        QCOMPARE(TextScale::scaled(pixels, 2.0).pixelSize(), 26);
        QFont tiny;
        tiny.setPixelSize(1);
        QCOMPARE(TextScale::scaled(tiny, 0.5).pixelSize(), 1);
    }

    // --- The application font.
    void setFactorScalesAppFont()
    {
        TextScale scale(nullptr);
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        scale.setFactor(1.5);
        QCOMPARE(scale.factor(), 1.5);
        QCOMPARE(changed.count(), 1);
        QCOMPARE(QGuiApplication::font().pointSizeF(), m_appFont.pointSizeF() * 1.5);
        QCOMPARE(QGuiApplication::font().family(), m_appFont.family());
        scale.setFactor(1.0);
        QCOMPARE(QGuiApplication::font(), m_appFont);
        QCOMPARE(changed.count(), 2);
        scale.setFactor(42.0);   // refused: 1.0, no change
        QCOMPARE(scale.factor(), 1.0);
        QCOMPARE(changed.count(), 2);
    }
    void factorOneLeavesAppFont()
    {
        TextScale scale(nullptr);
        QSignalSpy changed(&scale, &TextScale::factorChanged);
        scale.setFactor(1.0);
        QCOMPARE(changed.count(), 0);
        QCOMPARE(QGuiApplication::font(), m_appFont);
        QCOMPARE(QGuiApplication::font().resolveMask(), m_appFont.resolveMask());
    }


    // --- Kirigami's fonts (the stand-in's Theme), gridUnit and the QML
    // singleton follow the app's one TextScale, live.
    void themeFontsFollow()
    {
        TextScale *scale = TextScale::instance();
        scale->setFactor(1.0);
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData("import QtQuick\nimport Hearthwire.Compat.Kirigami as Kirigami\nItem {\n"
                          "property font normal: Kirigami.Theme.defaultFont\n"
                          "property font small: Kirigami.Theme.smallFont\n"
                          "property font fixed: Kirigami.Theme.fixedWidthFont\n"
                          "property int grid: Kirigami.Units.gridUnit\n"
                          "property real factor: Kirigami.TextScale.factor\n"
                          "property QtObject single: Kirigami.TextScale\n}\n",
                          QUrl(QStringLiteral("qrc:/tst_textscale.qml")));
        std::unique_ptr<QObject> item(component.create());
        QVERIFY2(item, qPrintable(component.errorString()));
        QCOMPARE(item->property("single").value<QObject *>(), scale);
        const QFont fixedBase = QFontDatabase::systemFont(QFontDatabase::FixedFont);
        // 1.0: exactly today's fonts.
        QCOMPARE(item->property("normal").value<QFont>(), m_appFont);
        QCOMPARE(item->property("small").value<QFont>().pointSizeF(), m_appFont.pointSizeF() * 0.8);
        QCOMPARE(item->property("fixed").value<QFont>(), fixedBase);
        const int grid = item->property("grid").toInt();
        QCOMPARE(grid, int(std::ceil(QFontMetricsF(m_appFont).height())));
        // 1.5, live.
        scale->setFactor(1.5);
        QCOMPARE(item->property("factor").toDouble(), 1.5);
        QCOMPARE(item->property("normal").value<QFont>().pointSizeF(), m_appFont.pointSizeF() * 1.5);
        QCOMPARE(item->property("small").value<QFont>().pointSizeF(), m_appFont.pointSizeF() * 1.5 * 0.8);
        QCOMPARE(item->property("fixed").value<QFont>(), TextScale::scaled(fixedBase, 1.5));
        QVERIFY2(item->property("grid").toInt() > grid, "gridUnit did not grow with the font");
        // Back to 1.0: today's fonts again.
        scale->setFactor(1.0);
        QCOMPARE(item->property("factor").toDouble(), 1.0);
        QCOMPARE(item->property("normal").value<QFont>(), m_appFont);
        QCOMPARE(item->property("fixed").value<QFont>(), fixedBase);
        QCOMPARE(item->property("grid").toInt(), grid);
    }

    // The windows' control font (AppWindow.qml, SettingsWindow.qml): the
    // style's own font times the factor, live; at 1.0 the style's font.
    void windowControlFontFollows()
    {
        TextScale *scale = TextScale::instance();
        scale->setFactor(1.0);
        QQmlEngine engine;
        QQmlComponent component(&engine);
        component.setData("import QtQuick\nimport QtQuick.Controls\nimport Hearthwire.Compat.Kirigami as Kirigami\n"
                          "Item {\n"
                          "readonly property Control styleFont: Control {}\n"
                          "property font font: Kirigami.TextScale.scaledFont(styleFont.font, Kirigami.TextScale.factor)\n"
                          "}\n",
                          QUrl(QStringLiteral("qrc:/tst_textscale_window.qml")));
        std::unique_ptr<QObject> item(component.create());
        QVERIFY2(item, qPrintable(component.errorString()));
        const QFont style = item->property("styleFont").value<QObject *>()->property("font").value<QFont>();
        QCOMPARE(item->property("font").value<QFont>(), style);
        scale->setFactor(1.5);
        QCOMPARE(item->property("font").value<QFont>(), TextScale::scaled(style, 1.5));
        QVERIFY(item->property("font").value<QFont>() != style);
        scale->setFactor(1.0);
        QCOMPARE(item->property("font").value<QFont>(), style);
    }
};

QTEST_MAIN(TestTextScale)
#include "tst_textscale.moc"
