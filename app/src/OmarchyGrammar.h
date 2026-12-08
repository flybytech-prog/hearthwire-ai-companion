// Task 015: the two value grammars the app shares with the helper's Omarchy
// support (src/hearthwire/core/omarchysetup.py, agentspanel.py), in one
// place for ConfigStore (settings.json "app") and ProcessRunner (the
// HEARTHWIRE_AGENTS_PANEL list).
// - catalogIds(): the provider ids, in catalog order (ProviderCatalog.js).
// - validKeybind(): the canonical keybind, the only accepted form:
//     ^(SUPER\+)?(CTRL\+)?(ALT\+)?(SHIFT\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])$
//   at most 24 characters, at least one of SUPER, CTRL, ALT, and never
//   CTRL+ALT+F1 .. F12, also with SUPER and/or SHIFT held (xkb still
//   switches the console; tests/fixtures/omarchy_keys.json). No
//   normalization: "super+u", "SHIFT+SUPER+U" or "SUPER + U" are refused.
#pragma once

#include <QRegularExpression>
#include <QString>
#include <QStringList>

namespace HwOmarchy {

inline const QStringList &catalogIds()
{
    static const QStringList ids{QStringLiteral("claude"), QStringLiteral("codex"), QStringLiteral("cursor"),
                                 QStringLiteral("antigravity"), QStringLiteral("copilot"), QStringLiteral("devin"),
                                 QStringLiteral("grok")};
    return ids;
}

inline constexpr int MaxKeybindLength = 24;

inline QString defaultKeybind()
{
    return QStringLiteral("SUPER+CTRL+ALT+U");
}

// F1 to F12 only (the letter F alone is a plain key).
inline bool isFunctionKey(const QString &key)
{
    static const QRegularExpression functionKey(QRegularExpression::anchoredPattern(QStringLiteral("F([1-9]|1[0-2])")));
    return functionKey.match(key).hasMatch();
}

inline bool validKeybind(const QString &key)
{
    // anchoredPattern(): \A...\z, so a final "\n" can't slip past a "$".
    static const QRegularExpression grammar(QRegularExpression::anchoredPattern(
        QStringLiteral("(SUPER\\+)?(CTRL\\+)?(ALT\\+)?(SHIFT\\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])")));
    if (key.size() > MaxKeybindLength)
        return false;
    const QRegularExpressionMatch match = grammar.match(key);
    if (!match.hasMatch())
        return false;
    // At least one of SUPER, CTRL, ALT (SHIFT alone is not a shortcut).
    if (match.captured(1).isEmpty() && match.captured(2).isEmpty() && match.captured(3).isEmpty())
        return false;
    // CTRL and ALT with an F key: the console switch, whatever else is held.
    const bool consoleSwitch = !match.captured(2).isEmpty() && !match.captured(3).isEmpty()
        && isFunctionKey(match.captured(5));
    return !consoleSwitch;
}

} // namespace HwOmarchy
