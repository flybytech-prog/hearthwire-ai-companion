import QtQuick
import QtQuick.Controls
import Hearthwire.Compat.Plasmoid
import Hearthwire.Compat.Plasma5Support as Plasma5Support
import Hearthwire.App
import "qrc:/qt/qml/Hearthwire/Plasmoid/ChatStorage.js" as ChatStorage

// FIXTURE BUILDS ONLY (task 012; HW_FIXTURES=ON): with --checks, drives the
// app through the Usage tab and the settings dialog and prints one
// "SPIKE CHECK <name>: PASS|FAIL" line per Plasma semantic it compares,
// then quits; the last checks prove the URL guard is installed and refused
// nothing else. With --shots only, saves the Usage tab and every settings
// page. Without either option it does nothing.
// Task 013: the run starts on the Chat tab, which must load the plasmoid's
// ChatWebView (Qt WebEngine) without a QML warning; then the vault status
// with hearthwire-askpass missing and the helper's bad-frontend refusal,
// both from the fixture book (applet id 2147483648 in every command).
// Task 015 B3: closing Settings re-reads the vault state (AppWindow's
// Settings-close hook, ledger row 62) only in encrypted mode; the app
// settings API reaches settings.json; Close hides the window with "Keep
// running in the background" on and the name owned, else quits.
// Task 016: App.quitRequested (SIGTERM/SIGINT) takes the window's quit path.
// The tray (no bus here: the host is simulated): the flag rule, the menu,
// level and tooltip, Show/Hide and left click, Settings, and its Quit on
// the same quit path.
Item {
    id: checks

    // The AppWindow it is loaded into.
    readonly property var appWindow: checks.Window.window
    readonly property bool active: App.runChecks() || App.shots() !== ""
    readonly property var config: Plasmoid.configuration
    readonly property var settings: appWindow ? appWindow.settings : null
    readonly property var page: settings ? settings.currentPage : null

    property int step: 0
    property int failures: 0
    property var emitted: []
    property int reemitsBefore: 0
    property string holdStamp: ""
    property bool chatShownBefore: false
    property bool activeBefore: false
    property int presentsBefore: 0
    // QML warnings before Settings first opens (round 2: a TypeError while a
    // page goes away must fail a check, not only move the count).
    property int qmlWarningsBefore: -1
    // Task 015: main.qml's vault status runs (chatOp "status"), and the
    // quit requests before the close steps.
    property int statusRuns: 0
    property int statusRunsBefore: 0
    property int quitsBefore: 0
    property int warningsBefore015: 0
    property int warningsBeforeOmarchy: 0

    Connections {
        target: checks.appWindow ? checks.appWindow.plasmoidItem : null
        function onChatOpChanged() {
            var root = checks.appWindow.plasmoidItem
            if (root.chatOp === "status")
                checks.statusRuns += 1
            // 028 M-1: the remove-site Clear <site> data queued, and its answer.
            if (checks.clearWatching) {
                if (root.chatOp === "remove-site" && root.chatRemoveSite === "claude")
                    checks.clearQueued = true
                else if (checks.lastChatOp === "remove-site" && checks.clearQueued)
                    checks.clearAnswered = true
                checks.checkClearLeak()
            }
            checks.lastChatOp = root.chatOp
        }
        function onChatFreshSitesChanged() {
            if (checks.clearArmed && checks.appWindow.plasmoidItem.chatFreshSites.indexOf("claude") >= 0) {
                checks.clearArmed = false
                Qt.callLater(checks.clearSiteNow)
            }
        }
    }

    // 028 M-1 (audit-lows-3, review-lows-final L-1): from Clear <site> data
    // until its remove-site has answered, the cleared site has no profile
    // and none may be made (a saved profile on the old folder would open it
    // signed in again before the delete).
    property bool clearWatching: false
    property bool clearQueued: false
    property bool clearAnswered: false
    property int clearLeaks: 0
    property string clearLeakWhat: ""
    property string lastChatOp: ""
    function checkClearLeak() {
        var chat = checks.chatView()
        var web = chat ? chat.web : null
        if (!checks.clearWatching || checks.clearAnswered || !web)
            return
        var views = web.viewList().filter(function (view) { return view.site === "claude" })
        var what = (web.profileFor("claude") ? "profile " : "") + (web.siteProfileSpec("claude") ? "spec " : "")
            + (views.length > 0 ? views.length + " view(s)" : "")
        if (what !== "") {
            checks.clearLeaks += 1
            checks.clearLeakWhat = what
        }
    }
    // Right after the prepare that made claude fresh: a status (the folder
    // recheck, or the one a failing page asks for: the gate is offline)
    // ends "fresh", and the bug needs it.
    property bool clearArmed: false
    property bool clearDone: false
    property int clearTries: 0
    function clearSiteNow() {
        var root = appWindow.plasmoidItem
        var chat = checks.chatView()
        var web = chat ? chat.web : null
        // The view makes the profile as the prepared list reaches it.
        if ((!web || !web.profileFor("claude")) && root.chatFreshSites.indexOf("claude") >= 0
                && checks.clearTries < 50) {
            checks.clearTries += 1
            Qt.callLater(checks.clearSiteNow)
            return
        }
        check("M-1 setup: saved sign-ins unlocked, claude prepared with its saved profile",
              root.chatStorageReady && root.chatFreshSites.indexOf("claude") >= 0 && web !== null
              && web.staySignedIn === true && web.profileFor("claude") !== null
              && JSON.stringify(root.chatPendingClears) === "[]",
              "ready " + root.chatStorageReady + ", fresh " + JSON.stringify(root.chatFreshSites)
              + ", state '" + root.chatVaultState + "', profile " + (web ? web.profileFor("claude") !== null : "no web")
              + ", tries " + checks.clearTries)
        var opened = App.setSettingsFolderMode(493)
        config.writeConfig()
        check("M-1 setup: the settings folder is opened up, saves are refused",
              opened && App.settingsProblem !== "" && config.settingsProblem === App.settingsProblem)
        // A delete that failed earlier in this round, and its rewant.
        root.chatRemoveTried = ["claude"]
        root.chatRemoveRewanted = ["claude"]
        checks.clearQueued = false
        checks.clearAnswered = false
        checks.clearLeaks = 0
        checks.clearLeakWhat = ""
        checks.lastChatOp = root.chatOp
        checks.clearWatching = true
        // The toolbar's Clear <site> data, confirmed.
        chat.confirmingClearSite = "claude"
        chat.clearSiteData()
        check("M-1: the cleared site's delete is owed (in memory)",
              JSON.stringify(root.chatPendingClears) === "[\"claude\"]",
              "pending " + JSON.stringify(root.chatPendingClears))
        check("M-1: the cleared site left chatFreshSites, chatRemoveTried and chatRemoveRewanted",
              root.chatFreshSites.indexOf("claude") < 0 && root.chatRemoveTried.indexOf("claude") < 0
              && root.chatRemoveRewanted.indexOf("claude") < 0,
              "fresh " + JSON.stringify(root.chatFreshSites) + ", tried " + JSON.stringify(root.chatRemoveTried)
              + ", rewanted " + JSON.stringify(root.chatRemoveRewanted))
        checks.checkClearLeak()
        check("M-1: no profile for the cleared site, and none may be made",
              web.profileFor("claude") === null && web.siteProfileSpec("claude") === null)
        checks.clearDone = true
    }
    Connections {
        target: checks.clearWatching && checks.chatView() ? checks.chatView().web : null
        ignoreUnknownSignals: true
        function onProfilesRevisionChanged() {
            checks.checkClearLeak()
        }
    }

    function check(name, ok, detail) {
        if (!ok)
            checks.failures += 1
        console.info("SPIKE CHECK " + name + ": " + (ok ? "PASS" : "FAIL") + (detail ? " (" + detail + ")" : ""))
    }

    function shot(window, name) {
        if (App.shots() !== "")
            check("screenshot " + name, App.grab(window, name))
    }

    property real defaultWidth: 0

    // The Usage tab for usage.png (the popup opens on Chat by default).
    function showUsage() {
        if (appWindow.plasmoidItem)
            appWindow.plasmoidItem.popupTab = "usage"
    }

    // The right edge, in form's coordinates, of the furthest visible item
    // under item.
    function rightEdge(item, form) {
        if (!item || !item.visible)
            return 0
        var edge = item.width > 0 ? item.mapToItem(form, item.width, 0).x : 0
        for (var i = 0; i < item.children.length; i++)
            edge = Math.max(edge, checks.rightEdge(item.children[i], form))
        return edge
    }

    // The first ComboBox under item (QQC2's, from the app style).
    function findCombo(item) {
        if (!item)
            return null
        if (item.implicitContentWidthPolicy !== undefined && item.popup !== undefined)
            return item
        for (var i = 0; i < item.children.length; i++) {
            var found = checks.findCombo(item.children[i])
            if (found)
                return found
        }
        if (item.contentItem && item.contentItem !== item && item.contentItem.parent !== item) {
            var inside = checks.findCombo(item.contentItem)
            if (inside)
                return inside
        }
        return null
    }

    // The first item under item with this objectName.
    function findByName(item, name) {
        if (!item)
            return null
        if (item.objectName === name)
            return item
        for (var i = 0; i < item.children.length; i++) {
            var found = checks.findByName(item.children[i], name)
            if (found)
                return found
        }
        if (item.contentItem && item.contentItem !== item && item.contentItem.parent !== item)
            return checks.findByName(item.contentItem, name)
        return null
    }

    // Fixture-book commands answered with {"ok":false,"error":"bad-frontend"}.
    readonly property var badFrontendCommands: [
        "env HEARTHWIRE_RUN=7 HEARTHWIRE_APPLET=2147483648 python3 -P -m hearthwire --vault lock",
        "env HEARTHWIRE_RUN=8 HEARTHWIRE_APPLET=2147483648 python3 -P -m hearthwire --web-data remove --store encrypted --applet 2147483648"
    ]
    property var helperReplies: ({})
    // Exit code and stdout as the runner gave them (task 015: not chat replies).
    property var rawReplies: ({})
    function rawJson(source) {
        var reply = checks.rawReplies[source]
        if (!reply || reply.code !== 0)
            return undefined
        try {
            return JSON.parse(reply.stdout)
        } catch (error) {
            return undefined
        }
    }
    // Task 015: commands of the Omarchy page (fixture book rows).
    readonly property var omarchyCommands: [
        "env HEARTHWIRE_RUN=21 python3 -P -m hearthwire --omarchy-setup status",
        "env HEARTHWIRE_RUN=22 python3 -P -m hearthwire --omarchy-setup add --keybind --key SUPER+W",
        "python3 -P -m hearthwire --agents-panel clear --keep-providers=claude,grok"
    ]

    Plasma5Support.DataSource {
        id: probe
        engine: "executable"
        onNewData: (source, data) => {
            var replies = Object.assign({}, checks.helperReplies)
            replies[source] = ChatStorage.replyFor(data["exit code"], data["stdout"])
            checks.helperReplies = replies
            var raw = Object.assign({}, checks.rawReplies)
            raw[source] = {code: data["exit code"], stdout: data["stdout"]}
            checks.rawReplies = raw
            probe.disconnectSource(source)
        }
    }

    function chatView() {
        return checks.findByName(appWindow.full, "chatView")
    }

    function shownText(name) {
        var item = checks.findByName(page, name)
        return item ? item.text : undefined
    }

    Connections {
        target: checks.config
        function onValueChanged(key, value) {
            checks.emitted.push(key)
        }
    }

    // Each step returns how long to wait before the next, in ms.
    readonly property var steps: [
        // Task 013: the Chat tab with Qt WebEngine.
        function () {
            appWindow.plasmoidItem.popupTab = "chat"
            return 4000
        },
        function () {
            var chat = checks.chatView()
            var web = chat ? chat.web : null
            check("the Chat tab loads the plasmoid's ChatWebView (Qt WebEngine)",
                  chat !== null && chat.current === true && web !== null && web.siteIds !== undefined
                  && web.activeView !== null && web.activeView !== undefined,
                  chat ? "current " + chat.current + ", web " + (web !== null) : "no chatView")
            // The web view gets storageApplet only for saved sign-ins (-1 in
            // memory mode), so the stored id is checked on ChatView.
            check("the Chat views keep the app id 2147483648 (double, not int)",
                  web !== null && web.appletId === 2147483648 && chat.appletId === 2147483648
                  && chat.storageApplet === 2147483648 && web.storageApplet === -1,
                  web ? "appletId " + web.appletId + "/" + chat.appletId + ", storageApplet " + chat.storageApplet
                        + "/" + web.storageApplet : "")
            check("no QML warning from the start through the Chat tab", App.qmlWarnings() === 0,
                  App.qmlWarnings() + " QML warning(s)")
            config.chatSignInStorage = "encrypted"
            return 1500
        },
        function () {
            var root = appWindow.plasmoidItem
            var chat = checks.chatView()
            check("vault status: hearthwire-askpass is reported missing",
                  root.chatVaultState === "unavailable"
                  && JSON.stringify(root.chatVaultMissing) === "[\"hearthwire-askpass\"]",
                  "state '" + root.chatVaultState + "', missing " + JSON.stringify(root.chatVaultMissing))
            check("the Chat tab shows the install card for it",
                  chat !== null && chat.card.view === "install"
                  && ChatStorage.installCommand(root.chatVaultMissing, root.installDistro).indexOf("hearthwire-") >= 0,
                  chat ? "view " + chat.card.view : "")
            config.chatSignInStorage = "memory"
            for (var i = 0; i < checks.badFrontendCommands.length; i++)
                probe.connectSource(checks.badFrontendCommands[i])
            return 800
        },
        function () {
            var chat = checks.chatView()
            for (var i = 0; i < checks.badFrontendCommands.length; i++) {
                var command = checks.badFrontendCommands[i]
                var reply = checks.helperReplies[command]
                var code = reply ? ChatStorage.messageFor(reply.error) : ""
                var text = chat && code !== "" ? chat.storageText(code) : ""
                check("bad-frontend reply " + (i + 1) + " gives the version message",
                      reply !== undefined && reply.ok === false && reply.error === "bad-frontend"
                      && code === "bad-frontend" && text.indexOf("of the same version") >= 0,
                      reply ? "error '" + reply.error + "', text '" + text + "'" : "no reply")
            }
            check("no QML warning in the Chat steps", App.qmlWarnings() === 0, App.qmlWarnings() + " QML warning(s)")
            // Task 013 F2: the http acknowledgement goes main.qml ->
            // Plasmoid.configuration -> settings.json, and back into the view.
            appWindow.plasmoidItem.chatHttpSiteAcknowledged("http://example.org:8080/not-an-origin")
            appWindow.plasmoidItem.chatHttpSiteAcknowledged("http://example.org:8080")
            return 300
        },
        function () {
            var chat = checks.chatView()
            var stored = App.storedValue("chatHttpWarnedSites")
            check("an http acknowledgement is saved to settings.json (0600) and reaches the Chat view",
                  JSON.stringify(stored) === "[\"http://example.org:8080\"]" && App.fileMode() === 384
                  && chat !== null && JSON.stringify(chat.httpWarnedSites) === "[\"http://example.org:8080\"]",
                  "stored " + JSON.stringify(stored) + ", mode " + App.fileMode().toString(8)
                  + ", view " + (chat ? JSON.stringify(chat.httpWarnedSites) : "none"))
            return 100
        },
        // 028 M-1 (audit-lows-3, review-lows-final L-1): Clear <site> data
        // while the app's store refuses saves. Saved sign-ins, unlocked, the
        // shown site (claude) prepared: the fixture book's "vault" phase
        // answers status (unlocked), prepare, keep and prune, and fails the
        // remove-site, so the delete stays owed.
        function () {
            check("M-1: the fixture book's vault phase can be set", App.setFixturePhase("vault"))
            checks.clearDone = false
            checks.clearTries = 0
            checks.clearArmed = true
            config.chatSignInStorage = "encrypted"
            return 3500
        },
        function () {
            var root = appWindow.plasmoidItem
            var chat = checks.chatView()
            var web = chat ? chat.web : null
            checks.clearArmed = false
            check("M-1: the site was prepared and cleared", checks.clearDone)
            check("M-1: a remove-site for the cleared site was queued and answered",
                  checks.clearQueued && checks.clearAnswered,
                  "queued " + checks.clearQueued + ", answered " + checks.clearAnswered + ", op '" + root.chatOp + "'")
            checks.checkClearLeak()
            check("M-1: no web view or profile for the cleared site until its remove-site answered",
                  checks.clearLeaks === 0, checks.clearLeaks + " time(s): " + checks.clearLeakWhat)
            check("M-1: the failed delete keeps the site closed and owed",
                  web !== null && web.profileFor("claude") === null
                  && web.viewList().filter(function (view) { return view.site === "claude" }).length === 0
                  && JSON.stringify(root.chatPendingClears) === "[\"claude\"]")
            checks.clearWatching = false
            check("M-1: the settings folder can be fixed", App.setSettingsFolderMode(448))
            config.writeConfig()
            check("M-1: once saving works the owed delete is in settings.json",
                  App.settingsProblem === "" && App.storedValue("chatPendingSiteClears") === "claude",
                  "stored '" + App.storedValue("chatPendingSiteClears") + "'")
            // Back as before: nothing owed, memory mode (its leave steps
            // answered from the usual book).
            root.chatWritePendingClears([])
            root.chatStorageNotice = ""
            App.setFixturePhase("")
            config.chatSignInStorage = "memory"
            return 1500
        },
        function () {
            // A second remove-site (the view wanted the site again) may
            // have failed meanwhile.
            appWindow.plasmoidItem.chatStorageNotice = ""
            check("M-1: back to memory mode, nothing owed, no QML warning",
                  appWindow.plasmoidItem.chatStorageMode === "memory" && App.storedValue("chatPendingSiteClears") === ""
                  && App.qmlWarnings() === 0, App.qmlWarnings() + " QML warning(s)")
            return 100
        },
        function () {
            checks.showUsage()
            return 1500
        },
        function () {
            var root = appWindow.plasmoidItem
            check("main.qml and FullRepresentation load", root !== null && appWindow.full !== null)
            check("Plasmoid.id is the app id 2147483648", Plasmoid.id === 2147483648, "id " + Plasmoid.id)
            // main.qml keeps the id in a `property int` (32-bit): reported, not checked.
            console.info("SPIKE INFO main.qml chatAppletId = " + (root ? root.chatAppletId : "?"))
            check("fixture snapshot shown", root && root.hasData === true && root.snapshot.providers.length > 0,
                  root ? "providers " + (root.snapshot.providers || []).length + ", error '" + root.lastError + "'" : "")
            shot(appWindow, "usage.png")
            if (!App.runChecks() && App.shots() === "")
                return -1
            checks.qmlWarningsBefore = App.qmlWarnings()
            Plasmoid.internalAction("configure").trigger()
            return 1500
        },
        function () {
            check("configure opens Settings on its first page", settings.visible && page !== null
                  && settings.currentSource === "configGeneral.qml")
            check("page opens with cfg_<key> = stored value",
                  page.cfg_refreshInterval === config.refreshInterval && page.cfg_usageMode === config.usageMode
                  && page.cfg_trackedProviders === config.trackedProviders)
            check("page opens with cfg_<key>Default from \"<key>Default\" entries",
                  config.keys().indexOf("refreshIntervalDefault") >= 0
                  && page.cfg_refreshIntervalDefault === config.refreshIntervalDefault
                  && page.cfg_refreshIntervalDefault === 300)
            check("Apply disabled after open", settings.applyEnabled === false)
            // R2 look: the app style, and the form in two columns at the default size.
            var combo = checks.findCombo(page)
            check("the app style sizes a ComboBox to its widest item", combo !== null
                  && combo.implicitContentWidthPolicy === 1, combo ? "policy " + combo.implicitContentWidthPolicy : "none")
            var edge = checks.rightEdge(page.mainItem, page.mainItem)
            check("nothing on General extends past the form's edge (default size)",
                  page.mainItem !== null && edge <= page.mainItem.width + 1,
                  "right edge " + Math.round(edge) + ", form " + Math.round(page.mainItem.width)
                  + (page.mainItem.wideMode ? ", two columns" : ", one column"))
            shot(settings, "settings-general.png")
            if (!App.runChecks())
                return -1
            checks.defaultWidth = settings.width
            settings.width = settings.minimumWidth
            return 600
        },
        function () {
            var edge = checks.rightEdge(page.mainItem, page.mainItem)
            check("nothing on General extends past the form's edge (minimum size)",
                  page.mainItem !== null && edge <= page.mainItem.width + 1,
                  "right edge " + Math.round(edge) + ", form " + Math.round(page.mainItem.width)
                  + (page.mainItem.wideMode ? ", two columns" : ", one column"))
            shot(settings, "settings-general-min.png")
            settings.width = checks.defaultWidth
            return 600
        },
        function () {
            page.cfg_refreshInterval = 60
            return 50
        },
        function () {
            check("a cfg_ change enables Apply", settings.applyEnabled === true)
            page.cfg_refreshInterval = config.refreshInterval
            return 50
        },
        function () {
            check("changing back disables Apply (compare with stored)", settings.applyEnabled === false)
            page.cfg_refreshInterval = 60
            checks.emitted = []
            checks.reemitsBefore = config.reemitCount
            settings.apply()
            return 100
        },
        function () {
            var real = config.keys().filter(function (key) { return !/Default$/.test(key) })
            var lastKey = checks.emitted.length ? checks.emitted[checks.emitted.length - 1] : ""
            check("Apply stores the value", config.refreshInterval === 60 && App.storedValue("refreshInterval") === 60)
            check("Apply re-emits every key once, backupAutoExport last",
                  config.reemitCount === checks.reemitsBefore + 1 && lastKey === "backupAutoExport"
                  && real.every(function (key) { return checks.emitted.indexOf(key) >= 0 }),
                  checks.emitted.length + " emits for " + real.length + " keys, last " + lastKey)
            check("Apply disables Apply", settings.applyEnabled === false)
            check("settings file is 0600", App.fileMode() === 384, "mode " + App.fileMode().toString(8))
            check("main.qml sees the applied value", appWindow.plasmoidItem.refreshInterval === 60)
            // Task 017 H2a (review-h1 L3): a settings folder opened up while
            // the app runs: the next save fails and Settings says so.
            check("no \"can't be saved\" notice while saving works",
                  settings.notSavedShown === false && App.settingsProblem === "")
            check("the settings folder can be opened up for the check", App.setSettingsFolderMode(493))
            config.writeConfig()
            return 200
        },
        function () {
            var folder = App.settingsFile().replace(/\/settings\.json$/, "")
            check("a failed save shows the \"can't be saved\" notice with the folder and the fix",
                  settings.notSavedShown === true
                  && settings.notSavedText.indexOf("Settings can't be saved: the folder " + folder + " ") === 0
                  && settings.notSavedText.indexOf("chmod 700 ") > 0,
                  "'" + settings.notSavedText + "'")
            // 028 review L-B: the widget sees the same problem on its
            // configuration, so a deletion still owed isn't taken as stored.
            check("the widget reads the problem on Plasmoid.configuration",
                  config.settingsProblem === App.settingsProblem && config.settingsProblem !== ""
                  && ChatStorage.settingsProblem(config) === App.settingsProblem,
                  "'" + config.settingsProblem + "'")
            check("main.qml: a pending site clear isn't stored while saves are refused",
                  appWindow.plasmoidItem.chatWritePendingClears([]) === false)
            check("the settings folder can be closed again", App.setSettingsFolderMode(448))
            config.writeConfig()
            return 200
        },
        function () {
            check("the notice goes once a save works again",
                  settings.notSavedShown === false && App.settingsProblem === "" && App.fileMode() === 384,
                  "'" + settings.notSavedText + "'")
            check("main.qml: a pending site clear is stored again once saves work",
                  config.settingsProblem === "" && appWindow.plasmoidItem.chatWritePendingClears([]) === true)
            page.cfg_usageMode = "used"
            settings.cancel()
            return 200
        },
        function () {
            check("Cancel with changes asks first", settings.visible && settings.promptOpen === true)
            settings.discard()
            return 200
        },
        function () {
            check("Discard closes without storing", settings.visible === false && config.usageMode === "remaining")
            check("closing destroys the page (Plasma's ConfigView is deleted when hidden)",
                  settings.currentPage === null && settings.currentSource === "")
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        function () {
            check("reopening shows the stored values, Apply off",
                  page.cfg_refreshInterval === 60 && page.cfg_usageMode === "remaining" && settings.applyEnabled === false)
            page.cfg_usageMode = "used"
            settings.openCategory(settings.configModel.get(1))
            return 200
        },
        function () {
            check("switching page with changes asks first", settings.currentSource === "configGeneral.qml"
                  && settings.promptOpen === true)
            settings.discard()
            return 1200
        },
        function () {
            check("Discard opens the other page", settings.currentSource === "configUsage.qml"
                  && page !== null && page.cfg_usageMode === "remaining")
            check("the AI Provider Settings list opens at its top (header not cut off)",
                  page.view.contentY === page.view.originY && page.view.headerItem.height > 0,
                  "contentY " + page.view.contentY + ", originY " + page.view.originY)
            shot(settings, "settings-usage.png")
            page.cfg_usageMode = "used"
            settings.accept()
            return 200
        },
        function () {
            check("OK stores and closes", settings.visible === false && config.usageMode === "used"
                  && App.storedValue("usageMode") === "used")
            check("OK: the page is destroyed after the apply", settings.currentPage === null)
            checks.emitted = []
            checks.reemitsBefore = config.reemitCount
            config.chatSiteZoom = "{\"claude\":110}"
            return 100
        },
        function () {
            check("a widget's own write is stored and re-emits every key",
                  App.storedValue("chatSiteZoom") === "{\"claude\":110}"
                  && config.reemitCount === checks.reemitsBefore + 1
                  && checks.emitted[checks.emitted.length - 1] === "backupAutoExport",
                  checks.emitted.length + " emits")
            config.refreshIntervalDefault = 5
            check("\"<key>Default\" entries can't be written", config.refreshIntervalDefault === 300)
            config.refreshInterval = "900"
            return 100
        },
        function () {
            check("Int key keeps its type", config.refreshInterval === 900 && App.storedValue("refreshInterval") === 900)
            // Ledger 81 (028 review H1): the app started with the settings
            // folder open to others; Settings shows the defaults. After the
            // fix, Apply saves and the open page reloads from the stored
            // settings, so OK can't write the defaults it showed over them.
            config.usageMode = "remaining"
            return 100
        },
        function () {
            check("the settings folder can be opened up for the start check", App.setSettingsFolderMode(493))
            check("the store opens again as at a start with that folder",
                  App.reopenSettings(["refreshInterval", "usageMode"]) && App.settingsProblem !== "" && config.refreshInterval === 300
                  && config.usageMode === "remaining" && App.storedValue("usageMode") === "remaining")
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        function () {
            check("Settings shows the defaults and the notice", settings.visible && page !== null
                  && page.cfg_refreshInterval === 300 && settings.notSavedShown === true)
            page.cfg_usageMode = "used"
            settings.apply()
            return 200
        },
        function () {
            check("Apply while the folder is open stores nothing", settings.notSavedShown === true
                  && App.storedValue("usageMode") === "remaining" && App.storedValue("refreshInterval") === 900)
            check("the settings folder can be fixed", App.setSettingsFolderMode(448))
            settings.apply()
            return 300
        },
        function () {
            check("Apply after the fix saves and clears the notice", settings.notSavedShown === false
                  && App.storedValue("usageMode") === "used" && App.storedValue("refreshInterval") === 900
                  && App.fileMode() === 384)
            check("the open page reloads from the recovered settings", page !== null
                  && page.cfg_refreshInterval === 900 && page.cfg_usageMode === "used" && settings.applyEnabled === false,
                  "cfg_refreshInterval " + (page ? page.cfg_refreshInterval : "(no page)"))
            settings.accept()
            return 300
        },
        function () {
            check("OK after the recovery keeps the stored settings", settings.visible === false
                  && config.refreshInterval === 900 && App.storedValue("refreshInterval") === 900
                  && App.storedValue("usageMode") === "used" && App.storedValue("chatSiteZoom") === "{\"claude\":110}",
                  "stored refreshInterval " + App.storedValue("refreshInterval"))
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        // review-1 #2: a hold on Automatic backup (an import confirmation
        // open) ends when Settings is closed, through the page's
        // Component.onDestruction, as in Plasma.
        function () {
            check("Settings opens on General again", settings.visible && page !== null
                  && settings.currentSource === "configGeneral.qml")
            page.restoreHoldWait = 100
            page.holdAutoBackup()
            checks.holdStamp = config.backupRestoreAt
            return 350
        },
        function () {
            check("the page holds Automatic backup", checks.holdStamp !== "" && page.restoreHold !== ""
                  && config.backupRestoreAt !== "" && settings.applyEnabled === false,
                  "hold '" + checks.holdStamp + "', apply " + settings.applyEnabled)
            settings.close()
            return 300
        },
        function () {
            check("closing Settings destroys the held page", settings.visible === false && settings.currentPage === null)
            check("its onDestruction ended the hold", config.backupRestoreAt === "" && App.storedValue("backupRestoreAt") === "",
                  "backupRestoreAt '" + config.backupRestoreAt + "'")
            checks.reemitsBefore = config.reemitCount
            return 500
        },
        function () {
            check("no hold refresh after the close", config.reemitCount === checks.reemitsBefore && config.backupRestoreAt === "",
                  (config.reemitCount - checks.reemitsBefore) + " re-emits")
            check("no QML warning while Settings opened, applied and closed its pages",
                  checks.qmlWarningsBefore >= 0 && App.qmlWarnings() === checks.qmlWarningsBefore,
                  (App.qmlWarnings() - checks.qmlWarningsBefore) + " new")
            // R2: main.qml's `expanded = false` (the popup's Minimize button).
            appWindow.plasmoidItem.expanded = false
            return 300
        },
        // R3.4 (M16): without single instance nothing could bring a hidden
        // window back, so Minimize keeps it; with it, Minimize hides.
        function () {
            check("M16a: expanded = false keeps the window without single instance",
                  App.instance.available === false && appWindow.hideOnCollapse === false
                  && appWindow.visible === true && appWindow.plasmoidItem.expanded === true)
            App.simulateInstance(true)
            appWindow.plasmoidItem.expanded = false
            return 300
        },
        function () {
            check("M16b: with single instance, expanded = false hides the window (the app keeps running)",
                  appWindow.hideOnCollapse === true && appWindow.visible === false
                  && appWindow.plasmoidItem.expanded === false)
            checks.chatShownBefore = config.showChatTab
            config.showChatTab = false
            checks.presentsBefore = App.presents()
            App.simulateShow("chat", "hw-check-token")
            return 300
        },
        function () {
            check("M16c: Show(chat) with Chat hidden shows the window on Usage",
                  appWindow.visible === true && appWindow.plasmoidItem.expanded === true
                  && appWindow.plasmoidItem.popupTab === "usage", "tab " + appWindow.plasmoidItem.popupTab)
            // review-6 L1: one present(), so the token goes to the one activation.
            check("showing a hidden window presents it once and uses the token",
                  App.presents() - checks.presentsBefore === 1 && App.tokenPending() === false,
                  (App.presents() - checks.presentsBefore) + " present(s)")
            config.showChatTab = checks.chatShownBefore
            checks.activeBefore = appWindow.active
            checks.presentsBefore = App.presents()
            App.simulateToggle("hw-check-token")
            return 300
        },
        function () {
            check("Toggle on a shown, active window hides it", checks.activeBefore === true && appWindow.visible === false,
                  "active before " + checks.activeBefore)
            // review-6 I2: the hiding call's token is not kept for a later present().
            check("the hiding Toggle keeps no token and presents nothing",
                  App.tokenPending() === false && App.presents() === checks.presentsBefore)
            App.simulateToggle()
            return 300
        },
        function () {
            check("the next Toggle shows it again", appWindow.visible === true && appWindow.plasmoidItem.expanded === true)
            check("the showing Toggle presents once", App.presents() - checks.presentsBefore === 1,
                  (App.presents() - checks.presentsBefore) + " present(s)")
            checks.presentsBefore = App.presents()
            App.simulateShow("", "hw-check-token")
            return 300
        },
        function () {
            check("Show on a shown window presents it once and uses the token",
                  appWindow.visible === true && App.presents() - checks.presentsBefore === 1 && App.tokenPending() === false,
                  (App.presents() - checks.presentsBefore) + " present(s)")
            appWindow.plasmoidItem.expanded = false
            return 300
        },
        // review-6 L4: losing the name brings a hidden window back.
        function () {
            check("M16d: hidden before the name is lost", appWindow.visible === false && App.instance.available === true)
            App.simulateInstance(false)
            return 300
        },
        function () {
            check("M16d: losing the name shows the hidden window",
                  App.instance.available === false && appWindow.visible === true && appWindow.plasmoidItem.expanded === true)
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        // R2: Escape = Cancel, Return = OK.
        function () {
            page.cfg_refreshInterval = 120
            check("Escape: sent", App.sendKey(settings, Qt.Key_Escape))
            return 200
        },
        function () {
            check("Escape with changes asks first (Cancel)", settings.visible && settings.promptOpen === true)
            settings.discard()
            return 300
        },
        function () {
            check("Discard after Escape closes without storing", settings.visible === false && config.refreshInterval === 900)
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        function () {
            page.cfg_refreshInterval = 120
            check("Return: sent", App.sendKey(settings, Qt.Key_Return))
            return 300
        },
        function () {
            check("Return applies and closes (OK)", settings.visible === false && config.refreshInterval === 120
                  && App.storedValue("refreshInterval") === 120)
            check("no QML warning in the R2 steps", App.qmlWarnings() === checks.qmlWarningsBefore,
                  (App.qmlWarnings() - checks.qmlWarningsBefore) + " new")
            // The URL guard refused nothing the app itself loads...
            check("the URL guard refused nothing in the whole run", App.guardRefusals() === 0,
                  App.guardRefusals() + " refusal(s)")
            // ...and is installed: a file outside the app and Qt is refused.
            var probe = Qt.createComponent("file:///hw-guard-probe/none.qml")
            var error = probe.status === Component.Error ? probe.errorString() : ""
            check("the URL guard is installed (a probe outside the app is refused)",
                  error.indexOf("hearthwire-refused") >= 0 && App.guardRefusals() === 1,
                  "refusals " + App.guardRefusals())
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        // R4 P2c: About, the last category, with no settings.
        function () {
            var list = settings.categoryList
            // Task 015: Omarchy comes before About.
            check("About is the last category, after config.qml's and Omarchy",
                  list.length === settings.configModel.count + 2 && list[list.length - 1] === settings.aboutCategory
                  && list[list.length - 2] === settings.omarchyCategory
                  && settings.aboutCategory.name === "About", list.length + " categories")
            page.cfg_refreshInterval = 121
            settings.openCategory(settings.aboutCategory)
            return 200
        },
        function () {
            check("switching to About with unsaved changes asks first",
                  settings.promptOpen === true && settings.currentSource === "configGeneral.qml")
            settings.discard()
            return 800
        },
        function () {
            var about = App.about
            check("About opens, titled About, Apply off", settings.currentSource === "about" && settings.aboutShown
                  && page !== null && page.title === "About" && settings.applyEnabled === false
                  && config.refreshInterval === 120)
            check("About has no cfg_ properties",
                  Object.keys(page).filter(function (key) { return key.indexOf("cfg_") === 0 }).length === 0)
            check("About shows App.about's values",
                  shownText("aboutName") === "Hearthwire"
                  && shownText("aboutAppVersion") === "hearthwire-hyprland " + about.version
                  && shownText("aboutComment") === about.comment && shownText("aboutLicense") === "MIT"
                  && shownText("aboutAuthors") === about.authors && shownText("aboutWebsite") === about.website
                  && shownText("aboutBugReportUrl") === about.bugReportUrl
                  && /^https:\/\//.test(about.website) && /^https:\/\//.test(about.bugReportUrl)
                  && about.version !== "" && about.comment !== "" && about.authors !== "",
                  "website " + about.website)
            // review-7 I2: the label follows the number of authors.
            var authorsLabel = checks.findByName(page, "aboutAuthorsLabel")
            var shownLabel = authorsLabel ? authorsLabel.text : ""
            page.about = Object.assign({}, about, {authorCount: 2, authors: "A, B"})
            var manyLabel = authorsLabel ? authorsLabel.text : ""
            page.about = Object.assign({}, about, {authorCount: 1})
            var oneLabel = authorsLabel ? authorsLabel.text : ""
            page.about = Qt.binding(function () { return App.about })
            check("About says Author: for one author and Authors: for more",
                  about.authorCount >= 1 && shownLabel === (about.authorCount === 1 ? "Author:" : "Authors:")
                  && manyLabel === "Authors:" && oneLabel === "Author:" && shownText("aboutAuthors") === about.authors,
                  "count " + about.authorCount + ": " + shownLabel + ", " + manyLabel + ", " + oneLabel)
            shot(settings, "settings-about.png")
            checks.findByName(page, "aboutCopyWebsite").clicked()
            check("Copy puts the website on the clipboard", App.clipboardText() === about.website)
            checks.findByName(page, "aboutCopyBugReportUrl").clicked()
            check("Copy puts the bug report address on the clipboard", App.clipboardText() === about.bugReportUrl)
            check("only the two links can be copied", App.copyAbout("comment") === false && App.copyAbout("") === false
                  && App.clipboardText() === about.bugReportUrl)
            check("About's links are plain read-only text", checks.findByName(page, "aboutWebsite").readOnly === true
                  && checks.findByName(page, "aboutWebsite").textFormat === TextEdit.PlainText)
            check("opening About leaves Apply off", settings.applyEnabled === false)
            settings.openCategory(settings.configModel.get(0))
            return 800
        },
        function () {
            check("leaving About never asks", settings.promptOpen === false && settings.currentSource === "configGeneral.qml"
                  && page !== null && settings.applyEnabled === false,
                  "prompt " + settings.promptOpen + ", " + settings.currentSource + ", apply " + settings.applyEnabled)
            settings.openCategory(settings.aboutCategory)
            return 800
        },
        function () {
            check("About opens again without asking", settings.promptOpen === false && settings.aboutShown)
            checks.reemitsBefore = config.reemitCount
            settings.accept()
            return 300
        },
        function () {
            check("OK on About only closes: nothing written, no re-emit",
                  settings.visible === false && config.reemitCount === checks.reemitsBefore,
                  (config.reemitCount - checks.reemitsBefore) + " re-emits")
            check("no QML warning on the About steps", App.qmlWarnings() === checks.qmlWarningsBefore,
                  (App.qmlWarnings() - checks.qmlWarningsBefore) + " new")
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        // Task 015 phase C: the Omarchy page, with the real DataSource and the
        // fixture book (its commands: replies.json), after the About steps.
        function () {
            checks.warningsBeforeOmarchy = App.qmlWarnings()
            settings.openCategory(settings.omarchyCategory)
            return 1000
        },
        function () {
            check("015 C: Omarchy is the category before About",
                  settings.categoryList[settings.categoryList.length - 2] === settings.omarchyCategory
                  && settings.categoryList[settings.categoryList.length - 1] === settings.aboutCategory
                  && settings.omarchyCategory.name === "Omarchy")
            check("015 C: the Omarchy page opens, titled Omarchy, with no cfg_ property and Apply off",
                  settings.currentSource === "omarchy" && page !== null && page.title === "Omarchy"
                  && settings.applyEnabled === false
                  && Object.keys(page).filter(function (key) { return key.indexOf("cfg_") === 0 }).length === 0)
            check("015 C: the page read the status through the helper (fixture book) and is idle",
                  page.status !== null && page.status.omarchy === true && page.status.hyprland === "lua"
                  && page.status.collectors.length === 7 && page.busyItem === "" && page.issued.length === 1,
                  "busy '" + page.busyItem + "', issued " + page.issued.length)
            check("015 C: the key picker starts at the default key",
                  page.composedKey === "SUPER+CTRL+ALT+U"
                  && checks.shownText("keyPreview") === "Shortcut: SUPER + CTRL + ALT + U")
            shot(settings, "settings-omarchy.png")
            checks.findByName(page, "keyAdd").clicked()
            return 800
        },
        function () {
            // The fixture book answers the default key as installed, with a clash.
            check("015 C: Add keybind sends the picked key and shows the conflict warning",
                  page.issued.length === 2 && /--omarchy-setup add --keybind --key SUPER\+CTRL\+ALT\+U$/.test(page.issued[1])
                  && page.status.keybind === true && page.status.keyConflict === true
                  && checks.findByName(page, "conflictMessage").visible === true
                  && checks.findByName(page, "keyChange").visible === true
                  && App.keybind() === "SUPER+CTRL+ALT+U",
                  "issued " + page.issued.length + ", " + JSON.stringify(page.status))
            shot(settings, "settings-omarchy-conflict.png")
            checks.findByName(page, "keyRemove").clicked()
            return 800
        },
        function () {
            check("015 C: Remove sends remove --keybind and the page shows no key installed",
                  page.issued.length === 3 && /--omarchy-setup remove --keybind$/.test(page.issued[2])
                  && page.status.keybind === false && checks.findByName(page, "keyAdd").visible === true)
            check("015 C: no QML warning on the Omarchy steps", App.qmlWarnings() === checks.warningsBeforeOmarchy,
                  (App.qmlWarnings() - checks.warningsBeforeOmarchy) + " new")
            // The wording catalog is live: an override reaches i18n() (F6).
            // qmllint disable unqualified
            check("015 F6: the app's wording catalog overrides a plasmoid text (and leaves a kept one alone)",
                  i18n("That text is too long.")
                  === "That text is too long. A personality can have at most 8000 characters; a prompt 32000."
                  && i18n("Panel icon:") === "Panel icon:",
                  i18n("That text is too long."))
            // qmllint enable unqualified
            settings.openCategory(settings.configModel.get(0))
            return 600
        },
        // Task 015 B3, ledger row 62: AppWindow's Settings-close hook.
        function () {
            settings.close()
            checks.warningsBefore015 = App.qmlWarnings()
            config.chatSignInStorage = "encrypted"
            // The fixture book answers the Omarchy page's commands (phase C).
            for (var i = 0; i < checks.omarchyCommands.length; i++)
                probe.connectSource(checks.omarchyCommands[i])
            return 1500
        },
        function () {
            var status = checks.rawJson(checks.omarchyCommands[0])
            var taken = checks.rawJson(checks.omarchyCommands[1])
            var clear = checks.rawJson(checks.omarchyCommands[2])
            check("015: the fixture book answers --omarchy-setup and --agents-panel clear",
                  status !== undefined && status.ok === true && status.hyprland === "lua" && status.key === null
                  && status.collectors.length === 7 && taken !== undefined && taken.ok === false
                  && taken.error === "key-taken" && clear !== undefined && clear.ok === true && clear.removed === 0,
                  JSON.stringify([status, taken, clear]))
            var root = appWindow.plasmoidItem
            check("015: encrypted mode with the vault state read (the hook's premise)",
                  root.chatShown && root.chatStorageMode === "encrypted" && root.chatVaultState === "unavailable"
                  && settings.visible === false, "state '" + root.chatVaultState + "'")
            checks.statusRunsBefore = checks.statusRuns
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        function () {
            check("015: opening Settings runs no vault status", checks.statusRuns === checks.statusRunsBefore,
                  (checks.statusRuns - checks.statusRunsBefore) + " run(s)")
            settings.close()
            return 600
        },
        function () {
            check("015 row 62: closing Settings re-reads the vault state once (vaultMayHaveChanged)",
                  settings.visible === false && checks.statusRuns === checks.statusRunsBefore + 1,
                  (checks.statusRuns - checks.statusRunsBefore) + " status run(s)")
            config.chatSignInStorage = "memory"
            return 800
        },
        function () {
            checks.statusRunsBefore = checks.statusRuns
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        function () {
            settings.close()
            return 600
        },
        function () {
            check("015 row 62: in memory mode closing Settings runs no vault status",
                  settings.visible === false && checks.statusRuns === checks.statusRunsBefore,
                  (checks.statusRuns - checks.statusRunsBefore) + " status run(s)")
            // The app settings API (App.*), saved at once into "app" (0600).
            var flags = App.setAppFlag("omarchyBar", true) && App.setAgentsPanelProvider("devin", true)
                && App.setKeybind("SUPER+CTRL+U")
            var refused = !App.setAppFlag("keybind", true) && !App.setAgentsPanelProvider("agy", true)
                && !App.setKeybind("SUPER+U\") os.execute(\"x") && !App.setKeybind("CTRL+ALT+F2")
            check("015: the app settings API stores valid values and refuses the rest",
                  flags && refused && App.appFlag("omarchyBar") === true && App.storedAppValue("omarchyBar") === true
                  && JSON.stringify(App.storedAppValue("agentsPanelProviders")) === "{\"devin\":true}"
                  && App.storedAppValue("keybind") === "SUPER+CTRL+U" && App.keybind() === "SUPER+CTRL+U"
                  && App.storedAppValue("keybind") !== undefined && App.fileMode() === 384,
                  "stored " + JSON.stringify(App.storedAppValue("agentsPanelProviders")) + ", key "
                  + App.storedAppValue("keybind") + ", mode " + App.fileMode().toString(8))
            // Close with background on and the name owned: hides.
            check("015: background set", App.setAppFlag("background", true) && App.storedAppValue("background") === true)
            App.simulateInstance(true)
            App.holdQuit(true)
            checks.quitsBefore = App.quitRequests()
            appWindow.close()
            return 300
        },
        function () {
            check("015: with background on and the name owned, Close hides the window and keeps running",
                  appWindow.visible === false && appWindow.plasmoidItem.expanded === false
                  && App.quitRequests() === checks.quitsBefore && App.tokenPending() === false,
                  "visible " + appWindow.visible + ", quits " + (App.quitRequests() - checks.quitsBefore))
            App.simulateShow("", "")
            return 300
        },
        function () {
            check("015: a later launch shows the hidden window again", appWindow.visible === true
                  && appWindow.plasmoidItem.expanded === true)
            App.setAppFlag("background", false)
            appWindow.close()
            return 300
        },
        function () {
            check("015: with background off, Close quits even with the name owned",
                  App.quitRequests() === checks.quitsBefore + 1, (App.quitRequests() - checks.quitsBefore) + " quit(s)")
            App.setAppFlag("background", true)
            App.simulateInstance(false)
            App.simulateShow("", "")
            return 300
        },
        function () {
            check("015: no QML warning in the 015 steps", App.qmlWarnings() === checks.warningsBefore015,
                  (App.qmlWarnings() - checks.warningsBefore015) + " new")
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        // R3.4: closing the window quits, Settings and its changes go too
        // (task 015: also with background on, when no other launch could
        // reach this copy).
        function () {
            page.cfg_refreshInterval = 333
            App.holdQuit(true)
            appWindow.close()
            return 300
        },
        function () {
            check("closing the window quits; open Settings closes without asking, its change dropped",
                  App.quitRequests() === checks.quitsBefore + 2 && settings.visible === false && settings.promptOpen === false
                  && config.refreshInterval === 120 && App.storedValue("refreshInterval") === 120
                  && App.appFlag("background") === true && App.instance.available === false,
                  "quit " + (App.quitRequests() - checks.quitsBefore) + ", refreshInterval " + config.refreshInterval)
            Plasmoid.internalAction("configure").trigger()
            return 800
        },
        // Task 016 (ledger row 30): SIGTERM/SIGINT reach the window as
        // App.quitRequested (SignalQuit -> AppTools::requestQuit()) and take
        // the same quit path: one quit, open Settings closed, its change dropped.
        function () {
            check("016: Settings open again before the signal quit", settings.visible === true)
            page.cfg_refreshInterval = 444
            App.holdQuit(true)
            App.quitRequested()
            return 300
        },
        function () {
            check("016: a signal's quit request quits once; open Settings closes without asking, its change dropped",
                  App.quitRequests() === checks.quitsBefore + 3 && settings.visible === false && settings.promptOpen === false
                  && config.refreshInterval === 120 && App.storedValue("refreshInterval") === 120,
                  "quit " + (App.quitRequests() - checks.quitsBefore) + ", refreshInterval " + config.refreshInterval)
            return 100
        },
        // Task 016 C+D: the tray icon.
        function () {
            App.simulateInstance(true)
            App.setAppFlag("tray", false)
            App.simulateTrayHost(true)
            var state = App.trayState()
            check("016: tray off: no icon, even with a host", state.shown === false && state.hostPresent === true)
            App.setAppFlag("tray", true)
            state = App.trayState()
            check("016: tray on with the background, a host and the name: shown with its menu",
                  state.shown === true && state.menu.length === 4
                  && state.menu[0] === (appWindow.visible ? "Hide Hearthwire" : "Show Hearthwire")
                  && state.menu[1] === "Refresh" && state.menu[2] === "Settings…" && state.menu[3] === "Quit Hearthwire",
                  JSON.stringify(state.menu))
            check("016: the tray's level and tooltip are the usage tooltip's",
                  state.level === appWindow.trayLevel && state.text === appWindow.trayText
                  && state.text.indexOf("Hearthwire\n") === 0 && !/[<>&]/.test(state.text)
                  && ["none", "normal", "warning", "critical"].indexOf(state.level) >= 0,
                  state.level + ", " + state.text.split("\n").length + " line(s)")
            App.setAppFlag("background", false)
            check("016: background off hides the tray icon and turns the tray off",
                  App.trayState().shown === false && App.appFlag("tray") === false
                  && App.storedAppValue("tray") === false)
            App.setAppFlag("background", true)
            check("016: background on again keeps the tray off; the tray can't be on without it",
                  App.trayState().shown === false && App.appFlag("tray") === false)
            App.setAppFlag("tray", true)
            check("016: tray on again shows it", App.trayState().shown === true)
            if (appWindow.visible)
                App.simulateTrayAction("trayShowHide")
            return 300
        },
        function () {
            check("016: tray Show/Hide hides a shown window", appWindow.visible === false
                  && App.trayState().menu[0] === "Show Hearthwire")
            checks.presentsBefore = App.presents()
            App.simulateTrayAction("activate")
            return 300
        },
        function () {
            check("016: a left click on the tray icon shows the window, presented once",
                  appWindow.visible === true && App.presents() === checks.presentsBefore + 1
                  && App.trayState().menu[0] === "Hide Hearthwire",
                  "presents " + (App.presents() - checks.presentsBefore))
            App.simulateTrayAction("trayShowHide")
            return 300
        },
        function () {
            check("016: tray Show/Hide hides it again", appWindow.visible === false)
            App.simulateTrayAction("traySettings")
            return 800
        },
        function () {
            check("016: tray Settings… opens Settings", settings.visible === true)
            if (page && page.cfg_refreshInterval !== undefined)
                page.cfg_refreshInterval = 555
            App.holdQuit(true)
            App.simulateTrayAction("trayQuit")
            return 300
        },
        function () {
            check("016: tray Quit quits once on the same path; open Settings closes, its change dropped",
                  App.quitRequests() === checks.quitsBefore + 4 && settings.visible === false && settings.promptOpen === false
                  && config.refreshInterval === 120,
                  "quit " + (App.quitRequests() - checks.quitsBefore) + ", refreshInterval " + config.refreshInterval)
            return -1
        }
    ]

    // --shots without --checks: the Usage tab and every settings page.
    readonly property var shotSteps: [
        function () {
            appWindow.plasmoidItem.popupTab = "chat"
            return 4000
        },
        function () {
            shot(appWindow, "chat.png")
            checks.showUsage()
            return 1500
        },
        function () {
            shot(appWindow, "usage.png")
            Plasmoid.internalAction("configure").trigger()
            return 1500
        },
        function () {
            shot(settings, "settings-general.png")
            checks.defaultWidth = settings.width
            settings.width = settings.minimumWidth
            return 1000
        },
        function () {
            shot(settings, "settings-general-min.png")
            settings.width = checks.defaultWidth
            settings.openCategory(settings.configModel.get(1))
            return 1500
        },
        function () {
            shot(settings, "settings-usage.png")
            settings.openCategory(settings.configModel.get(2))
            return 1500
        },
        function () {
            shot(settings, "settings-chat.png")
            settings.openCategory(settings.aboutCategory)
            return 1500
        },
        function () {
            shot(settings, "settings-about.png")
            return -1
        }
    ]
    readonly property var plan: App.runChecks() ? checks.steps : checks.shotSteps

    Timer {
        id: driver
        running: checks.active
        interval: 100
        onTriggered: {
            var wait = -1
            try {
                wait = checks.plan[checks.step]()
            } catch (error) {
                checks.check("step " + checks.step, false, String(error))
            }
            checks.step += 1
            if (wait < 0 || checks.step >= checks.plan.length) {
                console.info("SPIKE CHECKS: " + checks.failures + " failed")
                App.finish(checks.failures === 0 ? 0 : 1)
                return
            }
            driver.interval = Math.max(1, wait)
            driver.start()
        }
    }
}
