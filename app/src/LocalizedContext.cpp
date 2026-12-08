#include "LocalizedContext.h"

#include <QFile>
#include <QHash>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>

#include <algorithm>

namespace {
QHash<QString, QString> s_wording;

// The placeholders %1..%9 of `text`, sorted (a multiset).
QList<int> placeholders(const QString &text)
{
    QList<int> found;
    for (qsizetype i = 0; i + 1 < text.size(); ++i) {
        if (text.at(i) == QLatin1Char('%') && text.at(i + 1) >= QLatin1Char('1') && text.at(i + 1) <= QLatin1Char('9'))
            found.append(text.at(i + 1).digitValue());
    }
    std::sort(found.begin(), found.end());
    return found;
}

QVariantList list(const QVariant &a1, const QVariant &a2, const QVariant &a3, const QVariant &a4,
                  const QVariant &a5, const QVariant &a6, const QVariant &a7, const QVariant &a8,
                  const QVariant &a9)
{
    return {a1, a2, a3, a4, a5, a6, a7, a8, a9};
}

QString shown(const QVariant &value)
{
    // Whole doubles read as integers, like KLocalizedString's number args.
    if (value.typeId() == QMetaType::Double) {
        const double number = value.toDouble();
        if (number == double(qint64(number)))
            return QString::number(qint64(number));
    }
    return value.toString();
}
}

QString LocalizedContext::substitute(const QString &text, const QVariantList &args)
{
    QString result;
    result.reserve(text.size());
    for (qsizetype i = 0; i < text.size(); ++i) {
        const QChar c = text.at(i);
        if (c == QLatin1Char('%') && i + 1 < text.size() && text.at(i + 1).isDigit()) {
            const int index = text.at(i + 1).digitValue();
            if (index >= 1 && index <= args.size() && args.at(index - 1).isValid()) {
                result += shown(args.at(index - 1));
                ++i;
                continue;
            }
        }
        result += c;
    }
    return result;
}

void LocalizedContext::clearWording()
{
    s_wording.clear();
}

int LocalizedContext::wordingCount()
{
    return int(s_wording.size());
}

QString LocalizedContext::word(const QString &text)
{
    const auto it = s_wording.constFind(text);
    return it == s_wording.cend() ? text : it.value();
}

bool LocalizedContext::loadWording(const QString &path)
{
    s_wording.clear();
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly))
        return false;
    const QByteArray data = file.read(MaxWordingBytes + 1);
    if (data.size() > MaxWordingBytes)
        return false;
    QJsonParseError error;
    const QJsonDocument doc = QJsonDocument::fromJson(data, &error);
    if (error.error != QJsonParseError::NoError || !doc.isObject())
        return false;
    const QJsonObject root = doc.object();
    const QStringList keys{QStringLiteral("format"), QStringLiteral("keep"), QStringLiteral("strings"),
                           QStringLiteral("version")};
    const QVariant version = root.value(QLatin1String("version")).toVariant();
    if (QStringList(root.keys()) != keys || root.value(QLatin1String("format")) != QJsonValue(QStringLiteral("hearthwire-wording"))
        || version.typeId() != QMetaType::LongLong || version.toLongLong() != 1
        || !root.value(QLatin1String("strings")).isObject() || !root.value(QLatin1String("keep")).isArray())
        return false;
    const QJsonArray keep = root.value(QLatin1String("keep")).toArray();
    for (const QJsonValue &entry : keep) {
        if (!entry.isString())
            return false;
    }
    const QJsonObject strings = root.value(QLatin1String("strings")).toObject();
    QHash<QString, QString> wording;
    for (auto it = strings.begin(); it != strings.end(); ++it) {
        if (!it.value().isString())
            return false;
        const QString text = it.value().toString();
        if (placeholders(text) == placeholders(it.key()))
            wording.insert(it.key(), text);
    }
    s_wording = wording;
    return true;
}

#define HW_LIST list(a1, a2, a3, a4, a5, a6, a7, a8, a9)
#define HW_PARAMS const QVariant &a1, const QVariant &a2, const QVariant &a3, const QVariant &a4, \
    const QVariant &a5, const QVariant &a6, const QVariant &a7, const QVariant &a8, const QVariant &a9

QString LocalizedContext::i18n(const QString &text, HW_PARAMS) const
{
    return substitute(word(text), HW_LIST);
}

QString LocalizedContext::i18nc(const QString &, const QString &text, HW_PARAMS) const
{
    return substitute(word(text), HW_LIST);
}

QString LocalizedContext::i18np(const QString &singular, const QString &plural, HW_PARAMS) const
{
    return substitute(word(a1.toLongLong() == 1 ? singular : plural), HW_LIST);
}

QString LocalizedContext::i18ncp(const QString &, const QString &singular, const QString &plural, HW_PARAMS) const
{
    return substitute(word(a1.toLongLong() == 1 ? singular : plural), HW_LIST);
}

QString LocalizedContext::i18nd(const QString &, const QString &text, HW_PARAMS) const
{
    return substitute(word(text), HW_LIST);
}

QString LocalizedContext::i18ndc(const QString &, const QString &, const QString &text, HW_PARAMS) const
{
    return substitute(word(text), HW_LIST);
}
