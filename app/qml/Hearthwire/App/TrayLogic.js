.pragma library

// The tray icon's level and tooltip (task 016 D5): pure rules, no QML state.
// AppWindow.qml passes main.qml's tooltipSections (TooltipLogic.js:
// [{name, items: [{title, value, level}]}], the catalog's display names and
// metric titles, values as the hover popup shows them, level
// normal|warning|critical, or "" for a reading that is not a percentage)
// and hands the result to App.tray.setUsage(), which strips <, > and & and
// caps the text again (Tray.h).
// The tooltip holds names, metric titles and percentages only: never a
// helper error, a plan name, account data or a reset time; readings that
// are not percentages (amounts, credits) are left out.

var TITLE = "Hearthwire"
var LOADING = "Loading…"
var UNAVAILABLE = "Usage unavailable"
var EMPTY = "No usage to show"

var RANK = { normal: 1, warning: 2, critical: 3 }

function percentItems(section) {
    var items = section && Array.isArray(section.items) ? section.items : []
    return items.filter(function (item) {
        return !!item && typeof item === "object" && RANK[item.level] !== undefined
    })
}

// none (no data, usage hidden, or nothing to show) | normal | warning |
// critical: the worst level of every reading.
function trayLevel(sections, hasData, hasError, usageOn) {
    if (!hasData || usageOn === false)
        return "none"
    var list = Array.isArray(sections) ? sections : []
    var worst = 0
    for (var i = 0; i < list.length; i++) {
        var items = percentItems(list[i])
        for (var j = 0; j < items.length; j++)
            worst = Math.max(worst, RANK[items[j].level])
    }
    return worst === 3 ? "critical" : worst === 2 ? "warning" : worst === 1 ? "normal" : "none"
}

// "Hearthwire", then one line per provider "<name>: <title> <value>, ...",
// or one fixed line: Loading… / Usage unavailable / No usage to show.
function trayText(sections, hasData, hasError, usageOn) {
    var lines = [TITLE]
    if (usageOn === false) {
        lines.push(EMPTY)
    } else if (!hasData) {
        lines.push(hasError ? UNAVAILABLE : LOADING)
    } else {
        var list = Array.isArray(sections) ? sections : []
        for (var i = 0; i < list.length; i++) {
            var items = percentItems(list[i])
            if (items.length === 0)
                continue
            var parts = items.map(function (item) {
                return (String(item.title || "") + " " + String(item.value || "")).trim()
            })
            lines.push(String(list[i].name || "") + ": " + parts.join(", "))
        }
        if (lines.length === 1)
            lines.push(EMPTY)
    }
    return lines.join("\n")
}
