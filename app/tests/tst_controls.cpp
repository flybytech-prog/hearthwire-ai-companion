// The controls as the app draws them (task 061):
// - the app's style is in effect whatever style a platform theme plugin sets
//   while the application object is made (the real binary);
// - an unchecked box, an unchecked radio button, a switch that is off, tab
//   icons and every popup (tooltips, menus, dialogs, a combo box's list) read
//   on their background: in a dark theme, in a light one, and after a switch
//   between them while the app runs;
// - hover is on, whatever the platform theme says, unless the user's own
//   QT_QUICK_CONTROLS_HOVER_ENABLED says otherwise.
#include <QGuiApplication>
#include <QProcess>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QScopeGuard>
#include <QStyleHints>
#include <QTest>
#include <QtQml/qqmlextensionplugin.h>

#include <memory>

#include "ImportPaths.h"
#include "KirigamiCompat.h"

Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_KirigamiPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_Compat_PlasmaComponentsPlugin)
Q_IMPORT_QML_PLUGIN(Hearthwire_StylePlugin)

namespace {

constexpr double ControlContrast = 3.0;
constexpr double TextContrast = 4.5;

// Omarchy's Tokyo Night and Flexoki Light, and one theme of each kind whose
// background is far from black or white.
HwTheme::Source themeSource(const QString &name)
{
    HwTheme::Source s;
    const auto set = [&s](bool dark, const char *background, const char *foreground, const char *accent) {
        s.dark = dark;
        s.background = QColor(QLatin1String(background));
        s.foreground = QColor(QLatin1String(foreground));
        s.accent = QColor(QLatin1String(accent));
    };
    if (name == QLatin1String("tokyo-night"))
        set(true, "#1a1b26", "#a9b1d6", "#7aa2f7");
    else if (name == QLatin1String("flexoki-light"))
        set(false, "#fffcf0", "#100f0f", "#205ea6");
    else if (name == QLatin1String("grey-dark"))
        set(true, "#565656", "#ffffff", "#ffd75f");
    else if (name == QLatin1String("grey-light"))
        set(false, "#a8a8a8", "#000000", "#003366");
    return s;
}

const char kWindow[] = R"(
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Controls.Material
import Hearthwire.Compat.Kirigami as Kirigami
import Hearthwire.Compat.PlasmaComponents as PC

QQC2.ApplicationWindow {
    width: 700
    height: 700
    visible: true
    // As AppWindow.qml and SettingsWindow.qml.
    color: Kirigami.Theme.backgroundColor
    Material.theme: Kirigami.Theme.dark ? Material.Dark : Material.Light
    Material.accent: Kirigami.Theme.highlightColor
    Material.background: Kirigami.Theme.backgroundColor
    Material.foreground: Kirigami.Theme.textColor

    property alias box: box
    property alias radio: radio
    property alias toggle: toggle
    property alias styleBox: styleBox
    property alias styleRadio: styleRadio
    property alias styleToggle: styleToggle
    property alias tab: tab
    property alias combo: combo
    property alias dialog: dialog
    property alias dialogLabel: dialogLabel
    property alias menu: menu
    property alias menuItem: menuItem
    property alias tip: tip
    property alias plainTip: plainTip
    property var attachedTip: null

    function dimText() { Material.foreground = Qt.alpha(Kirigami.Theme.textColor, 0.2) }

    // As configChat.qml's: a tooltip whose text is a label of its own.
    component PlainToolTip: QQC2.ToolTip {
        id: plain
        contentItem: QQC2.Label { text: plain.text; textFormat: Text.PlainText }
    }

    function openAll() {
        plainTip.open()
        tip.open()
        tipButton.QQC2.ToolTip.show("attached")
        attachedTip = tipButton.QQC2.ToolTip.toolTip
        dialog.open()
        menu.open()
        combo.popup.open()
    }

    Column {
        QQC2.CheckBox { id: box; text: "box" }
        QQC2.RadioButton { id: radio; text: "radio" }
        QQC2.Switch { id: toggle; text: "switch"; hoverEnabled: true }
        // Material's own, to compare with (radio buttons of one parent
        // exclude each other).
        Column {
            CheckBox { id: styleBox; text: "box" }
            RadioButton { id: styleRadio; text: "radio" }
            Switch { id: styleToggle; text: "switch" }
        }
        PC.TabButton { id: tab; text: "tab"; icon.name: "configure" }
        QQC2.ComboBox { id: combo; model: ["one", "two"] }
        QQC2.Button { id: tipButton; text: "button" }
        Item {
            width: 10
            height: 10
            QQC2.ToolTip { id: tip; text: "tip" }
            PlainToolTip { id: plainTip; text: "plain" }
        }
    }
    QQC2.Dialog { id: dialog; title: "dialog"; QQC2.Label { id: dialogLabel; text: "text" } }
    QQC2.Menu { id: menu; QQC2.MenuItem { id: menuItem; text: "item" } }
}
)";

