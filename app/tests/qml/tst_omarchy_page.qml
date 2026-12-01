import QtQuick
import QtQuick.Controls
import QtTest

// Task 015 phase C: OmarchyPage.qml, the Omarchy page of the app's Settings.
// The page is driven through its public surface only: the controls (found by
// objectName and clicked), `issued` (the helper commands it started) and
// `finish()` (the DataSource's reply path: the helper itself is the boundary,
// so a test plays its answer). The App singleton is a stand-in that stores
// what the page writes. Reply texts are the contract's (build-1b/1c).
TestCase {
    id: tc
    name: "OmarchyPage"
    width: 700
    height: 3000
    visible: true
    when: windowShown

    readonly property var all7: ["claude", "codex", "cursor", "antigravity", "copilot", "devin", "grok"]

    Component {
        id: toolsComponent
        QtObject {
            property var flags: ({ background: false, agentsPanel: false, tray: false, omarchyBar: false })
            property var providers: ({})
            property string key: ""
            property var log: []
            property bool refuseFlags: false
            // Task 016: App.tray's two properties.
            property QtObject tray: QtObject {
                property bool hostPresent: false
                property bool shown: false
            }
            signal appFlagsChanged()
            function appFlag(name) {
                return flags[name] === true
            }
            function setAppFlag(name, value) {
                log.push("flag " + name + "=" + value)
                if (refuseFlags)
                    return false
                var next = {}
                for (var k in flags)
                    next[k] = flags[k]
                next[name] = value
                flags = next
                appFlagsChanged()
                return true
            }
            function agentsPanelProviders() {
                return providers
            }
            function setAgentsPanelProvider(id, on) {
                log.push("provider " + id + "=" + on)
                var next = {}
                for (var k in providers)
                    next[k] = providers[k]
                next[id] = on
                providers = next
                appFlagsChanged()
                return true
            }
            function keybind() {
                return key !== "" ? key : "SUPER+CTRL+ALT+U"
            }
            function setKeybind(value) {
                log.push("keybind " + value)
                key = value
                appFlagsChanged()
                return true
            }
        }
    }

    SignalSpy {
        id: refreshSpy
        signalName: "usageRefreshRequested"
    }

    function status(over) {
        var o = { ok: true, omarchy: true, hyprland: "lua", keybind: false, key: null, keyConflict: null,
                  autostart: false, bar: false, barOutdated: false, barOrphan: false, collectors: all7 }
        for (var k in over)
            o[k] = over[k]
        return JSON.stringify(o)
    }

    // The page with a stand-in App; the opening status call is answered with `reply`.
    function make(reply, toolsInit) {
        var tools = createTemporaryObject(toolsComponent, tc, toolsInit || {})
        verify(tools !== null)
        var component = Qt.createComponent(Qt.resolvedUrl("../../qml/Hearthwire/App/OmarchyPage.qml"))
        compare(component.status, Component.Ready, component.errorString())
        var page = createTemporaryObject(component, tc, { tools: tools, width: 680, height: 2900 })
        verify(page !== null)
        refreshSpy.target = page
        refreshSpy.clear()
        compare(page.issued.length, 1)
        compare(page.issued[0], "env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --omarchy-setup status")
        if (reply !== undefined)
            answer(page, reply)
        return { page: page, tools: tools }
    }

    function answer(page, reply, exitCode) {
        var name = page.issued[page.issued.length - 1]
        page.finish(name, exitCode === undefined ? 0 : exitCode, reply)
    }

    function control(page, name) {
        var found = findChild(page, name)
        verify(found !== null, "no control " + name)
        return found
    }

    function lastCommand(page) {
        return page.issued[page.issued.length - 1]
    }

    function words(command) {
        return command.replace(/^env HEARTHWIRE_RUN=\d+ python3 -P -m hearthwire /, "")
    }

    function test_opensWithOneStatusCallAndShowsItIsBusy() {
        var m = make()
        compare(m.page.busyItem, "status")
        verify(control(m.page, "busyLabel").visible)
        verify(!control(m.page, "backgroundSwitch").enabled)
        verify(!control(m.page, "keyAdd").enabled)
        compare(m.page.timeLimitMs, 20000)
        answer(m.page, status({}))
        compare(m.page.busyItem, "")
        verify(!control(m.page, "busyLabel").visible)
        compare(m.page.issued.length, 1)
    }

    function test_notOmarchyDisablesWhatNeedsIt() {
        var m = make(status({ omarchy: false, hyprland: "none", collectors: [], bar: null }))
        verify(control(m.page, "statusMessage").visible)
        verify(!control(m.page, "agentsSwitch").enabled)
        verify(!control(m.page, "barAdd").enabled)
        // The app's own switch still works.
        verify(control(m.page, "backgroundSwitch").enabled)
        verify(control(m.page, "manualBox").visible)
    }

    function test_unreadableStatusAsksToCheckAgain() {
        var m = make()
        answer(m.page, "garbage", 0)
        verify(control(m.page, "statusMessage").visible)
        compare(m.page.status, null)
        control(m.page, "checkAgain").click()
        compare(m.page.issued.length, 2)
        compare(words(lastCommand(m.page)), "--omarchy-setup status")
    }

    function test_pickerStartsAtTheDefaultKey() {
        var m = make(status({}))
        verify(control(m.page, "modifierSUPER").checked)
        verify(control(m.page, "modifierCTRL").checked)
        verify(control(m.page, "modifierALT").checked)
        verify(!control(m.page, "modifierSHIFT").checked)
        compare(control(m.page, "keyChoice").currentText, "U")
        compare(control(m.page, "keyPreview").text, "Shortcut: SUPER + CTRL + ALT + U")
        compare(m.page.composedKey, "SUPER+CTRL+ALT+U")
        verify(control(m.page, "keyAdd").visible)
        verify(control(m.page, "keyAdd").enabled)
        verify(!control(m.page, "keyChange").visible)
        verify(!control(m.page, "keyRemove").visible)
    }

    function test_pickerStartsAtTheSavedKeyWhenNothingIsInstalled() {
        var m = make(status({}), { key: "ALT+SHIFT+F12" })
        verify(!control(m.page, "modifierSUPER").checked)
        verify(control(m.page, "modifierALT").checked)
        verify(control(m.page, "modifierSHIFT").checked)
        compare(control(m.page, "keyChoice").currentText, "F12")
    }

    function test_installedKeyWinsOverTheSavedOne() {
        var m = make(status({ keybind: true, key: "SUPER+CTRL+U", keyConflict: false }), { key: "ALT+Q" })
        compare(m.page.composedKey, "SUPER+CTRL+U")
        verify(control(m.page, "keyChange").visible)
        verify(!control(m.page, "keyChange").enabled)
        verify(control(m.page, "keyRemove").visible)
        verify(!control(m.page, "keyAdd").visible)
        verify(!control(m.page, "conflictMessage").visible)
    }

    function test_theKeyIsSentOnlyAfterTheUserClicksAdd() {
        var m = make(status({}))
        compare(m.page.issued.length, 1)
        control(m.page, "keyAdd").click()
        compare(words(lastCommand(m.page)), "--omarchy-setup add --keybind --key SUPER+CTRL+ALT+U")
        compare(m.page.timeLimitMs, 65000)
        // Busy: nothing else can start.
        verify(!control(m.page, "keyAdd").enabled)
        verify(!control(m.page, "barAdd").enabled)
        compare(m.page.perform("add", "bar"), false)
        compare(m.page.issued.length, 2)
        // Not by another route either: a status read or a clear while one runs.
        compare(m.page.refreshStatus(), false)
        compare(m.page.clearRecords([]), false)
        compare(m.page.issued.length, 2)
    }

    function test_addedKeyWithAConflictWarns() {
        var m = make(status({}))
        control(m.page, "keyAdd").click()
        answer(m.page, status({ keybind: true, key: "SUPER+CTRL+ALT+U", keyConflict: true }))
        compare(m.tools.key, "SUPER+CTRL+ALT+U")
        verify(control(m.page, "conflictMessage").visible)
        verify(control(m.page, "conflictMessage").text.indexOf("SUPER + CTRL + ALT + U") >= 0)
        verify(control(m.page, "conflictMessage").text.indexOf("Pick another key") >= 0)
        verify(control(m.page, "keyChange").visible)
        verify(!control(m.page, "keyChange").enabled)
        verify(control(m.page, "keyRemove").visible)
        compare(m.page.messageIsError, false)
    }

    function test_pickingAnotherKeyChangesIt() {
        var m = make(status({ keybind: true, key: "SUPER+CTRL+ALT+U", keyConflict: true }))
        control(m.page, "modifierALT").click()
        compare(m.page.composedKey, "SUPER+CTRL+U")
        verify(control(m.page, "keyChange").enabled)
        control(m.page, "keyChange").click()
        compare(words(lastCommand(m.page)), "--omarchy-setup add --keybind --key SUPER+CTRL+U")
        answer(m.page, status({ keybind: true, key: "SUPER+CTRL+U", keyConflict: false }))
        compare(m.tools.key, "SUPER+CTRL+U")
        verify(!control(m.page, "conflictMessage").visible)
        compare(m.page.composedKey, "SUPER+CTRL+U")
    }

    function test_listPicksAKey() {
        var m = make(status({}))
        var combo = control(m.page, "keyChoice")
        compare(combo.count, 48)
        combo.activated(combo.find("F5"))
        // SUPER+CTRL+ALT+F5 is the console switch: no key until one is let go.
        compare(m.page.composedKey, "")
        control(m.page, "modifierCTRL").click()
        compare(m.page.composedKey, "SUPER+ALT+F5")
        control(m.page, "modifierALT").click()
        compare(m.page.composedKey, "SUPER+F5")
        control(m.page, "modifierSHIFT").click()
        compare(m.page.composedKey, "SUPER+SHIFT+F5")
    }

    function test_noChoiceThePickerCanMakeEmitsAnInvalidKey() {
        var m = make(status({}))
        var names = ["SUPER", "CTRL", "ALT", "SHIFT"]
        var combo = control(m.page, "keyChoice")
        var pattern = /^(SUPER\+)?(CTRL\+)?(ALT\+)?(SHIFT\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])$/
        var sent = 0
        var refused = 0
        // Every modifier set with a sample of keys: letters, a digit, F1, F5, F12.
        var keys = ["A", "Z", "0", "9", "F1", "F5", "F12", "F"]
        for (var bits = 0; bits < 16; bits++) {
            for (var n = 0; n < 4; n++) {
                var box = control(m.page, "modifier" + names[n])
                if (box.checked !== !!(bits & (1 << n)))
                    box.click()
            }
            for (var k = 0; k < keys.length; k++) {
                combo.activated(combo.find(keys[k]))
                var add = control(m.page, "keyAdd")
                var before = m.page.issued.length
                add.click()
                if (m.page.issued.length === before) {
                    refused++
                    verify(!add.enabled)
                    continue
                }
                sent++
                var parts = lastCommand(m.page).split(" ")
                var key = parts[parts.length - 1]
                verify(pattern.test(key), "sent " + key)
                verify(/SUPER|CTRL|ALT/.test(key), "no modifier: " + key)
                verify(!/CTRL\+ALT.*F([1-9]|1[0-2])$/.test(key), "console switch: " + key)
                // Answer with an error so the next click is possible.
                answer(m.page, "{\"ok\":false,\"error\":\"key-taken\"}")
                answer(m.page, status({}))
            }
        }
        // 16 sets x 8 keys = 128; refused: 2 sets without SUPER/CTRL/ALT x 8 = 16,
        // CTRL+ALT sets (4) with F1, F5, F12 = 12; "F" alone is fine: 128 - 16 - 12 = 100.
        compare(sent, 100)
        compare(refused, 28)
    }

    function test_withoutAModifierTheKeyIsRefusedWithAReason() {
        var m = make(status({}))
        control(m.page, "modifierSUPER").click()
        control(m.page, "modifierCTRL").click()
        control(m.page, "modifierALT").click()
        compare(m.page.composedKey, "")
        verify(!control(m.page, "keyAdd").enabled)
        compare(control(m.page, "keyPreview").text, "Tick at least one of SUPER, CTRL or ALT.")
        control(m.page, "modifierSHIFT").click()
        verify(!control(m.page, "keyAdd").enabled)
        compare(control(m.page, "keyPreview").text, "Tick at least one of SUPER, CTRL or ALT.")
    }

    function test_theConsoleSwitchIsRefusedWithAReason() {
        var m = make(status({}))
        var combo = control(m.page, "keyChoice")
        combo.activated(combo.find("F3"))
        compare(m.page.composedKey, "")
        verify(!control(m.page, "keyAdd").enabled)
        compare(control(m.page, "keyPreview").text, "CTRL + ALT with F1 to F12 switches the text console. Pick another key.")
        control(m.page, "modifierCTRL").click()
        compare(m.page.composedKey, "SUPER+ALT+F3")
        verify(control(m.page, "keyAdd").enabled)
    }

    function test_keyTakenChangesNothing() {
        var m = make(status({}))
        control(m.page, "keyAdd").click()
        answer(m.page, "{\"ok\":false,\"error\":\"key-taken\"}")
        compare(m.page.messageIsError, true)
        compare(m.page.messageText, "That key is already used by Omarchy or Hyprland. Pick another key. Nothing was changed.")
        compare(m.tools.key, "")
        // The truth is read again.
        compare(words(lastCommand(m.page)), "--omarchy-setup status")
        answer(m.page, status({}))
        compare(m.page.status.keybind, false)
        compare(m.page.messageText.length > 0, true)
    }

    function test_removeKey() {
        var m = make(status({ keybind: true, key: "SUPER+CTRL+U", keyConflict: false }))
        control(m.page, "keyRemove").click()
        compare(words(lastCommand(m.page)), "--omarchy-setup remove --keybind")
        answer(m.page, status({}))
        verify(control(m.page, "keyAdd").visible)
        verify(!control(m.page, "keyRemove").visible)
    }

    function test_errorSentencesAreFixedAndPlain() {
        var cases = {
            "not-omarchy": "This doesn't look like Omarchy with a Lua Hyprland config, so nothing was changed.",
            "bad-key": "That key isn't allowed. Pick another one. Nothing was changed.",
            "config-error-restored": "Hyprland reported an error with the new setup, so your old config was put back. Nothing was changed.",
            "missing-tool": "A program that is needed (hyprctl or omarchy) wasn't found. Nothing was changed.",
            "os-error": "Hearthwire couldn't finish this change (a file couldn't be written, Hyprland did not load it, or time ran out). It was undone where possible, so check the state shown here.",
            "interrupted": "The change was stopped before it finished. What it had done was undone."
        }
        for (var code in cases) {
            var m = make(status({}))
            control(m.page, "keyAdd").click()
            answer(m.page, "{\"ok\":false,\"error\":\"" + code + "\"}")
            compare(m.page.messageText, cases[code], code)
            verify(control(m.page, "problemMessage").visible, code)
        }
    }

    function test_removeOsErrorSaysTheRemoveRan() {
        var m = make(status({ keybind: true, key: "SUPER+CTRL+U", keyConflict: false }))
        control(m.page, "keyRemove").click()
        answer(m.page, "{\"ok\":false,\"error\":\"os-error\"}")
        compare(m.page.messageText, "Hearthwire couldn't finish the remove. Some of it may be done, or nothing was changed. Check the state shown here.")
        compare(m.page.messageIsError, true)
    }

    function test_removeInterruptedSaysItMayBeDone() {
        var m = make(status({ keybind: true, key: "SUPER+CTRL+U", keyConflict: false }))
        control(m.page, "keyRemove").click()
        answer(m.page, "{\"ok\":false,\"error\":\"interrupted\"}", 143)
        compare(m.page.messageText, "The remove was stopped. It may already be done. Check the state shown here.")
        verify(m.page.messageText.indexOf("undone") < 0)
    }

    function test_interruptedExit143IsAPlainError() {
        var m = make(status({}))
        control(m.page, "keyAdd").click()
        answer(m.page, "", 143)
        compare(m.page.messageText, "The change was stopped before it finished. What it had done was undone.")
        compare(m.page.messageIsError, true)
        answer(m.page, status({}))
        control(m.page, "keyAdd").click()
        answer(m.page, "{\"ok\":false,\"error\":\"interrupted\"}", 143)
        compare(m.page.messageText, "The change was stopped before it finished. What it had done was undone.")
    }

    function test_helperTextNeverReachesThePage() {
        var m = make(status({}))
        control(m.page, "keyAdd").click()
        answer(m.page, "{\"ok\":false,\"error\":\"token=sk-secret-123 ~/.ssh/id_rsa\",\"detail\":\"hunter2\"}")
        compare(m.page.messageText, "That didn't work. Check the state shown here, then try again.")
        verify(m.page.messageText.indexOf("secret") < 0 && m.page.messageText.indexOf("hunter2") < 0)
        answer(m.page, status({}))
        control(m.page, "keyAdd").click()
        answer(m.page, "stderr: password=hunter2", 1)
        verify(m.page.messageText.indexOf("hunter2") < 0)
    }

    function test_unsafeFileNamesWhatToDeleteByHand() {
        var m = make(status({ bar: true, autostart: true, keybind: true, key: "SUPER+U", keyConflict: false }))
        control(m.page, "barRemove").click()
        answer(m.page, "{\"ok\":false,\"error\":\"unsafe-file\"}")
        verify(m.page.messageText.indexOf("~/.config/omarchy/plugins/hearthwire-usage") >= 0)
        verify(m.page.messageText.indexOf("omarchy plugin disable hearthwire.usage") >= 0)
        answer(m.page, status({ bar: true, autostart: true, keybind: true, key: "SUPER+U", keyConflict: false }))
        control(m.page, "keyRemove").click()
        answer(m.page, "{\"ok\":false,\"error\":\"unsafe-file\"}")
        verify(m.page.messageText.indexOf("~/.config/hypr/hearthwire.lua") >= 0)
        verify(m.page.messageText.indexOf("~/.config/hypr/hyprland.lua") >= 0)
        answer(m.page, status({ bar: true, autostart: true, keybind: true, key: "SUPER+U", keyConflict: false }))
        m.tools.setAppFlag("background", true)
        control(m.page, "loginSwitch").click()
        answer(m.page, "{\"ok\":false,\"error\":\"unsafe-file\"}")
        verify(m.page.messageText.indexOf("~/.config/autostart/hearthwire-hyprland.desktop") >= 0)
    }

    function test_notOmarchyReplyShowsTheManualLines() {
        var m = make(status({ hyprland: "conf" }))
        verify(control(m.page, "manualBox").visible)
        verify(!control(m.page, "keyAdd").visible)
        var lines = control(m.page, "manualLines").text.split("\n")
        compare(lines[0], "bind = SUPER CTRL ALT, U, exec, /usr/bin/hearthwire-hyprland --toggle")
        compare(lines.length, 5)
        verify(control(m.page, "manualLines").readOnly)
        // The lines follow the picked key.
        control(m.page, "modifierSHIFT").click()
        compare(control(m.page, "manualLines").text.split("\n")[0],
                "bind = SUPER CTRL ALT SHIFT, U, exec, /usr/bin/hearthwire-hyprland --toggle")
        var lua = make(status({}))
        verify(!control(lua.page, "manualBox").visible)
    }

    // ---- background and login ------------------------------------------------

    function test_backgroundSwitchWritesTheFlag() {
        var m = make(status({}))
        var sw = control(m.page, "backgroundSwitch")
        verify(!sw.checked)
        verify(!control(m.page, "loginSwitch").enabled)
        sw.click()
        compare(m.tools.flags.background, true)
        verify(sw.checked)
        verify(control(m.page, "loginSwitch").enabled)
        compare(m.page.issued.length, 1)
        // The hint says how to quit.
        verify(control(m.page, "backgroundHint").text.indexOf("To quit, turn this off, then close the window.") >= 0)
    }

    function test_loginNeedsTheBackgroundAndRunsTheHelper() {
        var m = make(status({}), { flags: { background: true, agentsPanel: false, tray: false, omarchyBar: false } })
        var login = control(m.page, "loginSwitch")
        verify(login.enabled)
        login.click()
        compare(words(lastCommand(m.page)), "--omarchy-setup add --autostart")
        answer(m.page, status({ autostart: true }))
        verify(login.checked)
        login.click()
        compare(words(lastCommand(m.page)), "--omarchy-setup remove --autostart")
        answer(m.page, status({ autostart: false }))
        verify(!login.checked)
    }

    function test_backgroundOffAlsoRemovesTheLoginStart() {
        var m = make(status({ autostart: true }), { flags: { background: true, agentsPanel: false, tray: false, omarchyBar: false } })
        control(m.page, "backgroundSwitch").click()
        compare(m.tools.flags.background, false)
        compare(words(lastCommand(m.page)), "--omarchy-setup remove --autostart")
        answer(m.page, status({ autostart: false }))
        verify(!control(m.page, "loginSwitch").checked)
        verify(!control(m.page, "loginSwitch").enabled)
    }

    function test_backgroundOffWithoutLoginStartRunsNothing() {
        var m = make(status({ autostart: false }), { flags: { background: true, agentsPanel: false, tray: false, omarchyBar: false } })
        control(m.page, "backgroundSwitch").click()
        compare(m.page.issued.length, 1)
    }

    function test_aRefusedFlagWriteIsShown() {
        var m = make(status({}), { refuseFlags: true })
        control(m.page, "backgroundSwitch").click()
        compare(m.page.messageText, "That setting couldn't be saved.")
        verify(!control(m.page, "backgroundSwitch").checked)
    }

    // ---- tray icon (task 016) ------------------------------------------------

    readonly property string trayHostHint: "The icon's menu can show or hide the window, refresh, open Settings and quit. Needs Keep running in the background."
    readonly property string trayNoHostHint: "No system tray is running, so there is no icon. Omarchy's bar has a tray; on plain Hyprland, add one to your bar."
    readonly property var backgroundOnFlags: ({ background: true, agentsPanel: false, tray: false, omarchyBar: false })

    function test_traySwitchIsDisabledWithoutAHost() {
        var m = make(status({}), { flags: backgroundOnFlags })
        var sw = control(m.page, "traySwitch")
        verify(sw.visible)
        verify(!sw.enabled)
        compare(control(m.page, "trayHint").text, trayNoHostHint)
        // A host comes up: enabled, the other hint.
        m.tools.tray.hostPresent = true
        verify(sw.enabled)
        compare(control(m.page, "trayHint").text, trayHostHint)
    }

    function test_traySwitchIsDisabledWithTheBackgroundOff() {
        var m = make(status({}))
        m.tools.tray.hostPresent = true
        var sw = control(m.page, "traySwitch")
        verify(sw.visible)
        verify(!sw.enabled)
        compare(control(m.page, "trayHint").text, trayHostHint)
        control(m.page, "backgroundSwitch").click()
        verify(sw.enabled)
    }

    // review-2 L4: the host went away while the tray is on: still enabled,
    // so it can be turned off; once off it greys out until a host returns.
    function test_anOnTraySwitchCanBeTurnedOffWithoutAHost() {
        var m = make(status({}), { flags: { background: true, agentsPanel: false, tray: true, omarchyBar: false } })
        var sw = control(m.page, "traySwitch")
        verify(sw.checked)
        verify(sw.enabled)
        compare(control(m.page, "trayHint").text, trayNoHostHint)
        sw.click()
        compare(m.tools.flags.tray, false)
        verify(!sw.checked)
        verify(!sw.enabled)
    }

    function test_traySwitchWritesTheFlag() {
        var m = make(status({}), { flags: backgroundOnFlags })
        m.tools.tray.hostPresent = true
        var sw = control(m.page, "traySwitch")
        verify(!sw.checked)
        sw.click()
        compare(m.tools.flags.tray, true)
        verify(sw.checked)
        sw.click()
        compare(m.tools.flags.tray, false)
        verify(!sw.checked)
        // Nothing of the helper runs for it.
        compare(m.page.issued.length, 1)
    }

    function test_backgroundOffAlsoTurnsTheTrayOff() {
        var m = make(status({}), { flags: { background: true, agentsPanel: false, tray: true, omarchyBar: false } })
        m.tools.tray.hostPresent = true
        verify(control(m.page, "traySwitch").checked)
        control(m.page, "backgroundSwitch").click()
        compare(m.tools.flags.background, false)
        compare(m.tools.flags.tray, false)
        verify(m.tools.log.indexOf("flag tray=false") >= 0)
        verify(!control(m.page, "traySwitch").checked)
        verify(!control(m.page, "traySwitch").enabled)
        // Turning the background on again does not bring the tray back.
        control(m.page, "backgroundSwitch").click()
        compare(m.tools.flags.tray, false)
    }

    function test_trayCannotBeTurnedOnWithoutTheBackground() {
        var m = make(status({}))
        m.tools.tray.hostPresent = true
        m.page.setTray(true)
        compare(m.tools.flags.tray, false)
        compare(m.tools.log.length, 0)
    }

    function test_backgroundHintNamesTheTrayWhenTheIconIsShown() {
        var m = make(status({}), { flags: { background: true, agentsPanel: false, tray: true, omarchyBar: false } })
        var hint = control(m.page, "backgroundHint")
        compare(hint.text, "Closing the window hides it and the app keeps refreshing your usage. Open it again with the shortcut or the launcher. To quit, turn this off, then close the window.")
        m.tools.tray.hostPresent = true
        m.tools.tray.shown = true
        compare(hint.text, "Closing the window hides it and the app keeps refreshing your usage. Open it again with the shortcut, the launcher or the tray icon. To quit, choose Quit in the tray icon's menu.")
        m.tools.tray.shown = false
        verify(hint.text.indexOf("To quit, turn this off, then close the window.") >= 0)
    }

    function test_aPageWithoutATrayStillWorks() {
        var m = make(status({}), { flags: backgroundOnFlags, tray: null })
        verify(!control(m.page, "traySwitch").enabled)
        compare(control(m.page, "trayHint").text, trayNoHostHint)
        control(m.page, "backgroundSwitch").click()
        compare(m.tools.flags.background, false)
    }

    // ---- Agents panel -------------------------------------------------------------

    function test_agentsPanelFirstTimeWritesPerProviderDefaults() {
        // Omarchy 4.5 covers all seven: every switch starts off, written explicitly.
        var m = make(status({}))
        for (var i = 0; i < all7.length; i++) {
            verify(!control(m.page, "providerSwitch_" + all7[i]).enabled)
            verify(control(m.page, "providerNote_" + all7[i]).visible)
        }
        control(m.page, "agentsSwitch").click()
        compare(m.tools.flags.agentsPanel, true)
        compare(m.tools.providers, { claude: false, codex: false, cursor: false, antigravity: false,
                                     copilot: false, devin: false, grok: false })
        compare(refreshSpy.count, 1)
        for (var j = 0; j < all7.length; j++) {
            verify(control(m.page, "providerSwitch_" + all7[j]).enabled)
            verify(!control(m.page, "providerSwitch_" + all7[j]).checked)
        }
        // Nothing for the helper yet: no records exist until a usage run.
        compare(m.page.issued.length, 1)
    }

    function test_agentsPanelDefaultsFollowTheCollectors() {
        var m = make(status({ collectors: ["claude", "codex"] }))
        control(m.page, "agentsSwitch").click()
        compare(m.tools.providers, { claude: false, codex: false, cursor: true, antigravity: true,
                                     copilot: true, devin: true, grok: true })
        verify(control(m.page, "providerNote_claude").visible)
        verify(!control(m.page, "providerNote_cursor").visible)
        verify(control(m.page, "providerSwitch_cursor").checked)
        compare(control(m.page, "providerNote_claude").text,
                "Omarchy already shows Claude Code; turn on to add Hearthwire's reading next to it.")
    }

    function test_agentsPanelWithNoCollectorsSwitchesAllOn() {
        var m = make(status({ collectors: [] }))
        control(m.page, "agentsSwitch").click()
        compare(m.tools.providers, { claude: true, codex: true, cursor: true, antigravity: true,
                                     copilot: true, devin: true, grok: true })
    }

    function test_anEarlierChoiceStaysWhenTheFeatureComesBackOn() {
        var m = make(status({ collectors: [] }), { providers: { claude: false, grok: true } })
        control(m.page, "agentsSwitch").click()
        compare(m.tools.providers.claude, false)
        compare(m.tools.providers.grok, true)
        compare(m.tools.providers.codex, true)
    }

    function test_oneProviderOffKeepsTheOthers() {
        var m = make(status({ collectors: [] }), { providers: { claude: true, codex: true, cursor: false, antigravity: false,
                                                               copilot: false, devin: false, grok: true },
                                                    flags: { background: false, agentsPanel: true, tray: false, omarchyBar: false } })
        control(m.page, "providerSwitch_codex").click()
        compare(words(lastCommand(m.page)), "--agents-panel clear --keep-providers=claude,grok")
        compare(m.page.timeLimitMs, 20000)
        // Still on while its record is being removed.
        compare(m.tools.providers.codex, true)
        verify(control(m.page, "providerSwitch_codex").checked)
        answer(m.page, "{\"ok\":true,\"removed\":1}")
        compare(m.tools.providers.codex, false)
        compare(m.page.messageIsError, false)
        compare(m.page.issued.length, 2)
        // The last one off: keep none.
        control(m.page, "providerSwitch_claude").click()
        answer(m.page, "{\"ok\":true,\"removed\":1}")
        control(m.page, "providerSwitch_grok").click()
        compare(words(lastCommand(m.page)), "--agents-panel clear --keep-providers=none")
    }

    function test_aFailedProviderClearKeepsTheSwitchOnAndCanBeRetried() {
        var m = make(status({ collectors: [] }), { providers: { claude: true, grok: true },
                                                    flags: { background: false, agentsPanel: true, tray: false, omarchyBar: false } })
        control(m.page, "providerSwitch_claude").click()
        answer(m.page, "{\"ok\":false,\"error\":\"unsafe-file\"}")
        compare(m.page.messageIsError, true)
        compare(m.tools.providers.claude, true)
        answer(m.page, status({ collectors: [] }))
        verify(control(m.page, "providerSwitch_claude").checked)
        control(m.page, "providerSwitch_claude").click()
        compare(words(lastCommand(m.page)), "--agents-panel clear --keep-providers=grok")
        answer(m.page, "{\"ok\":true,\"removed\":1}")
        compare(m.tools.providers.claude, false)
        verify(!control(m.page, "providerSwitch_claude").checked)
        compare(m.tools.providers.grok, true)
    }

    function test_oneProviderOnAsksForARefresh() {
        var m = make(status({ collectors: [] }), { providers: { claude: false },
                                                    flags: { background: false, agentsPanel: true, tray: false, omarchyBar: false } })
        control(m.page, "providerSwitch_claude").click()
        compare(m.tools.providers.claude, true)
        compare(refreshSpy.count, 1)
        compare(m.page.issued.length, 1)
    }

    function test_featureOffClearsFirstAndSwitchesOffOnlyAfterwards() {
        var m = make(status({}), { providers: { claude: true },
                                    flags: { background: false, agentsPanel: true, tray: false, omarchyBar: false } })
        control(m.page, "agentsSwitch").click()
        compare(words(lastCommand(m.page)), "--agents-panel clear")
        // Still on while the records are being removed.
        compare(m.tools.flags.agentsPanel, true)
        verify(control(m.page, "agentsSwitch").checked)
        answer(m.page, "{\"ok\":true,\"removed\":2}")
        compare(m.tools.flags.agentsPanel, false)
        verify(!control(m.page, "agentsSwitch").checked)
        verify(!control(m.page, "providerSwitch_claude").enabled)
    }

    function test_clearFailureKeepsTheFeatureOnAndCanBeRetried() {
        var m = make(status({}), { flags: { background: false, agentsPanel: true, tray: false, omarchyBar: false } })
        control(m.page, "agentsSwitch").click()
        answer(m.page, "{\"ok\":false,\"error\":\"unsafe-file\"}")
        compare(m.page.messageIsError, true)
        verify(m.page.messageText.indexOf("~/.local/state/omarchy/agents/usage") >= 0)
        compare(m.tools.flags.agentsPanel, true)
        answer(m.page, status({}))
        verify(control(m.page, "agentsSwitch").checked)
        control(m.page, "agentsSwitch").click()
        compare(words(lastCommand(m.page)), "--agents-panel clear")
        answer(m.page, "{\"ok\":true,\"removed\":1}")
        compare(m.tools.flags.agentsPanel, false)
    }

    function test_featureAndProvidersCanBeTurnedOffWithoutAReadableStatus() {
        var m = make(undefined, { providers: { claude: true, grok: true },
                                   flags: { background: false, agentsPanel: true, tray: false, omarchyBar: false } })
        answer(m.page, "garbage")
        compare(m.page.status, null)
        verify(control(m.page, "agentsSwitch").enabled)
        verify(control(m.page, "providerSwitch_claude").enabled)
        // Off still works; a provider that is off cannot be turned on.
        control(m.page, "providerSwitch_claude").click()
        compare(words(lastCommand(m.page)), "--agents-panel clear --keep-providers=grok")
        answer(m.page, "{\"ok\":true,\"removed\":1}")
        verify(!control(m.page, "providerSwitch_claude").enabled)
        control(m.page, "agentsSwitch").click()
        compare(words(lastCommand(m.page)), "--agents-panel clear")
        answer(m.page, "{\"ok\":true,\"removed\":1}")
        compare(m.tools.flags.agentsPanel, false)
        // Turning on needs Omarchy: the switch does nothing without it.
        verify(!control(m.page, "agentsSwitch").enabled)
        m.page.setAgentsPanel(true)
        compare(m.tools.flags.agentsPanel, false)
    }

    function test_agentsHintSaysWhereSwitchesStartOff() {
        var m = make(status({}))
        compare(control(m.page, "agentsHint").text.indexOf("every switch starts off"), -1)
        verify(control(m.page, "agentsHint").text.indexOf("starts off where Omarchy already shows that provider") >= 0)
    }

    // ---- the bar --------------------------------------------------------------------

    function test_addBarHasASixtySecondLimitAndRefreshesOnce() {
        var m = make(status({}))
        verify(control(m.page, "barAdd").visible)
        verify(!control(m.page, "barRemove").visible)
        verify(!control(m.page, "barUpdate").visible)
        control(m.page, "barAdd").click()
        compare(words(lastCommand(m.page)), "--omarchy-setup add --bar")
        compare(m.page.timeLimitMs, 75000)
        compare(control(m.page, "busyLabel").text, "Installing the bar module. This can take a minute or more.")
        compare(m.tools.flags.omarchyBar, false)
        answer(m.page, status({ bar: true }))
        compare(m.tools.flags.omarchyBar, true)
        compare(refreshSpy.count, 1)
        verify(!control(m.page, "barAdd").visible)
        verify(control(m.page, "barRemove").visible)
        compare(control(m.page, "barNote").text, "The bar module is installed. It shows your highest usage in Omarchy's bar.")
    }

    function test_aFailedAddBarAsksForNoRefreshAndKeepsTheFlagOff() {
        var m = make(status({}))
        control(m.page, "barAdd").click()
        answer(m.page, "{\"ok\":false,\"error\":\"os-error\"}")
        compare(m.tools.flags.omarchyBar, false)
        compare(refreshSpy.count, 0)
        compare(m.page.messageIsError, true)
    }

    function test_updateIsAddBarAgain() {
        var m = make(status({ bar: true, barOutdated: true }), { flags: { background: true, agentsPanel: false, tray: false, omarchyBar: true } })
        verify(control(m.page, "barUpdate").visible)
        verify(!control(m.page, "barAdd").visible)
        verify(control(m.page, "barRemove").visible)
        control(m.page, "barUpdate").click()
        compare(words(lastCommand(m.page)), "--omarchy-setup add --bar")
        compare(m.page.timeLimitMs, 75000)
        answer(m.page, status({ bar: true, barOutdated: false }))
        verify(!control(m.page, "barUpdate").visible)
        compare(m.tools.flags.omarchyBar, true)
        compare(refreshSpy.count, 1)
    }

    function test_removeBarTurnsTheFlagOff() {
        var m = make(status({ bar: true }), { flags: { background: true, agentsPanel: false, tray: false, omarchyBar: true } })
        control(m.page, "barRemove").click()
        compare(words(lastCommand(m.page)), "--omarchy-setup remove --bar")
        // Off at once, so no usage run writes the bar file again meanwhile.
        compare(m.tools.flags.omarchyBar, false)
        answer(m.page, status({ bar: false }))
        compare(m.tools.flags.omarchyBar, false)
        verify(control(m.page, "barAdd").visible)
        verify(!control(m.page, "barRemove").visible)
    }

    function failedRemove(statusAfter) {
        var m = make(status({ bar: true }), { flags: { background: true, agentsPanel: false, tray: false, omarchyBar: true } })
        control(m.page, "barRemove").click()
        compare(m.page.timeLimitMs, 60000)
        compare(m.tools.flags.omarchyBar, false)
        answer(m.page, "{\"ok\":false,\"error\":\"unsafe-file\"}")
        verify(m.page.messageText.indexOf("~/.config/omarchy/plugins/hearthwire-usage") >= 0)
        // Not guessed: it waits for the status.
        compare(m.tools.flags.omarchyBar, false)
        compare(words(lastCommand(m.page)), "--omarchy-setup status")
        answer(m.page, status(statusAfter))
        return m
    }

    function test_aFailedRemoveBarKeepsTheFlagWhenTheModuleIsStillThere() {
        compare(failedRemove({ bar: true }).tools.flags.omarchyBar, true)
        compare(failedRemove({ bar: true, barOutdated: true }).tools.flags.omarchyBar, true)
    }

    function test_aFailedRemoveBarLeavesTheFlagOffWhenTheModuleIsGone() {
        compare(failedRemove({ bar: false }).tools.flags.omarchyBar, false)
        compare(failedRemove({ bar: false, barOrphan: true }).tools.flags.omarchyBar, false)
    }

    function test_aFailedRemoveBarWithAnUnclearStateKeepsTheFlagOffAndExplains() {
        var m = failedRemove({ bar: null })
        compare(m.tools.flags.omarchyBar, false)
        verify(control(m.page, "barNote").text.indexOf("can't tell if the bar module is installed") > 0)
    }

    function test_theFlagWaitsForAStatusThatCouldNotBeRead() {
        var m = make(status({ bar: true }), { flags: { background: true, agentsPanel: false, tray: false, omarchyBar: true } })
        control(m.page, "barRemove").click()
        answer(m.page, "{\"ok\":false,\"error\":\"os-error\"}")
        answer(m.page, "garbage")
        compare(m.tools.flags.omarchyBar, false)
        control(m.page, "checkAgain").click()
        answer(m.page, status({ bar: true }))
        compare(m.tools.flags.omarchyBar, true)
    }

    function test_theBarNeedsTheBackgroundToStayCurrent() {
        var m = make(status({}))
        verify(control(m.page, "barBackgroundHint").visible)
        control(m.page, "backgroundSwitch").click()
        verify(!control(m.page, "barBackgroundHint").visible)
    }

    function test_orphanIsExplainedInPlainWords() {
        var m = make(status({ bar: false, barOrphan: true }))
        var note = control(m.page, "barNote").text
        verify(note.indexOf("Omarchy still lists the Hearthwire bar module, but its files are gone.") === 0)
        verify(note.indexOf("never edits Omarchy's shell.json") > 0)
        verify(note.indexOf("press Add bar module and then Remove") > 0)
        verify(control(m.page, "barAdd").visible)
        verify(control(m.page, "barRemove").visible)
    }

    function test_unknownBarStateIsExplained() {
        var m = make(status({ bar: null }))
        var note = control(m.page, "barNote").text
        verify(note.indexOf("can't tell if the bar module is installed") > 0)
        verify(note.indexOf("~/.config/omarchy/plugins/hearthwire-usage") > 0)
        verify(control(m.page, "barAdd").visible)
        verify(control(m.page, "barRemove").visible)
    }

    function test_aStuckCallIsStoppedAtItsLimitWithAPlainError() {
        var m = make(status({}))
        control(m.page, "barAdd").click()
        compare(m.page.busyItem, "bar")
        m.page.timedOut()
        // The state is read again.
        compare(m.page.busyItem, "status")
        compare(m.page.messageText, "This took too long and was stopped. Check the state shown here, then try again.")
        // A late answer of the stopped call is ignored.
        var stopped = m.page.issued[1]
        m.page.finish(stopped, 0, status({ bar: true }))
        compare(m.page.status.bar, false)
        compare(m.tools.flags.omarchyBar, false)
        compare(words(lastCommand(m.page)), "--omarchy-setup status")
    }

    function test_theTrackedProvidersGetASwitchEach() {
        var m = make(status({}))
        for (var i = 0; i < all7.length; i++)
            verify(control(m.page, "providerSwitch_" + all7[i]) !== null)
    }

    function test_everyCommandIsTheHelperAndAUniqueSource() {
        var m = make(status({}))
        control(m.page, "keyAdd").click()
        answer(m.page, "{\"ok\":false,\"error\":\"key-taken\"}")
        answer(m.page, status({}))
        var seen = {}
        for (var i = 0; i < m.page.issued.length; i++) {
            var command = m.page.issued[i]
            verify(/^env HEARTHWIRE_RUN=\d+ python3 -P -m hearthwire --(omarchy-setup|agents-panel) [a-z -]*[A-Za-z+]*$/.test(command), command)
            verify(seen[command] === undefined, "duplicate " + command)
            seen[command] = true
        }
    }
}
