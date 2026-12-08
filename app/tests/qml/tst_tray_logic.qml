import QtQuick
import QtTest
import "../../qml/Hearthwire/App/TrayLogic.js" as TrayLogic

// Task 016 D5: TrayLogic.js, the tray icon's level and tooltip text from
// main.qml's tooltipSections. Expected values are literal strings worked by
// hand from the plan: line 1 "Hearthwire", then "<name>: <title> <value>,
// ..." per provider (percentage readings only), or one fixed line.
TestCase {
    name: "TrayLogic"

    function item(title, value, level) {
        return { title: title, value: value, level: level }
    }

    readonly property var normalOnly: [
        { name: "Claude", items: [item("Session", "42% used", "normal"), item("Weekly", "10% used", "normal")] }
    ]
    readonly property var mixed: [
        { name: "Claude", items: [item("Session", "82% used", "warning"), item("Weekly", "10% used", "normal")] },
        { name: "Codex", items: [item("5-hour", "97% used", "critical")] },
        { name: "Cursor", items: [item("Credits", "$12.30", "")] }
    ]

    function test_levelEmpty() {
        compare(TrayLogic.trayLevel([], true, false, true), "none")
        compare(TrayLogic.trayLevel(undefined, true, false, true), "none")
        compare(TrayLogic.trayLevel(null, true, false), "none")
    }

    function test_levelNoDataOrHidden() {
        compare(TrayLogic.trayLevel(mixed, false, false, true), "none")
        compare(TrayLogic.trayLevel(mixed, false, true, true), "none")
        compare(TrayLogic.trayLevel(mixed, true, false, false), "none")
    }

    function test_levelNormal() {
        compare(TrayLogic.trayLevel(normalOnly, true, false, true), "normal")
    }

    function test_levelWarning() {
        compare(TrayLogic.trayLevel([{ name: "Claude", items: [item("Session", "82% used", "warning"),
                                                              item("Weekly", "1% used", "normal")] }], true, false, true),
                "warning")
    }

    function test_levelCritical() {
        compare(TrayLogic.trayLevel([{ name: "Codex", items: [item("5-hour", "97% used", "critical")] }], true, false, true),
                "critical")
    }

    function test_levelMixedIsTheWorst() {
        compare(TrayLogic.trayLevel(mixed, true, false, true), "critical")
        // Stale data after an error still shows its level.
        compare(TrayLogic.trayLevel(mixed, true, true, true), "critical")
    }

    function test_levelIgnoresAmountsAndUnknownLevels() {
        compare(TrayLogic.trayLevel([{ name: "Cursor", items: [item("Credits", "$12.30", ""),
                                                              item("X", "1", "error"), null] }], true, false, true),
                "none")
    }

    function test_fixedLines() {
        compare(TrayLogic.trayText([], false, false, true), "Hearthwire\nLoading…")
        compare(TrayLogic.trayText([], false, true, true), "Hearthwire\nUsage unavailable")
        compare(TrayLogic.trayText([], true, false, true), "Hearthwire\nNo usage to show")
        compare(TrayLogic.trayText(mixed, true, false, false), "Hearthwire\nNo usage to show")
        compare(TrayLogic.trayText(mixed, false, false, false), "Hearthwire\nNo usage to show")
    }

    function test_textFormat() {
        compare(TrayLogic.trayText(normalOnly, true, false, true),
                "Hearthwire\nClaude: Session 42% used, Weekly 10% used")
        compare(TrayLogic.trayText(mixed, true, false),
                "Hearthwire\nClaude: Session 82% used, Weekly 10% used\nCodex: 5-hour 97% used")
    }

    function test_textLeavesOutAmountsAndEmptyProviders() {
        compare(TrayLogic.trayText([{ name: "Cursor", items: [item("Credits", "$12.30", "")] }], true, false, true),
                "Hearthwire\nNo usage to show")
        compare(TrayLogic.trayText([{ name: "Cursor", items: [] }, { name: "Grok", items: [item("Monthly", "5% left", "normal")] }],
                                   true, false, true),
                "Hearthwire\nGrok: Monthly 5% left")
    }

    function test_textWithStaleDataAfterAnError() {
        compare(TrayLogic.trayText(normalOnly, true, true, true), "Hearthwire\nClaude: Session 42% used, Weekly 10% used")
    }

    // Only the fields named: nothing else of a section or item gets in.
    function test_textCarriesNoOtherFields() {
        var sections = [{ name: "Claude", plan: "Max", error: "token expired", items: [
            { title: "Session", value: "42% used", level: "normal", resetsAt: "in 2 h", plan: "Max" }] }]
        compare(TrayLogic.trayText(sections, true, false, true), "Hearthwire\nClaude: Session 42% used")
    }
}