QObject *object(QObject *from, const char *property)
{
    return from ? qvariant_cast<QObject *>(from->property(property)) : nullptr;
}

// A colour as drawn on `on`.
QColor over(const QColor &color, const QColor &on)
{
    const double a = color.alphaF();
    return QColor::fromRgbF(float(color.redF() * a + on.redF() * (1 - a)), float(color.greenF() * a + on.greenF() * (1 - a)),
                            float(color.blueF() * a + on.blueF() * (1 - a)));
}

double drawnContrast(const QColor &color, const QColor &on)
{
    return HwTheme::contrast(over(color, on), on);
}

}

class TestControls : public QObject
{
    Q_OBJECT

private:
    std::unique_ptr<QQmlEngine> m_engine;
    std::unique_ptr<QObject> m_root;

    QObject *control(const char *name) const { return object(m_root.get(), name); }
    static QColor color(QObject *item) { return item ? item->property("color").value<QColor>() : QColor(); }
    QColor windowColor() const { return color(m_root.get()); }
    QColor popupColor(QObject *popup) const
    {
        QObject *item = object(popup, "background");
        QColor drawn = color(item);
        if (item)
            drawn.setAlphaF(drawn.alphaF() * float(item->property("opacity").toDouble()));
        return over(drawn, windowColor());
    }

    // Every colour pair the views need that does not read; empty when all do.
    QStringList unreadable() const
    {
        QStringList bad;
        const auto check = [&bad](const char *what, const QColor &text, const QColor &on, double least) {
            const double found = text.isValid() && on.isValid() ? drawnContrast(text, on) : 0;
            if (found < least)
                bad << QStringLiteral("%1 %2:1 (%3 on %4)").arg(QLatin1String(what)).arg(found, 0, 'f', 2)
                           .arg(text.name(QColor::HexArgb), on.name());
        };
        for (const char *name : {"box", "radio", "toggle"})
            check(name, color(object(object(control(name), "indicator"), "border")), windowColor(), ControlContrast);
        QObject *track = object(control("toggle"), "indicator");
        check("switch handle", color(object(track, "handle")), over(color(track), windowColor()), ControlContrast);
        // The tab's icon has no colour of its own: it is drawn in the label's.
        check("tab", color(object(control("tab"), "contentItem")), windowColor(), TextContrast);
        for (const char *name : {"tip", "plainTip", "attachedTip"})
            check(name, color(object(control(name), "contentItem")), popupColor(control(name)), TextContrast);
        check("dialog", color(control("dialogLabel")), popupColor(control("dialog")), TextContrast);
        check("menu", color(object(control("menuItem"), "contentItem")), popupColor(control("menu")), TextContrast);
        check("combo box", color(object(control("combo"), "contentItem")), windowColor(), TextContrast);
        QObject *popup = object(control("combo"), "popup");
        QQuickItem *row = nullptr;
        QMetaObject::invokeMethod(object(popup, "contentItem"), "itemAtIndex", Q_RETURN_ARG(QQuickItem *, row), Q_ARG(int, 1));
        check("combo list", color(object(row, "contentItem")), popupColor(popup), TextContrast);
        return bad;
    }

private Q_SLOTS:
    void initTestCase()
    {
        QQuickStyle::setStyle(QStringLiteral("Hearthwire.Style"));
        QQuickStyle::setFallbackStyle(QStringLiteral("Material"));
    }

    void init()
    {
        ThemePalette::instance()->setTheme(themeSource(QStringLiteral("tokyo-night")));
        m_engine = std::make_unique<QQmlEngine>();
        m_engine->setImportPathList(hwImportPaths(m_engine->importPathList()));
        QQmlComponent component(m_engine.get());
        component.setData(kWindow, QUrl(QStringLiteral("qrc:/controls-test.qml")));
        m_root.reset(component.create());
        QVERIFY2(m_root, qPrintable(component.errorString()));
        QVERIFY(QTest::qWaitForWindowExposed(qobject_cast<QQuickWindow *>(m_root.get())));
    }

