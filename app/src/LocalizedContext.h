// i18n(), i18nc(), i18np(), i18ncp(), i18nd(), i18ndc() for the shared QML,
// set as the root context object like KLocalizedContext. English only:
// %1..%9 are replaced with the arguments; i18np picks the form from the
// first argument.
//
// Task 015 B4, the app's wording: before the arguments are filled in, every
// source text (each form of i18np/i18ncp; context and domain are ignored) is
// looked up in the catalog loadWording() read, and its override is used
// instead. The catalog (app/wording/hyprland.json, compiled into the app) is
//   {"format":"hearthwire-wording","version":1,
//    "strings":{"<exact source text>":"<the app's text>", ...},
//    "keep":["<source text that stays as it is>", ...]}
// with exactly those keys, at most MaxWordingBytes. Anything else gives no
// overrides at all (the shared wording). An override whose placeholders
// (%1..%9, counted) differ from its source's is dropped. app/tests/
// check_wording.py keeps the catalog complete: every source text of the
// plasmoid that names Plasma, KDE, System Settings, a widget or a panel is
// in "strings" or "keep", and no entry is stale.
#pragma once

#include <QObject>
#include <QVariant>

class LocalizedContext : public QObject
{
    Q_OBJECT

public:
    explicit LocalizedContext(QObject *parent = nullptr) : QObject(parent) {}

#define HW_ARGS const QVariant &a1 = {}, const QVariant &a2 = {}, const QVariant &a3 = {}, \
    const QVariant &a4 = {}, const QVariant &a5 = {}, const QVariant &a6 = {}, \
    const QVariant &a7 = {}, const QVariant &a8 = {}, const QVariant &a9 = {}
    Q_INVOKABLE QString i18n(const QString &text, HW_ARGS) const;
    Q_INVOKABLE QString i18nc(const QString &context, const QString &text, HW_ARGS) const;
    Q_INVOKABLE QString i18np(const QString &singular, const QString &plural, HW_ARGS) const;
    Q_INVOKABLE QString i18ncp(const QString &context, const QString &singular, const QString &plural, HW_ARGS) const;
    Q_INVOKABLE QString i18nd(const QString &domain, const QString &text, HW_ARGS) const;
    Q_INVOKABLE QString i18ndc(const QString &domain, const QString &context, const QString &text, HW_ARGS) const;
#undef HW_ARGS

    static QString substitute(const QString &text, const QVariantList &args);

    static constexpr qint64 MaxWordingBytes = 1024 * 1024;
    // Replaces the overrides with `path`'s; false (and none) when it is not a catalog.
    static bool loadWording(const QString &path);
    static void clearWording();
    // Overrides in use.
    static int wordingCount();
    // The override of `text`, or `text`.
    static QString word(const QString &text);
};
