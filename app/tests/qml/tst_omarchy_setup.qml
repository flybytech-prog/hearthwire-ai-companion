import QtQuick
import QtTest
import "../../qml/Hearthwire/App/OmarchySetup.js" as Setup
import "../../../plasmoid/contents/ui/ProviderCatalog.js" as Catalog

// Task 015 phase C: OmarchySetup.js, the pure logic of the Omarchy page of
// the app's Settings: the key grammar mirror, the helper command builders,
// reply parsing, the per-provider defaults. Expected values are worked by
// hand from the plan's contract and tests/fixtures/omarchy_keys.json (the
// vectors below are a verbatim copy of that file: the C++ side reads the
// file itself, a qmltest cannot).
TestCase {
    id: tc
    name: "OmarchySetup"

    readonly property var validKeys: ["SUPER+SHIFT+U", "SUPER+U", "CTRL+U", "ALT+U", "SUPER+SHIFT+H", "SUPER+CTRL+U",
        "SUPER+CTRL+ALT+U", "SUPER+W", "SUPER+CTRL+ALT+SHIFT+Z", "SUPER+0", "SUPER+9", "SUPER+F1", "SUPER+F9",
        "SUPER+F10", "SUPER+F11", "CTRL+SHIFT+A", "CTRL+ALT+Z", "CTRL+ALT+1", "ALT+SHIFT+F12", "ALT+F4", "CTRL+F5",
        "SUPER+ALT+F2", "SUPER+CTRL+F3", "SUPER+SHIFT+Z", "CTRL+ALT+SHIFT+Q", "SUPER+F", "CTRL+ALT+F",
        "SUPER+CTRL+ALT+SHIFT+F"]
    readonly property var invalidKeys: ["", "super+u", "SHIFT+SUPER+U", "SUPER+SUPER+U", "SHIFT+U", "U", "F1",
        "SHIFT+F1", "SUPER+SHIFT+U\"", "SUPER+SHIFT+U\n", "SUPER+]", "SUPER+..", "SUPER+U\") os.execute(\"x",
        "SUPER+U--", "SUPER+Ü", "SUPER＋U", "SUPER+Ｕ", "SUPER + U", "SUPER+F13", "SUPER+F0",
        "SUPER+F01", "SUPER+10", "CTRL+ALT+F1", "CTRL+ALT+F2", "CTRL+ALT+F12", "SUPER+CTRL+ALT+F1",
        "CTRL+ALT+SHIFT+F3", "SUPER+CTRL+ALT+SHIFT+F1", "SUPER+CTRL+ALT+SHIFT+F12", "SUPER+CTRL+ALT+SHIFT+F12X",
        "SUPER+CTRL+ALT+SHIFT+F12+U", "SUPER+", "+U", "SUPER++U", "SUPER+UU", "SUPER+u", "SUPER+SHIFT",
        "SUPER+SHIFT+U ", " SUPER+U", "SUPER+U\r", "SUPER+U\u0000", "SUPER+\tU", "SUPER+١", "SUPER+K",
        "SUPER+İ", "SUPER+SPACE", "SUPER+RETURN", "SUPER+ESCAPE", "SUPER+SHIFT+U\nhl.exec_cmd(\"x\")",
        "SUPER+U]]..os.execute('x')--[[", "SUPER+SHIFT+U\\", "SUPER+'", "SUPER+$", "SUPER+CTRL+SHIFT+ALT+U",
        "CTRL+SUPER+U", "ALT+CTRL+U", "META+U", "MOD4+U", "SUPER+SHIFT+u", "Super+Shift+U"]

    readonly property string collectors7: "[\"claude\",\"codex\",\"cursor\",\"antigravity\",\"copilot\",\"devin\",\"grok\"]"

    function mods(list) {
        var m = { SUPER: false, CTRL: false, ALT: false, SHIFT: false }
        for (var i = 0; i < list.length; i++)
            m[list[i]] = true
        return m
    }

    function statusJson(over) {
        var o = { ok: true, omarchy: true, hyprland: "lua", keybind: false, key: null, keyConflict: null,
                  autostart: false, bar: false, barOutdated: false, barOrphan: false,
                  collectors: ["claude", "codex", "cursor", "antigravity", "copilot", "devin", "grok"] }
        for (var k in over) {
            if (over[k] === undefined)
                delete o[k]
            else
                o[k] = over[k]
        }
        return JSON.stringify(o)
    }

    // ---- the key grammar -------------------------------------------------

    function test_defaultKeyIsTheUnusualCombo() {
        compare(Setup.DEFAULT_KEY, "SUPER+CTRL+ALT+U")
        verify(Setup.isValidKey(Setup.DEFAULT_KEY))
    }

    function test_sharedVectorsValid() {
        for (var i = 0; i < validKeys.length; i++)
            verify(Setup.isValidKey(validKeys[i]), "refused valid " + validKeys[i])
        compare(validKeys.length, 28)
    }

    function test_sharedVectorsInvalid() {
        for (var i = 0; i < invalidKeys.length; i++)
            verify(!Setup.isValidKey(invalidKeys[i]), "accepted invalid " + JSON.stringify(invalidKeys[i]))
        compare(invalidKeys.length, 60)
    }

    function test_nonStringsAreNotKeys() {
        var odd = [null, undefined, 5, true, {}, ["SUPER+U"], { toString: function () { return "SUPER+U" } }]
        for (var i = 0; i < odd.length; i++)
            verify(!Setup.isValidKey(odd[i]), "accepted " + odd[i])
    }

    function test_longestKeysAndNothingLonger() {
        // The 24-character spelling is the console switch, so it is refused;
        // the longest valid ones have 22.
        var longest = "SUPER+CTRL+ALT+SHIFT+F12"
        compare(longest.length, 24)
        verify(!Setup.isValidKey(longest))
        verify(Setup.isValidKey("SUPER+CTRL+ALT+SHIFT+Z"))
        verify(Setup.isValidKey("SUPER+ALT+SHIFT+F12"))
        verify(!Setup.isValidKey(longest + "+"))
        verify(!Setup.isValidKey("SUPER+CTRL+ALT+SHIFT+Z" + "+"))
    }

    function test_parseKeySplitsEveryValidVector() {
        var parsed = Setup.parseKey("SUPER+CTRL+ALT+U")
        compare(parsed.key, "U")
        compare(parsed.mods, mods(["SUPER", "CTRL", "ALT"]))
        parsed = Setup.parseKey("ALT+SHIFT+F12")
        compare(parsed.key, "F12")
        compare(parsed.mods, mods(["ALT", "SHIFT"]))
        for (var i = 0; i < validKeys.length; i++) {
            var p = Setup.parseKey(validKeys[i])
            verify(p !== null, validKeys[i])
            compare(Setup.composeKey(p.mods, p.key), validKeys[i])
        }
        for (var j = 0; j < invalidKeys.length; j++)
            compare(Setup.parseKey(invalidKeys[j]), null)
    }

    function test_theKeyListIsExactlyAToZDigitsAndF1ToF12() {
        compare(Setup.KEY_CHOICES.length, 48)
        compare(Setup.KEY_CHOICES[0], "A")
        compare(Setup.KEY_CHOICES[25], "Z")
        compare(Setup.KEY_CHOICES[26], "0")
        compare(Setup.KEY_CHOICES[35], "9")
        compare(Setup.KEY_CHOICES[36], "F1")
        compare(Setup.KEY_CHOICES[47], "F12")
        compare(Setup.MODIFIERS, ["SUPER", "CTRL", "ALT", "SHIFT"])
    }

    // Every choice the picker can make: 16 modifier sets x 48 keys = 768.
    // Without SUPER/CTRL/ALT: 2 sets x 48 = 96 refused. CTRL+ALT (4 sets)
    // with F1..F12: 48 refused. 768 - 96 - 48 = 624 valid.
    function test_pickerEmitsOnlyGrammarValidKeys() {
        var names = Setup.MODIFIERS
        var valid = 0
        var refused = 0
        var pattern = /^(SUPER\+)?(CTRL\+)?(ALT\+)?(SHIFT\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])$/
        for (var bits = 0; bits < 16; bits++) {
            var chosen = []
            for (var b = 0; b < 4; b++)
                if (bits & (1 << b))
                    chosen.push(names[b])
            for (var k = 0; k < Setup.KEY_CHOICES.length; k++) {
                var key = Setup.composeKey(mods(chosen), Setup.KEY_CHOICES[k])
                if (key === "") {
                    refused++
                    verify(Setup.keyProblem(mods(chosen), Setup.KEY_CHOICES[k]) !== "")
                    continue
                }
                valid++
                verify(pattern.test(key), key)
                verify(key.length <= 24, key)
                verify(Setup.isValidKey(key), key)
                verify(!/^(?!.*(SUPER|CTRL|ALT)).*$/.test(key), "no modifier: " + key)
                verify(!/CTRL\+ALT.*F([1-9]|1[0-2])$/.test(key), "console switch: " + key)
            }
        }
        compare(valid, 624)
        compare(refused, 144)
    }

    function test_composeKeyOrderIsCanonical() {
        compare(Setup.composeKey(mods(["SHIFT", "ALT", "CTRL", "SUPER"]), "Z"), "SUPER+CTRL+ALT+SHIFT+Z")
        compare(Setup.composeKey(mods(["CTRL"]), "5"), "CTRL+5")
    }

    function test_composeKeyRefusesWhatTheListDoesNotHold() {
        var bad = ["", "a", "u", "F13", "F0", "AB", "SPACE", "]", "U\n", "ü", 5, null, undefined, "F"]
        for (var i = 0; i < bad.length - 1; i++)
            compare(Setup.composeKey(mods(["SUPER"]), bad[i]), "", String(bad[i]))
        // The letter F is a key of its own (not F1..F12).
        compare(Setup.composeKey(mods(["SUPER"]), "F"), "SUPER+F")
        compare(Setup.composeKey(mods(["CTRL", "ALT"]), "F"), "CTRL+ALT+F")
    }

    function test_onlyTrueSelectsAModifier() {
        compare(Setup.composeKey({ SUPER: "yes", CTRL: 1, ALT: "true", SHIFT: {} }, "U"), "")
        compare(Setup.composeKey(null, "U"), "")
        compare(Setup.composeKey(undefined, "U"), "")
        compare(Setup.composeKey({}, "U"), "")
        // A modifier that is not exactly true is not held, whatever else is.
        compare(Setup.composeKey({ SUPER: true, CTRL: "yes", ALT: 1, SHIFT: {} }, "U"), "SUPER+U")
    }

    function test_keyProblemNamesTheReason() {
        compare(Setup.keyProblem(mods([]), "U"), "no-modifier")
        compare(Setup.keyProblem(mods(["SHIFT"]), "U"), "no-modifier")
        compare(Setup.keyProblem(mods(["CTRL", "ALT"]), "F5"), "console-switch")
        compare(Setup.keyProblem(mods(["SUPER", "CTRL", "ALT", "SHIFT"]), "F12"), "console-switch")
        compare(Setup.keyProblem(mods(["SUPER"]), ""), "no-key")
        compare(Setup.keyProblem(mods(["SUPER"]), "U"), "")
        compare(Setup.keyProblem(mods(["CTRL"]), "F5"), "")
        compare(Setup.keyProblem(mods(["ALT"]), "F5"), "")
    }

    function test_displayKey() {
        compare(Setup.displayKey("SUPER+CTRL+ALT+U"), "SUPER + CTRL + ALT + U")
        compare(Setup.displayKey("ALT+F4"), "ALT + F4")
        compare(Setup.displayKey("nonsense"), "")
        compare(Setup.displayKey(null), "")
    }

    function test_manualLinesFollowTheKey() {
        var lines = Setup.manualLines("SUPER+CTRL+ALT+U")
        compare(lines[0], "bind = SUPER CTRL ALT, U, exec, /usr/bin/hearthwire-hyprland --toggle")
        compare(lines.length, 5)
        compare(lines[1], "windowrule = float on, match:class ^(hearthwire-hyprland)$")
        compare(lines[2], "windowrule = center on, match:class ^(hearthwire-hyprland)$")
        compare(lines[3], "windowrule = float on, match:class ^(hearthwire-askpass)$")
        compare(lines[4], "windowrule = center on, match:class ^(hearthwire-askpass)$")
        compare(Setup.manualLines("ALT+SHIFT+F12")[0],
                "bind = ALT SHIFT, F12, exec, /usr/bin/hearthwire-hyprland --toggle")
        // A key that is not valid falls back to the default one.
        compare(Setup.manualLines("junk\nx")[0], lines[0])
    }

    // ---- the helper commands --------------------------------------------

    function test_statusCommand() {
        compare(Setup.statusCommand(7), "env HEARTHWIRE_RUN=7 python3 -P -m hearthwire --omarchy-setup status")
        compare(Setup.statusCommand(-1), "")
        compare(Setup.statusCommand(1.5), "")
        compare(Setup.statusCommand("7"), "")
        compare(Setup.statusCommand(2147483649), "")
    }

    function test_setupCommands() {
        var p = "env HEARTHWIRE_RUN=12 python3 -P -m hearthwire --omarchy-setup "
        compare(Setup.setupCommand(12, "add", "keybind", "SUPER+CTRL+ALT+U"), p + "add --keybind --key SUPER+CTRL+ALT+U")
        compare(Setup.setupCommand(12, "add", "autostart", ""), p + "add --autostart")
        compare(Setup.setupCommand(12, "add", "bar", ""), p + "add --bar")
        compare(Setup.setupCommand(12, "remove", "keybind", ""), p + "remove --keybind")
        compare(Setup.setupCommand(12, "remove", "autostart", ""), p + "remove --autostart")
        compare(Setup.setupCommand(12, "remove", "bar", ""), p + "remove --bar")
        // --key only with add --keybind, never anywhere else.
        compare(Setup.setupCommand(12, "add", "autostart", "SUPER+U"), p + "add --autostart")
        compare(Setup.setupCommand(12, "add", "bar", "SUPER+U"), p + "add --bar")
        compare(Setup.setupCommand(12, "remove", "keybind", "SUPER+U"), p + "remove --keybind")
    }

    function test_setupCommandsRefuseWhatIsOff() {
        compare(Setup.setupCommand(12, "add", "keybind", ""), "")
        compare(Setup.setupCommand(12, "add", "keybind", "SUPER+u"), "")
        compare(Setup.setupCommand(12, "add", "keybind", "CTRL+ALT+F2"), "")
        compare(Setup.setupCommand(12, "add", "keybind", "SUPER+U\n"), "")
        compare(Setup.setupCommand(12, "add", "keybind", "SUPER+U --bar"), "")
        compare(Setup.setupCommand(12, "add", "other", ""), "")
        compare(Setup.setupCommand(12, "change", "keybind", "SUPER+U"), "")
        compare(Setup.setupCommand(12, "add; rm", "bar", ""), "")
        compare(Setup.setupCommand(0 / 0, "add", "bar", ""), "")
        compare(Setup.setupCommand(null, "add", "bar", ""), "")
    }

    function test_clearCommand() {
        var p = "env HEARTHWIRE_RUN=3 python3 -P -m hearthwire --agents-panel clear"
        compare(Setup.clearCommand(3, undefined), p)
        compare(Setup.clearCommand(3, null), p)
        compare(Setup.clearCommand(3, []), p + " --keep-providers=none")
        compare(Setup.clearCommand(3, ["claude"]), p + " --keep-providers=claude")
        // Catalog order, each id once, unknown ids dropped.
        compare(Setup.clearCommand(3, ["grok", "claude", "grok", "bogus", "codex"]),
                p + " --keep-providers=claude,codex,grok")
        compare(Setup.clearCommand(3, ["bogus"]), p + " --keep-providers=none")
        compare(Setup.clearCommand(3, "claude"), p)
        compare(Setup.clearCommand(0.5, []), "")
    }

    function test_timeouts() {
        compare(Setup.timeoutMs("add", "bar"), 75000)
        compare(Setup.timeoutMs("remove", "bar"), 60000)
        compare(Setup.timeoutMs("add", "keybind"), 65000)
        compare(Setup.timeoutMs("remove", "keybind"), 65000)
        compare(Setup.timeoutMs("add", "autostart"), 65000)
        compare(Setup.timeoutMs("remove", "autostart"), 65000)
        compare(Setup.timeoutMs("status", ""), 20000)
        compare(Setup.timeoutMs("clear", ""), 20000)
        compare(Setup.timeoutMs("what", "ever"), 65000)
    }

    // ---- reply parsing ---------------------------------------------------

    function test_parseStatusReply() {
        var r = Setup.parseReply(0, statusJson({}))
        compare(r.ok, true)
        compare(r.error, "")
        compare(r.status.omarchy, true)
        compare(r.status.hyprland, "lua")
        compare(r.status.keybind, false)
        compare(r.status.key, null)
        compare(r.status.keyConflict, null)
        compare(r.status.autostart, false)
        compare(r.status.bar, false)
        compare(r.status.barOutdated, false)
        compare(r.status.barOrphan, false)
        compare(r.status.collectors.length, 7)
        compare(r.removed, -1)
    }

    function test_parseInstalledKeyWithConflict() {
        var r = Setup.parseReply(0, statusJson({ keybind: true, key: "SUPER+CTRL+ALT+U", keyConflict: true }))
        compare(r.status.keybind, true)
        compare(r.status.key, "SUPER+CTRL+ALT+U")
        compare(r.status.keyConflict, true)
        r = Setup.parseReply(0, statusJson({ keybind: true, key: "SUPER+CTRL+U", keyConflict: false }))
        compare(r.status.keyConflict, false)
    }

    function test_parseGuardsEveryField() {
        // Missing or wrong-typed fields read as the safe value.
        var r = Setup.parseReply(0, "{\"ok\":true,\"omarchy\":true}")
        compare(r.ok, true)
        compare(r.status.hyprland, "none")
        compare(r.status.keybind, false)
        compare(r.status.key, null)
        compare(r.status.keyConflict, null)
        compare(r.status.autostart, false)
        compare(r.status.bar, null)
        compare(r.status.barOutdated, false)
        compare(r.status.barOrphan, false)
        compare(r.status.collectors, [])
        r = Setup.parseReply(0, statusJson({ hyprland: "wayland", keybind: "yes", key: "super+u", keyConflict: "true",
                                             autostart: 1, bar: "true", barOutdated: "x", barOrphan: null }))
        compare(r.status.hyprland, "none")
        compare(r.status.keybind, false)
        compare(r.status.key, null)
        compare(r.status.keyConflict, null)
        compare(r.status.autostart, false)
        compare(r.status.bar, null)
        compare(r.status.barOutdated, false)
        compare(r.status.barOrphan, false)
        // A key reply of a lua-less hyprland.
        compare(Setup.parseReply(0, statusJson({ hyprland: "conf" })).status.hyprland, "conf")
        compare(Setup.parseReply(0, statusJson({ hyprland: "none" })).status.hyprland, "none")
    }

    function test_parseCollectorsKeepsOnlyCatalogIdsOnce() {
        var r = Setup.parseReply(0, statusJson({ collectors: ["grok", "claude", "bogus", "claude", 5, null, "agy"] }))
        compare(r.status.collectors, ["claude", "grok"])
        compare(Setup.parseReply(0, statusJson({ collectors: "claude" })).status.collectors, [])
    }

    function test_parseSetupErrors() {
        var codes = ["not-omarchy", "unsafe-file", "key-taken", "bad-key", "config-error-restored", "missing-tool",
                     "os-error", "interrupted"]
        for (var i = 0; i < codes.length; i++) {
            var r = Setup.parseReply(0, "{\"ok\":false,\"error\":\"" + codes[i] + "\"}")
            compare(r.ok, false)
            compare(r.error, codes[i])
            compare(r.status, null)
        }
    }

    function test_interruptedIsAPlainError() {
        // Exit 143, with or without the helper's JSON.
        var r = Setup.parseReply(143, "{\"ok\":false,\"error\":\"interrupted\"}")
        compare(r.ok, false)
        compare(r.error, "interrupted")
        r = Setup.parseReply(143, "")
        compare(r.ok, false)
        compare(r.error, "interrupted")
    }

    function test_runnerExitCodes() {
        compare(Setup.parseReply(124, "").error, "timeout")
        compare(Setup.parseReply(127, "").error, "failed")
        compare(Setup.parseReply(1, "").error, "failed")
        compare(Setup.parseReply(2, "{\"ok\":false,\"error\":\"bad-frontend\"}").error, "failed")
        compare(Setup.parseReply(undefined, "").error, "failed")
    }

    function test_unknownOrHostileErrorTextNeverSurvives() {
        var r = Setup.parseReply(0, "{\"ok\":false,\"error\":\"password=hunter2 ~/.ssh\"}")
        compare(r.ok, false)
        compare(r.error, "failed")
        r = Setup.parseReply(0, "{\"ok\":false,\"error\":5}")
        compare(r.error, "failed")
        r = Setup.parseReply(0, "{\"ok\":false}")
        compare(r.error, "failed")
        // Only the code reaches the caller.
        compare(Object.keys(r).sort(), ["error", "ok", "removed", "status"])
    }

    function test_badRepliesAreFailures() {
        var bad = ["", "not json", "[]", "null", "5", "\"ok\"", "{}", "{\"ok\":\"true\"}", "{\"ok\":1}",
                   "{\"ok\":true,\"omarchy\":\"yes\"}"]
        for (var i = 0; i < bad.length; i++) {
            var r = Setup.parseReply(0, bad[i])
            if (bad[i] === "{\"ok\":true,\"omarchy\":\"yes\"}") {
                // ok, but nothing to show: no status.
                compare(r.ok, true)
                compare(r.status, null)
                continue
            }
            compare(r.ok, false, bad[i])
            compare(r.error, "failed", bad[i])
        }
        compare(Setup.parseReply(0, undefined).error, "failed")
        compare(Setup.parseReply(0, 5).error, "failed")
    }

    function test_oversizeReplyIsRefused() {
        var big = "{\"ok\":true,\"omarchy\":true,\"pad\":\"" + new Array(70000).join("a") + "\"}"
        compare(Setup.parseReply(0, big).ok, false)
        compare(Setup.parseReply(0, big).error, "failed")
    }

    function test_parseClearReply() {
        var r = Setup.parseReply(0, "{\"ok\":true,\"removed\":3}")
        compare(r.ok, true)
        compare(r.removed, 3)
        compare(r.status, null)
        compare(Setup.parseReply(0, "{\"ok\":true,\"removed\":0}").removed, 0)
        compare(Setup.parseReply(0, "{\"ok\":true,\"removed\":-4}").removed, -1)
        compare(Setup.parseReply(0, "{\"ok\":true,\"removed\":1.5}").removed, -1)
        compare(Setup.parseReply(0, "{\"ok\":true,\"removed\":\"2\"}").removed, -1)
        compare(Setup.parseReply(0, "{\"ok\":false,\"error\":\"unsafe-file\"}").error, "unsafe-file")
    }

    // ---- derived state ---------------------------------------------------

    function status(over) {
        return Setup.parseReply(0, statusJson(over)).status
    }

    function test_barState() {
        compare(Setup.barState(status({ bar: false })), "off")
        compare(Setup.barState(status({ bar: true })), "on")
        compare(Setup.barState(status({ bar: true, barOutdated: true })), "outdated")
        compare(Setup.barState(status({ bar: null })), "unknown")
        // Our entry is still in Omarchy's list while its files are gone.
        compare(Setup.barState(status({ bar: false, barOrphan: true })), "orphan")
        compare(Setup.barState(status({ bar: null, barOrphan: true })), "orphan")
        compare(Setup.barState(status({ bar: true, barOutdated: true, barOrphan: true })), "orphan")
        compare(Setup.barState(null), "unknown")
    }

    function test_panelDefaultsFromCollectors() {
        var allCovered = Setup.panelDefaults(["claude", "codex", "cursor", "antigravity", "copilot", "devin", "grok"])
        compare(allCovered, { claude: false, codex: false, cursor: false, antigravity: false, copilot: false,
                              devin: false, grok: false })
        compare(Setup.panelDefaults([]), { claude: true, codex: true, cursor: true, antigravity: true, copilot: true,
                                           devin: true, grok: true })
        compare(Setup.panelDefaults(["claude", "grok", "bogus"]),
                { claude: false, codex: true, cursor: true, antigravity: true, copilot: true, devin: true,
                  grok: false })
        compare(Setup.panelDefaults(null).claude, true)
        compare(Object.keys(Setup.panelDefaults(["claude"])).length, 7)
    }

    function test_panelListIsTheSwitchedOnIdsInCatalogOrder() {
        compare(Setup.panelList({ grok: true, claude: true, codex: false }), ["claude", "grok"])
        compare(Setup.panelList({}), [])
        compare(Setup.panelList(null), [])
        compare(Setup.panelList({ bogus: true, devin: true, cursor: "yes" }), ["devin"])
    }

    function test_trackedIds() {
        compare(Setup.trackedIds("[\"codex\",\"claude\"]"), ["claude", "codex"])
        compare(Setup.trackedIds("[]"), [])
        compare(Setup.trackedIds("[\"claude\",\"claude\",\"bogus\"]"), ["claude"])
        // Unreadable: every provider (the plasmoid's own fallback).
        compare(Setup.trackedIds("nonsense"), Setup.CATALOG_IDS)
        compare(Setup.trackedIds(""), Setup.CATALOG_IDS)
        compare(Setup.trackedIds(undefined), Setup.CATALOG_IDS)
        compare(Setup.trackedIds("{\"a\":1}"), Setup.CATALOG_IDS)
    }

    function test_namesAndOrderMatchTheCatalog() {
        compare(Setup.CATALOG_IDS, Catalog.providerIds())
        for (var i = 0; i < Catalog.providers.length; i++)
            compare(Setup.DISPLAY_NAMES[Catalog.providers[i].provider_id], Catalog.providers[i].display_name)
    }
}
