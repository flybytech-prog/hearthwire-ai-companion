// LocalizedContext (task 015 B4): the app's wording catalog
// (app/wording/hyprland.json). The i18n functions look the exact source
// text up first, then fill %1..%9; a catalog that is not the format gives
// no overrides at all; an entry whose placeholders differ from its source
// is dropped. The shipped catalog loads.
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QTemporaryDir>
#include <QTest>

#include "LocalizedContext.h"

namespace {
QByteArray catalog(const QJsonObject &strings, const QJsonArray &keep = {})
{
    return QJsonDocument(QJsonObject{{"format", "hearthwire-wording"},
                                     {"version", 1},
                                     {"strings", strings},
                                     {"keep", keep}})
        .toJson();
}
}

class TestLocalizedContext : public QObject
{
    Q_OBJECT

    QTemporaryDir m_dir;

    QString write(const QByteArray &data)
    {
        const QString path = m_dir.filePath(QStringLiteral("hyprland.json"));
        QFile file(path);
        if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate))
            return QString();
        file.write(data);
        return path;
    }

private Q_SLOTS:
    void cleanup()
    {
        LocalizedContext::clearWording();
    }

    void noCatalogKeepsTheSourceText()
    {
        LocalizedContext context;
        QCOMPARE(context.i18n(QStringLiteral("Open KDE Wallet")), QStringLiteral("Open KDE Wallet"));
        QCOMPARE(context.i18n(QStringLiteral("%1 of %2"), 1, 2), QStringLiteral("1 of 2"));
    }

    void overridesEveryForm()
    {
        const QString path = write(catalog({{"Open KDE Wallet", "Open the keyring"},
                                            {"Add the widget to a panel", "Start the app"},
                                            {"%1 widget", "%1 app"},
                                            {"%1 widgets", "%1 apps"},
                                            {"Shown in %1 and %2", "%2 and %1 show it"}},
                                           {"Plasma session"}));
        QVERIFY(LocalizedContext::loadWording(path));
        QCOMPARE(LocalizedContext::wordingCount(), 5);
        LocalizedContext context;
        QCOMPARE(context.i18n(QStringLiteral("Open KDE Wallet")), QStringLiteral("Open the keyring"));
        QCOMPARE(context.i18nc(QStringLiteral("button"), QStringLiteral("Open KDE Wallet")), QStringLiteral("Open the keyring"));
        QCOMPARE(context.i18nd(QStringLiteral("plasma_applet"), QStringLiteral("Add the widget to a panel")),
                 QStringLiteral("Start the app"));
        QCOMPARE(context.i18ndc(QStringLiteral("d"), QStringLiteral("c"), QStringLiteral("Add the widget to a panel")),
                 QStringLiteral("Start the app"));
        QCOMPARE(context.i18np(QStringLiteral("%1 widget"), QStringLiteral("%1 widgets"), 1), QStringLiteral("1 app"));
        QCOMPARE(context.i18np(QStringLiteral("%1 widget"), QStringLiteral("%1 widgets"), 3), QStringLiteral("3 apps"));
        QCOMPARE(context.i18ncp(QStringLiteral("c"), QStringLiteral("%1 widget"), QStringLiteral("%1 widgets"), 2),
                 QStringLiteral("2 apps"));
        // Placeholders are filled after the lookup, in the override's order.
        QCOMPARE(context.i18n(QStringLiteral("Shown in %1 and %2"), QStringLiteral("A"), QStringLiteral("B")),
                 QStringLiteral("B and A show it"));
        // "keep" entries and unknown texts are the source text.
        QCOMPARE(context.i18n(QStringLiteral("Plasma session")), QStringLiteral("Plasma session"));
        QCOMPARE(context.i18n(QStringLiteral("Open KDE Wallet ")), QStringLiteral("Open KDE Wallet "));
        // An argument is never looked up (only the source text is).
        QCOMPARE(context.i18n(QStringLiteral("Name: %1"), QStringLiteral("Open KDE Wallet")),
                 QStringLiteral("Name: Open KDE Wallet"));
    }

    // An override that loses, adds or renumbers a placeholder is dropped.
    void placeholderMismatchesAreDropped()
    {
        const QString path = write(catalog({{"%1 of %2", "%1 of many"},
                                            {"Total", "Total: %1"},
                                            {"%1 left", "%2 left"},
                                            {"%1 and %1", "%1"},
                                            {"Fine %1", "Good %1"}}));
        QVERIFY(LocalizedContext::loadWording(path));
        QCOMPARE(LocalizedContext::wordingCount(), 1);
        LocalizedContext context;
        QCOMPARE(context.i18n(QStringLiteral("%1 of %2"), 1, 2), QStringLiteral("1 of 2"));
        QCOMPARE(context.i18n(QStringLiteral("Total")), QStringLiteral("Total"));
        QCOMPARE(context.i18n(QStringLiteral("%1 left"), 4), QStringLiteral("4 left"));
        QCOMPARE(context.i18n(QStringLiteral("Fine %1"), 4), QStringLiteral("Good 4"));
    }

    void notACatalogGivesNoOverrides_data()
    {
        QTest::addColumn<QByteArray>("data");
        const QJsonObject good{{"KDE", "Omarchy"}};
        auto with = [&](const char *key, const QJsonValue &value) {
            QJsonObject root = QJsonDocument::fromJson(catalog(good)).object();
            if (value.isUndefined())
                root.remove(QLatin1String(key));
            else
                root.insert(QLatin1String(key), value);
            return QJsonDocument(root).toJson();
        };
        QTest::newRow("not JSON") << QByteArray("{ \"strings\": ");
        QTest::newRow("an array") << QByteArray("[]");
        QTest::newRow("wrong format") << with("format", QJsonValue("hearthwire-app-settings"));
        QTest::newRow("version 2") << with("version", QJsonValue(2));
        QTest::newRow("version as text") << with("version", QJsonValue("1"));
        QTest::newRow("version 1.5") << with("version", QJsonValue(1.5));
        QTest::newRow("no strings") << with("strings", QJsonValue());
        QTest::newRow("strings an array") << with("strings", QJsonValue(QJsonArray{"KDE"}));
        QTest::newRow("no keep") << with("keep", QJsonValue());
        QTest::newRow("keep an object") << with("keep", QJsonValue(QJsonObject{}));
        QTest::newRow("a non-string override") << with("strings", QJsonValue(QJsonObject{{"KDE", "Omarchy"}, {"x", 1}}));
        QTest::newRow("a non-string keep") << with("keep", QJsonValue(QJsonArray{"x", 1}));
        QTest::newRow("an unknown key") << with("extra", QJsonValue(true));
        QTest::newRow("too large") << catalog({{"KDE", QString(1024 * 1024, QLatin1Char('x'))}});
    }

    void notACatalogGivesNoOverrides()
    {
        QFETCH(QByteArray, data);
        // A good catalog first: a bad one must also clear it.
        QVERIFY(LocalizedContext::loadWording(write(catalog({{"KDE", "Omarchy"}}))));
        QCOMPARE(LocalizedContext::wordingCount(), 1);
        QVERIFY(!LocalizedContext::loadWording(write(data)));
        QCOMPARE(LocalizedContext::wordingCount(), 0);
        LocalizedContext context;
        QCOMPARE(context.i18n(QStringLiteral("KDE")), QStringLiteral("KDE"));
    }

    void aMissingFileGivesNoOverrides()
    {
        QVERIFY(!LocalizedContext::loadWording(m_dir.filePath(QStringLiteral("none.json"))));
        QCOMPARE(LocalizedContext::wordingCount(), 0);
    }

    // The catalog the app ships (compiled into the binary from this file).
    void theShippedCatalogLoads()
    {
        QVERIFY(LocalizedContext::loadWording(QStringLiteral(HW_WORDING)));
        QFile file(QStringLiteral(HW_WORDING));
        QVERIFY(file.open(QIODevice::ReadOnly));
        const QJsonObject root = QJsonDocument::fromJson(file.readAll()).object();
        // Every override in it is taken (none dropped for its placeholders).
        QCOMPARE(LocalizedContext::wordingCount(), int(root.value(QLatin1String("strings")).toObject().size()));
    }
};

QTEST_GUILESS_MAIN(TestLocalizedContext)
#include "tst_localizedcontext.moc"