    void cleanup()
    {
        m_root.reset();
        m_engine.reset();
        ThemePalette::instance()->setTheme(std::nullopt);
    }

    void everythingReads_data()
    {
        QTest::addColumn<QStringList>("themes");
        QTest::newRow("dark") << QStringList{QStringLiteral("tokyo-night")};
        QTest::newRow("light") << QStringList{QStringLiteral("flexoki-light")};
        QTest::newRow("dark to light and back") << QStringList{QStringLiteral("tokyo-night"), QStringLiteral("flexoki-light"),
                                                               QStringLiteral("tokyo-night")};
        QTest::newRow("grey, dark to light") << QStringList{QStringLiteral("grey-dark"), QStringLiteral("grey-light")};
    }

    // Each theme is set while everything is open, as a live switch does.
    void everythingReads()
    {
        QFETCH(QStringList, themes);
        QVERIFY(QMetaObject::invokeMethod(m_root.get(), "openAll"));
        for (const QString &theme : themes) {
            ThemePalette::instance()->setTheme(themeSource(theme));
            QCOMPARE(windowColor(), themeSource(theme).background);
            // The controls fade to their new colours (200 ms at most).
            QTRY_VERIFY2_WITH_TIMEOUT(unreadable().isEmpty(),
                                      qPrintable(theme + QStringLiteral(": ") + unreadable().join(QStringLiteral("; "))), 1500);
        }
    }

    // A tooltip has its own text colour, not the one of the window it opens over.
    void aTooltipKeepsItsTextColour()
    {
        QVERIFY(QMetaObject::invokeMethod(m_root.get(), "dimText"));
        QVERIFY(QMetaObject::invokeMethod(m_root.get(), "openAll"));
        for (const char *name : {"tip", "plainTip", "attachedTip"})
            QTRY_VERIFY2(drawnContrast(color(object(control(name), "contentItem")), popupColor(control(name))) >= TextContrast, name);
    }

    // The pointer over a switch that is off shows on its track, and the
    // handle still reads there.
    void hoverShowsOnASwitch_data()
    {
        QTest::addColumn<QString>("theme");
        QTest::newRow("dark") << QStringLiteral("tokyo-night");
        QTest::newRow("light") << QStringLiteral("flexoki-light");
    }

    void hoverShowsOnASwitch()
    {
        QFETCH(QString, theme);
        ThemePalette::instance()->setTheme(themeSource(theme));
        QObject *toggle = control("toggle");
        QObject *track = object(toggle, "indicator");
        QTRY_COMPARE(color(object(track, "border")), themeSource(theme).foreground);
        const QColor before = over(color(track), windowColor());
        auto *item = qobject_cast<QQuickItem *>(toggle);
        QVERIFY(item);
        QTest::mouseMove(item->window(), QPoint(1, 1));
        QTest::mouseMove(item->window(), item->mapToScene(QPointF(item->width() / 2, item->height() / 2)).toPoint());
        QTRY_VERIFY_WITH_TIMEOUT(toggle->property("hovered").toBool(), 1500);
        QTRY_VERIFY2(HwTheme::contrast(over(color(track), windowColor()), before) >= 1.25,
                     qPrintable(color(track).name(QColor::HexArgb)));
        QTRY_VERIFY(drawnContrast(color(object(track, "handle")), over(color(track), windowColor())) >= ControlContrast);
    }

    // Off, the outlines are in the theme's text colour, after a live switch
    // too; disabled, they are the style's own again.
    void offControlsTakeTheThemesTextColour()
    {
        for (const char *theme : {"tokyo-night", "flexoki-light"}) {
            const HwTheme::Source source = themeSource(QLatin1String(theme));
            ThemePalette::instance()->setTheme(source);
            for (const char *name : {"box", "radio", "toggle"}) {
                QObject *border = object(object(control(name), "indicator"), "border");
                QTRY_COMPARE_WITH_TIMEOUT(color(border), source.foreground, 1500);
                QVERIFY(control(name)->setProperty("enabled", false));
                QTRY_VERIFY2_WITH_TIMEOUT(color(border) != source.foreground, name, 1500);
                QVERIFY(control(name)->setProperty("enabled", true));
            }
        }
    }

