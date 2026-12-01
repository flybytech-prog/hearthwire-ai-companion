import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import Hearthwire.Compat.Kirigami as Kirigami
import Hearthwire.Compat.Plasmoid
import Hearthwire.Compat.Plasma5Support as Plasma5Support
import "OmarchySetup.js" as Setup

// The Omarchy page of the app's Settings (task 015 phase C), the category
// before About. It has no cfg_ properties, so opening it never enables Apply
// and leaving it never asks: every control acts at once.
// - The app's own settings (settings.json "app": background, agentsPanel,
//   tray, omarchyBar, the per-provider switches, the keybind) go through `tools`
//   (the App singleton: appFlag/setAppFlag, agentsPanelProviders/
//   setAgentsPanelProvider, keybind/setKeybind).
// - Everything on disk is the helper's: `--omarchy-setup status|add|remove`
//   and `--agents-panel clear`, run through the app's DataSource (only the
//   helper can run). One call at a time (`busyItem`); each has its own time
//   limit (OmarchySetup.timeoutMs) and is stopped when it runs out.
// - The truth about what is installed is the helper's status reply, read
//   when the page opens and after every call. Its text is never shown: an
//   error is one of the fixed codes, each with its own sentence below.
// - The key picker (modifier boxes and a list of keys) can only make keys
//   the grammar allows (OmarchySetup.composeKey); nothing is typed.
// - Tests drive the page through `finish()` (the DataSource's reply path);
//   `issued` lists the commands it has started.
// i18n() is the app's context property (LocalizedContext), which the linter
// can't see.
// qmllint disable unqualified
Item {
    id: page

    property string title
    // The App singleton (a stand-in in the tests).
    property var tools: null

    // A usage refresh is wanted: after a bar module was added or updated and
    // after Agents-panel switches were turned on, so their files appear now.
    signal usageRefreshRequested()

    // The reduced reply of the last status call (OmarchySetup.parseReply), or null.
    property var status: null
    property bool statusFailed: false
    // "" while idle, else the item of the running call: keybind, autostart,
    // bar, agents or status.
    property string busyItem: ""
    property string busyOp: ""
    // The last problem or note, as a sentence.
    property string messageText: ""
    property bool messageIsError: false

    // The app's own settings, read through `tools`.
    property bool backgroundOn: false
    // Task 016: settings.json app.tray, and the tray itself (tools.tray:
    // hostPresent, shown; null without one).
    property bool trayOn: false
    readonly property var trayObject: page.tools && page.tools.tray ? page.tools.tray : null
    readonly property bool trayHost: page.trayObject !== null && page.trayObject.hostPresent === true
    readonly property bool trayShown: page.trayObject !== null && page.trayObject.shown === true
    property bool agentsPanelOn: false
    property bool barFlagOn: false
    property var providerMap: ({})

    // The picker's choice: the modifiers held and the key.
    property var keyMods: ({ SUPER: true, CTRL: true, ALT: true, SHIFT: false })
    property string keyChoice: "U"
    property bool keyTouched: false

    // The commands started, in order (the tests read them).
    property var issued: []
    property int runCounter: 0
    // source name -> {op, item, key}
    property var pending: ({})
    property string activeSource: ""
    // A remove of the bar module failed: set omarchyBar from the next status.
    property bool reconcileBar: false

    readonly property bool omarchy: page.status !== null && page.status.omarchy
    readonly property bool lua: page.omarchy && page.status.hyprland === "lua"
    readonly property bool idle: page.busyItem === ""
    // The time limit of the running call, in ms (OmarchySetup.timeoutMs).
    readonly property int timeLimitMs: limit.interval
    readonly property bool keyInstalled: page.status !== null && page.status.keybind
    readonly property string installedKey: page.status !== null && page.status.key !== null ? page.status.key : ""
    readonly property string composedKey: Setup.composeKey(page.keyMods, page.keyChoice)
    readonly property string keyProblem: Setup.keyProblem(page.keyMods, page.keyChoice)
    readonly property string barState: Setup.barState(page.status)
    readonly property var tracked: Setup.trackedIds(page.configValue("trackedProviders"))

    // ---- the app's own settings ------------------------------------------

    // One of the plasmoid's settings (the host's store; not a cfg_ key).
    function configValue(name) {
        return Plasmoid.configuration[name]
    }

    function readFlags() {
        if (!page.tools)
            return
        page.backgroundOn = page.tools.appFlag("background") === true
        page.trayOn = page.tools.appFlag("tray") === true
        page.agentsPanelOn = page.tools.appFlag("agentsPanel") === true
        page.barFlagOn = page.tools.appFlag("omarchyBar") === true
        var map = page.tools.agentsPanelProviders()
        page.providerMap = map && typeof map === "object" ? map : {}
    }

    function say(text, isError) {
        page.messageText = text
        page.messageIsError = isError
    }

    function clearMessage() {
        page.messageText = ""
        page.messageIsError = false
    }

    // ---- the picker ---------------------------------------------------------

    // The picker shows the installed key, else the saved one, else the default.
    function syncPicker() {
        if (page.keyTouched)
            return
        var key = ""
        if (page.status !== null && page.status.keybind && page.status.key !== null)
            key = page.status.key
        else if (page.tools)
            key = page.tools.keybind()
        var parsed = Setup.parseKey(key) || Setup.parseKey(Setup.DEFAULT_KEY)
        page.keyMods = parsed.mods
        page.keyChoice = parsed.key
    }

    function setModifier(name, on) {
        var next = {}
        for (let i = 0; i < Setup.MODIFIERS.length; i++)
            next[Setup.MODIFIERS[i]] = page.keyMods[Setup.MODIFIERS[i]] === true
        next[name] = on
        page.keyMods = next
        page.keyTouched = true
    }

    function setKeyChoice(key) {
        if (Setup.KEY_CHOICES.indexOf(key) < 0)
            return
        page.keyChoice = key
        page.keyTouched = true
    }

    // ---- running the helper -------------------------------------------------------

    // Starts one call; false when another is running or the command is refused.
    function start(op, item, command, extra) {
        if (command === "" || !page.idle)
            return false
        page.issued = page.issued.concat([command])
        var entry = { op: op, item: item, key: extra && extra.key ? extra.key : "",
                      restoreBarFlag: !!(extra && extra.restoreBarFlag), flagOffAfter: !!(extra && extra.flagOffAfter),
                      providerOffAfter: extra && extra.providerOffAfter ? extra.providerOffAfter : "" }
        var table = page.pending
        table[command] = entry
        page.pending = table
        page.activeSource = command
        page.busyItem = item
        page.busyOp = op
        limit.interval = Setup.timeoutMs(op, item)
        limit.restart()
        source.connectSource(command)
        return true
    }

    function nextRun() {
        page.runCounter += 1
        return page.runCounter
    }

    function refreshStatus() {
        return page.start("status", "status", Setup.statusCommand(page.nextRun()), null)
    }

    // op: add | remove; item: keybind | autostart | bar.
    function perform(op, item) {
        if (!page.idle)
            return false
        page.clearMessage()
        var key = op === "add" && item === "keybind" ? page.composedKey : ""
        var extra = { key: key, restoreBarFlag: false }
        if (op === "remove" && item === "bar" && page.tools) {
            // The next usage run must not write the bar file again while (or
            // after) the module is removed; put back if the removal fails.
            extra.restoreBarFlag = page.barFlagOn
            page.tools.setAppFlag("omarchyBar", false)
            page.readFlags()
        }
        return page.start(op, item, Setup.setupCommand(page.nextRun(), op, item, key), extra)
    }

    // --agents-panel clear: keep = ids to keep (undefined: remove all of ours).
    function clearRecords(keep, extra) {
        return page.start("clear", "agents", Setup.clearCommand(page.nextRun(), keep), extra || null)
    }

    // The reply path of the DataSource (the tests call it directly).
    function finish(name, exitCode, stdout) {
        var entry = page.pending[name]
        if (entry === undefined)
            return
        var table = page.pending
        delete table[name]
        page.pending = table
        limit.stop()
        source.disconnectSource(name)
        page.activeSource = ""
        page.busyItem = ""
        page.busyOp = ""
        var reply = Setup.parseReply(exitCode, stdout)
        if (reply.ok && reply.status !== null) {
            page.status = reply.status
            page.statusFailed = false
        } else if (entry.op === "status") {
            page.statusFailed = true
        }
        if (reply.ok)
            page.succeeded(entry)
        else
            page.failed(entry, reply.error)
        if (entry.op === "status") {
            page.syncPicker()
            if (reply.ok && reply.status !== null && page.reconcileBar)
                page.reconcileBarFlag()
        }
    }

    // After a failed bar removal: on only while the module is really there
    // (installed, or outdated); gone, orphaned or unclear keeps it off (the
    // note under Omarchy bar then says what to do).
    function reconcileBarFlag() {
        page.reconcileBar = false
        if (!page.tools)
            return
        const state = page.barState
        page.tools.setAppFlag("omarchyBar", state === "on" || state === "outdated")
        page.readFlags()
    }

    function succeeded(entry) {
        if (entry.op === "add" && entry.item === "keybind") {
            if (entry.key !== "" && page.tools)
                page.tools.setKeybind(entry.key)
            page.keyTouched = false
            page.say(i18n("The shortcut is %1.", Setup.displayKey(entry.key)), false)
        } else if (entry.op === "add" && entry.item === "bar") {
            if (page.tools)
                page.tools.setAppFlag("omarchyBar", true)
            page.usageRefreshRequested()
        } else if (entry.op === "remove" && entry.item === "bar") {
            if (page.tools)
                page.tools.setAppFlag("omarchyBar", false)
        } else if (entry.op === "remove" && entry.item === "keybind") {
            page.keyTouched = false
        } else if (entry.op === "clear" && entry.flagOffAfter) {
            // The records are gone: now the feature may go off.
            if (page.tools)
                page.tools.setAppFlag("agentsPanel", false)
        } else if (entry.op === "clear" && entry.providerOffAfter !== "") {
            // The record is gone: now the switch may go off.
            if (page.tools && !page.tools.setAgentsPanelProvider(entry.providerOffAfter, false))
                page.say(i18n("That setting couldn't be saved."), true)
        }
        page.readFlags()
        page.syncPicker()
        // A setup reply without a status is followed by a fresh read.
        if (entry.op !== "status" && entry.op !== "clear" && page.status === null)
            page.refreshStatus()
    }

    function failed(entry, code) {
        page.say(page.errorSentence(code, entry.item, entry.op), true)
        // A failed remove may have done part of its work: the flag follows
        // what the next status read says (reconcileBarFlag()).
        if (entry.restoreBarFlag)
            page.reconcileBar = true
        // What was done or undone is only known from the helper: read it again.
        if (entry.op !== "status")
            page.refreshStatus()
    }

    // The time limit ran out: the helper is stopped (no reply will come).
    function timedOut() {
        if (page.activeSource !== "")
            page.finish(page.activeSource, 124, "")
    }

    // ---- sentences --------------------------------------------------------------------

    function errorSentence(code, item, op) {
        switch (code) {
        case "not-omarchy":
            return i18n("This doesn't look like Omarchy with a Lua Hyprland config, so nothing was changed.")
        case "unsafe-file":
            return page.unsafeSentence(item)
        case "key-taken":
            return i18n("That key is already used by Omarchy or Hyprland. Pick another key. Nothing was changed.")
        case "bad-key":
            return i18n("That key isn't allowed. Pick another one. Nothing was changed.")
        case "config-error-restored":
            return i18n("Hyprland reported an error with the new setup, so your old config was put back. Nothing was changed.")
        case "missing-tool":
            return i18n("A program that is needed (hyprctl or omarchy) wasn't found. Nothing was changed.")
        case "os-error":
            // A remove keeps what it removed (files gone, state cleared, or
            // nothing done when time was short); only an add or change is undone.
            if (op === "remove")
                return i18n("Hearthwire couldn't finish the remove. Some of it may be done, or nothing was changed. Check the state shown here.")
            return i18n("Hearthwire couldn't finish this change (a file couldn't be written, Hyprland did not load it, or time ran out). It was undone where possible, so check the state shown here.")
        case "interrupted":
            // A remove stopped during its final check is already done.
            if (op === "remove")
                return i18n("The remove was stopped. It may already be done. Check the state shown here.")
            return i18n("The change was stopped before it finished. What it had done was undone.")
        case "timeout":
            return i18n("This took too long and was stopped. Check the state shown here, then try again.")
        default:
            return i18n("That didn't work. Check the state shown here, then try again.")
        }
    }

    // unsafe-file: nothing was changed; say which file to fix by hand.
    function unsafeSentence(item) {
        switch (item) {
        case "keybind":
            return i18n("~/.config/hypr/hyprland.lua is a link, belongs to someone else, or was edited by hand, so nothing was changed. To remove the shortcut yourself, delete the lines marked Hearthwire in that file and delete the file ~/.config/hypr/hearthwire.lua.")
        case "autostart":
            return i18n("The login file was changed by hand or isn't a normal file, so nothing was changed. To remove it yourself, delete ~/.config/autostart/hearthwire-hyprland.desktop.")
        case "bar":
            return i18n("A file of the bar module was changed by hand or isn't a normal file, so nothing was changed. To remove it yourself, run \"omarchy plugin disable hearthwire.usage\" in a terminal, then delete the folder ~/.config/omarchy/plugins/hearthwire-usage.")
        default:
            return i18n("The Agents panel folder (~/.local/state/omarchy/agents/usage) is a link or isn't yours, so nothing was changed.")
        }
    }

    function barNote(state) {
        switch (state) {
        case "on":
            return i18n("The bar module is installed. It shows your highest usage in Omarchy's bar.")
        case "outdated":
            return i18n("A newer bar module came with this version of Hearthwire. Press Update to install it.")
        case "orphan":
            return i18n("Omarchy still lists the Hearthwire bar module, but its files are gone. Hearthwire never edits Omarchy's shell.json. To clear the entry, press Add bar module and then Remove, or remove it in Omarchy's own bar settings.")
        case "unknown":
            return i18n("Hearthwire can't tell if the bar module is installed: some of its files are missing or were changed. Press Remove to clean up. If that says a file was changed, delete the folder ~/.config/omarchy/plugins/hearthwire-usage by hand.")
        default:
            return i18n("Shows your highest usage in Omarchy's bar.")
        }
    }

    function keyHint() {
        switch (page.keyProblem) {
        case "no-modifier":
            return i18n("Tick at least one of SUPER, CTRL or ALT.")
        case "console-switch":
            return i18n("CTRL + ALT with F1 to F12 switches the text console. Pick another key.")
        default:
            return ""
        }
    }

    // ---- toggles ---------------------------------------------------------------------

    function setBackground(on) {
        if (!page.tools || !page.idle)
            return
        page.clearMessage()
        if (!page.tools.setAppFlag("background", on)) {
            page.say(i18n("That setting couldn't be saved."), true)
            page.readFlags()
            return
        }
        page.readFlags()
        // No background, no tray icon (task 016 Q1): it could not bring a
        // closed window back otherwise.
        if (!on && page.trayOn) {
            if (!page.tools.setAppFlag("tray", false))
                page.say(i18n("That setting couldn't be saved."), true)
            page.readFlags()
        }
        // No background, no login start (Q4).
        if (!on && page.status !== null && page.status.autostart)
            page.perform("remove", "autostart")
    }

    // Task 016: the tray icon, only with the background on.
    function setTray(on) {
        if (!page.tools || !page.idle || (on && !page.backgroundOn))
            return
        page.clearMessage()
        if (!page.tools.setAppFlag("tray", on))
            page.say(i18n("That setting couldn't be saved."), true)
        page.readFlags()
    }

    function setAgentsPanel(on) {
        if (!page.tools || !page.idle)
            return
        page.clearMessage()
        if (on) {
            // Turning on needs Omarchy; turning off never does.
            if (!page.omarchy)
                return
            // The first time: off where Omarchy has its own collector, on
            // elsewhere. A choice made earlier stays.
            const defaults = Setup.panelDefaults(page.status.collectors)
            const current = page.tools.agentsPanelProviders() || {}
            for (let i = 0; i < Setup.CATALOG_IDS.length; i++) {
                const id = Setup.CATALOG_IDS[i]
                if (typeof current[id] !== "boolean")
                    page.tools.setAgentsPanelProvider(id, defaults[id])
            }
            if (!page.tools.setAppFlag("agentsPanel", true)) {
                page.say(i18n("That setting couldn't be saved."), true)
                page.readFlags()
                return
            }
            page.readFlags()
            page.usageRefreshRequested()
        } else {
            // The records go first; the feature stays on until that worked, so
            // a failure can be tried again.
            page.clearRecords(undefined, { flagOffAfter: true })
        }
    }

    function setProvider(id, on) {
        if (!page.tools || !page.idle)
            return
        if (on && !page.omarchy)
            return
        page.clearMessage()
        if (!on) {
            // The record goes first, keeping the others that are on; the
            // switch stays on until that worked, so a failure can be retried.
            const keep = Setup.panelList(page.providerMap).filter(function (other) {
                return other !== id
            })
            page.clearRecords(keep, { providerOffAfter: id })
            return
        }
        if (!page.tools.setAgentsPanelProvider(id, true)) {
            page.say(i18n("That setting couldn't be saved."), true)
            page.readFlags()
            return
        }
        page.readFlags()
        page.usageRefreshRequested()
    }

    Component.onCompleted: {
        page.readFlags()
        page.syncPicker()
        page.refreshStatus()
    }

    Connections {
        target: page.tools
        ignoreUnknownSignals: true
        function onAppFlagsChanged() {
            page.readFlags()
        }
    }

    Timer {
        id: limit
        repeat: false
        onTriggered: page.timedOut()
    }

    Plasma5Support.DataSource {
        id: source
        engine: "executable"
        connectedSources: []
        onNewData: (name, data) => page.finish(name, data["exit code"], data["stdout"])
    }

    ScrollView {
        id: scroll
        anchors.fill: parent
        contentWidth: availableWidth

        ColumnLayout {
            width: scroll.availableWidth
            spacing: Kirigami.Units.largeSpacing

            Item {
                Layout.preferredHeight: Kirigami.Units.smallSpacing
            }

            Kirigami.InlineMessage {
                objectName: "statusMessage"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                visible: page.status === null ? page.statusFailed : !page.omarchy
                type: Kirigami.MessageType.Warning
                text: page.status === null
                    ? i18n("Hearthwire couldn't read the Omarchy setup. Check that Omarchy is installed, then press Check again.")
                    : i18n("This doesn't look like Omarchy. The shortcut, Agents panel and bar options need Omarchy.")
            }

            Kirigami.InlineMessage {
                objectName: "problemMessage"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                visible: page.messageText !== ""
                type: page.messageIsError ? Kirigami.MessageType.Error : Kirigami.MessageType.Positive
                text: page.messageText
            }

            RowLayout {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                visible: page.busyItem !== ""
                spacing: Kirigami.Units.largeSpacing
                BusyIndicator {
                    running: page.busyItem !== ""
                    implicitWidth: Kirigami.Units.iconSizes.smallMedium
                    implicitHeight: Kirigami.Units.iconSizes.smallMedium
                }
                Label {
                    objectName: "busyLabel"
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    text: page.busyItem === "bar" && page.busyOp === "add"
                        ? i18n("Installing the bar module. This can take a minute or more.")
                        : i18n("Working…")
                }
            }

            // ---- background ------------------------------------------------
            Kirigami.Heading {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                level: 2
                text: i18n("Background")
            }
            Switch {
                objectName: "backgroundSwitch"
                Layout.leftMargin: Kirigami.Units.largeSpacing
                text: i18n("Keep running in the background")
                enabled: page.idle
                checked: page.backgroundOn
                onToggled: {
                    page.setBackground(checked)
                    checked = Qt.binding(() => page.backgroundOn)
                }
            }
            Label {
                objectName: "backgroundHint"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                wrapMode: Text.WordWrap
                opacity: 0.72
                text: page.trayShown
                    ? i18n("Closing the window hides it and the app keeps refreshing your usage. Open it again with the shortcut, the launcher or the tray icon. To quit, choose Quit in the tray icon's menu.")
                    : i18n("Closing the window hides it and the app keeps refreshing your usage. Open it again with the shortcut or the launcher. To quit, turn this off, then close the window.")
            }
            Switch {
                objectName: "loginSwitch"
                Layout.leftMargin: Kirigami.Units.largeSpacing
                text: i18n("Start at login")
                enabled: page.idle && page.backgroundOn
                checked: page.status !== null && page.status.autostart
                onToggled: {
                    page.perform(checked ? "add" : "remove", "autostart")
                    checked = Qt.binding(() => page.status !== null && page.status.autostart)
                }
            }
            Label {
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                wrapMode: Text.WordWrap
                opacity: 0.72
                text: i18n("Starts hidden when you log in. Needs Keep running in the background.")
            }
            Switch {
                objectName: "traySwitch"
                Layout.leftMargin: Kirigami.Units.largeSpacing
                text: i18n("Show an icon in the system tray")
                // On can always be turned off, host or not (review-2 L4).
                enabled: page.idle && page.backgroundOn && (page.trayHost || page.trayOn)
                checked: page.trayOn
                onToggled: {
                    page.setTray(checked)
                    checked = Qt.binding(() => page.trayOn)
                }
            }
            Label {
                objectName: "trayHint"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                wrapMode: Text.WordWrap
                opacity: 0.72
                text: page.trayHost
                    ? i18n("The icon's menu can show or hide the window, refresh, open Settings and quit. Needs Keep running in the background.")
                    : i18n("No system tray is running, so there is no icon. Omarchy's bar has a tray; on plain Hyprland, add one to your bar.")
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }

            // ---- shortcut ---------------------------------------------------------
            Kirigami.Heading {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                level: 2
                text: i18n("Shortcut")
            }
            Label {
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                wrapMode: Text.WordWrap
                opacity: 0.72
                text: i18n("One key shows and hides the window. While the shortcut is set, the app and its passphrase window open floating and centered.")
            }

            // Plain Hyprland (or a config Hearthwire can't change): the lines to add by hand.
            ColumnLayout {
                objectName: "manualBox"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                visible: page.status !== null && page.status.hyprland !== "lua"
                spacing: Kirigami.Units.smallSpacing
                Label {
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    text: i18n("Hearthwire can only change a Lua Hyprland config (Omarchy's). For yours, add these lines to your Hyprland config yourself:")
                }
                TextEdit {
                    objectName: "manualLines"
                    Layout.fillWidth: true
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.WrapAnywhere
                    font: Kirigami.Theme.fixedWidthFont
                    color: Kirigami.Theme.textColor
                    selectionColor: Kirigami.Theme.highlightColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                    text: Setup.manualLines(page.composedKey !== "" ? page.composedKey : Setup.DEFAULT_KEY).join("\n")
                }
            }

            RowLayout {
                objectName: "keyPicker"
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                spacing: Kirigami.Units.largeSpacing
                enabled: page.idle

                Repeater {
                    model: Setup.MODIFIERS
                    delegate: CheckBox {
                        id: modifierBox
                        required property string modelData
                        objectName: "modifier" + modelData
                        text: modelData
                        checked: page.keyMods[modelData] === true
                        onToggled: {
                            page.setModifier(modelData, checked)
                            checked = Qt.binding(() => page.keyMods[modelData] === true)
                        }
                    }
                }
                ComboBox {
                    id: keyBox
                    objectName: "keyChoice"
                    model: Setup.KEY_CHOICES
                    currentIndex: Setup.KEY_CHOICES.indexOf(page.keyChoice)
                    onActivated: (index) => {
                        page.setKeyChoice(Setup.KEY_CHOICES[index])
                        currentIndex = Qt.binding(() => Setup.KEY_CHOICES.indexOf(page.keyChoice))
                    }
                }
            }
            Label {
                objectName: "keyPreview"
                Layout.leftMargin: Kirigami.Units.largeSpacing
                text: page.composedKey !== "" ? i18n("Shortcut: %1", Setup.displayKey(page.composedKey)) : page.keyHint()
                color: page.composedKey !== "" ? Kirigami.Theme.textColor : Kirigami.Theme.negativeTextColor
            }

            Kirigami.InlineMessage {
                objectName: "conflictMessage"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                visible: page.keyInstalled && page.status.keyConflict === true
                type: Kirigami.MessageType.Warning
                text: page.installedKey !== ""
                    ? i18n("%1 is also used by something else in Omarchy or Hyprland. Pick another key above and press Change key.", Setup.displayKey(page.installedKey))
                    : ""
            }

            RowLayout {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                spacing: Kirigami.Units.smallSpacing
                visible: page.lua
                Button {
                    objectName: "keyAdd"
                    visible: !page.keyInstalled
                    enabled: page.idle && page.composedKey !== ""
                    text: i18n("Add keybind and window rules")
                    onClicked: page.perform("add", "keybind")
                }
                Button {
                    objectName: "keyChange"
                    visible: page.keyInstalled
                    enabled: page.idle && page.composedKey !== "" && page.composedKey !== page.installedKey
                    text: i18n("Change key")
                    onClicked: page.perform("add", "keybind")
                }
                Button {
                    objectName: "keyRemove"
                    visible: page.keyInstalled
                    enabled: page.idle
                    text: i18n("Remove")
                    onClicked: page.perform("remove", "keybind")
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }

            // ---- Agents panel -------------------------------------------------------
            Kirigami.Heading {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                level: 2
                text: i18n("Omarchy's Agents panel")
            }
            Switch {
                objectName: "agentsSwitch"
                Layout.leftMargin: Kirigami.Units.largeSpacing
                text: i18n("Show in Omarchy's Agents panel")
                enabled: page.idle && (page.omarchy || page.agentsPanelOn)
                checked: page.agentsPanelOn
                onToggled: {
                    page.setAgentsPanel(checked)
                    checked = Qt.binding(() => page.agentsPanelOn)
                }
            }
            Label {
                objectName: "agentsHint"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                wrapMode: Text.WordWrap
                opacity: 0.72
                text: i18n("Adds an entry named, for example, \"Claude Code (Hearthwire)\" for each provider you switch on, next to Omarchy's own. A switch starts off where Omarchy already shows that provider, and on elsewhere. Turning one off removes its entry.")
            }
            Repeater {
                model: page.tracked
                delegate: ColumnLayout {
                    id: providerRow
                    required property string modelData
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.gridUnit * 2
                    Layout.rightMargin: Kirigami.Units.largeSpacing
                    spacing: 0
                    readonly property bool covered: page.status !== null && page.status.collectors.indexOf(modelData) >= 0
                    Switch {
                        objectName: "providerSwitch_" + providerRow.modelData
                        text: Setup.DISPLAY_NAMES[providerRow.modelData]
                        enabled: page.idle && page.agentsPanelOn
                            && (page.omarchy || page.providerMap[providerRow.modelData] === true)
                        checked: page.providerMap[providerRow.modelData] === true
                        onToggled: {
                            page.setProvider(providerRow.modelData, checked)
                            checked = Qt.binding(() => page.providerMap[providerRow.modelData] === true)
                        }
                    }
                    Label {
                        objectName: "providerNote_" + providerRow.modelData
                        Layout.fillWidth: true
                        Layout.leftMargin: Kirigami.Units.gridUnit * 2
                        visible: providerRow.covered
                        wrapMode: Text.WordWrap
                        opacity: 0.72
                        text: i18n("Omarchy already shows %1; turn on to add Hearthwire's reading next to it.", Setup.DISPLAY_NAMES[providerRow.modelData])
                    }
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
            }

            // ---- bar ------------------------------------------------------------------
            Kirigami.Heading {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                level: 2
                text: i18n("Omarchy bar")
            }
            Label {
                objectName: "barNote"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                wrapMode: Text.WordWrap
                opacity: 0.72
                text: page.barNote(page.barState)
            }
            Label {
                objectName: "barBackgroundHint"
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                visible: !page.backgroundOn
                wrapMode: Text.WordWrap
                opacity: 0.72
                text: i18n("The bar only updates while Hearthwire is running. Turn on Keep running in the background to keep it current.")
            }
            RowLayout {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                spacing: Kirigami.Units.smallSpacing
                Button {
                    objectName: "barAdd"
                    visible: page.barState === "off" || page.barState === "orphan" || page.barState === "unknown"
                    enabled: page.idle && page.omarchy
                    text: i18n("Add bar module")
                    onClicked: page.perform("add", "bar")
                }
                Button {
                    objectName: "barUpdate"
                    visible: page.barState === "outdated"
                    enabled: page.idle && page.omarchy
                    text: i18n("Update")
                    onClicked: page.perform("add", "bar")
                }
                Button {
                    objectName: "barRemove"
                    visible: page.barState !== "off"
                    enabled: page.idle && page.omarchy
                    text: i18n("Remove")
                    onClicked: page.perform("remove", "bar")
                }
            }

            RowLayout {
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                Button {
                    objectName: "checkAgain"
                    enabled: page.idle
                    text: i18n("Check again")
                    onClicked: {
                        page.clearMessage()
                        page.refreshStatus()
                    }
                }
            }

            Item {
                Layout.preferredHeight: Kirigami.Units.largeSpacing
            }
        }
    }
}
