import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import QtQuick.Controls.Material
import Hearthwire.Compat.Kirigami as Kirigami
import Hearthwire.Compat.Plasmoid
import Hearthwire.App
import "qrc:/qt/qml/Hearthwire/Plasmoid/SettingsLogic.js" as SettingsLogic
import "TrayLogic.js" as TrayLogic

// The app window: the plasmoid's main.qml (unchanged, from the synced
// Hearthwire.Plasmoid module) lives here without a panel, and its
// fullRepresentation fills the window. expanded follows the window: shown
// = expanded. `expanded = true` shows and raises a hidden window.
// Task 012 R3.4:
// - Minimize (main.qml's `expanded = false`, the popup's button) hides the
//   window only while this copy owns the single-instance name
//   (hideOnCollapse = App.instance.available): it keeps running (refresh,
//   alerts) and a new launch, --toggle or --tab brings it back. Without a
//   session bus nothing could bring it back (review-4 S3), so expanded is
//   set back to true and the window stays.
// - Closing the window (its close button, Hyprland's killactive, Super+W)
//   quits the app; an open Settings dialog closes too and its unapplied
//   changes are dropped, as Cancel + Discard would, without asking. The
//   helpers stop as the engine is torn down.
// - Task 015: with "Keep running in the background" on (settings.json
//   app.background) and this copy owning the single-instance name
//   (App.hidesOnClose()), closing hides the window instead, as Minimize
//   does: the app keeps running and a launch, --toggle or --tab brings it
//   back. Settings stays as it is. --background (the login start) starts
//   hidden when this copy owns the name (App.startHidden).
// - Task 016: SIGTERM and SIGINT (App.quitRequested) take the same quit
//   path as closing the window does when it quits (quitApp()).
// - Task 016: the tray icon (App.tray, opt-in, only with the background on).
//   Its Show/Hide goes by visibility alone: a shown window hides (the
//   Minimize path), a hidden one comes up (bringUp(), presented once with
//   the token Qt's tray got from the host). Refresh = main.qml's refresh(),
//   Settings opens the dialog, Quit is App.quitRequested -> quitApp().
//   Its level dot and tooltip come from main.qml's tooltipSections
//   (TrayLogic.js); the menu label follows the window.
// - A compositor's own minimize needs nothing here.
// - Focus loss never hides the window (main.qml's hideOnWindowDeactivate
//   is a panel popup's and is ignored).
// - Show(tab) / Toggle() from a later launch (SingleInstance.h) pick the
//   tab through SettingsLogic.shortcutPlan(), as the plasmoid's shortcut
//   does; Plasmoid.activated is not sent (shortcutOpens is panel-only).
// Settings opens from Plasmoid.internalAction("configure").
ApplicationWindow {
    id: window

    title: "Hearthwire"
    visible: !App.startHidden
    width: Kirigami.Units.gridUnit * 30
    height: Kirigami.Units.gridUnit * 36
    color: Kirigami.Theme.backgroundColor

    // Task 026: the text scaling factor (Kirigami.TextScale), live. Every
    // control in this window, its menus and dialogs take the window's font:
    // the style's own font (what a control outside any window has) times
    // the factor; at 1.0 it is the style's font unchanged.
    readonly property Control styleFont: Control {}
    font: Kirigami.TextScale.scaledFont(styleFont.font, Kirigami.TextScale.factor)

    Material.theme: Kirigami.Theme.dark ? Material.Dark : Material.Light
    Material.accent: Kirigami.Theme.highlightColor
    Material.background: Kirigami.Theme.backgroundColor
    Material.foreground: Kirigami.Theme.textColor

    // Only a copy others can reach (single instance) may hide.
    readonly property bool hideOnCollapse: App.instance.available

    // main.qml's PlasmoidItem (created at run time, so untyped here).
    property var plasmoidItem: null
    property Item full: null
    readonly property alias settings: settingsWindow

    Item {
        id: holder
        visible: false
    }

    Item {
        id: stage
        anchors.fill: parent
    }

    Component.onCompleted: {
        window.pushTray()
        var component = Qt.createComponent("qrc:/qt/qml/Hearthwire/Plasmoid/main.qml")
        if (component.status !== Component.Ready) {
            console.warn("main.qml:", component.errorString())
            return
        }
        window.plasmoidItem = component.createObject(holder)
        if (!window.plasmoidItem || !window.plasmoidItem.fullRepresentation)
            return
        window.plasmoidItem.expanded = window.visible
        window.full = window.plasmoidItem.fullRepresentation.createObject(stage)
        window.full.anchors.fill = stage
        window.plasmoidItem.fullRepresentationItem = window.full
        var preferredWidth = window.full.Layout.preferredWidth
        var preferredHeight = window.full.Layout.preferredHeight
        if (preferredWidth > 0)
            window.width = preferredWidth
        if (preferredHeight > 0)
            window.height = preferredHeight
        if (App.tray)
            App.tray.setWindowShown(window.visible)
        window.pushTray()
        window.pushTrayColors()
    }

    onVisibleChanged: {
        if (window.plasmoidItem)
            window.plasmoidItem.expanded = window.visible
        if (App.tray)
            App.tray.setWindowShown(window.visible)
    }

    // ---- the tray icon (task 016) ----------------------------------------
    // main.qml's state the icon reads (untyped: main.qml is made at run time).
    readonly property var traySections: window.plasmoidItem ? window.plasmoidItem.tooltipSections : []
    readonly property bool trayHasData: window.plasmoidItem ? window.plasmoidItem.hasData === true : false
    readonly property bool trayHasError: window.plasmoidItem ? window.plasmoidItem.lastError !== "" : false
    readonly property bool trayUsageOn: window.plasmoidItem
        ? window.plasmoidItem.usageShown === true && window.plasmoidItem.tooltipShowsUsage === true : false
    readonly property string trayLevel: TrayLogic.trayLevel(window.traySections, window.trayHasData,
                                                            window.trayHasError, window.trayUsageOn)
    readonly property string trayText: TrayLogic.trayText(window.traySections, window.trayHasData,
                                                          window.trayHasError, window.trayUsageOn)
    readonly property color trayWarningColor: window.plasmoidItem ? window.plasmoidItem.warnUsageColor : "transparent"
    readonly property color trayCriticalColor: window.plasmoidItem ? window.plasmoidItem.criticalUsageColor : "transparent"
    onTrayLevelChanged: window.pushTray()
    onTrayTextChanged: window.pushTray()
    onTrayWarningColorChanged: window.pushTrayColors()
    onTrayCriticalColorChanged: window.pushTrayColors()
    // The symbol's colour: the theme's text colour (the Omarchy theme's
    // foreground through ThemeWatcher), followed live, so it reads on the bar.
    readonly property color trayForegroundColor: Kirigami.Theme.textColor
    onTrayForegroundColorChanged: window.pushTrayColors()

    function pushTray() {
        if (App.tray)
            App.tray.setUsage(window.trayLevel, window.trayText)
    }

    function pushTrayColors() {
        if (App.tray && window.plasmoidItem)
            App.tray.setColors(window.trayWarningColor, window.trayCriticalColor, window.trayForegroundColor)
    }

    // Tray Show/Hide: by visibility alone.
    function trayShowHide() {
        var root = window.plasmoidItem
        if (window.visible) {
            // Hidden, not presented: the call's token is not kept for later.
            App.dropToken()
            if (root)
                root.expanded = false
            else if (window.hideOnCollapse)
                window.hide()
            return
        }
        window.bringUp()
    }

    Connections {
        target: App.tray
        function onShowHideRequested() {
            window.trayShowHide()
        }
        function onRefreshRequested() {
            if (window.plasmoidItem && typeof window.plasmoidItem.refresh === "function")
                window.plasmoidItem.refresh()
        }
        function onSettingsRequested() {
            settingsWindow.openDialog()
        }
    }

    Connections {
        target: window.plasmoidItem
        function onExpandedChanged() {
            var expanded = window.plasmoidItem.expanded
            if (expanded && !window.visible) {
                App.present(window)
            } else if (!expanded && window.visible) {
                if (window.hideOnCollapse)
                    window.hide()
                else
                    window.plasmoidItem.expanded = true
            }
        }
    }

    // A later launch: show on a tab ("" keeps the tab).
    function showTab(tab) {
        var root = window.plasmoidItem
        var plan = null
        if (root && tab !== "") {
            // The linter can't see into a qrc: JS import.
            // qmllint disable missing-property
            plan = SettingsLogic.shortcutPlan(tab, root.popupTabs, root.chatSiteIds.indexOf("ollama") >= 0)
            // qmllint enable missing-property
            if (plan.tab !== "")
                root.popupTab = plan.tab
            if (plan.site !== "")
                root.chatSiteId = plan.site
            if (plan.focusInput)
                root.ollamaFocusRequested()
        }
        window.bringUp()
    }

    // --toggle: hide a shown, active window; else show it.
    function toggle() {
        var root = window.plasmoidItem
        if (window.visible && window.active) {
            // Hidden, not presented: the call's token is not kept for later.
            App.dropToken()
            if (root)
                root.expanded = false
            return
        }
        window.bringUp()
    }

    // Expanded and presented exactly once (the call's token is used once,
    // for the one requestActivate()): a hidden window is presented by
    // onExpandedChanged above, a shown one here.
    function bringUp() {
        var root = window.plasmoidItem
        if (root && !root.expanded && !window.visible) {
            root.expanded = true
            if (window.visible)
                return
        }
        if (root)
            root.expanded = true
        App.present(window)
    }

    Connections {
        target: App.instance
        function onShowRequested(tab) {
            window.showTab(tab)
        }
        function onToggleRequested() {
            window.toggle()
        }
        // The name was lost: nothing can bring a hidden window back.
        function onAvailableChanged() {
            if (!App.instance.available && !window.visible)
                window.showTab("")
        }
    }

    onClosing: (close) => {
        if (App.hidesOnClose()) {
            close.accepted = false
            // Hidden, not presented: the call's token is not kept for later.
            App.dropToken()
            if (window.plasmoidItem)
                window.plasmoidItem.expanded = false
            if (window.visible)
                window.hide()
            return
        }
        window.quitApp()
    }

    // The one way the app quits: closing the window (when it does not hide),
    // SIGTERM/SIGINT and the tray's Quit (task 016, App.quitRequested). An open Settings
    // dialog closes and its unapplied changes are dropped without asking.
    function quitApp() {
        settingsWindow.dropAndClose()
        App.quit()
    }

    Connections {
        target: App
        function onQuitRequested() {
            window.quitApp()
        }
    }

    Connections {
        target: App.host
        function onConfigureRequested() {
            settingsWindow.openDialog()
        }
    }

    SettingsWindow {
        id: settingsWindow
    }

    // The Omarchy page asks for one usage refresh (a bar module was added or
    // updated, Agents-panel switches were turned on) so the bar file and the
    // records appear now, not at the next timer.
    Connections {
        target: settingsWindow
        function onUsageRefreshRequested() {
            if (window.plasmoidItem && typeof window.plasmoidItem.refresh === "function")
                window.plasmoidItem.refresh()
        }
    }

    // Settings can delete or change the encrypted folder while the Chat tab
    // stays shown: when it closes, the Chat tab reads the state again.
    Connections {
        target: settingsWindow
        function onVisibleChanged() {
            if (!settingsWindow.visible && window.plasmoidItem
                    && typeof window.plasmoidItem.vaultMayHaveChanged === "function")
                window.plasmoidItem.vaultMayHaveChanged()
        }
    }

    // Fixture builds only (SpikeChecks.qml is not in a release build).
    Loader {
        active: App.fixtures
        source: "SpikeChecks.qml"
    }
}