    // Checked, the style's own colours are back.
    void onKeepsTheAccent()
    {
        for (const char *name : {"box", "radio", "toggle"})
            QVERIFY(control(name)->setProperty("checked", true));
        for (const char *name : {"box", "radio"})
            QTRY_COMPARE(color(object(object(control(name), "indicator"), "border")), themeSource(QStringLiteral("tokyo-night")).accent);
        QObject *track = object(control("toggle"), "indicator");
        QTRY_VERIFY(drawnContrast(color(track), windowColor()) >= ControlContrast);
        QTRY_COMPARE(color(object(track, "border")), color(track));
    }

    // Clicked as a user does, also again while the last colour change still
    // runs: a control that is on looks on.
    void clickedOnLooksOn_data()
    {
        QTest::addColumn<QString>("name");
        QTest::addColumn<int>("clicks");
        QTest::addColumn<int>("hold");
        for (const char *name : {"box", "radio", "toggle"}) {
            for (const int clicks : {1, 3}) {
                for (const int hold : {0, 20, 60, 250})
                    QTest::addRow("%s, %d x %d ms", name, clicks, hold) << QString::fromLatin1(name) << clicks << hold;
            }
        }
    }

    void clickedOnLooksOn()
    {
        QFETCH(QString, name);
        QFETCH(int, clicks);
        QFETCH(int, hold);
        auto *item = qobject_cast<QQuickItem *>(control(qPrintable(name)));
        QVERIFY(item);
        const QPoint at = item->mapToScene(QPointF(12, item->height() / 2)).toPoint();
        for (int i = 0; i < clicks; ++i) {
            QTest::mousePress(item->window(), Qt::LeftButton, {}, at);
            QTest::qWait(hold);
            QTest::mouseRelease(item->window(), Qt::LeftButton, {}, at);
        }
        QVERIFY(item->property("checked").toBool());
        // The colours when the last change has long ended (200 ms at most).
        QTest::qWait(400);
        QObject *indicator = object(item, "indicator");
        if (name == QLatin1String("toggle")) {
            QVERIFY2(drawnContrast(color(indicator), windowColor()) >= ControlContrast, qPrintable(color(indicator).name(QColor::HexArgb)));
            QCOMPARE(color(object(indicator, "border")), color(indicator));
            QVERIFY(drawnContrast(color(object(indicator, "handle")), color(indicator)) >= ControlContrast);
        } else {
            QCOMPARE(color(object(indicator, "border")), themeSource(QStringLiteral("tokyo-night")).accent);
        }
    }

    // Every state but "enabled and off" is drawn as Material draws it.
    void otherStatesAreMaterials_data()
    {
        QTest::addColumn<QString>("name");
        QTest::addColumn<QString>("styleName");
        QTest::addColumn<QVariantMap>("state");
        const QString enabled = QStringLiteral("enabled"), checked = QStringLiteral("checked");
        const QList<std::pair<QString, QString>> controls{{QStringLiteral("box"), QStringLiteral("styleBox")},
                                                          {QStringLiteral("radio"), QStringLiteral("styleRadio")},
                                                          {QStringLiteral("toggle"), QStringLiteral("styleToggle")}};
        for (const auto &[name, styleName] : controls) {
            QTest::addRow("%s, on", qPrintable(name)) << name << styleName << QVariantMap{{checked, true}};
            QTest::addRow("%s, on, disabled", qPrintable(name)) << name << styleName << QVariantMap{{checked, true}, {enabled, false}};
            QTest::addRow("%s, off, disabled", qPrintable(name)) << name << styleName << QVariantMap{{enabled, false}};
        }
        QTest::newRow("box, partly") << controls[0].first << controls[0].second
                                     << QVariantMap{{QStringLiteral("checkState"), int(Qt::PartiallyChecked)}};
        QTest::newRow("radio, pressed") << controls[1].first << controls[1].second << QVariantMap{{QStringLiteral("down"), true}};
    }

