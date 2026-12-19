import QtQuick
import QtQuick.Layouts
import QtQuick.Controls
import QtQuick.Controls.Material
import Hearthwire.Compat.Kirigami as Kirigami
import Hearthwire.Compat.Plasmoid
import Hearthwire.App

// Plasma's applet settings dialog, rebuilt from config.qml's ConfigModel.
// The page logic follows plasma-desktop 6.8's AppletConfiguration.qml:
// - a page opens with cfg_<key> = configuration[<key>] for every key of
//   Plasmoid.configuration, "<key>Default" entries included;
// - Apply is enabled by any cfg_<key>Changed (compared with the stored
//   value), configurationChanged() or unsavedChanges;
// - Apply calls the page's saveConfig(), writes every cfg_<key> the page
//   has, then writeConfig(); OK applies and closes;
// - Cancel, closing the window or picking another page with unsaved
//   changes asks: Apply, Discard or Cancel.
// Plasma 6.8 has no Defaults button for applets; neither has this.
// Ledger 81 (028 review H1): the store may read its file again while a page
// is open (it was unreadable at the start, then the user fixed it); its
// recovered() makes the page stale: it showed defaults. A page with no
// unsaved change opens again from the stored values at once; one with
// changes writes only the keys the user changed on it (Apply or OK), then
// opens again. Its writes are the user's (setUserWrites, ConfigStore.h).
// After config.qml's categories come the app's own Omarchy page
// (OmarchyPage.qml, task 015) and About (AboutPage.qml, task 012 R4 P2c),
// always last: neither has cfg_ settings (the Omarchy page acts at once), so
// opening them never enables Apply, leaving them never asks, and OK there
// only closes.
// Keys as in Plasma's dialog: Return/Enter = OK, Escape = Cancel. They act
// only when the control with focus leaves the key alone (a text area keeps
// its Return, an open ComboBox list or the prompt its Escape).
// Like Plasma's ConfigView (deleted once hidden), a hidden dialog destroys
// its page on a later turn: the page's Component.onDestruction runs (it
// ends an Automatic backup hold) and its DataSources stop their helpers.
ApplicationWindow {
    id: dialog

    title: i18n("Hearthwire Settings")
    // Wide enough by default for General's form in two columns (it needs
    // about 34 grid units beside the category list); at the minimum the
    // form is one column and its widest row (Notifications, about 25 grid
    // units) still fits (review-4 S1; checked by the fixture checks).
    width: Kirigami.Units.gridUnit * 48
    height: Kirigami.Units.gridUnit * 35
    minimumWidth: Kirigami.Units.gridUnit * 39
    minimumHeight: Kirigami.Units.gridUnit * 21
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

    readonly property string packageBase: "qrc:/qt/qml/Hearthwire/Plasmoid/"
    property QtObject configModel: null
    property string currentSource
    property bool wasConfigurationChangedSignalSent: false
    readonly property Item currentPage: stack.currentItem
    readonly property bool applyEnabled: applyButton.enabled
    readonly property bool promptOpen: prompt.visible
    // The "can't be saved" notice (task 017 H2a), for the fixture checks.
    readonly property bool notSavedShown: notSaved.visible
    readonly property string notSavedText: notSaved.visible ? App.settingsProblem : ""
    // The category a prompt was opened for; null = the dialog is closing.
    property QtObject pendingItem: null
    // The category shown, the values its page opened with, and whether the
    // store has read its file again since (ledger 81).
    property QtObject currentCategory: null
    property var pageBase: ({})
    property bool pageStale: false
    property bool applying: false

    // i18n() is the app's context property (LocalizedContext).
    // qmllint disable unqualified
    readonly property QtObject aboutCategory: QtObject {
        readonly property string name: i18n("About")
        readonly property string icon: "help-about"
        readonly property string source: "about"
        readonly property bool visible: true
    }
    readonly property QtObject omarchyCategory: QtObject {
        readonly property string name: i18n("Omarchy")
        readonly property string icon: "preferences-system-windows"
        readonly property string source: "omarchy"
        readonly property bool visible: true
    }
    // qmllint enable unqualified
    readonly property bool aboutShown: dialog.currentSource === dialog.aboutCategory.source
    readonly property bool omarchyShown: dialog.currentSource === "omarchy"
    // The Omarchy page asks for a usage refresh (a bar module was added or
    // updated, Agents-panel switches were turned on); AppWindow runs it.
    signal usageRefreshRequested()
    // config.qml's categories, then Omarchy and About.
    readonly property var categoryList: {
        var list = []
        var model = dialog.configModel
        for (var i = 0; model && i < model.count; i++)
            list.push(model.get(i))
        list.push(dialog.omarchyCategory)
        list.push(dialog.aboutCategory)
        return list
    }

    function load() {
        if (dialog.configModel)
            return true
        var component = Qt.createComponent(dialog.packageBase + "config.qml")
        if (component.status !== Component.Ready) {
            console.warn("config.qml:", component.errorString())
            return false
        }
        dialog.configModel = component.createObject(dialog)
        return dialog.configModel !== null
    }

    function openDialog() {
        if (!dialog.load())
            return
        // Plasma makes a new dialog for each opening: fresh pages, first
        // category, Apply off. While shown it only comes to the front.
        if (!dialog.visible) {
            stack.clear()
            dialog.wasConfigurationChangedSignalSent = false
            if (dialog.configModel.count > 0)
                dialog.open(dialog.configModel.get(0))
        }
        dialog.show()
        dialog.raise()
        dialog.requestActivate()
    }

    function closingAllowed() {
        if (applyButton.enabled) {
            dialog.pendingItem = null
            prompt.open()
            return false
        }
        return true
    }

    function saveConfig() {
        // About and Omarchy have nothing to save (Omarchy acts at once).
        if (dialog.aboutShown || dialog.omarchyShown)
            return
        var config = Plasmoid.configuration
        var page = stack.currentItem
        // The page's own handling first, so it can still set cfg_ values.
        if (page.saveConfig)
            page.saveConfig()
        var stale = dialog.pageStale
        if (config.setUserWrites)
            config.setUserWrites(true)
        try {
            config.keys().forEach(function (key) {
                var cfgKey = "cfg_" + key
                if (!(cfgKey in page))
                    return
                // A stale page: only what the user changed on it.
                if (stale && dialog.sameValue(page[cfgKey], dialog.pageBase[key]))
                    return
                config[key] = page[cfgKey]
            })
        } finally {
            if (config.setUserWrites)
                config.setUserWrites(false)
        }
        Plasmoid.configuration.writeConfig()
    }

    function sameValue(a, b) {
        return a == b || String(a) == String(b)
    }

    // ConfigStore.recovered(): see the header.
    function storeRecovered() {
        if (!dialog.visible || !stack.currentItem || !dialog.currentCategory
                || dialog.aboutShown || dialog.omarchyShown)
            return
        if (dialog.applying || applyButton.enabled) {
            dialog.pageStale = true
            return
        }
        dialog.open(dialog.currentCategory)
    }

    Connections {
        target: Plasmoid.configuration
        ignoreUnknownSignals: true
        function onRecovered() {
            dialog.storeRecovered()
        }
    }

    function isConfigurationChanged() {
        var config = Plasmoid.configuration
        var page = stack.currentItem
        if (!page)
            return false
        return config.keys().some(function (key) {
            var cfgKey = "cfg_" + key
            if (!page.hasOwnProperty(cfgKey))
                return false
            return config[key] != page[cfgKey]
                && String(config[key]) != String(page[cfgKey])
        })
    }

    function settingValueChanged() {
        var page = stack.currentItem
        // A page going away (its onDestruction may still write settings).
        if (!page)
            return
        applyButton.enabled = dialog.wasConfigurationChangedSignalSent || dialog.isConfigurationChanged()
            || (page && page.unsavedChanges === true)
    }

    function open(item) {
        dialog.currentSource = item.source
        dialog.currentCategory = item
        dialog.pageStale = false
        var props = { "title": item.name }
        // About and Omarchy: the app's own pages, no cfg_ properties.
        var page = item === dialog.omarchyCategory ? omarchyComponent : aboutComponent
        if (item !== dialog.aboutCategory && item !== dialog.omarchyCategory) {
            var config = Plasmoid.configuration
            let base = {}
            config.keys().forEach(function (key) {
                props["cfg_" + key] = config[key]
                base[key] = config[key]
            })
            dialog.pageBase = base
            page = Qt.resolvedUrl(dialog.packageBase + item.source)
        }
        if (stack.depth === 0)
            stack.push(page, props)
        else
            stack.replace(page, props)
        applyButton.enabled = false
    }

    Component {
        id: aboutComponent
        AboutPage {}
    }

    Component {
        id: omarchyComponent
        OmarchyPage {
            tools: App
        }
    }

    function openCategory(item) {
        if (applyButton.enabled) {
            dialog.pendingItem = item
            prompt.open()
            return
        }
        dialog.open(item)
    }

    function apply() {
        dialog.applying = true
        try {
            dialog.saveConfig()
        } finally {
            dialog.applying = false
        }
        dialog.wasConfigurationChangedSignalSent = false
        applyButton.enabled = false
        // Stale (ledger 81): the user's changes are saved; show the stored values.
        if (dialog.pageStale && dialog.visible && dialog.currentCategory)
            dialog.open(dialog.currentCategory)
    }

    function accept() {
        applyButton.enabled = false
        dialog.close()
        dialog.apply()
    }

    function cancel() {
        if (dialog.closingAllowed())
            dialog.close()
    }

    function keyAccept(event) {
        event.accepted = true
        if (stack.currentItem)
            dialog.accept()
    }

    function discard() {
        dialog.wasConfigurationChangedSignalSent = false
        if (dialog.pendingItem) {
            dialog.open(dialog.pendingItem)
            prompt.close()
        } else {
            applyButton.enabled = false
            prompt.close()
            dialog.close()
        }
        dialog.pendingItem = null
    }

    // The app is quitting (its window was closed, task 012 R3.4): unapplied
    // changes are dropped, as Cancel + Discard would, without asking.
    function dropAndClose() {
        dialog.pendingItem = null
        dialog.wasConfigurationChangedSignalSent = false
        applyButton.enabled = false
        prompt.close()
        dialog.close()
    }

    onClosing: (close) => {
        close.accepted = dialog.closingAllowed()
    }

    // Later, not now: accept() closes first and then applies with the page
    // still there, as Plasma's deleteLater allows. Opened again meanwhile:
    // openDialog() has already made the new page, which stays.
    onVisibleChanged: {
        if (!dialog.visible)
            Qt.callLater(dialog.dropPages)
    }

    function dropPages() {
        if (dialog.visible)
            return
        stack.clear(StackView.Immediate)
        dialog.currentSource = ""
        dialog.currentCategory = null
        dialog.pageStale = false
    }

    Connections {
        target: stack
        function onCurrentItemChanged() {
            var page = stack.currentItem
            if (page === null)
                return
            Plasmoid.configuration.keys().forEach(function (key) {
                var changed = page["cfg_" + key + "Changed"]
                if (changed)
                    changed.connect(dialog.settingValueChanged)
            })
            if (page.configurationChanged) {
                page.configurationChanged.connect(function () {
                    dialog.wasConfigurationChangedSignalSent = true
                    dialog.settingValueChanged()
                })
            }
            if (page.unsavedChangesChanged)
                page.unsavedChangesChanged.connect(dialog.settingValueChanged)
            // The Omarchy page (not a cfg_ page) asks for a usage refresh.
            if (page.usageRefreshRequested)
                page.usageRefreshRequested.connect(dialog.usageRefreshRequested)
            if (page.settingValueChanged) {
                page.settingValueChanged.connect(function () {
                    dialog.wasConfigurationChangedSignalSent = true
                })
            }
        }
    }

    // The category list is as wide as its widest entry (within limits).
    Item {
        visible: false
        Repeater {
            id: measure
            model: dialog.categoryList
            delegate: ItemDelegate {
                id: entry
                required property var modelData
                text: entry.modelData.name
                icon.name: entry.modelData.icon
            }
        }
    }
    readonly property real categoriesWidth: {
        var widest = Kirigami.Units.gridUnit * 9
        for (var i = 0; i < measure.count; i++) {
            var item = measure.itemAt(i)
            if (item)
                widest = Math.max(widest, item.implicitWidth)
        }
        return Math.min(Math.ceil(widest), Kirigami.Units.gridUnit * 16)
    }

    FocusScope {
        id: keys
        anchors.fill: parent
        focus: true

        Keys.onReturnPressed: (event) => dialog.keyAccept(event)
        Keys.onEnterPressed: (event) => dialog.keyAccept(event)
        Keys.onEscapePressed: (event) => {
            event.accepted = true
            dialog.cancel()
        }

        RowLayout {
            anchors.fill: parent
            spacing: 0

            ListView {
                id: categories
                objectName: "settingsCategories"
                Layout.fillHeight: true
                Layout.preferredWidth: dialog.categoriesWidth
                model: dialog.categoryList
                delegate: ItemDelegate {
                    required property var modelData
                    width: ListView.view.width
                    visible: modelData.visible
                    text: modelData.name
                    icon.name: modelData.icon
                    highlighted: dialog.currentSource === modelData.source
                    onClicked: dialog.openCategory(modelData)
                }
            }
            Kirigami.Separator {
                Layout.fillHeight: true
            }
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 0

                Label {
                    Layout.fillWidth: true
                    Layout.margins: Kirigami.Units.largeSpacing
                    text: stack.currentItem ? stack.currentItem.title : ""
                    font.pointSize: Kirigami.Theme.defaultFont.pointSize * 1.35
                }
                // Task 017 H2a (review-h1 L3): settings.json can't be saved
                // (App.settingsProblem: the folder or file and the fix, never
                // a value). Shown on every page while it lasts. Plain text:
                // the path is the user's, never markup.
                Pane {
                    id: notSaved
                    objectName: "settingsNotSaved"
                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.largeSpacing
                    Layout.rightMargin: Kirigami.Units.largeSpacing
                    Layout.bottomMargin: Kirigami.Units.smallSpacing
                    visible: App.settingsProblem !== ""
                    padding: Kirigami.Units.largeSpacing
                    background: Rectangle {
                        radius: Kirigami.Units.cornerRadius
                        color: Qt.alpha(Kirigami.Theme.negativeTextColor, 0.15)
                        border.color: Qt.alpha(Kirigami.Theme.negativeTextColor, 0.6)
                        border.width: 1
                    }
                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing
                        Kirigami.Icon {
                            Layout.alignment: Qt.AlignTop
                            Layout.preferredWidth: Kirigami.Units.iconSizes.smallMedium
                            Layout.preferredHeight: Kirigami.Units.iconSizes.smallMedium
                            source: "dialog-error"
                        }
                        Label {
                            objectName: "settingsNotSavedText"
                            Layout.fillWidth: true
                            text: App.settingsProblem
                            textFormat: Text.PlainText
                            wrapMode: Text.Wrap
                        }
                    }
                }
                StackView {
                    id: stack
                    objectName: "settingsStack"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                }
                Kirigami.Separator {
                    Layout.fillWidth: true
                }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.margins: Kirigami.Units.largeSpacing
                    spacing: Kirigami.Units.smallSpacing
                    Item {
                        Layout.fillWidth: true
                    }
                    Button {
                        objectName: "settingsOk"
                        icon.name: "dialog-ok"
                        text: i18n("OK")
                        onClicked: dialog.accept()
                    }
                    Button {
                        id: applyButton
                        objectName: "settingsApply"
                        enabled: false
                        icon.name: "dialog-ok-apply"
                        text: i18n("Apply")
                        visible: stack.currentItem !== null
                        onClicked: dialog.apply()
                    }
                    Button {
                        objectName: "settingsCancel"
                        icon.name: "dialog-cancel"
                        text: i18n("Cancel")
                        onClicked: dialog.cancel()
                    }
                }
            }
        }
    }

    Dialog {
        id: prompt
        objectName: "settingsPrompt"
        anchors.centerIn: parent
        modal: true
        title: i18n("Apply Settings")
        standardButtons: Dialog.Apply | Dialog.Discard | Dialog.Cancel
        Label {
            text: i18n("The current page has unsaved changes. Apply the changes or discard them?")
            wrapMode: Text.WordWrap
            width: Kirigami.Units.gridUnit * 20
        }
        onApplied: {
            dialog.apply()
            dialog.discard()
        }
        onDiscarded: dialog.discard()
        onRejected: dialog.pendingItem = null
    }
}