    void otherStatesAreMaterials()
    {
        QFETCH(QString, name);
        QFETCH(QString, styleName);
        QFETCH(QVariantMap, state);
        QObject *ours = object(control(qPrintable(name)), "indicator");
        QObject *styles = object(control(qPrintable(styleName)), "indicator");
        QVERIFY(ours && styles);
        for (auto it = state.cbegin(); it != state.cend(); ++it) {
            QVERIFY(control(qPrintable(name))->setProperty(qPrintable(it.key()), it.value()));
            QVERIFY(control(qPrintable(styleName))->setProperty(qPrintable(it.key()), it.value()));
        }
        QTest::qWait(400);
        QCOMPARE(color(object(ours, "border")), color(object(styles, "border")));
        QCOMPARE(color(ours), color(styles));
        QCOMPARE(color(object(ours, "handle")), color(object(styles, "handle")));
    }

    // The real binary with a preloaded "platform theme plugin" that sets
    // Fusion inside the application object's constructor and says nothing
    // about hover (style_override.cpp). The user's variable stays as it was.
    void theAppsStyleWinsOverAPlatformTheme_data()
    {
        QTest::addColumn<QString>("variable");
        QTest::newRow("no variable") << QString();
        QTest::newRow("the user's no") << QStringLiteral("0");
        QTest::newRow("the user's yes") << QStringLiteral("1");
    }

    void theAppsStyleWinsOverAPlatformTheme()
    {
        QFETCH(QString, variable);
        QProcess app;
        QProcessEnvironment env = QProcessEnvironment::systemEnvironment();
        env.insert(QStringLiteral("LD_PRELOAD"), QStringLiteral(HW_STYLE_OVERRIDE));
        env.remove(QStringLiteral("QT_QUICK_CONTROLS_HOVER_ENABLED"));
        if (!variable.isNull())
            env.insert(QStringLiteral("QT_QUICK_CONTROLS_HOVER_ENABLED"), variable);
        app.setProcessEnvironment(env);
        app.start(QStringLiteral(HW_APP_BINARY), {QStringLiteral("--version")});
        QVERIFY(app.waitForFinished(30000));
        QCOMPARE(app.exitCode(), 0);
        const QByteArray err = app.readAllStandardError();
        QVERIFY2(err.contains("HW-STYLE Hearthwire.Style\n"), err.constData());
        // Hover is on in the app, although this theme says no hover.
        QVERIFY2(err.contains("HW-HOVER theme 0 app 1\n"), err.constData());
        const QByteArray expected = "HW-HOVER-VARIABLE " + (variable.isNull() ? QByteArray("unset") : variable.toLatin1()) + '\n';
        QVERIFY2(err.contains(expected), err.constData());
        if (err.contains("HW-FALLBACK unknown\n"))
            QSKIP("this Qt doesn't tell the fallback style");
        QVERIFY2(err.contains("HW-FALLBACK Material\n"), err.constData());
    }

    // What the app sets reaches a control that says nothing about hover;
    // the user's own variable wins, either way.
    void hoverFollowsTheAppUnlessTheUserSaysOtherwise_data()
    {
        QTest::addColumn<bool>("app");
        QTest::addColumn<QByteArray>("variable");
        QTest::addColumn<bool>("expected");
        QTest::newRow("the theme's no") << false << QByteArray() << false;
        QTest::newRow("the app's yes") << true << QByteArray() << true;
        QTest::newRow("the user's no") << true << QByteArray("0") << false;
        QTest::newRow("the user's yes") << false << QByteArray("1") << true;
    }

    void hoverFollowsTheAppUnlessTheUserSaysOtherwise()
    {
        QFETCH(bool, app);
        QFETCH(QByteArray, variable);
        QFETCH(bool, expected);
        const char *name = "QT_QUICK_CONTROLS_HOVER_ENABLED";
        const auto restore = qScopeGuard([name] {
            qunsetenv(name);
            QGuiApplication::styleHints()->setUseHoverEffects(false);
        });
        QGuiApplication::styleHints()->setUseHoverEffects(app);
        if (!variable.isEmpty())
            qputenv(name, variable);
        QQmlComponent component(m_engine.get());
        component.setData("import QtQuick.Controls\nButton { text: \"b\" }", QUrl(QStringLiteral("qrc:/hover-test.qml")));
        std::unique_ptr<QObject> button(component.create());
        QVERIFY2(button, qPrintable(component.errorString()));
        QCOMPARE(button->property("hoverEnabled").toBool(), expected);
    }
};

QTEST_MAIN(TestControls)
#include "tst_controls.moc"
