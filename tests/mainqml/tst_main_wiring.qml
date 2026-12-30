import QtQuick
import QtQuick.Controls as QQC2
import QtTest
import HearthwireStubs
import org.kde.kirigami as Kirigami
import org.kde.plasma.plasmoid
import org.kde.plasma.plasma5support as Plasma5Support
import org.kde.notification
import "../../plasmoid/contents/ui/ChatSites.js" as ChatSites
import "../../plasmoid/contents/ui/ProviderCatalog.js" as Catalog
import "../../plasmoid/contents/ui/SettingsBackup.js" as SettingsBackup

// The real main.qml with a stubbed Plasmoid: its colors, levels and tooltip,
// read through the same properties the bars, numbers and dots use. Run by
// tests/test_main_qml_wiring.py, which puts the stubs on the import path. The
// HearthwireStubs import and the two isStub bindings below refuse to compile
// this file unless these modules are the stubs, so the real DataSource can
// never start the helper from here.
TestCase {
    id: testCase
    name: "MainWiring"
    width: 400
    height: 400
    // TestCase hides itself by default; the panel item must take clicks.
    visible: true
    when: windowShown

    // A compile error unless the module is the stub: nothing has run yet then.
    Plasma5Support.DataSource {
        isStub: true
    }

    Notification {
        isStub: true
    }

    readonly property url schema: Qt.resolvedUrl("../../plasmoid/contents/config/main.xml")
    readonly property url mainFile: Qt.resolvedUrl("../../plasmoid/contents/ui/main.qml")
    readonly property url usagePageFile: Qt.resolvedUrl("../../plasmoid/contents/ui/configUsage.qml")
    readonly property url generalPageFile: Qt.resolvedUrl("../../plasmoid/contents/ui/configGeneral.qml")
    readonly property url chatPageFile: Qt.resolvedUrl("../../plasmoid/contents/ui/configChat.qml")
    // ChatView's web view in the real popup: the stub, no Qt WebEngine.
    readonly property url chatWebStub: Qt.resolvedUrl("../qml/ChatWebStub.qml")
    readonly property string normalPick: "#00aa00"
    readonly property string warningPick: "#aa0000"
    readonly property string criticalPick: "#0000aa"

    // Plasma injects i18n(); a stand-in that fills %1, %2... (each one
    // wherever it appears, as KI18n does).
    function i18n(text) {
        var result = text
        for (var index = 1; index < arguments.length; index++)
            result = result.split("%" + index).join(String(arguments[index]))
        return result
    }

    function i18np(singular, plural, count) {
        return (count === 1 ? singular : plural).replace("%1", String(count))
    }

    function i18nc(context, text) {
        return i18n.apply(null, Array.prototype.slice.call(arguments, 1))
    }

    // The stub's applet id is shared by every test; one that changes it
    // can't leak into the next.
    function init() {
        Plasmoid.id = 7
        Plasmoid.actionsAvailable = false
        Plasmoid.triggered = []
        Plasmoid.triggeredRestoreAt = []
        SentNotifications.sent = []
    }

    function load(file, settings) {
        verify(Plasmoid.loadSchema(testCase.schema), "main.xml is readable")
        // No first-run settings window, no metric migration.
        Plasmoid.configuration.initialSetupComplete = true
        Plasmoid.configuration.configSchemaVersion = 3
        Plasmoid.configuration.providerMetrics = JSON.stringify({claude: ["session", "weekly", "sonnet"]})
        for (var key in settings)
            Plasmoid.configuration[key] = settings[key]
        var component = Qt.createComponent(file)
        compare(component.status, Component.Ready, component.errorString())
        var item = createTemporaryObject(component, testCase)
        verify(item, "created")
        return item
    }

    // The objects main.qml really made are the stubs. Its first refresh can
    // start while it is created, so what keeps the helper from running is
    // the compile-time check above; this one confirms it held.
    function checkStubs(main) {
        var sources = []
        var notifications = []
        for (var index = 0; index < main.data.length; index++) {
            var object = main.data[index]
            if (typeof object.connectSource === "function")
                sources.push(object)
            else if (typeof object.createObject === "function")
                notifications.push(object)
        }
        compare(sources.length, 8, "usage, history, library, dropped, install info, confirmed sites, backup and storage sources")
        sources.forEach(function (source) { compare(source.isStub, true, "a stub DataSource") })
        compare(notifications.length, 2, "the alert and backup notifications' Components")
        notifications.forEach(function (component) {
            var notification = component.createObject(main, {})
            verify(notification, "created")
            compare(notification.isStub, true, "a stub Notification")
            notification.destroy()
        })
    }

    function loadMain(settings) {
        var main = load(testCase.mainFile, settings)
        checkStubs(main)
        main.applySnapshot({
            schema_version: 2,
            generated_at: "2026-11-09T12:00:00Z",
            catalog: Catalog.providers,
            installed_provider_ids: ["claude"],
            providers: [{
                provider_id: "claude",
                status: "ok",
                windows: [
                    {kind: "session", used_percent: 97, resets_at: null},
                    {kind: "weekly", used_percent: 70, resets_at: null},
                    {kind: "sonnet", used_percent: 40, resets_at: null}
                ]
            }]
        })
        return main
    }

    function sameColor(actual, expected, what) {
        verify(Qt.colorEqual(actual, expected), what + ": got " + actual + ", expected " + expected)
    }

    // The levels' colors everywhere main.qml hands them out.
    function checkColors(main, critical, warning, normal) {
        sameColor(main.barColor(97), critical, "critical bar")
        sameColor(main.valueColor(97), critical, "critical value")
        sameColor(main.barColor(70), warning, "warning bar")
        sameColor(main.valueColor(70), warning, "warning value")
        sameColor(main.barColor(40), normal, "normal bar")
        sameColor(main.valueColor(40), Kirigami.Theme.textColor, "normal value")
        sameColor(main.usageTooltip.criticalColor, critical, "tooltip critical")
        sameColor(main.usageTooltip.warningColor, warning, "tooltip warning")
        sameColor(main.usageTooltip.normalColor, normal, "tooltip normal")
    }

    function defaultNormal() {
        var background = Kirigami.Theme.backgroundColor
        var luminance = background.r * 0.2126 + background.g * 0.7152 + background.b * 0.0722
        return luminance < 0.5 ? "#32c7d3" : "#008c95"
    }

    // Normal and Warning set, Critical left empty: Critical is the Warning color.
    function test_emptyCriticalFollowsCustomWarning() {
        var main = loadMain({usageNormalColor: normalPick, usageWarnColor: warningPick})
        checkColors(main, warningPick, warningPick, normalPick)
        verify(!Qt.colorEqual(Kirigami.Theme.negativeTextColor, warningPick), "the theme can't pass by chance")
    }

    function test_allThreeCustom() {
        var main = loadMain({usageNormalColor: normalPick, usageWarnColor: warningPick,
                             usageCriticalColor: criticalPick})
        checkColors(main, criticalPick, warningPick, normalPick)
    }

    function test_noCustomColorsUseTheTheme() {
        var main = loadMain({})
        checkColors(main, Kirigami.Theme.negativeTextColor, Kirigami.Theme.neutralTextColor, defaultNormal())
    }

    // Warning and Normal keep their own fallbacks.
    function test_customCriticalOnlyLeavesWarningOnTheTheme() {
        var main = loadMain({usageCriticalColor: criticalPick})
        checkColors(main, criticalPick, Kirigami.Theme.neutralTextColor, defaultNormal())
    }

    // Applying a change in the settings reaches the running widget.
    function test_warningChangeReachesCriticalLive() {
        var main = loadMain({usageNormalColor: normalPick})
        sameColor(main.barColor(97), Kirigami.Theme.negativeTextColor, "before")
        Plasmoid.configuration.usageWarnColor = warningPick
        sameColor(main.barColor(97), warningPick, "after")
        sameColor(main.usageTooltip.criticalColor, warningPick, "tooltip after")
        Plasmoid.configuration.usageWarnColor = ""
        sameColor(main.barColor(97), Kirigami.Theme.negativeTextColor, "cleared")
    }

    function findAll(item, objectName, found) {
        found = found || []
        if (item.objectName === objectName)
            found.push(item)
        for (var index = 0; index < item.children.length; index++)
            findAll(item.children[index], objectName, found)
        return found
    }

    function test_tooltipSectionsCarryTheLevels() {
        var main = loadMain({usageNormalColor: normalPick, usageWarnColor: warningPick})
        compare(main.tooltipSections.length, 1)
        var section = main.tooltipSections[0]
        compare(section.name, "Claude Code")
        compare(section.items.map(function (item) { return item.title }), ["Session", "Weekly", "Sonnet"])
        compare(section.items.map(function (item) { return item.value }), ["3% left", "30% left", "60% left"])
        compare(section.items.map(function (item) { return item.level }), ["critical", "warning", "normal"])
        compare(main.usageTooltip.sections.length, 1)
        compare(main.toolTipItem, main.usageTooltip)
        var dots = findAll(main.usageTooltip, "tooltipReadingDot")
        compare(dots.length, 3)
        sameColor(dots[0].color, warningPick, "critical dot")
        sameColor(dots[1].color, warningPick, "warning dot")
        sameColor(dots[2].color, normalPick, "normal dot")
    }

    function test_defaultThresholdBoundaries() {
        var main = loadMain({usageNormalColor: normalPick, usageWarnColor: warningPick,
                             usageCriticalColor: criticalPick})
        compare(main.usageThresholds.warn, 60)
        compare(main.usageThresholds.critical, 85)
        sameColor(main.barColor(59.9), normalPick, "just under warning")
        sameColor(main.barColor(60), warningPick, "at warning")
        sameColor(main.barColor(84.9), warningPick, "just under critical")
        sameColor(main.barColor(85), criticalPick, "at critical")
        sameColor(main.barColor(100), criticalPick, "full")
    }

    // The theme as the color box itself reads it: the settings page has its
    // own colors under some styles.
    Component {
        id: themeProbe
        Item {
            visible: false
            readonly property color negative: Kirigami.Theme.negativeTextColor
        }
    }

    function colorSwatch(button) {
        for (var index = 0; index < button.children.length; index++) {
            if (button.children[index].border !== undefined)
                return button.children[index]
        }
        return null
    }

    function namedInPage(item, objectName) {
        if (item.objectName === objectName)
            return item
        var kids = item.children || []
        for (var index = 0; index < kids.length; index++) {
            var found = namedInPage(kids[index], objectName)
            if (found)
                return found
        }
        if (item.contentItem)
            return namedInPage(item.contentItem, objectName)
        return null
    }

    // One color box of a freshly loaded page: its button, swatch and dialog.
    function colorBox(page, level) {
        var button = null
        tryVerify(function () {
            button = namedInPage(page, level + "ColorButton")
            return button !== null
        }, 5000, "the " + level + " box exists")
        var dialog = null
        var data = button.parent.data
        for (var index = 0; index < data.length; index++) {
            if (data[index].selectedColor !== undefined)
                dialog = data[index]
        }
        verify(dialog, level + " dialog found")
        return {button: button, swatch: colorSwatch(button), dialog: dialog}
    }

    // OK in the dialog without picking another color saves nothing, so
    // Critical goes on following Warning.
    function test_settingsUnchangedOkKeepsCriticalEmpty() {
        var page = load(testCase.usagePageFile, {})
        var box = colorBox(page, "critical")
        page.cfg_usageWarnColor = warningPick
        sameColor(box.swatch.color, warningPick, "shows Warning")
        box.dialog.accepted()
        compare(page.cfg_usageCriticalColor, "")
        page.cfg_usageWarnColor = criticalPick
        sameColor(box.swatch.color, criticalPick, "follows the new Warning")
        compare(page.cfg_usageCriticalColor, "")
    }

    function test_settingsUnchangedOkKeepsEveryEmptyBoxEmpty() {
        var page = load(testCase.usagePageFile, {})
        colorBox(page, "normal").dialog.accepted()
        compare(page.cfg_usageNormalColor, "")
        colorBox(page, "warning").dialog.accepted()
        compare(page.cfg_usageWarnColor, "")
        colorBox(page, "critical").dialog.accepted()
        compare(page.cfg_usageCriticalColor, "")
    }

    function test_settingsDifferentColorStillSaves() {
        var page = load(testCase.usagePageFile, {})
        var box = colorBox(page, "critical")
        page.cfg_usageWarnColor = warningPick
        box.dialog.selectedColor = criticalPick
        box.dialog.accepted()
        compare(page.cfg_usageCriticalColor, criticalPick)
        sameColor(box.swatch.color, criticalPick, "shows its own color")
    }

    // The Critical box while empty shows what main.qml will use, follows the
    // Warning box before Apply, and saves nothing of its own.
    function test_settingsCriticalBoxFollowsWarning() {
        var page = load(testCase.usagePageFile, {})
        var box = colorBox(page, "critical")
        var button = box.button
        var swatch = box.swatch
        verify(swatch, "swatch found")
        var probe = createTemporaryObject(themeProbe, button.parent)
        verify(!Qt.colorEqual(probe.negative, warningPick), "the theme can't pass by chance")
        sameColor(swatch.color, probe.negative, "empty Warning: the theme")
        page.cfg_usageWarnColor = warningPick
        sameColor(swatch.color, warningPick, "Warning picked")
        compare(page.cfg_usageCriticalColor, "")
        page.cfg_usageWarnColor = ""
        sameColor(swatch.color, probe.negative, "Warning reset")
        page.cfg_usageCriticalColor = criticalPick
        page.cfg_usageWarnColor = warningPick
        sameColor(swatch.color, criticalPick, "its own color wins")
    }

    // --- Usage ring ---------------------------------------------------------

    function compactOf(main) {
        var compact = createTemporaryObject(main.compactRepresentation, main, {width: 48, height: 48})
        verify(compact, "the real CompactRepresentation")
        return compact
    }

    function ringOf(compact) {
        var rings = findAll(compact, "usageRing")
        compare(rings.length, 1, "one ring")
        return rings[0]
    }

    function checkRing(main, fraction, color) {
        verify(main.ringState.visible, "the ring shows")
        fuzzyCompare(main.ringState.fraction, fraction, 0.0001, "fraction")
        sameColor(main.ringState.color, color, "ring color")
    }

    // Default: the first reading in the hover popup (Session, 97 used).
    function test_ringDefaultIsTheFirstHoverReading() {
        var main = loadMain({usageNormalColor: normalPick, usageWarnColor: warningPick,
                             usageCriticalColor: criticalPick})
        compare(Plasmoid.configuration.panelRing, "auto")
        checkRing(main, 0.03, criticalPick)
    }

    // Left drains, Used fills, live.
    function test_ringFollowsLeftAndUsed() {
        var main = loadMain({usageMode: "used", usageCriticalColor: criticalPick})
        checkRing(main, 0.97, criticalPick)
        Plasmoid.configuration.usageMode = "remaining"
        checkRing(main, 0.03, criticalPick)
    }

    function test_ringChosenPairUsesItsLevelColor() {
        var main = loadMain({panelRing: "claude.weekly", usageWarnColor: warningPick, usageNormalColor: normalPick})
        checkRing(main, 0.3, warningPick)
        Plasmoid.configuration.panelRing = "claude.sonnet"
        checkRing(main, 0.6, normalPick)
    }

    // The ring uses the bars' colors, so an empty Critical follows Warning.
    function test_ringCriticalFollowsWarning() {
        var main = loadMain({})
        sameColor(main.ringState.color, Kirigami.Theme.negativeTextColor, "theme")
        Plasmoid.configuration.usageWarnColor = warningPick
        sameColor(main.ringState.color, warningPick, "follows")
        sameColor(main.ringState.color, main.barColor(97), "the bar's color")
    }

    function test_ringOffHidesIt() {
        var main = loadMain({panelRing: "off"})
        verify(!main.ringState.visible, "off")
        var ring = ringOf(compactOf(main))
        verify(!ring.visible, "the ring item is hidden")
    }

    function test_ringHiddenWithoutUsageTab() {
        var main = loadMain({showUsageTab: false})
        compare(main.usageShown, false)
        verify(!main.ringState.visible, "no usage, no ring")
    }

    function test_ringHiddenForAReadingWithoutPercentage() {
        var main = loadMain({panelRing: "claude.fable"})
        verify(!main.ringState.visible, "no such window")
    }

    function test_ringSkipsAFailedProviderInAuto() {
        var main = loadMain({})
        main.applySnapshot({
            schema_version: 2,
            generated_at: "2026-11-09T12:01:00Z",
            catalog: Catalog.providers,
            installed_provider_ids: ["claude", "codex"],
            providers: [
                {provider_id: "claude", status: "error", failure_kind: "auth"},
                {provider_id: "codex", status: "ok", windows: [{kind: "weekly", used_percent: 10, resets_at: null}]}
            ]
        })
        checkRing(main, 0.9, main.normalUsageColor)
    }

    function test_ringDimsWhenStale() {
        var main = loadMain({})
        var ring = ringOf(compactOf(main))
        compare(ring.stale, false)
        compare(ring.opacity, 1)
        main.applySnapshot({
            schema_version: 2,
            generated_at: "2026-11-09T12:01:00Z",
            catalog: Catalog.providers,
            installed_provider_ids: ["claude"],
            providers: [{provider_id: "claude", status: "error", failure_kind: "transient"}]
        })
        compare(main.ringState.stale, true)
        verify(main.ringState.visible, "the last good reading stays")
        compare(ring.stale, true)
        verify(ring.opacity < 1, "dimmed")
    }

    // The real panel item draws what main.qml computed, and makes room.
    function test_compactRingWiring() {
        var main = loadMain({usageWarnColor: warningPick})
        var compact = compactOf(main)
        var ring = ringOf(compact)
        verify(ring.visible, "shown")
        fuzzyCompare(ring.fraction, 0.03, 0.0001, "fraction")
        sameColor(ring.ringColor, warningPick, "color")
        compare(ring.width, 48)
        compare(ring.height, 48)
        var withRing = compact.children[compact.children.length - 1].width
        Plasmoid.configuration.panelRing = "off"
        verify(compact.children[compact.children.length - 1].width > withRing, "the icon grows back without a ring")
    }

    function test_compactRingSizes() {
        var main = loadMain({})
        var compact = compactOf(main)
        var ring = ringOf(compact)
        var thin = Math.round(Kirigami.Units.smallSpacing / 2)
        compact.width = 22
        compact.height = 22
        verify(ring.ringWidth >= thin && ring.ringWidth >= 2, "small panel: " + ring.ringWidth)
        verify(ring.ringWidth * 2 < 22 / 2, "leaves room: " + ring.ringWidth)
        compact.width = 96
        compact.height = 48
        compare(ring.width, 48)
        compare(ring.height, 48)
        compare(ring.ringWidth, 5)
    }

    // --- Middle-click -------------------------------------------------------

    function middle(compact) {
        mouseClick(compact, 10, 10, Qt.MiddleButton)
    }

    function test_middleClickDefaultRefreshes() {
        var main = loadMain({})
        compare(main.middleClickTarget, "refresh")
        main.refreshQueued = false
        var runs = main.refreshRun
        main.middleClick()
        verify(main.refreshRun > runs || main.refreshQueued, "a refresh ran or queued")
        compare(main.expanded, false)
    }

    function test_middleClickButtonCallsIt() {
        var main = loadMain({middleClickOpens: "usage"})
        var compact = compactOf(main)
        middle(compact)
        compare(main.expanded, true)
        compare(main.popupTab, "usage")
        middle(compact)
        compare(main.expanded, false)
        compare(Plasmoid.configuration.middleClickOpens, "usage", "the setting is unchanged")
    }

    function test_leftClickStillToggles() {
        var main = loadMain({middleClickOpens: "usage"})
        var compact = compactOf(main)
        mouseClick(compact, 10, 10, Qt.LeftButton)
        compare(main.expanded, true)
        mouseClick(compact, 10, 10, Qt.LeftButton)
        compare(main.expanded, false)
    }

    function test_middleClickOpensAWebSite() {
        var main = loadMain({middleClickOpens: "chatgpt"})
        main.middleClick()
        compare(main.expanded, true)
        compare(main.popupTab, "chat")
        compare(main.chatSiteId, "chatgpt")
        main.middleClick()
        compare(main.expanded, false)
    }

    function test_middleClickSwitchesAnOpenPopup() {
        var main = loadMain({middleClickOpens: "usage", popupDefaultTab: "chat"})
        main.popupTab = "chat"
        main.expanded = true
        main.middleClick()
        compare(main.expanded, true)
        compare(main.popupTab, "usage")
    }

    function test_middleClickOllamaTakesTheFocus() {
        var main = loadMain({middleClickOpens: "ollama",
                             chatSites: JSON.stringify(["claude", "ollama"])})
        var focused = 0
        main.ollamaFocusRequested.connect(function () { focused += 1 })
        main.middleClick()
        compare(main.expanded, true)
        compare(main.chatSiteId, "ollama")
        compare(focused, 1)
    }

    // Ollama is off by default: a plain click, nothing else changes.
    function test_middleClickOffTargetIsANormalClick() {
        var main = loadMain({middleClickOpens: "ollama"})
        var site = main.chatSiteId
        main.middleClick()
        compare(main.expanded, true)
        compare(main.chatSiteId, site)
        main.middleClick()
        compare(main.expanded, false)
    }

    function test_middleClickOddSettingIsRefresh() {
        var main = loadMain({middleClickOpens: "constructor"})
        compare(main.middleClickTarget, "refresh")
    }

    // --- Color preview ------------------------------------------------------

    function previewPart(page, kind, level) {
        var part = null
        tryVerify(function () {
            part = namedInPage(page, kind + "_" + level)
            return part !== null
        }, 5000, kind + " " + level + " exists")
        return part
    }

    function checkPreview(page, level, color, what) {
        sameColor(previewPart(page, "previewFill", level).color, color, what + " " + level + " bar")
        sameColor(previewPart(page, "previewDot", level).color, color, what + " " + level + " dot")
    }

    function test_previewShowsChosenColorsBeforeApply() {
        var page = load(testCase.usagePageFile, {})
        page.cfg_usageNormalColor = normalPick
        page.cfg_usageWarnColor = warningPick
        page.cfg_usageCriticalColor = criticalPick
        checkPreview(page, "normal", normalPick, "chosen")
        checkPreview(page, "warning", warningPick, "chosen")
        checkPreview(page, "critical", criticalPick, "chosen")
        compare(Plasmoid.configuration.usageCriticalColor, "", "nothing is applied")
    }

    function test_previewEmptyCriticalFollowsWarning() {
        var page = load(testCase.usagePageFile, {})
        var box = colorBox(page, "critical")
        page.cfg_usageWarnColor = warningPick
        checkPreview(page, "critical", warningPick, "follows")
        sameColor(box.swatch.color, warningPick, "as its box")
        page.cfg_usageWarnColor = criticalPick
        checkPreview(page, "critical", criticalPick, "follows the change")
        compare(page.cfg_usageCriticalColor, "", "and saves nothing")
    }

    function test_previewDefaultsMatchTheBoxes() {
        var page = load(testCase.usagePageFile, {})
        var levels = ["normal", "warning", "critical"]
        levels.forEach(function (level) {
            checkPreview(page, level, colorBox(page, level).swatch.color, "default")
        })
    }

    // The samples read the theme where they are, as the boxes do: the page's
    // own can differ under some styles.
    function test_previewReadsTheThemeOfItsRow() {
        var page = load(testCase.usagePageFile, {})
        checkPreview(page, "warning", colorBox(page, "warning").swatch.color, "before")
        var column = namedInPage(page, "usagePreview")
        verify(column, "preview found")
        column.Kirigami.Theme.inherit = false
        column.Kirigami.Theme.neutralTextColor = "#abcdef"
        checkPreview(page, "warning", "#abcdef", "the row's theme")
    }

    function previewWidths(page) {
        return ["normal", "warning", "critical"].map(function (level) {
            return previewPart(page, "previewFill", level).width
        })
    }

    function test_previewFollowsLeftAndUsed() {
        var page = load(testCase.usagePageFile, {})
        page.cfg_usageMode = "remaining"
        tryVerify(function () { return previewWidths(page)[0] > 0 }, 5000, "laid out")
        var left = previewWidths(page)
        verify(left[0] > left[1] && left[1] > left[2], "left drains: " + left)
        compare(previewPart(page, "previewLabel", "critical").text, "Critical · 7% left")
        page.cfg_usageMode = "used"
        tryVerify(function () { var w = previewWidths(page); return w[0] < w[2] }, 5000, "used fills")
        var used = previewWidths(page)
        verify(used[0] < used[1] && used[1] < used[2], "used grows: " + used)
        compare(previewPart(page, "previewLabel", "critical").text, "Critical · 93% used")
    }

    // At the far end of the scale the bars still show their color.
    function test_previewBarsStayVisible() {
        var page = load(testCase.usagePageFile, {})
        page.cfg_usageMode = "remaining"
        page.cfg_usageWarnPercent = 90
        page.cfg_usageCriticalPercent = 95
        var track = previewPart(page, "previewTrack", "critical")
        tryVerify(function () { return track.width > 0 }, 5000, "laid out")
        compare(previewPart(page, "previewLabel", "critical").text, "Critical · 2% left")
        verify(previewPart(page, "previewFill", "critical").width >= track.width * 0.25, "visible")
        page.cfg_usageMode = "used"
        var normalTrack = previewPart(page, "previewTrack", "normal")
        verify(previewPart(page, "previewFill", "normal").width >= normalTrack.width * 0.25, "visible")
    }

    function test_previewLabelsArePlainText() {
        var page = load(testCase.usagePageFile, {})
        compare(previewPart(page, "previewLabel", "normal").textFormat, Text.PlainText)
    }

    function test_settingsRingChoiceSaves() {
        var page = load(testCase.usagePageFile, {})
        compare(page.cfg_panelRing, "auto")
        compare(page.ringChoice.value, "auto")
        page.setPanelRing("claude.weekly")
        compare(page.cfg_panelRing, "claude.weekly")
        compare(page.ringChoice.mode, "pair")
    }

    function choiceBox(page, objectName) {
        var combo = null
        tryVerify(function () {
            combo = namedInPage(page, objectName)
            return combo !== null
        }, 5000, objectName + " exists")
        return combo
    }

    // As the user picking the entry with this value.
    function pick(combo, value) {
        var index = combo.indexOfValue(value)
        verify(index >= 0, value + " is offered")
        combo.currentIndex = index
        combo.activated(index)
    }

    // The widget keeps every panel-only row (the app hides them with
    // `visible: !Host.isApp`; tests/qml/tst_host_rows.qml checks that side):
    // each one and everything above it up to the page is visible here.
    function test_settingsPanelRowsAreVisibleInTheWidget() {
        var general = load(testCase.generalPageFile, {})
        var usage = load(testCase.usagePageFile, {})
        var rows = [[general, "keepOpenChoice"], [general, "middleClickChoice"], [usage, "hoverPopupHeading"],
                    [usage, "panelIconRow"], [usage, "tooltipUsageChoice"], [usage, "usageRingRow"],
                    [usage, "panelRingChoice"], [usage, "readingsRow"], [usage, "tooltipSameChoice"]]
        for (var i = 0; i < rows.length; i++) {
            var item = findChild(rows[i][0], rows[i][1])
            verify(item !== null, rows[i][1])
            for (var up = item; up && up !== rows[i][0]; up = up.parent)
                verify(up.visible, rows[i][1] + " hidden by " + up)
        }
    }

    function test_settingsRingBoxSaves() {
        var page = load(testCase.usagePageFile, {})
        var combo = choiceBox(page, "panelRingChoice")
        compare(combo.currentValue, "auto")
        verify(combo.indexOfValue("claude.extra_usage") < 0, "no money reading")
        pick(combo, "codex.weekly")
        compare(page.cfg_panelRing, "codex.weekly")
        pick(combo, "off")
        compare(page.cfg_panelRing, "off")
        compare(combo.currentValue, "off")
    }

    function test_settingsRingBoxShowsOddValuesAsAutomatic() {
        var page = load(testCase.usagePageFile, {})
        page.cfg_panelRing = "claude.spark"
        compare(choiceBox(page, "panelRingChoice").currentValue, "auto")
        compare(page.cfg_panelRing, "claude.spark", "untouched until a pick")
    }

    function test_settingsMiddleClickBoxSaves() {
        var page = load(testCase.generalPageFile, {})
        var combo = choiceBox(page, "middleClickChoice")
        compare(combo.currentValue, "refresh")
        pick(combo, "usage")
        compare(page.cfg_middleClickOpens, "usage")
        pick(combo, "local")
        compare(page.cfg_middleClickOpens, "local")
        pick(combo, "ollama")
        compare(page.cfg_middleClickOpens, "ollama")
    }

    function test_settingsMiddleClickBoxShowsOddValuesAsRefresh() {
        var page = load(testCase.generalPageFile, {})
        page.cfg_middleClickOpens = "chat"
        compare(choiceBox(page, "middleClickChoice").currentValue, "refresh")
        compare(page.cfg_middleClickOpens, "chat", "untouched until a pick")
    }

    // Task 012 R4: the app hides the shortcut row and words the address note
    // for its own settings file. The widget keeps both as they were; the
    // app run (tests/qml/tst_host_rows.qml) only checks the app's branch.
    function textInPage(item, text) {
        if (item.text === text)
            return item
        var kids = item.children || []
        for (var index = 0; index < kids.length; index++) {
            var found = textInPage(kids[index], text)
            if (found)
                return found
        }
        return item.contentItem ? textInPage(item.contentItem, text) : null
    }

    function test_widgetKeepsTheShortcutRow() {
        var page = load(testCase.generalPageFile, {})
        var choice = choiceBox(page, "shortcutOpensChoice")
        verify(choice.visible, "the shortcut box is visible")
        verify(choice.parent.visible, "its row is visible")
    }

    function test_widgetChatAddressNoteIsThePlasmaText() {
        var chat = load(testCase.chatPageFile, {})
        verify(textInPage(chat, "Custom and added addresses are saved in your Plasma configuration file: don't put passwords, tokens or other secrets in them.") !== null, "Plasma text")
        compare(textInPage(chat, "Custom and added addresses are saved in the app's settings file (~/.config/hearthwire-hyprland/settings.json): don't put passwords, tokens or other secrets in them."), null, "no app text")
    }

    // --- Usage history ------------------------------------------------------

    // A settings page keeps its sources deeper down than main.qml does.
    function sourcesOf(owner, found, seen) {
        found = found || []
        seen = seen || []
        if (!owner || seen.indexOf(owner) >= 0)
            return found
        seen.push(owner)
        if (typeof owner.connectSource === "function")
            found.push(owner)
        var lists = [owner.data, owner.children, owner.contentItem ? [owner.contentItem] : []]
        lists.forEach(function (list) {
            for (var index = 0; list && index < list.length; index++)
                sourcesOf(list[index], found, seen)
        })
        return found
    }

    function everyCommand(owner) {
        var found = []
        sourcesOf(owner).forEach(function (source) { found = found.concat(source.commands) })
        return found
    }

    // Every command the owner's sources were asked to run; none ever starts.
    // Each one names this widget and carries no settings.
    function historyCommands(owner) {
        wait(0)
        var found = []
        sourcesOf(owner).forEach(function (source) {
            source.commands.forEach(function (command) {
                if (command.indexOf("--usage-history") >= 0)
                    found.push(command)
            })
        })
        found.forEach(namesTheWidget)
        return found
    }

    // The fixed helper, the operation, then this widget's id as the only
    // --applet (a record's sample after it), and no --data.
    function namesTheWidget(command) {
        var pattern = new RegExp("^env HEARTHWIRE_RUN=[0-9]+ python3 -P -m hearthwire --(usage-history|settings-backup) "
                                 + "[a-z]+ --applet " + Plasmoid.id + "( --sample [a-z_.=0-9,]+)?$")
        verify(pattern.test(command), command)
        compare(command.split("--applet").length, 2, "one --applet: " + command)
        verify(command.indexOf("--data") < 0, "no --data: " + command)
    }

    function ops(commands) {
        return commands.map(function (command) {
            return command.split("--usage-history ")[1].split(" ")[0]
        })
    }

    // The helper answering its running step.
    function answer(owner, reply, exitCode) {
        wait(0)
        var running = null
        sourcesOf(owner).forEach(function (source) {
            source.connectedSources.forEach(function (command) {
                if (command.indexOf("--usage-history") >= 0) {
                    running = {source: source, command: command}
                }
            })
        })
        verify(running, "a history step is running")
        running.source.newData(running.command, {"exit code": exitCode === undefined ? 0 : exitCode, "stdout": reply})
        wait(0)
    }

    function nowSeconds() {
        var seconds = Math.floor(Date.now() / 1000)
        return seconds - seconds % 3600
    }

    function historyReply(points) {
        return JSON.stringify({ok: true, history_version: 1, bucket_seconds: 3600, now: nowSeconds(),
                               series: [{provider_id: "claude", metric_id: "weekly", points: points}]})
    }

    function goodSnapshot(main, providers) {
        main.applySnapshot({schema_version: 2, generated_at: "2026-11-09T12:01:00Z", catalog: Catalog.providers,
                            installed_provider_ids: ["claude"], providers: providers})
    }

    function okClaude() {
        return [{provider_id: "claude", status: "ok", windows: [{kind: "weekly", used_percent: 50, resets_at: null}]}]
    }

    readonly property string firstSample: "--sample claude.session=97,claude.weekly=70,claude.sonnet=40"

    function test_historyOffByDefaultRunsNothing() {
        var main = loadMain({})
        compare(Plasmoid.configuration.usageHistoryEnabled, false)
        compare(main.usageHistoryEnabled, false)
        goodSnapshot(main, okClaude())
        wait(20)
        compare(historyCommands(main), [])
        compare(main.historyPoints("claude", "weekly"), [])
    }

    function test_historyOnReadsOnceAndRecords() {
        var main = loadMain({usageHistoryEnabled: true})
        var commands = historyCommands(main)
        compare(ops(commands), ["read"], "one at a time")
        answer(main, historyReply([[nowSeconds(), 70]]))
        commands = historyCommands(main)
        compare(ops(commands), ["read", "record"])
        verify(commands[1].indexOf(firstSample) > 0, commands[1])
        verify(commands[1].indexOf("env HEARTHWIRE_RUN=") === 0, "the fixed helper command")
        verify(commands[1].indexOf("python3 -P -m hearthwire --usage-history record") > 0, commands[1])
        answer(main, historyReply([[nowSeconds(), 70]]))
        compare(ops(historyCommands(main)), ["read", "record"], "reads only once")
    }

    function test_historyReplyFeedsTheSeries() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([[nowSeconds(), 12]]))
        compare(main.historyPoints("claude", "weekly"), [[nowSeconds(), 12]])
        compare(main.historyNow, nowSeconds())
    }

    function test_historyNothingRecordedForStaleOrError() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, historyReply([]))
        compare(ops(historyCommands(main)), ["read", "record"])
        main.historyLastRecord = 0
        goodSnapshot(main, [{provider_id: "claude", status: "error", failure_kind: "transient"}])
        compare(main.snapshot.providers[0].status, "stale", "the last good reading stays shown")
        wait(20)
        compare(ops(historyCommands(main)), ["read", "record"], "stale records nothing")
        goodSnapshot(main, [{provider_id: "claude", status: "error", failure_kind: "auth"}])
        wait(20)
        compare(ops(historyCommands(main)), ["read", "record"], "error records nothing")
    }

    function test_historyMinGap() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, historyReply([]))
        goodSnapshot(main, okClaude())
        wait(20)
        compare(ops(historyCommands(main)), ["read", "record"], "inside the gap")
        main.historyLastRecord = Date.now() - 890000
        goodSnapshot(main, okClaude())
        wait(20)
        compare(ops(historyCommands(main)), ["read", "record"], "still inside the gap")
        main.historyLastRecord = Date.now() - 900000
        goodSnapshot(main, okClaude())
        compare(ops(historyCommands(main)), ["read", "record", "record"], "after the gap")
    }

    function test_historyOffClearsAndHidesAtOnce() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([[nowSeconds(), 12]]))
        answer(main, historyReply([[nowSeconds(), 12]]))
        compare(main.historyPoints("claude", "weekly").length, 1)
        Plasmoid.configuration.usageHistoryEnabled = false
        compare(main.historyPoints("claude", "weekly"), [], "gone at once")
        compare(main.historySeries, {})
        compare(ops(historyCommands(main)), ["read", "record", "clear"])
        answer(main, JSON.stringify({ok: true}))
        goodSnapshot(main, okClaude())
        wait(20)
        compare(ops(historyCommands(main)), ["read", "record", "clear"], "nothing after off")
    }

    // Back on: a new read, and the next good snapshot records at once.
    function test_historyOnAgainStartsOver() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, historyReply([]))
        Plasmoid.configuration.usageHistoryEnabled = false
        answer(main, JSON.stringify({ok: true}))
        Plasmoid.configuration.usageHistoryEnabled = true
        compare(ops(historyCommands(main)), ["read", "record", "clear", "read"])
        answer(main, historyReply([]))
        goodSnapshot(main, okClaude())
        compare(ops(historyCommands(main)), ["read", "record", "clear", "read", "record"])
    }

    // A record still running when history goes off can't land after the clear.
    function test_historyClearWaitsForTheRunningStep() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        compare(ops(historyCommands(main)), ["read", "record"])
        Plasmoid.configuration.usageHistoryEnabled = false
        wait(20)
        compare(ops(historyCommands(main)), ["read", "record"], "the clear waits")
        answer(main, historyReply([[nowSeconds(), 12]]))
        compare(main.historyPoints("claude", "weekly"), [], "the late reply is not shown")
        compare(main.historySeries, {})
        compare(ops(historyCommands(main)), ["read", "record", "clear"])
    }

    function test_historyQueuedStepsDroppedWhenOff() {
        var main = loadMain({usageHistoryEnabled: true})
        // The read runs; the first snapshot's record waits behind it.
        compare(ops(historyCommands(main)), ["read"])
        compare(main.historyQueue.length, 1)
        Plasmoid.configuration.usageHistoryEnabled = false
        answer(main, historyReply([]))
        compare(ops(historyCommands(main)), ["read", "clear"], "the queued record is dropped")
    }

    function test_historyNotReadWithoutTheUsageTab() {
        var main = loadMain({usageHistoryEnabled: true, showUsageTab: false})
        compare(main.usageShown, false)
        goodSnapshot(main, okClaude())
        wait(20)
        compare(historyCommands(main), [])
    }

    function test_historyReadsWhenTheUsageTabComesBack() {
        var main = loadMain({usageHistoryEnabled: true, showUsageTab: false})
        compare(historyCommands(main), [])
        Plasmoid.configuration.showUsageTab = true
        compare(main.usageShown, true)
        compare(ops(historyCommands(main)), ["read"])
    }

    // Only this run's results: a provider left out of it keeps showing "ok"
    // from an earlier run, and its old reading must not be recorded as new.
    function test_historyRecordsOnlyThisRunsResults() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, historyReply([]))
        main.historyLastRecord = 0
        main.applySnapshot({schema_version: 2, generated_at: "2026-11-09T12:01:00Z", catalog: Catalog.providers,
                            installed_provider_ids: ["claude", "codex"],
                            providers: [{provider_id: "codex", status: "ok",
                                         windows: [{kind: "weekly", used_percent: 5, resets_at: null}]}]})
        compare(main.snapshot.providers.length, 2, "Claude is still shown")
        var commands = historyCommands(main)
        compare(ops(commands), ["read", "record", "record"])
        verify(commands[2].indexOf("--sample codex.weekly=5") > 0 && commands[2].indexOf("claude") < 0, commands[2])
    }

    function test_historyMalformedReplyIsNoHistory() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([[nowSeconds(), 12]]))
        compare(main.historyPoints("claude", "weekly").length, 1)
        answer(main, JSON.stringify({ok: true, history_version: 1, bucket_seconds: 3600, now: nowSeconds(),
                                     series: [{provider_id: "claude", metric_id: "weekly", points: [[nowSeconds(), 900]]}]}))
        compare(main.historyPoints("claude", "weekly"), [], "never rendered")
    }

    function test_historyHelperErrorKeepsTheLastGoodLines() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([[nowSeconds(), 12]]))
        answer(main, JSON.stringify({ok: false, error: "busy"}))
        compare(main.historyPoints("claude", "weekly").length, 1)
        compare(main.historyNotice, "", "busy shows nothing")
    }

    function test_historyLegacyDataShowsTheFixedMessage() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, JSON.stringify({ok: false, error: "legacy-data"}))
        compare(main.historyNotice, "Saved sign-ins from the previous version haven't been moved yet. Run the installer again with --restart-plasma.")
        Plasmoid.configuration.usageHistoryEnabled = false
        compare(main.historyNotice, "", "cleared with the history")
    }

    function test_historyGivesUpOnAStepThatNeverAnswers() {
        var main = loadMain({usageHistoryEnabled: true})
        compare(ops(historyCommands(main)), ["read"])
        main.historyStartedAt = Date.now() - 200000
        main.historyNext()
        compare(ops(historyCommands(main)), ["read", "record"])
    }

    function allNamed(item, objectName, found) {
        found = found || []
        if (!item || found.indexOf(item) >= 0)
            return found
        if (item.objectName === objectName)
            found.push(item)
        var kids = item.children || []
        for (var index = 0; index < kids.length; index++)
            allNamed(kids[index], objectName, found)
        if (item.contentItem)
            allNamed(item.contentItem, objectName, found)
        return found
    }

    function sparklineMain(settings) {
        var main = loadMain(Object.assign({usageHistoryEnabled: true, showChatTab: false,
                                           providerMetrics: "{}"}, settings))
        answer(main, historyReply([[nowSeconds() - 3600, 70], [nowSeconds(), 70]]))
        answer(main, historyReply([[nowSeconds() - 3600, 70], [nowSeconds(), 70]]))
        var full = createTemporaryObject(main.fullRepresentation, main, {width: 600, height: 800})
        verify(full, "the real popup")
        return {main: main, full: full}
    }

    // The real popup: a sparkline for the reading with history, colored by
    // the level of percent used, gone at once when history goes off.
    function test_sparklineInTheRealPopup() {
        var shown = sparklineMain({usageWarnColor: warningPick})
        var sparks = []
        tryVerify(function () {
            sparks = allNamed(shown.full, "usageSparkline").filter(function (item) { return item.visible })
            return sparks.length === 1
        }, 5000, "one reading has history")
        tryCompare(sparks[0].segments, "length", 1)
        sameColor(sparks[0].segmentColors[0], warningPick, "70% used is the warning level")
        Plasmoid.configuration.usageHistoryEnabled = false
        compare(sparks[0].visible, false, "gone at once")
    }

    function test_sparklineAbsentInCompactInTheRealPopup() {
        var shown = sparklineMain({usageCompact: true})
        wait(50)
        verify(allNamed(shown.full, "usageHistoryNotice").length === 1, "the Usage tab is built")
        compare(allNamed(shown.full, "usageSparkline").length, 0)
    }

    // --- Usage history settings ---------------------------------------------

    function generalPage() {
        var page = load(testCase.generalPageFile, {})
        // Its first vault status check is not part of these tests.
        wait(0)
        return page
    }

    function generalPart(page, objectName) {
        var part = null
        tryVerify(function () {
            part = namedInPage(page, objectName)
            return part !== null
        }, 5000, objectName + " exists")
        return part
    }

    // From the helper's raw reply to the text under the Wallet row.
    function test_missingWalletReplyReachesTheShownText() {
        var page = generalPage()
        // The page's own first status check ends before add-key can start.
        var first = runningOn(page, "--vault status")
        verify(first, "the first status check is running")
        first.source.newData(first.command, {"exit code": 0, "stdout": "{\"ok\":true,\"state\":\"absent\"}"})
        wait(0)
        page.runVault("add-key", "wallet")
        var running = runningOn(page, "--vault add-key")
        verify(running, "add-key is running")
        running.source.newData(running.command, {"exit code": 0, "stdout": "{\"ok\":false,\"error\":\"wallet-missing\"}"})
        wait(0)
        compare(page.vaultMessage, "wallet-missing")
        compare(page.vaultText(page.vaultMessage),
                "KDE Wallet has no wallet yet. Create one in KWalletManager or System Settings, then try again.")
        compare(page.cfg_chatVaultUnlock !== "wallet", true)
    }

    // 028 review L-B: the pending-clears list counts as stored only when the
    // settings store can save (the app's settingsProblem is "").
    function test_pendingClearsAreNotStoredWhileTheStoreRefusesSaves() {
        var main = loadMain({})
        compare(main.chatWritePendingClears(["claude"]), true, "no problem key (the widget)")
        Plasmoid.setSettingsProblem("")
        compare(main.chatWritePendingClears(["claude", "chatgpt"]), true, "the app, saving works")
        Plasmoid.setSettingsProblem("The settings folder is open to other users.")
        compare(main.chatWritePendingClears(["claude"]), false, "the app, saving refused")
        Plasmoid.setSettingsProblem("")
        compare(main.chatWritePendingClears([]), true)
    }

    function test_missingWalletSaysSoAndNamesTheFix() {
        var page = generalPage()
        compare(page.vaultText("wallet-missing"),
                "KDE Wallet has no wallet yet. Create one in KWalletManager or System Settings, then try again.")
        // An unknown code still gets the generic text.
        compare(page.vaultText("no-such-code"), "That didn't work. Nothing was changed.")
    }

    function test_settingsHistoryBoxIsOffAndRunsNothing() {
        var page = generalPage()
        compare(page.cfg_usageHistoryEnabled, false)
        compare(generalPart(page, "usageHistoryChoice").checked, false)
        compare(sourcesOf(page).length, 4, "the vault's, the install info's, the delete button's and the backup's")
        verify(everyCommand(page).length > 0, "its other source is really seen")
        compare(historyCommands(page), [])
    }

    function test_settingsHistoryBoxSaves() {
        var page = generalPage()
        var box = generalPart(page, "usageHistoryChoice")
        box.toggle()
        box.toggled()
        compare(page.cfg_usageHistoryEnabled, true)
        compare(historyCommands(page), [], "ticking runs nothing by itself")
    }

    // The short line stays shown; the rest is in the "?" beside the box.
    function test_settingsExplanationIsPlainAndSaysWhere() {
        var page = generalPage()
        var label = generalPart(page, "usageHistoryExplanation")
        compare(label.textFormat, Text.PlainText)
        compare(label.text, "Only on this computer. Turning it off and applying deletes this widget's history.")
        var help = generalPart(page, "usageHistoryHelp")
        compare(help.parent, generalPart(page, "usageHistoryChoice").parent, "beside the box")
        var text = help.toolTipText
        verify(text.indexOf("usage-history") >= 0, "where")
        verify(text.indexOf("percent used") >= 0, "what")
        verify(text.indexOf("Each widget keeps its own history.") >= 0, "per widget")
        verify(text.indexOf("saved at most every 15 minutes, keeping one value per hour") >= 0, "how often")
        verify(text.indexOf("once per hour") < 0, "not the old wording")
        verify(text.indexOf("No names, plans, amounts or accounts are saved.") >= 0, "what is not kept")
        verify(text.indexOf("Delete usage history deletes it at once.") >= 0, "the button")
    }

    function pressDelete(page) {
        var button = generalPart(page, "usageHistoryDelete")
        verify(button.enabled)
        button.clicked()
        compare(ops(historyCommands(page)), ["clear"])
        compare(button.enabled, false, "busy while it runs")
        return button
    }

    function test_settingsDeleteSuccess() {
        var page = generalPage()
        var button = pressDelete(page)
        var status = generalPart(page, "usageHistoryStatus")
        answer(page, JSON.stringify({ok: true}))
        compare(status.text, "Usage history deleted.")
        compare(status.textFormat, Text.PlainText)
        compare(button.enabled, true)
    }

    function test_settingsDeleteFailureIsAFixedMessage() {
        var page = generalPage()
        pressDelete(page)
        answer(page, JSON.stringify({ok: false, error: "not-owned"}))
        compare(generalPart(page, "usageHistoryStatus").text, "Couldn't delete the usage history. Try again in a moment.")
    }

    function test_settingsDeleteNeverShowsHelperText() {
        var page = generalPage()
        pressDelete(page)
        answer(page, "/home/user/.local/share boom <b>secret</b>", 1)
        var text = generalPart(page, "usageHistoryStatus").text
        compare(text, "Couldn't delete the usage history. Try again in a moment.")
    }

    // A clear never meets legacy data (only a write does): no own text.
    function test_settingsDeleteLegacyDataIsAFailure() {
        var page = generalPage()
        pressDelete(page)
        answer(page, JSON.stringify({ok: false, error: "legacy-data"}))
        compare(generalPart(page, "usageHistoryStatus").text, "Couldn't delete the usage history. Try again in a moment.")
    }

    // --- History turned off: the clear is owed until the helper confirms it --

    readonly property string busy: JSON.stringify({ok: false, error: "busy"})
    readonly property string clearOk: JSON.stringify({ok: true})
    readonly property string clearNotice: "The usage history couldn't be deleted. Use Delete usage history in Settings → General → Privacy."

    // On, its first steps answered, then turned off and the first clear running.
    function mainClearing() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, historyReply([]))
        Plasmoid.configuration.usageHistoryEnabled = false
        compare(ops(historyCommands(main)), ["read", "record", "clear"])
        return main
    }

    function clearCount(main) {
        return ops(historyCommands(main)).filter(function (op) { return op === "clear" }).length
    }

    function test_clearIsOwedUntilConfirmed() {
        var main = mainClearing()
        compare(Plasmoid.configuration.usageHistoryClearOwed, true, "stored before the helper answers")
        answer(main, clearOk)
        compare(Plasmoid.configuration.usageHistoryClearOwed, false)
        compare(main.historyNotice, "")
    }

    function test_clearRetriesBusyAfterADelay() {
        var main = mainClearing()
        answer(main, busy)
        compare(clearCount(main), 1, "not at once")
        compare(main.historyNotice, "", "not told yet")
        tryVerify(function () { return clearCount(main) === 2 }, 6000, "retried by its timer")
    }

    function test_clearGivesUpAfterBoundedBusy() {
        var main = mainClearing()
        answer(main, busy)
        tryVerify(function () { return clearCount(main) === 2 }, 6000, "second try")
        answer(main, busy)
        tryVerify(function () { return clearCount(main) === 3 }, 6000, "third try")
        answer(main, busy)
        compare(clearCount(main), 3)
        compare(main.historyNotice, clearNotice)
        compare(Plasmoid.configuration.usageHistoryClearOwed, true, "still owed")
        wait(3200)
        compare(clearCount(main), 3, "no more tries")
    }

    function test_clearOtherFailureIsToldAtOnce() {
        var main = mainClearing()
        answer(main, JSON.stringify({ok: false, error: "not-owned"}))
        compare(main.historyNotice, clearNotice)
        compare(clearCount(main), 1, "only busy is retried")
    }

    function test_clearMalformedReplyIsAFailure() {
        var main = mainClearing()
        answer(main, "/home/user secret", 1)
        compare(main.historyNotice, clearNotice)
    }

    function test_clearOwedAtStartIsPaidOnce() {
        var main = loadMain({usageHistoryEnabled: false, usageHistoryClearOwed: true})
        compare(ops(historyCommands(main)), ["clear"], "and nothing else")
        answer(main, clearOk)
        compare(Plasmoid.configuration.usageHistoryClearOwed, false)
        goodSnapshot(main, okClaude())
        wait(20)
        compare(ops(historyCommands(main)), ["clear"])
    }

    function test_nothingOwedAtStartRunsNothing() {
        var main = loadMain({usageHistoryEnabled: false, usageHistoryClearOwed: false})
        wait(20)
        compare(historyCommands(main), [])
    }

    function test_clearNotOwedWhenOnAtStart() {
        var main = loadMain({usageHistoryEnabled: true, usageHistoryClearOwed: true})
        compare(Plasmoid.configuration.usageHistoryClearOwed, false)
        compare(ops(historyCommands(main)), ["read"])
    }

    function test_turningOnAgainDropsTheDebt() {
        var main = mainClearing()
        answer(main, busy)
        Plasmoid.configuration.usageHistoryEnabled = true
        compare(Plasmoid.configuration.usageHistoryClearOwed, false)
        compare(main.historyNotice, "")
        wait(3200)
        compare(clearCount(main), 1, "the retry was called off")
    }

    function test_clearReplyAfterTurningOnChangesNothing() {
        var main = mainClearing()
        Plasmoid.configuration.usageHistoryEnabled = true
        answer(main, busy)
        compare(main.historyNotice, "")
        compare(main.historyClearTries, 0)
    }

    function test_popupOpenPaysTheDebt() {
        var main = mainClearing()
        answer(main, JSON.stringify({ok: false, error: "os-error"}))
        compare(clearCount(main), 1)
        main.expanded = true
        compare(clearCount(main), 2)
        answer(main, clearOk)
        compare(main.historyNotice, "", "the notice goes once it worked")
        compare(Plasmoid.configuration.usageHistoryClearOwed, false)
        main.expanded = false
        main.expanded = true
        compare(clearCount(main), 2, "nothing owed any more")
    }

    function test_popupOpenDoesNotPileUpClears() {
        var main = mainClearing()
        main.expanded = true
        compare(clearCount(main), 1, "one is running")
        main.expanded = false
        main.expanded = true
        compare(main.historyQueue.length, 0, "and none waits behind it")
        answer(main, clearOk)
        wait(20)
        compare(clearCount(main), 1)
        compare(Plasmoid.configuration.usageHistoryClearOwed, false)
    }

    // The clear waits behind a running record: opening adds no second one.
    function test_popupOpenDoesNotAddToAQueuedClear() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        compare(ops(historyCommands(main)), ["read", "record"])
        Plasmoid.configuration.usageHistoryEnabled = false
        main.expanded = true
        answer(main, historyReply([]))
        compare(clearCount(main), 1)
        answer(main, clearOk)
        wait(20)
        compare(clearCount(main), 1)
    }

    // A debt written back while history is on (a stale settings page) is
    // never paid by deleting history that is in use.
    function test_popupOpenNeverClearsWhileOn() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, historyReply([]))
        Plasmoid.configuration.usageHistoryClearOwed = true
        main.expanded = true
        wait(20)
        compare(clearCount(main), 0)
    }

    function test_turningOnClearsTheNotice() {
        var main = mainClearing()
        answer(main, JSON.stringify({ok: false, error: "not-owned"}))
        compare(main.historyNotice, clearNotice)
        Plasmoid.configuration.usageHistoryEnabled = true
        compare(main.historyNotice, "")
    }

    // Off again starts a new count, and the old retry is called off.
    function test_turningOffAgainStartsOver() {
        var main = mainClearing()
        answer(main, busy)
        tryVerify(function () { return clearCount(main) === 2 }, 6000, "second try")
        answer(main, busy)
        compare(main.historyClearTries, 2)
        Plasmoid.configuration.usageHistoryEnabled = true
        Plasmoid.configuration.usageHistoryEnabled = false
        compare(clearCount(main), 3, "a fresh clear")
        answer(main, busy)
        compare(main.historyNotice, "", "the first of a new count")
        compare(main.historyClearTries, 1)
    }

    function test_turningOffAgainDropsTheOldRetry() {
        var main = mainClearing()
        answer(main, busy)
        Plasmoid.configuration.usageHistoryEnabled = true
        Plasmoid.configuration.usageHistoryEnabled = false
        compare(clearCount(main), 2, "the new clear")
        answer(main, clearOk)
        wait(3200)
        compare(clearCount(main), 2, "the old timer did not fire")
    }

    function test_popupOpenDuringRetryWaits() {
        var main = mainClearing()
        answer(main, busy)
        main.expanded = true
        compare(clearCount(main), 1, "the retry timer has it")
    }

    function test_pagesKeepTheDebtInStep() {
        [testCase.generalPageFile, testCase.usagePageFile,
         Qt.resolvedUrl("../../plasmoid/contents/ui/configChat.qml")].forEach(function (file) {
            var page = load(file, {})
            compare(page.cfg_usageHistoryClearOwed, false)
            Plasmoid.configuration.usageHistoryClearOwed = true
            compare(page.cfg_usageHistoryClearOwed, true, "so Apply can't write back an old value")
            page.destroy()
        })
    }

    function test_settingsOwedNotice() {
        var page = generalPage()
        var notice = generalPart(page, "usageHistoryOwedNotice")
        compare(notice.visible, false)
        compare(notice.textFormat, Text.PlainText)
        Plasmoid.configuration.usageHistoryClearOwed = true
        compare(notice.visible, true)
        page.cfg_usageHistoryEnabled = true
        compare(notice.visible, false, "history is on again in this page")
        page.cfg_usageHistoryEnabled = false
        pressDelete(page)
        answer(page, clearOk)
        compare(notice.visible, false, "deleted by hand")
    }

    // --- Tooltip error --------------------------------------------------------

    function test_tooltipErrorIsCapped() {
        var main = load(testCase.mainFile, {})
        verify(!main.hasData, "before any data")
        main.lastError = new Array(1000).join("x")
        var text = main.toolTipSubText
        verify(text.indexOf("Error: ") === 0, text.slice(0, 20))
        compare(text.length, "Error: ".length + 200)
        compare(text[text.length - 1], "…")
        main.lastError = "short"
        compare(main.toolTipSubText, "Error: short")
    }

    // --- Backup -------------------------------------------------------------

    function runningOn(owner, marker) {
        wait(0)
        var running = null
        sourcesOf(owner).forEach(function (source) {
            source.connectedSources.forEach(function (command) {
                if (command.indexOf(marker) >= 0)
                    running = {source: source, command: command}
            })
        })
        return running
    }

    function answerBackup(page, reply, exitCode) {
        var running = runningOn(page, "--settings-backup")
        verify(running, "a backup step is running")
        running.source.newData(running.command, {"exit code": exitCode === undefined ? 0 : exitCode, "stdout": reply})
        wait(0)
    }

    function backupCommands(page) {
        wait(0)
        var found = everyCommand(page).filter(function (command) { return command.indexOf("--settings-backup") >= 0 })
        found.forEach(namesTheWidget)
        return found
    }

    function backupOps(page) {
        return backupCommands(page).map(function (command) {
            return command.split("--settings-backup ")[1].split(" ")[0]
        })
    }

    readonly property string backupStamp: "2026-11-06T00:10:29Z"
    readonly property var goodBackup: ({
        trackedProviders: "[\"claude\",\"codex\"]",
        providerMetrics: "{\"claude\":[\"session\",\"weekly\"]}",
        providerOrder: "[\"codex\",\"claude\"]",
        usageMode: "used",
        refreshInterval: 900,
        tooltipShowsUsage: false,
        tooltipMetrics: "{\"claude\":[\"weekly\"],\"codex\":[]}",
        usageCompact: true,
        usageWarnPercent: 70,
        usageCriticalPercent: 90,
        usageNormalColor: "#00aaff",
        usageWarnColor: "",
        usageCriticalColor: "#ff0000",
        alertLowEnabled: true,
        alertResetEnabled: true,
        alertLowPercent: 40,
        chatSites: "[\"claude\",\"ollama\",\"local\",\"user-3fa9c01b\"]",
        chatDefaultSite: "ollama",
        chatOllamaUrl: "http://[::1]:11434",
        chatKeepOpen: true,
        showUsageTab: true,
        showChatTab: false,
        popupDefaultTab: "usage",
        popupSize: "large",
        shortcutOpens: "ollama",
        panelRing: "codex.spark_weekly",
        middleClickOpens: "mscopilot",
        chatCustomUrls: "{\"claude\":\"https://claude.example.org/new?x=1\",\"local\":\"http://localhost:8080/\"}",
        chatUserSites: "[{\"id\":\"user-3fa9c01b\",\"name\":\"Le Chat\",\"url\":\"https://chat.mistral.ai/chat\"}]",
        chatSiteOrder: "[\"user-3fa9c01b\",\"claude\",\"ollama\"]"
    })

    // The settings page after its first status check.
    function backupPage(status) {
        var page = load(testCase.generalPageFile, {})
        compare(backupOps(page), ["status"])
        answerBackup(page, JSON.stringify(status === undefined ? {ok: true, exists: false} : status))
        return page
    }

    function importing(page, settings, dropped, origin) {
        generalPart(page, "backupImport").clicked()
        answerBackup(page, JSON.stringify({ok: true, exported_at: backupStamp, settings: settings, dropped: dropped || 0,
                                           origin: origin || "this-computer"}))
    }

    // The last export, which must be the fixed command and nothing more.
    function lastExport(page) {
        var commands = backupCommands(page).filter(function (command) { return command.indexOf(" export ") >= 0 })
        verify(commands.length > 0, "an export ran")
        var command = commands[commands.length - 1]
        verify(/^env HEARTHWIRE_RUN=[0-9]+ python3 -P -m hearthwire --settings-backup export --applet 7$/.test(command), command)
        return command
    }

    function test_backupStatusAbsent() {
        var page = backupPage({ok: true, exists: false})
        compare(generalPart(page, "backupStatus").text, "No backup yet.")
    }

    function test_backupStatusExists() {
        var page = backupPage({ok: true, exists: true, exported_at: backupStamp})
        compare(generalPart(page, "backupStatus").text, "Last backup: 2026-11-06 00:10:29 UTC")
        compare(generalPart(page, "backupStatus").textFormat, Text.PlainText)
    }

    function test_backupStatusErrorIsFixedText() {
        var page = backupPage({ok: false, error: "unsafe-mode"})
        compare(generalPart(page, "backupStatus").text,
                "The backup file isn't safe to use, so it was left alone. Check the owner and permissions of its folder.")
    }

    // The "?" follows the status text, as on every other row: right after a
    // short status, and top-aligned beside a long one that wraps.
    function test_backupHelpFollowsTheStatus_data() {
        var unsafe = {ok: false, error: "unsafe-mode"}
        return [{tag: "short", status: {ok: true, exists: false}, units: 38, wraps: false},
                {tag: "long", status: unsafe, units: 38, wraps: true},
                {tag: "long smallest", status: unsafe, units: 23, wraps: true}]
    }

    function test_backupHelpFollowsTheStatus(data) {
        var page = backupPage(data.status)
        page.width = Kirigami.Units.gridUnit * data.units - 1
        page.height = Kirigami.Units.gridUnit * 30
        wait(100)
        var label = generalPart(page, "backupStatus")
        var help = generalPart(page, "backupHelp")
        compare(label.lineCount > 1, data.wraps, "wraps only when long")
        var shown = Math.min(label.implicitWidth, label.width)
        var at = label.mapToItem(label.parent, 0, 0)
        var helpAt = help.mapToItem(label.parent, 0, 0)
        fuzzyCompare(helpAt.x, at.x + shown + label.parent.spacing, 1, "right after the text")
        fuzzyCompare(helpAt.y, at.y, 1, "top-aligned")
        verify(helpAt.x + help.width <= label.parent.width + 0.5, "not clipped")
        compare(partsPastTheEdge(page), [])
    }

    // The short line stays shown; where and what is in the "?" beside the status.
    function test_backupExplanationIsPlain() {
        var page = backupPage()
        var label = generalPart(page, "backupExplanation")
        compare(label.textFormat, Text.PlainText)
        compare(label.text, "Export saves the applied settings: press Apply first.")
        var help = generalPart(page, "backupHelp")
        compare(help.parent, generalPart(page, "backupStatus").parent, "beside the status")
        compare(help.toolTipText, "One file on this computer, in the hearthwire folder of your configuration folder (usually ~/.config). It holds these settings, including your custom chat addresses. Sign-ins, the encrypted folder, zoom and the usage history setting are not part of it. Each backup is signed with a key kept only on this computer (in ~/.local/share/hearthwire), so Import can tell a backup made here from one made elsewhere.")
    }

    // Export reads the status again first (L-1), then goes on as before.
    function pressExport(page, status) {
        generalPart(page, "backupExport").clicked()
        compare(backupOps(page).slice(-1), ["status"], "the status is read again first")
        answerBackup(page, JSON.stringify(status === undefined ? {ok: true, exists: false} : status))
    }

    function test_backupExportWithoutABackupRunsAtOnce() {
        var page = backupPage({ok: true, exists: false})
        pressExport(page, {ok: true, exists: false})
        compare(backupOps(page), ["status", "status", "export"])
        compare(page.confirmingExport, false)
    }

    function test_backupExportOverABackupAsksFirst() {
        var page = backupPage({ok: true, exists: true, exported_at: backupStamp})
        pressExport(page, {ok: true, exists: true, exported_at: backupStamp})
        compare(backupOps(page), ["status", "status"], "nothing yet")
        var box = generalPart(page, "backupExportConfirm")
        compare(box.visible, true)
        box.actions[1].trigger()
        compare(page.confirmingExport, false)
        compare(backupOps(page), ["status", "status"], "Cancel")
        pressExport(page, {ok: true, exists: true, exported_at: backupStamp})
        box.actions[0].trigger()
        compare(backupOps(page), ["status", "status", "status", "export"], "Replace")
    }

    // L-1: the line said "No backup yet." but the panel menu or Automatic
    // backup wrote one meanwhile: Export still asks before replacing it.
    function test_backupExportRechecksTheStatus() {
        var page = backupPage({ok: true, exists: false})
        compare(generalPart(page, "backupStatus").text, "No backup yet.")
        pressExport(page, {ok: true, exists: true, exported_at: backupStamp})
        compare(generalPart(page, "backupStatus").text, "Last backup: 2026-11-06 00:10:29 UTC")
        compare(page.confirmingExport, true)
        compare(backupOps(page), ["status", "status"], "nothing exported without asking")
    }

    // Unknown state: it may exist, so it is not replaced without asking.
    function test_backupExportAsksWhenStatusFailed() {
        var page = backupPage({ok: false, error: "os-error"})
        pressExport(page, {ok: false, error: "os-error"})
        compare(page.confirmingExport, true)
        compare(backupOps(page), ["status", "status"])
    }

    // M1: the helper reads the applied settings itself; the page's values,
    // custom addresses included, never go on the command line.
    function test_backupExportSendsNoSettings() {
        var page = backupPage()
        page.cfg_usageHistoryEnabled = true
        page.cfg_chatSignInStorage = "encrypted"
        page.cfg_chatCustomUrls = JSON.stringify({claude: "https://private.example.org/secret-path"})
        page.cfg_chatOllamaUrl = "http://127.0.0.1:12345"
        pressExport(page)
        lastExport(page)
        everyCommand(page).forEach(function (command) {
            verify(command.indexOf("private.example.org") < 0 && command.indexOf("12345") < 0
                   && command.indexOf("7072697661746") < 0, command)
        })
        compare(page.backupSettings, undefined, "nothing gathers the page's values for an export")
    }

    function test_backupExportSaysApplied() {
        var page = backupPage({ok: true, exists: true, exported_at: backupStamp})
        compare(generalPart(page, "backupExplanation").text, "Export saves the applied settings: press Apply first.")
        pressExport(page, {ok: true, exists: true, exported_at: backupStamp})
        compare(generalPart(page, "backupExportConfirm").text,
                "Replace the existing backup with the applied settings? Changes not yet applied are not exported.")
    }

    function test_backupExportResultAndNewStatus() {
        var page = backupPage()
        pressExport(page)
        answerBackup(page, JSON.stringify({ok: true, saved: 27, dropped: 1}))
        compare(generalPart(page, "backupMessage").text, "Backup saved.")
        compare(generalPart(page, "backupDroppedCount").text, "Settings left out: 1")
        compare(backupOps(page), ["status", "status", "export", "status"])
    }

    function test_backupButtonsWaitWhileRunning() {
        var page = backupPage()
        var button = generalPart(page, "backupExport")
        button.clicked()
        compare(button.enabled, false)
        compare(generalPart(page, "backupImport").enabled, false)
    }

    function test_backupOneStepAtATime() {
        var page = backupPage()
        generalPart(page, "backupImport").clicked()
        page.runBackup("status")
        compare(backupOps(page), ["status", "import"], "a second step is refused while one runs")
    }

    function test_backupLateReplyIsIgnored() {
        var page = backupPage()
        generalPart(page, "backupImport").clicked()
        var running = runningOn(page, "--settings-backup")
        running.source.newData("env HEARTHWIRE_RUN=1 python3 -P -m hearthwire --settings-backup import",
                               {"exit code": 0, "stdout": JSON.stringify({ok: false, error: "invalid"})})
        wait(0)
        compare(generalPart(page, "backupMessage").text, "")
        compare(page.backupOp, "import")
    }

    function test_backupImportAsksBeforeApplying() {
        var page = backupPage()
        importing(page, {popupSize: "large"}, 2)
        compare(page.cfg_popupSize, "normal", "nothing applied yet")
        compare(generalPart(page, "backupImportConfirm").visible, true)
        var label = generalPart(page, "backupPlanLabel")
        compare(label.text, "Settings to apply: 1. Saved: 2026-11-06 00:10:29 UTC.")
        compare(label.textFormat, Text.PlainText)
        compare(generalPart(page, "backupDroppedCount").text, "Settings left out: 2")
    }

    function test_backupCancelAppliesNothing() {
        var page = backupPage()
        importing(page, {popupSize: "large"})
        generalPart(page, "backupImportConfirm").actions[1].trigger()
        compare(page.cfg_popupSize, "normal")
        compare(page.backupPlan, null)
        compare(page.confirmingImport, false)
    }

    function test_backupApplyWithoutAPlanDoesNothing() {
        var page = backupPage()
        page.applyBackup()
        compare(generalPart(page, "backupMessage").text, "")
    }

    // Every backup key, through the real page's cfg_ properties and back out.
    function test_backupRoundTripsEveryKey() {
        var page = backupPage()
        importing(page, goodBackup)
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        compare(generalPart(page, "backupMessage").text, "Backup loaded. Press Apply to save it.")
        for (var key in goodBackup)
            compare(page["cfg_" + key], goodBackup[key], key)
        compare(Object.keys(goodBackup).length, 30, "the fixture is complete")
        // The page shows what it took over.
        compare(generalPart(page, "middleClickChoice").currentValue, "mscopilot")
        // Out again is the helper's part (it reads the applied settings).
        pressExport(page, {ok: true, exists: true, exported_at: backupStamp})
        generalPart(page, "backupExportConfirm").actions[0].trigger()
        lastExport(page)
    }

    function test_backupKeysAllHaveAcfgProperty() {
        var page = backupPage()
        Object.keys(goodBackup).forEach(function (key) {
            verify(("cfg_" + key) in page, key)
            verify(Plasmoid.configuration[key] !== undefined, key + " is in main.xml")
        })
    }

    function test_backupNeverTurnsHistoryOn() {
        var page = backupPage()
        importing(page, {usageHistoryEnabled: true, usageHistoryClearOwed: true, chatSignInStorage: "encrypted",
                         chatVaultUnlock: "wallet", chatSiteZoom: "{\"claude\":2}", popupSize: "large"})
        compare(page.backupPlan.applied, 1)
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        compare(page.cfg_usageHistoryEnabled, false)
        compare(page.cfg_usageHistoryClearOwed, false)
        compare(page.cfg_chatSignInStorage, "memory")
        compare(page.cfg_chatVaultUnlock, "passphrase")
        compare(page.cfg_chatSiteZoom, "{}")
        compare(page.cfg_popupSize, "large")
        compare(generalPart(page, "backupDroppedCount").text, "Settings left out: 5")
    }

    function test_backupImportChecksAgainInTheWidget() {
        var page = backupPage()
        importing(page, {chatOllamaUrl: "http://192.168.1.2:11434",
                         chatCustomUrls: JSON.stringify({claude: "http://claude.example.org/"}),
                         popupSize: "large"})
        compare(page.backupPlan.applied, 1, "only the good one")
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        compare(page.cfg_chatOllamaUrl, "http://127.0.0.1:11434")
        compare(page.cfg_chatCustomUrls, "{}")
        compare(generalPart(page, "backupDroppedCount").text, "Settings left out: 2")
    }

    function test_backupImportWithNothingUsable() {
        var page = backupPage()
        importing(page, {usageHistoryEnabled: true})
        compare(page.confirmingImport, false)
        compare(generalPart(page, "backupMessage").text, "The backup has no settings that can be used.")
    }

    function checkBackupError(reply, exitCode, expected) {
        var page = backupPage()
        generalPart(page, "backupImport").clicked()
        answerBackup(page, reply, exitCode)
        var label = generalPart(page, "backupMessage")
        compare(label.text, expected)
        compare(label.textFormat, Text.PlainText)
        compare(page.confirmingImport, false)
        // One General page at a time, as in Plasma: another one would take
        // this page's import hold for a menu Restore.
        page.destroy()
        wait(0)
    }

    function test_backupErrorsAreFixedText() {
        var cases = [
            ["absent", "There is no backup yet."],
            ["invalid", "The backup file is damaged and can't be read."],
            ["unsupported", "The backup was made by a different version and can't be read."],
            ["too-large", "The settings are too large to back up."],
            ["bad-data", "These settings couldn't be backed up."],
            ["symlink", "The backup file isn't safe to use, so it was left alone. Check the owner and permissions of its folder."],
            ["not-owned", "The backup file isn't safe to use, so it was left alone. Check the owner and permissions of its folder."],
            ["unsafe-mode", "The backup file isn't safe to use, so it was left alone. Check the owner and permissions of its folder."],
            ["legacy-data", "Saved sign-ins from the previous version haven't been moved yet. Run the installer again with --restart-plasma."],
            ["os-error", "Something went wrong with the backup. Nothing was changed."],
            ["applet-not-found", "This widget's applied settings weren't found. Press Apply, then try again. Nothing was changed."],
            ["settings-unreadable", "Plasma's settings file for this widget couldn't be read safely, so nothing was exported. Check the owner and type of ~/.config/plasma-org.kde.plasma.desktop-appletsrc."],
            ["damaged", backupDamagedText],
            ["key-unusable", backupKeyText]
        ]
        cases.forEach(function (entry) {
            checkBackupError(JSON.stringify({ok: false, error: entry[0]}), 0, entry[1])
        })
    }

    function test_backupNeverShowsHelperText() {
        checkBackupError("/home/user/.config boom <b>secret</b>", 1, "Something went wrong with the backup. Nothing was changed.")
        checkBackupError(JSON.stringify({ok: false, error: "/home/user secret"}), 0, "Something went wrong with the backup. Nothing was changed.")
    }

    // --- Task 007: Automatic backup, the panel menu, the origin line ---------

    readonly property string backupDamagedText: "The backup file is damaged: its checksum doesn't match, so it wasn't used. Nothing was changed."
    readonly property string backupKeyText: "The backup key isn't safe to use, so nothing was exported. Delete the file backup-key in Hearthwire's data folder: the next export makes a new one, and older backups then show as not made by this Hearthwire."
    readonly property string originHere: "Made by Hearthwire on this computer."
    readonly property string originWarning: "Not made by this Hearthwire: check every change below before you press Replace."

    // The shared stub keeps every widget's list one after the other; this
    // test's widget made the last three.
    function menuActions() {
        var list = []
        var count = Plasmoid.contextualActions.length
        for (var index = Math.max(0, count - 3); index < count; index++)
            list.push(Plasmoid.contextualActions[index])
        return list
    }

    function backupMain(settings, wait) {
        var main = loadMain(settings || {})
        main.backupAutoWait = wait === undefined ? 50 : wait
        return main
    }

    // The exports main.qml ran, each the fixed command and nothing more.
    function mainExports(main) {
        var found = backupCommands(main)
        found.forEach(function (command) {
            verify(/^env HEARTHWIRE_RUN=[0-9]+ python3 -P -m hearthwire --settings-backup export --applet 7$/.test(command),
                   command)
        })
        return found.length
    }

    // Waits past the Automatic backup delay (and any re-arm).
    function settle(main) {
        wait(main.backupAutoWait * 3 + 50)
    }

    function exportOk() {
        return JSON.stringify({ok: true, saved: 30, dropped: 0})
    }

    function test_backupMenuActions() {
        backupMain()
        var actions = menuActions()
        compare(actions.map(function (action) { return action.text }),
                ["Refresh now", "Back up settings", "Restore settings…"])
        compare(actions.map(function (action) { return action.icon.name }),
                ["view-refresh", "document-export", "document-import"])
    }

    function test_backupMenuRunsTheExportAndTellsIt() {
        var main = backupMain()
        var action = menuActions()[1]
        action.trigger()
        compare(mainExports(main), 1)
        compare(action.enabled, false, "one at a time")
        action.trigger()
        compare(mainExports(main), 1, "a second press while it runs does nothing")
        var started = main.backupPendingFingerprint
        verify(started !== "", "taken when the export starts")
        // A change while it runs: the fingerprint stays the one it started from.
        Plasmoid.configuration.popupSize = "large"
        answerBackup(main, exportOk())
        compare(main.backupFingerprint, started)
        compare(action.enabled, true)
        compare(SentNotifications.sent.length, 1)
        var sent = SentNotifications.sent[0]
        compare(sent.eventId, "settingsBackup")
        compare(sent.componentName, "hearthwire")
        compare(sent.iconName, "hearthwire")
        compare(sent.autoDelete, true)
        compare(sent.title, "Settings backed up")
        compare(sent.text, "Any earlier backup was replaced.")
        compare(sent.urgency, Notification.LowUrgency)
        compare(sent.hasActions, false)
    }

    function test_backupMenuFailureTexts_data() {
        var folder = "The backup folder isn't safe to use. Check its owner and permissions."
        var read = "This widget's applied settings couldn't be read."
        var other = "Something went wrong. Nothing was changed."
        return [
            {tag: "too-large", reply: {ok: false, error: "too-large"}, text: "The settings are too large to back up."},
            {tag: "bad-data", reply: {ok: false, error: "bad-data"}, text: "These settings couldn't be backed up."},
            {tag: "symlink", reply: {ok: false, error: "symlink"}, text: folder},
            {tag: "not-owned", reply: {ok: false, error: "not-owned"}, text: folder},
            {tag: "unsafe-mode", reply: {ok: false, error: "unsafe-mode"}, text: folder},
            {tag: "key-unusable", reply: {ok: false, error: "key-unusable"},
             text: "The backup key can't be used. Delete the file backup-key in Hearthwire's data folder; the next backup makes a new one."},
            {tag: "legacy-data", reply: {ok: false, error: "legacy-data"},
             text: "Run the installer again with --restart-plasma first."},
            {tag: "applet-not-found", reply: {ok: false, error: "applet-not-found"}, text: read},
            {tag: "settings-unreadable", reply: {ok: false, error: "settings-unreadable"}, text: read},
            {tag: "os-error", reply: {ok: false, error: "os-error"}, text: other},
            {tag: "damaged", reply: {ok: false, error: "damaged"}, text: other},
            {tag: "helper text", reply: {ok: false, error: "/home/user/.config <b>x</b>"}, text: other},
            {tag: "bad reply", reply: "not json /home/user", text: other}
        ]
    }

    function test_backupMenuFailureTexts(data) {
        var main = backupMain()
        var before = main.backupFingerprint
        Plasmoid.configuration.popupSize = "large"
        menuActions()[1].trigger()
        answerBackup(main, typeof data.reply === "string" ? data.reply : JSON.stringify(data.reply))
        compare(SentNotifications.sent.length, 1)
        var sent = SentNotifications.sent[0]
        compare(sent.eventId, "settingsBackup")
        compare(sent.title, "Settings backup failed")
        compare(sent.text, data.text)
        compare(sent.urgency, Notification.NormalUrgency)
        compare(main.backupFingerprint, before, "a failure keeps the last good fingerprint")
        Plasmoid.configuration.popupSize = "normal"
    }

    function test_backupMenuWithoutAWidgetIdRunsNothing() {
        var main = backupMain()
        Plasmoid.id = 0
        menuActions()[1].trigger()
        compare(mainExports(main), 0)
        compare(SentNotifications.sent.length, 1)
        compare(SentNotifications.sent[0].text, "Something went wrong. Nothing was changed.")
        compare(main.backupOp, "")
    }

    // The request is written first, then Settings opens (the order the page needs).
    function test_backupRestoreWritesThenOpensSettings() {
        backupMain()
        Plasmoid.actionsAvailable = true
        var before = Date.now()
        menuActions()[2].trigger()
        compare(Plasmoid.triggered, ["configure"])
        var stamp = Plasmoid.configuration.backupRestoreAt
        verify(/^[0-9]{13}$/.test(stamp), stamp)
        verify(Number(stamp) >= before && Number(stamp) <= Date.now(), stamp)
        compare(Plasmoid.triggeredRestoreAt, [stamp], "written before the trigger")
        compare(SentNotifications.sent.length, 0)
    }

    // Kiosk: no configure action, so nothing is written either.
    function test_backupRestoreWithoutAConfigureAction() {
        backupMain()
        menuActions()[2].trigger()
        compare(Plasmoid.triggered, [])
        compare(Plasmoid.configuration.backupRestoreAt, "")
    }

    function test_autoOffExportsNothing() {
        var main = backupMain()
        Plasmoid.configuration.popupSize = "large"
        Plasmoid.configuration.usageMode = "used"
        settle(main)
        compare(mainExports(main), 0)
    }

    // The real delay: nothing before about 3 s, one export after.
    function test_autoOneChangeOneExportAfterThreeSeconds() {
        var main = backupMain({backupAutoExport: true}, 3000)
        compare(main.backupAutoWait, 3000)
        Plasmoid.configuration.popupSize = "large"
        wait(2500)
        compare(mainExports(main), 0, "not yet")
        tryVerify(function () { return mainExports(main) === 1 }, 2000, "one export")
        answerBackup(main, exportOk())
        compare(SentNotifications.sent.length, 0, "success is silent")
    }

    function test_autoBurstExportsOnce() {
        var main = backupMain({backupAutoExport: true}, 300)
        Plasmoid.configuration.popupSize = "large"
        Plasmoid.configuration.usageMode = "used"
        wait(150)
        Plasmoid.configuration.usageMode = "remaining"
        wait(150)
        Plasmoid.configuration.usageMode = "used"
        compare(mainExports(main), 0)
        settle(main)
        compare(mainExports(main), 1)
        answerBackup(main, exportOk())
        settle(main)
        compare(mainExports(main), 1, "nothing changed since")
    }

    function test_autoChangeBackExportsNothing() {
        var main = backupMain({backupAutoExport: true}, 200)
        Plasmoid.configuration.popupSize = "large"
        Plasmoid.configuration.popupSize = "normal"
        settle(main)
        compare(mainExports(main), 0)
    }

    function test_autoIgnoresKeysOutsideTheBackup() {
        var main = backupMain({backupAutoExport: true})
        Plasmoid.configuration.chatSiteZoom = "{\"claude\":2}"
        Plasmoid.configuration.usageHistoryEnabled = true
        Plasmoid.configuration.backupRestoreAt = String(Date.now())
        settle(main)
        compare(mainExports(main), 0)
    }

    // Plasma start writes (refresh normalization, metric migration,
    // first-run flags) never export.
    function test_autoStartupExportsNothing() {
        var main = load(testCase.mainFile, {backupAutoExport: true, refreshInterval: 123, configSchemaVersion: 2,
                                            tooltipMetrics: ""})
        main.backupAutoWait = 50
        verify(Plasmoid.configuration.refreshInterval !== 123, "normalized at start")
        compare(Plasmoid.configuration.configSchemaVersion, 3, "migrated at start")
        settle(main)
        wait(3100)
        compare(mainExports(main), 0)
    }

    function test_autoSwitchOnExportsOnce() {
        var main = backupMain()
        Plasmoid.configuration.backupAutoExport = true
        settle(main)
        compare(mainExports(main), 1, "once, with nothing else changed")
        answerBackup(main, exportOk())
        settle(main)
        compare(mainExports(main), 1)
        Plasmoid.configuration.backupAutoExport = false
        Plasmoid.configuration.popupSize = "large"
        settle(main)
        compare(mainExports(main), 1, "off again")
    }

    function test_autoSwitchOffStopsAWaitingExport() {
        var main = backupMain({backupAutoExport: true}, 200)
        Plasmoid.configuration.popupSize = "large"
        Plasmoid.configuration.backupAutoExport = false
        settle(main)
        compare(mainExports(main), 0)
    }

    function test_autoSameFailureTellsOnce() {
        var main = backupMain({backupAutoExport: true})
        var failure = JSON.stringify({ok: false, error: "unsafe-mode"})
        Plasmoid.configuration.popupSize = "large"
        settle(main)
        answerBackup(main, failure)
        compare(SentNotifications.sent.length, 1)
        compare(SentNotifications.sent[0].title, "Automatic settings backup failed")
        compare(SentNotifications.sent[0].text, "The backup folder isn't safe to use. Check its owner and permissions.")
        compare(SentNotifications.sent[0].urgency, Notification.NormalUrgency)
        compare(SentNotifications.sent[0].eventId, "settingsBackup")
        Plasmoid.configuration.usageMode = "used"
        settle(main)
        compare(mainExports(main), 2, "no retry, but the next change tries again")
        answerBackup(main, failure)
        compare(SentNotifications.sent.length, 1, "the same failure is told once")
        Plasmoid.configuration.usageMode = "remaining"
        settle(main)
        answerBackup(main, JSON.stringify({ok: false, error: "too-large"}))
        compare(SentNotifications.sent.length, 2, "another failure is told")
        Plasmoid.configuration.usageMode = "used"
        settle(main)
        answerBackup(main, exportOk())
        compare(SentNotifications.sent.length, 2, "success is silent")
        Plasmoid.configuration.usageMode = "remaining"
        settle(main)
        answerBackup(main, JSON.stringify({ok: false, error: "too-large"}))
        compare(SentNotifications.sent.length, 3, "told again after a success")
        compare(mainExports(main), 5)
    }

    // An export already running (here from the menu): the timer waits for it.
    function test_autoWaitsForARunningExport() {
        var main = backupMain({backupAutoExport: true}, 100)
        menuActions()[1].trigger()
        compare(mainExports(main), 1)
        Plasmoid.configuration.popupSize = "large"
        settle(main)
        compare(mainExports(main), 1, "re-armed, not a second run")
        compare(main.backupOp, "export")
        answerBackup(main, exportOk())
        settle(main)
        compare(mainExports(main), 2, "runs once the first is done")
    }

    // A change made while an export runs is still noticed afterwards.
    function test_autoChangeDuringAnExportIsNoticed() {
        var main = backupMain({backupAutoExport: true}, 100)
        Plasmoid.configuration.popupSize = "large"
        settle(main)
        compare(mainExports(main), 1)
        Plasmoid.configuration.usageMode = "used"
        answerBackup(main, exportOk())
        settle(main)
        compare(mainExports(main), 2)
    }

    // --- Round 2: Plasma re-sends every key (H-1), hung exports (INFO-3) --

    // Real Plasma: valueChanged for every key, unchanged ones too, on each
    // Apply and after the widget's own writes. None of these may export.
    function test_autoApplyReemitWithNoChangeExportsNothing() {
        var main = backupMain({backupAutoExport: true})
        Plasmoid.reemitAll()
        settle(main)
        Plasmoid.reemitAll()
        settle(main)
        compare(mainExports(main), 0)
        compare(main.backupAutoForce, false)
    }

    function test_autoChangeAndReversalWithReemitsExportsNothing() {
        var main = backupMain({backupAutoExport: true}, 300)
        Plasmoid.configuration.popupSize = "large"
        Plasmoid.reemitAll()
        wait(100)
        Plasmoid.configuration.popupSize = "normal"
        Plasmoid.reemitAll()
        settle(main)
        compare(mainExports(main), 0, "M-7: back to the same value")
    }

    function test_autoStartupReemitExportsNothing() {
        var main = load(testCase.mainFile, {backupAutoExport: true, refreshInterval: 123, configSchemaVersion: 2,
                                            tooltipMetrics: ""})
        main.backupAutoWait = 50
        compare(main.backupAutoOn, true, "seen at start")
        Plasmoid.reemitAll()
        settle(main)
        wait(3100)
        compare(mainExports(main), 0)
    }

    function test_autoZoomChangeReemitExportsNothing() {
        var main = backupMain({backupAutoExport: true})
        Plasmoid.configuration.chatSiteZoom = "{\"claude\":1.5}"
        Plasmoid.reemitAll()
        Plasmoid.configuration.usageHistoryEnabled = true
        Plasmoid.reemitAll()
        settle(main)
        compare(mainExports(main), 0)
    }

    // The restore must never overwrite the file it reads.
    function test_autoRestoreThenReemitExportsNothing() {
        var main = backupMain({backupAutoExport: true})
        Plasmoid.actionsAvailable = true
        menuActions()[2].trigger()
        Plasmoid.reemitAll()
        settle(main)
        compare(mainExports(main), 0)
        compare(Plasmoid.triggered, ["configure"])
    }

    // A real change waits while the Restore is in its window, then goes.
    function test_autoWaitsOutARestore() {
        var main = backupMain({backupAutoExport: true})
        Plasmoid.actionsAvailable = true
        Plasmoid.configuration.popupSize = "large"
        menuActions()[2].trigger()
        Plasmoid.reemitAll()
        settle(main)
        settle(main)
        compare(mainExports(main), 0, "not while the Restore is in its window")
        Plasmoid.configuration.backupRestoreAt = String(Date.now() - 61000)
        settle(main)
        compare(mainExports(main), 1, "after it")
    }

    // Turning it on still exports once, also with Plasma's re-sends.
    function test_autoSwitchOnWithReemitsExportsOnce() {
        var main = backupMain()
        Plasmoid.configuration.backupAutoExport = true
        Plasmoid.reemitAll()
        settle(main)
        compare(mainExports(main), 1)
        answerBackup(main, exportOk())
        Plasmoid.reemitAll()
        settle(main)
        compare(mainExports(main), 1, "the next Apply re-sends true: no second export")
        Plasmoid.configuration.backupAutoExport = false
        Plasmoid.reemitAll()
        Plasmoid.configuration.backupAutoExport = true
        settle(main)
        compare(mainExports(main), 2, "off and on again is a new switch-on")
    }

    function test_backupExportGivesUpWhenHung() {
        var main = backupMain()
        main.backupStaleWait = 100
        var action = menuActions()[1]
        action.trigger()
        var running = runningOn(main, "--settings-backup")
        verify(running, "running")
        compare(action.enabled, false)
        tryCompare(main, "backupOp", "", 2000)
        compare(action.enabled, true, "the menu works again")
        compare(SentNotifications.sent.length, 1)
        compare(SentNotifications.sent[0].title, "Settings backup failed")
        compare(SentNotifications.sent[0].text, "Something went wrong. Nothing was changed.")
        // Its late reply changes nothing.
        var fingerprint = main.backupFingerprint
        running.source.newData(running.command, {"exit code": 0, "stdout": exportOk()})
        wait(0)
        compare(SentNotifications.sent.length, 1)
        compare(main.backupFingerprint, fingerprint)
    }

    function test_backupStaleWaitDefault() {
        compare(backupMain().backupStaleWait, 180000, "RefreshGate.STALE_MS")
    }

    // M-1: the confirmation, the origin line and the plan line are in view.
    function checkRestoreInView(page) {
        var flickable = page.flickable
        wait(50)
        var origin = generalPart(page, "backupOrigin")
        var plan = generalPart(page, "backupPlanLabel")
        var confirm = generalPart(page, "backupImportConfirm")
        var originTop = origin.mapToItem(flickable.contentItem, 0, 0).y
        var planEnd = plan.mapToItem(flickable.contentItem, 0, plan.height).y
        var confirmTop = confirm.mapToItem(flickable.contentItem, 0, 0).y
        verify(flickable.contentY > 0, "scrolled: " + flickable.contentY)
        verify(planEnd <= flickable.contentY + flickable.height + 1,
               "the plan line ends in view: " + planEnd + " > " + (flickable.contentY + flickable.height))
        verify(originTop >= flickable.contentY - 1, "the origin line is in view")
        verify(confirmTop >= flickable.contentY - 1, "the confirmation is in view: " + confirmTop + " < " + flickable.contentY)
    }

    function test_backupRestoreShowsTheConfirmation_data() {
        return [{tag: "fresh", fresh: true}, {tag: "already open", fresh: false}]
    }

    function test_backupRestoreShowsTheConfirmation(data) {
        var page = data.fresh ? generalOpenedWith(String(Date.now())) : generalOpenedWith("")
        wait(50)
        answerBackup(page, JSON.stringify({ok: true, exists: true, exported_at: backupStamp}))
        if (!data.fresh)
            Plasmoid.configuration.backupRestoreAt = String(Date.now())
        compare(backupOps(page), ["status", "import"])
        answerBackup(page, JSON.stringify({ok: true, exported_at: backupStamp, settings: goodBackup,
                                           dropped: 0, origin: "other"}))
        compare(page.confirmingImport, true)
        checkRestoreInView(page)
    }

    // --- Round 3: the hold while an import's confirmation is open (LOW-C) --

    function freshHold() {
        var text = Plasmoid.configuration.backupRestoreAt
        var age = Date.now() - Number(text)
        return /^[0-9]{13}$/.test(text) && age >= 0 && age < 1000
    }

    // main.qml with the General page open beside it, as in Plasma.
    function mainAndGeneral(holdWait) {
        var main = backupMain({backupAutoExport: true}, 300)
        var component = Qt.createComponent(testCase.generalPageFile)
        compare(component.status, Component.Ready, component.errorString())
        var page = createTemporaryObject(component, testCase)
        page.restoreHoldWait = holdWait === undefined ? 50 : holdWait
        // As Plasma opens a page: each cfg_ from the applied value.
        Plasmoid.configuration.keys().forEach(function (key) {
            if (("cfg_" + key) in page)
                page["cfg_" + key] = Plasmoid.configuration[key]
        })
        answerBackup(page, JSON.stringify({ok: true, exists: true, exported_at: backupStamp}))
        return {main: main, page: page}
    }

    // Apply or OK as Plasma 6.8 does it (AppletConfiguration.qml
    // saveConfig): the page's saveConfig(), then every cfg_ written back.
    function applyPage(page) {
        if (page.saveConfig)
            page.saveConfig()
        Plasmoid.configuration.keys().forEach(function (key) {
            if (("cfg_" + key) in page)
                Plasmoid.configuration[key] = page["cfg_" + key]
        })
    }

    function openPreview(page) {
        importing(page, {popupSize: "large"}, 0, "other")
        compare(page.confirmingImport, true)
        wait(0)
        verify(freshHold(), "held")
    }

    // A backed-up change while the preview stays open past the 60 s window
    // never exports; after Cancel the export follows.
    function test_autoHeldWhileTheImportConfirmationIsOpen() {
        var both = mainAndGeneral()
        openPreview(both.page)
        Plasmoid.configuration.usageMode = "used"
        // As if more than a minute had passed: the page's next refresh
        // makes the hold fresh again before main.qml looks.
        Plasmoid.configuration.backupRestoreAt = String(Date.now() - 61000)
        tryVerify(freshHold, 1000, "refreshed by the page")
        for (var round = 0; round < 4; round++) {
            settle(both.main)
            Plasmoid.configuration.backupRestoreAt = String(Date.now() - 61000)
        }
        tryVerify(freshHold, 1000, "still held")
        settle(both.main)
        compare(mainExports(both.main), 0, "held while the confirmation is open")
        compare(backupOps(both.page), ["status", "import"], "its own refreshes start no import")
        compare(both.page.confirmingImport, true)
        generalPart(both.page, "backupImportConfirm").actions[1].trigger()
        tryCompare(Plasmoid.configuration, "backupRestoreAt", "", 1000)
        settle(both.main)
        compare(mainExports(both.main), 1, "after Cancel the export follows")
    }

    // L-5: Replace keeps the hold until Apply; then exactly one export, of
    // the restored settings.
    function test_autoWaitsForTheApplyAfterReplace() {
        var both = mainAndGeneral()
        openPreview(both.page)
        generalPart(both.page, "backupImportConfirm").actions[0].trigger()
        compare(both.page.cfg_popupSize, "large", "replaced on the page")
        // A popup change between Replace and Apply (main.qml's own write).
        Plasmoid.configuration.usageMode = "used"
        settle(both.main)
        settle(both.main)
        verify(freshHold(), "still held after Replace")
        compare(mainExports(both.main), 0, "nothing before Apply")
        applyPage(both.page)
        compare(Plasmoid.configuration.popupSize, "large", "applied")
        tryCompare(Plasmoid.configuration, "backupRestoreAt", "", 1000)
        settle(both.main)
        compare(mainExports(both.main), 1, "one export after Apply")
        var values = JSON.parse(both.main.backupPendingFingerprint)
        compare(values[SettingsBackup.BACKUP_KEYS.indexOf("popupSize")], "large", "of the restored settings")
        answerBackup(both.main, exportOk())
        settle(both.main)
        compare(mainExports(both.main), 1, "and only one")
    }

    // Replace, then Settings closed without Apply: held until the page goes.
    function test_replaceThenCloseWithoutApply() {
        var both = mainAndGeneral()
        openPreview(both.page)
        generalPart(both.page, "backupImportConfirm").actions[0].trigger()
        Plasmoid.configuration.usageMode = "used"
        settle(both.main)
        compare(mainExports(both.main), 0, "never while the hold is set")
        verify(freshHold())
        both.page.destroy()
        tryCompare(Plasmoid.configuration, "backupRestoreAt", "", 1000)
        compare(mainExports(both.main), 0, "nothing ran before the hold ended")
        settle(both.main)
        compare(mainExports(both.main), 1, "the applied settings, as after a Cancel")
        compare(Plasmoid.configuration.popupSize, "normal", "the replaced values were never applied")
    }

    // An Apply without a Replace leaves no hold behind and starts none.
    function test_applyWithoutReplaceHoldsNothing() {
        var both = mainAndGeneral()
        applyPage(both.page)
        wait(0)
        compare(Plasmoid.configuration.backupRestoreAt, "")
        compare(both.page.restoreHold, "")
    }

    // The import read itself is held too, and a new import right after a
    // Cancel keeps the hold without a gap.
    function test_holdCoversTheReadAndANewImport() {
        var both = mainAndGeneral(100000)
        generalPart(both.page, "backupImport").clicked()
        wait(0)
        verify(freshHold(), "held while the import is read")
        answerBackup(both.page, JSON.stringify({ok: true, exported_at: backupStamp, settings: {popupSize: "large"},
                                                dropped: 0, origin: "this-computer"}))
        var stamp = Plasmoid.configuration.backupRestoreAt
        generalPart(both.page, "backupImportConfirm").actions[1].trigger()
        generalPart(both.page, "backupImport").clicked()
        wait(0)
        compare(Plasmoid.configuration.backupRestoreAt, stamp, "no gap between the two")
        answerBackup(both.page, JSON.stringify({ok: false, error: "absent"}))
        tryCompare(Plasmoid.configuration, "backupRestoreAt", "", 1000)
    }

    // Plasma re-sends every key on Apply: a request already handled (or
    // the page's own hold) never runs the import again.
    function test_backupRestoreReemitDoesNotImportAgain() {
        var page = generalOpenedWith(String(Date.now()))
        wait(50)
        answerBackup(page, JSON.stringify({ok: true, exists: true, exported_at: backupStamp}))
        answerBackup(page, JSON.stringify({ok: true, exported_at: backupStamp, settings: {popupSize: "large"},
                                           dropped: 0, origin: "this-computer"}))
        Plasmoid.reemitAll()
        wait(0)
        compare(backupOps(page), ["status", "import"])
        compare(page.confirmingImport, true)
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        Plasmoid.reemitAll()
        wait(50)
        compare(backupOps(page), ["status", "import"], "Replace, then the Apply's re-send")
        compare(page.confirmingImport, false)
    }

    // A newer menu request during a preview runs its own import, and the
    // hold goes on.
    function test_newerMenuRequestDuringAPreview() {
        var both = mainAndGeneral(100000)
        openPreview(both.page)
        Plasmoid.configuration.backupRestoreAt = String(Date.now() + 0)
        wait(0)
        compare(backupOps(both.page), ["status", "import", "import"])
        verify(freshHold(), "held while the new import is read")
    }

    function test_settingsClosedEndsTheHold() {
        var both = mainAndGeneral(100000)
        openPreview(both.page)
        both.page.destroy()
        tryCompare(Plasmoid.configuration, "backupRestoreAt", "", 1000)
    }

    // --- Settings → General: the switch, the restore request, the origin ---

    function test_backupAutoSwitchWritesOnlyItsCfg() {
        var page = backupPage()
        var box = generalPart(page, "backupAutoExport")
        compare(box.checked, false)
        compare(box.text, "Back up automatically when settings are applied")
        compare(generalPart(page, "backupAutoHelp").toolTipText,
                "Saved about 3 seconds after you press Apply when a backed-up setting changed, and once when you turn this on. It replaces the previous backup without asking. With several Hearthwire widgets, the last one to apply wins. It waits while an import's Replace question is open and after Replace until you apply, and up to a minute after Restore settings… in the panel menu, so the backup being restored isn't replaced. The backup never holds sign-ins, the encrypted folder, zoom or the usage history setting.")
        box.toggle()
        box.toggled()
        compare(page.cfg_backupAutoExport, true)
        compare(Plasmoid.configuration.backupAutoExport, false, "saved only by Apply")
        compare(backupOps(page), ["status"], "the page runs nothing for it")
        compare(page.cfg_backupRestoreAt, "")
    }

    function test_pagesDeclareTheBackupKeys_data() {
        return [{tag: "usage", file: testCase.usagePageFile}, {tag: "general", file: testCase.generalPageFile},
                {tag: "chat", file: testCase.chatPageFile}]
    }

    function test_pagesDeclareTheBackupKeys(data) {
        var page = load(data.file, {})
        compare(page.cfg_backupAutoExport, false)
        compare(page.cfg_backupAutoExportDefault, false)
        compare(page.cfg_backupRestoreAt, "")
        compare(page.cfg_backupRestoreAtDefault, "")
        var stamp = String(Date.now() - 120000)
        Plasmoid.configuration.backupRestoreAt = stamp
        compare(page.cfg_backupRestoreAt, stamp, "kept in step")
    }

    function generalOpenedWith(restoreAt, height) {
        var page = load(testCase.generalPageFile, {backupRestoreAt: restoreAt})
        page.width = Kirigami.Units.gridUnit * 38
        page.height = height === undefined ? Kirigami.Units.gridUnit * 12 : height
        return page
    }

    function backupSectionTop(page) {
        return generalPart(page, "backupSection").mapToItem(page.flickable.contentItem, 0, 0).y
    }

    function test_backupRestoreFreshRunsStatusThenImport() {
        var stamp = String(Date.now() - 1000)
        var page = generalOpenedWith(stamp)
        compare(backupOps(page), ["status"], "the import waits for the status")
        wait(50)
        answerBackup(page, JSON.stringify({ok: true, exists: true, exported_at: backupStamp}))
        compare(backupOps(page), ["status", "import"])
        compare(page.restorePending, false)
        answerBackup(page, JSON.stringify({ok: true, exported_at: backupStamp, settings: {popupSize: "large"},
                                           dropped: 0, origin: "this-computer"}))
        compare(generalPart(page, "backupImportConfirm").visible, true)
        compare(page.cfg_popupSize, "normal", "nothing applied before Replace")
        compare(generalPart(page, "backupOrigin").text, originHere)
        // M-1: scrolled again once the confirmation was shown.
        checkRestoreInView(page)
        // The page holds Automatic backup with a fresh request (LOW-C).
        verify(freshHold(), "held: " + Plasmoid.configuration.backupRestoreAt)
        // Cancel leaves everything as it was, and ends the hold.
        generalPart(page, "backupImportConfirm").actions[1].trigger()
        compare(page.cfg_popupSize, "normal")
        compare(backupOps(page), ["status", "import"])
        tryCompare(Plasmoid.configuration, "backupRestoreAt", "", 1000)
    }

    function test_backupRestoreStaleDoesNothing_data() {
        return [{tag: "61 s old", value: String(Date.now() - 61000)},
                {tag: "future", value: String(Date.now() + 60000)},
                {tag: "empty", value: ""},
                {tag: "odd", value: "1e3"}]
    }

    function test_backupRestoreStaleDoesNothing(data) {
        var page = generalOpenedWith(data.value)
        wait(50)
        answerBackup(page, JSON.stringify({ok: true, exists: false}))
        compare(backupOps(page), ["status"])
        compare(page.restorePending, false)
        compare(page.flickable.contentY, 0)
    }

    // Lab check 8 as far as a test can go: Settings already open.
    function test_backupRestoreWhileGeneralIsOpen() {
        var page = backupPage({ok: true, exists: true, exported_at: backupStamp})
        Plasmoid.configuration.backupRestoreAt = String(Date.now())
        compare(backupOps(page), ["status", "import"], "the import starts at once")
        answerBackup(page, JSON.stringify({ok: true, exported_at: backupStamp, settings: {popupSize: "large"},
                                           dropped: 0, origin: "other"}))
        compare(page.confirmingImport, true)
        compare(generalPart(page, "backupOrigin").text, originWarning)
    }

    function test_backupRestoreWhileGeneralIsBusy() {
        var page = load(testCase.generalPageFile, {})
        compare(backupOps(page), ["status"])
        Plasmoid.configuration.backupRestoreAt = String(Date.now())
        compare(backupOps(page), ["status"], "waits for the running status")
        compare(page.restorePending, true)
        answerBackup(page, JSON.stringify({ok: true, exists: false}))
        compare(backupOps(page), ["status", "import"])
        compare(page.restorePending, false)
    }

    function test_backupRestoreDuringAnImportUsesIt() {
        var page = backupPage()
        generalPart(page, "backupImport").clicked()
        Plasmoid.configuration.backupRestoreAt = String(Date.now())
        compare(page.restorePending, true)
        answerBackup(page, JSON.stringify({ok: true, exported_at: backupStamp, settings: {popupSize: "large"},
                                           dropped: 0, origin: "unsigned"}))
        compare(page.restorePending, false)
        compare(page.confirmingImport, true)
        wait(50)
        compare(backupOps(page), ["status", "import"], "no second import")
    }

    function test_backupRestoreDuringAFailedExport() {
        var page = backupPage()
        pressExport(page)
        Plasmoid.configuration.backupRestoreAt = String(Date.now())
        answerBackup(page, JSON.stringify({ok: false, error: "key-unusable"}))
        compare(backupOps(page), ["status", "status", "export", "import"])
        compare(page.restorePending, false)
    }

    // Settings open on the Chat page: it only keeps the value in step; General,
    // made when the user goes to it, shows the import (lab check 8).
    function test_backupRestoreWhileChatIsOpen() {
        var chat = load(testCase.chatPageFile, {})
        var stamp = String(Date.now())
        Plasmoid.configuration.backupRestoreAt = stamp
        compare(chat.cfg_backupRestoreAt, stamp)
        compare(everyCommand(chat).filter(function (command) { return command.indexOf("--settings-backup") >= 0 }), [])
        var component = Qt.createComponent(testCase.generalPageFile)
        compare(component.status, Component.Ready, component.errorString())
        var page = createTemporaryObject(component, testCase)
        compare(backupOps(page), ["status"])
        answerBackup(page, JSON.stringify({ok: true, exists: false}))
        compare(backupOps(page), ["status", "import"])
    }

    function test_backupOriginLine_data() {
        return [{tag: "this-computer", origin: "this-computer", text: originHere, warning: false},
                {tag: "other", origin: "other", text: originWarning, warning: true},
                {tag: "unsigned", origin: "unsigned", text: originWarning, warning: true}]
    }

    function test_backupOriginLine(data) {
        var page = backupPage()
        var label = generalPart(page, "backupOrigin")
        compare(label.visible, false, "hidden until an import asks")
        importing(page, goodBackup, 0, data.origin)
        compare(label.visible, true)
        compare(label.text, data.text)
        compare(label.textFormat, Text.PlainText)
        sameColor(label.color, data.warning ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor, data.tag)
        // The checks and the preview are the same for every origin.
        compare(page.backupPlan.applied, 30)
        verify(generalPart(page, "backupAddressChanges").text !== "")
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        compare(label.visible, false)
        compare(page.cfg_popupSize, "large")
    }

    function test_backupImportWithoutAnOriginIsRefused() {
        var page = backupPage()
        generalPart(page, "backupImport").clicked()
        answerBackup(page, JSON.stringify({ok: true, exported_at: backupStamp, settings: {popupSize: "large"}, dropped: 0}))
        compare(page.confirmingImport, false)
        compare(generalPart(page, "backupMessage").text, "Something went wrong with the backup. Nothing was changed.")
    }

    function test_backupStatusDamaged() {
        var page = backupPage({ok: false, error: "damaged"})
        compare(generalPart(page, "backupStatus").text, backupDamagedText)
        generalPart(page, "backupImport").clicked()
        answerBackup(page, JSON.stringify({ok: false, error: "damaged"}))
        compare(generalPart(page, "backupMessage").text, backupDamagedText)
        compare(page.confirmingImport, false)
    }

    // --- Audit fixes: the widget's id on every step -------------------------

    readonly property string noAppletHistory: "This widget couldn't be identified, so its usage history can't be used."
    readonly property string noAppletBackup: "This widget couldn't be identified, so the backup can't be used. Nothing was changed."
    readonly property string emptyRead: JSON.stringify({ok: true, history_version: 1, bucket_seconds: 3600,
                                                        now: nowSeconds(), series: []})

    // The hearthwire-hyprland app's id, 2**31 (core/frontend.py APP_APPLET_ID),
    // reaches the chat storage and vault commands exactly: main.qml's
    // chatAppletId and configGeneral.qml's vaultApplet are doubles, as an int
    // would wrap it to -2147483648. A Plasma id (small) gives the same
    // commands as before.
    function appletIdRows() {
        return [{tag: "app id", id: 2147483648, text: "2147483648"},
                {tag: "plasma id", id: 7, text: "7"}]
    }

    function test_appletIdReachesTheChatCommands_data() {
        return appletIdRows()
    }

    function test_appletIdReachesTheChatCommands(data) {
        Plasmoid.id = data.id
        var main = loadMain({})
        compare(main.chatAppletId, data.id)
        var gen = main.chatGeneration
        verify(gen >= 0, "generation " + gen)
        var prefix = "env HEARTHWIRE_RUN=5 HEARTHWIRE_APPLET=" + data.text + " python3 -P -m hearthwire "
        compare(main.chatCommand("prepare", 5),
                prefix + "--web-data prepare --store encrypted --applet " + data.text + " --generation " + gen)
        compare(main.chatCommand("keep", 5),
                prefix + "--web-data remove --store encrypted --applet " + data.text + " --keep " + gen)
        compare(main.chatCommand("remove", 5), prefix + "--web-data remove --store encrypted --applet " + data.text)
        compare(main.chatCommand("status", 5), prefix + "--vault status")
        compare(main.chatCommand("unlock-wallet", 5), prefix + "--vault unlock --method wallet")
        compare(main.chatProfileName, "applet-" + data.text + "-g" + gen)
    }

    function test_appletIdReachesTheVaultPage_data() {
        return appletIdRows()
    }

    function test_appletIdReachesTheVaultPage(data) {
        Plasmoid.id = data.id
        var page = load(testCase.generalPageFile, {})
        compare(page.vaultApplet, data.id)
        // The page asks the vault's status and the install info on opening.
        tryVerify(function () { return everyCommand(page).length >= 2 }, 2000)
        var vault = new RegExp("^env HEARTHWIRE_RUN=[0-9]+ HEARTHWIRE_APPLET=" + data.text
                               + " python3 -P -m hearthwire --vault status$")
        var info = new RegExp("^env HEARTHWIRE_RUN=[0-9]+ HEARTHWIRE_APPLET=" + data.text
                              + " python3 -P( -s)? -m hearthwire --install-info$")
        var commands = everyCommand(page)
        verify(commands.some(function (c) { return vault.test(c) }), JSON.stringify(commands))
        verify(commands.some(function (c) { return info.test(c) }), JSON.stringify(commands))
    }

    // L1: each history step is this widget's, whatever its id is.
    function test_historyStepsNameTheWidget() {
        Plasmoid.id = 42
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        Plasmoid.configuration.usageHistoryEnabled = false
        answer(main, clearOk)
        var commands = historyCommands(main)
        compare(ops(commands), ["read", "record", "clear"])
        verify(/^env HEARTHWIRE_RUN=[0-9]+ python3 -P -m hearthwire --usage-history read --applet 42$/.test(commands[0]), commands[0])
        verify(/^env HEARTHWIRE_RUN=[0-9]+ python3 -P -m hearthwire --usage-history record --applet 42 --sample [a-z_.=0-9,]+$/.test(commands[1]), commands[1])
        verify(/^env HEARTHWIRE_RUN=[0-9]+ python3 -P -m hearthwire --usage-history clear --applet 42$/.test(commands[2]), commands[2])
    }

    function test_historyWithoutAWidgetIdRunsNothing() {
        Plasmoid.id = 0
        var main = loadMain({usageHistoryEnabled: true})
        goodSnapshot(main, okClaude())
        main.expanded = true
        wait(20)
        compare(historyCommands(main), [])
        compare(main.historyQueue, [], "nothing waits for an id either")
        compare(main.historyNotice, noAppletHistory)
        Plasmoid.configuration.usageHistoryEnabled = false
        wait(20)
        compare(historyCommands(main), [], "not even the clear")
        compare(Plasmoid.configuration.usageHistoryClearOwed, true, "still owed")
        compare(main.historyNotice, noAppletHistory, "and said")
    }

    function test_historyOwedClearWithoutAWidgetIdRunsNothing() {
        Plasmoid.id = -1
        var main = loadMain({usageHistoryClearOwed: true})
        main.expanded = true
        wait(20)
        compare(historyCommands(main), [])
        compare(main.historyNotice, noAppletHistory)
    }

    function test_historyNoNoticeWithoutAWidgetIdWhileOff() {
        Plasmoid.id = 0
        var main = loadMain({})
        compare(main.historyNotice, "", "history isn't used, nothing to say")
    }

    // The popup opens: history is read again, one read at a time.
    function test_historyRereadWhenThePopupOpens() {
        var main = loadMain({usageHistoryEnabled: true})
        answer(main, historyReply([]))
        answer(main, historyReply([]))
        compare(ops(historyCommands(main)), ["read", "record"])
        main.expanded = true
        compare(ops(historyCommands(main)), ["read", "record", "read"])
        main.expanded = false
        main.expanded = true
        compare(ops(historyCommands(main)), ["read", "record", "read"], "one is running")
        compare(main.historyQueue.length, 0, "and none waits behind it")
        answer(main, historyReply([]))
        main.expanded = false
        main.expanded = true
        compare(ops(historyCommands(main)), ["read", "record", "read", "read"])
    }

    function test_historyNoRereadBeforeTheFirstRead() {
        var main = loadMain({usageHistoryEnabled: true})
        compare(ops(historyCommands(main)), ["read"])
        main.expanded = true
        wait(20)
        compare(ops(historyCommands(main)), ["read"])
        compare(main.historyQueue.map(function (job) { return job.op }), ["record"], "no second read waits")
    }

    function test_historyNoRereadWhileOff() {
        var main = loadMain({})
        main.expanded = true
        wait(20)
        compare(historyCommands(main), [])
        var hidden = loadMain({usageHistoryEnabled: true, showUsageTab: false})
        hidden.expanded = true
        wait(20)
        compare(historyCommands(hidden), [], "nor without the Usage tab")
    }

    // Settings → Delete usage history, then the popup opens: the old lines go.
    function test_historyDeleteThenOpenDropsStaleLines() {
        var shown = sparklineMain({})
        var sparks = []
        tryVerify(function () {
            sparks = allNamed(shown.full, "usageSparkline").filter(function (item) { return item.visible })
            return sparks.length === 1
        }, 5000, "a line before the delete")
        var page = generalPage()
        pressDelete(page)
        verify(/ --usage-history clear --applet 7$/.test(historyCommands(page)[0]), "this widget's history")
        answer(page, clearOk)
        shown.main.expanded = true
        answer(shown.main, emptyRead)
        compare(shown.main.historyPoints("claude", "weekly"), [])
        tryCompare(sparks[0], "visible", false)
    }

    function test_settingsWithoutAWidgetIdRunsNothing() {
        Plasmoid.id = 0
        var page = load(testCase.generalPageFile, {})
        wait(0)
        compare(backupCommands(page), [])
        compare(generalPart(page, "backupStatus").text, noAppletBackup)
        generalPart(page, "backupExport").clicked()
        generalPart(page, "backupExportConfirm").actions[0].trigger()
        compare(generalPart(page, "backupMessage").text, noAppletBackup)
        generalPart(page, "backupImport").clicked()
        compare(backupCommands(page), [])
        compare(page.confirmingImport, false)
        var button = generalPart(page, "usageHistoryDelete")
        button.clicked()
        compare(historyCommands(page), [])
        compare(generalPart(page, "usageHistoryStatus").text,
                "This widget couldn't be identified, so its usage history can't be deleted.")
        compare(button.enabled, true, "not left busy")
    }

    // I3: Replace lists each chat address it would change, old → new.
    function test_backupImportListsAddressChanges() {
        var page = backupPage()
        page.cfg_chatCustomUrls = JSON.stringify({claude: "https://old.example.org/"})
        page.cfg_chatOllamaUrl = "http://127.0.0.1:11434"
        importing(page, {chatCustomUrls: JSON.stringify({chatgpt: "https://new.example.org/"}),
                         chatOllamaUrl: "http://[::1]:11434", popupSize: "large"})
        var label = generalPart(page, "backupAddressChanges")
        compare(label.visible, true)
        compare(label.textFormat, Text.PlainText)
        compare(label.text, ["This changes 3 chat sites or addresses:",
                             "Claude: old.example.org → claude.ai",
                             "ChatGPT: chatgpt.com → new.example.org",
                             "Ollama: http://127.0.0.1:11434 → http://[::1]:11434"].join("\n"))
        generalPart(page, "backupImportConfirm").actions[1].trigger()
        compare(label.visible, false, "Cancel")
        compare(page.backupAddressChanges, [])
        compare(page.cfg_chatCustomUrls, JSON.stringify({claude: "https://old.example.org/"}), "nothing applied")
    }

    function test_backupImportWithoutAddressChangesListsNone() {
        var page = backupPage()
        importing(page, {popupSize: "large", chatOllamaUrl: page.cfg_chatOllamaUrl})
        compare(page.confirmingImport, true)
        compare(generalPart(page, "backupAddressChanges").visible, false)
    }

    function test_backupAddressChangesGoAfterReplace() {
        var page = backupPage()
        importing(page, {chatOllamaUrl: "http://[::1]:11434"})
        compare(generalPart(page, "backupAddressChanges").text,
                "This changes 1 chat site or address:\nOllama: " + page.cfg_chatOllamaUrl + " → http://[::1]:11434")
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        compare(page.cfg_chatOllamaUrl, "http://[::1]:11434")
        compare(generalPart(page, "backupAddressChanges").visible, false)
    }

    // Each value capped; past the first eight a count. The text never links.
    function test_backupAddressChangesCappedAndCounted() {
        var page = backupPage()
        var long = "https://" + new Array(1500).join("a") + ".example.org/"
        page.cfg_chatCustomUrls = JSON.stringify({claude: long})
        importing(page, {chatCustomUrls: "{}"})
        var line = generalPart(page, "backupAddressChanges").text.split("\n")[1]
        verify(line.length < 500, "capped: " + line.length)
        verify(/^Claude: \u2026a+\.example\.org \u2192 claude\.ai$/.test(line), line)
        var many = []
        for (var index = 0; index < 11; index++)
            many.push({id: "claude", from: "https://a.example.org/", to: "https://b.example.org/<a href=x>"})
        var lines = page.addressChangeText(many).split("\n")
        compare(lines.length, 10)
        compare(lines[0], "This changes 11 chat sites or addresses:")
        compare(lines[9], "…and 3 more.")
    }

    // L2: Plasma's Apply and OK call the page's saveConfig() first; then
    // "press Apply" is no longer true.
    function test_settingsApplyClearsTheLoadedBackupNote() {
        var page = backupPage()
        importing(page, {popupSize: "large"})
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        var label = generalPart(page, "backupMessage")
        compare(label.text, "Backup loaded. Press Apply to save it.")
        verify(page.saveConfig, "the hook Plasma looks for")
        page.saveConfig()
        compare(label.text, "")
        compare(label.visible, false)
        compare(page.cfg_popupSize, "large", "the loaded value is what Apply saves")
    }

    function test_settingsApplyKeepsOtherBackupResults() {
        var page = backupPage()
        pressExport(page)
        answerBackup(page, JSON.stringify({ok: true, saved: 27, dropped: 1}))
        answerBackup(page, JSON.stringify({ok: true, exists: true, exported_at: backupStamp}))
        page.saveConfig()
        compare(generalPart(page, "backupMessage").text, "Backup saved.")
        compare(generalPart(page, "backupDroppedCount").text, "Settings left out: 1")
        generalPart(page, "backupImport").clicked()
        answerBackup(page, JSON.stringify({ok: false, error: "invalid"}))
        page.saveConfig()
        compare(generalPart(page, "backupMessage").text, "The backup file is damaged and can't be read.")
    }

    // Every visible text and control under the page's flickable.
    function shownParts(item, found) {
        found = found || []
        if (!item || !item.visible)
            return found
        if (item instanceof Text || item instanceof QQC2.Control)
            found.push(item)
        var kids = item.children || []
        for (var index = 0; index < kids.length; index++)
            shownParts(kids[index], found)
        return found
    }

    // The parts that reach past the scrollable content width (the
    // flickable, which the org.kde.desktop style keeps clear of the
    // scrollbar, less the page's own padding).
    function partsPastTheEdge(page) {
        var flickable = page.flickable
        var right = flickable.width - page.rightPadding
        return shownParts(flickable.contentItem).filter(function (part) {
            var at = part.mapToItem(flickable, 0, 0)
            return at.x < page.leftPadding - 0.5 || at.x + part.width > right + 0.5
        }).map(function (part) {
            var at = part.mapToItem(flickable, 0, 0)
            return (part.objectName || String(part).split("(")[0]) + " " + String(part.text).slice(0, 24)
                + ": " + Math.round(at.x) + " + " + Math.round(part.width) + " > " + right
        })
    }

    // L1: the long help texts and the inline messages wrap inside the page,
    // at about the settings dialog's default page width (45 grid units less
    // the 7 of its sidebar), a little narrower, and at its smallest (30 less 7).
    function test_settingsGeneralTextFitsThePage_data() {
        return [{tag: "default", units: 38}, {tag: "narrower", units: 35}, {tag: "smallest", units: 23}]
    }

    function test_settingsGeneralTextFitsThePage(data) {
        var page = backupPage({ok: true, exists: true, exported_at: backupStamp})
        page.width = Kirigami.Units.gridUnit * data.units - 1
        page.height = Kirigami.Units.gridUnit * 30
        // Every confirmation and long message at once.
        page.cfg_usageHistoryClearOwed = true
        page.historyClearState = "no-applet"
        page.confirmingWalletOff = true
        page.confirmingOff = true
        page.showFolderActions = true
        page.confirmingDelete = true
        page.vaultMessage = "wallet-off"
        page.confirmingExport = true
        importing(page, {chatOllamaUrl: "http://[::1]:11434", popupSize: "large"}, 2)
        page.backupMessage = "settings-unreadable"
        answerInstall(page, installReply({user_helper: true}))
        wait(100)
        var named = ["installShadowedNotice", "installShadowedCommand", "usageHistoryHelp", "usageHistoryExplanation",
                     "usageHistoryStatus", "usageHistoryOwedNotice", "walletOffConfirm", "backupStatus", "backupHelp",
                     "backupExplanation", "backupExportConfirm", "backupImportConfirm", "backupAddressChanges",
                     "backupMessage"]
        named.forEach(function (name) { verify(generalPart(page, name).visible, name + " is shown") })
        compare(generalPart(page, "usageHistoryExplanation").text,
                "Only on this computer. Turning it off and applying deletes this widget's history.")
        compare(generalPart(page, "backupExplanation").text, "Export saves the applied settings: press Apply first.")
        verify(generalPart(page, "usageHistoryHelp").toolTipText.indexOf("usage-history") >= 0, "the moved text")
        verify(generalPart(page, "backupHelp").toolTipText.indexOf("~/.config") >= 0, "the moved text")
        verify(shownParts(page.flickable.contentItem).length > 40, "the walk sees the page")
        compare(partsPastTheEdge(page), [])
    }

    // --- Install info: a script install shadowing the package ---------------

    readonly property string installPattern:
        "^env HEARTHWIRE_RUN=[0-9]+ HEARTHWIRE_APPLET=7 python3 -P -s -m hearthwire --install-info$"
    // The one retry after a failed -s run (a script install alone).
    readonly property string installRetryPattern:
        "^env HEARTHWIRE_RUN=[0-9]+ HEARTHWIRE_APPLET=7 python3 -P -m hearthwire --install-info$"
    readonly property string popupInstallNotice: "A script install of Hearthwire is running instead of the installed package. To fix it, run ./scripts/install.sh --remove-script-install from the Hearthwire source folder, then restart Plasma. Your settings and data are kept."
    readonly property string settingsInstallNotice: "A script install of Hearthwire is running instead of the installed package. To use the package, run ./scripts/install.sh --remove-script-install from the Hearthwire source folder, then restart Plasma. Your settings, usage history and saved sign-ins are kept."

    function installCommands(owner) {
        wait(0)
        return everyCommand(owner).filter(function (command) { return command.indexOf("--install-info") >= 0 })
    }

    function answerInstall(owner, reply, exitCode) {
        var running = runningOn(owner, "--install-info")
        verify(running, "the install info check is running")
        running.source.newData(running.command, {"exit code": exitCode === undefined ? 0 : exitCode, "stdout": reply})
        wait(0)
    }

    // The contract's reply: a system package alone, on Arch, unless changed.
    function installReply(changes) {
        var value = {ok: true, install_info_version: 1, helper: "system", system_helper: true,
                     user_helper: false, user_plasmoid: false, system_plasmoid: true, distro: "arch"}
        for (var key in changes)
            value[key] = changes[key]
        return JSON.stringify(value)
    }

    // Each combination of the four flags, and replies that mean unknown.
    function installRows() {
        var rows = []
        for (var bits = 0; bits < 16; bits++) {
            var flags = {user_helper: !!(bits & 1), system_helper: !!(bits & 2),
                         user_plasmoid: !!(bits & 4), system_plasmoid: !!(bits & 8)}
            rows.push({tag: "flags " + bits, reply: installReply(flags), exitCode: 0,
                       shown: (flags.user_helper && flags.system_helper)
                              || (flags.user_plasmoid && flags.system_plasmoid)})
        }
        var shadowed = {user_helper: true, user_plasmoid: true}
        rows.push({tag: "exit code 1", reply: installReply(shadowed), exitCode: 1, shown: false})
        rows.push({tag: "old helper", reply: "", exitCode: 2, shown: false})
        rows.push({tag: "os-error", reply: JSON.stringify({ok: false, error: "os-error"}), exitCode: 0, shown: false})
        rows.push({tag: "extra key", reply: installReply({user_helper: true, path: "/home/x"}), exitCode: 0, shown: false})
        rows.push({tag: "later version", reply: installReply({user_helper: true, install_info_version: 2}), exitCode: 0,
                   shown: false})
        rows.push({tag: "text flag", reply: installReply({user_helper: "true"}), exitCode: 0, shown: false})
        rows.push({tag: "not json", reply: "usage: hearthwire [-h] <b>boom</b>", exitCode: 0, shown: false})
        rows.push({tag: "no reply", reply: null, exitCode: 0, shown: false})
        return rows
    }

    function installPopup(main) {
        var full = createTemporaryObject(main.fullRepresentation, main, {width: 600, height: 800})
        verify(full, "the real popup")
        return full
    }

    // Once at start, the fixed command; nothing later runs it again.
    function test_installInfoRunsOnceAtStart() {
        var main = loadMain({})
        var commands = installCommands(main)
        compare(commands.length, 1, "once")
        verify(new RegExp(testCase.installPattern).test(commands[0]), commands[0])
        main.expanded = true
        main.refresh()
        main.expanded = false
        main.expanded = true
        answerInstall(main, installReply({}))
        main.checkInstall()
        main.expanded = false
        main.expanded = true
        compare(installCommands(main).length, 1, "still once")
        compare(runningOn(main, "--install-info"), null, "and done")
    }

    // Also with the Usage tab hidden: the install hints need the distro.
    function test_installInfoRunsWithoutTheUsageTab() {
        var main = loadMain({showUsageTab: false})
        compare(installCommands(main).length, 1)
    }

    function test_installNoticeInThePopup_data() {
        return installRows()
    }

    function test_installNoticeInThePopup(data) {
        var main = loadMain({showChatTab: false})
        var full = installPopup(main)
        var notice = null
        tryVerify(function () {
            notice = allNamed(full, "usageInstallNotice")[0] || null
            return notice !== null
        }, 5000, "the Usage tab is built")
        compare(notice.visible, false, "not before the reply")
        if (data.reply !== null)
            answerInstall(main, data.reply, data.exitCode)
        compare(main.installShadowed, data.shown)
        compare(notice.visible, data.shown)
        compare(notice.text, testCase.popupInstallNotice)
        compare(notice.textFormat, Text.PlainText)
    }

    function test_installNoticeInSettings_data() {
        return installRows()
    }

    function test_installNoticeInSettings(data) {
        var page = generalPage()
        var commands = installCommands(page)
        compare(commands.length, 1, "once per page open")
        verify(new RegExp(testCase.installPattern).test(commands[0]), commands[0])
        var notice = generalPart(page, "installShadowedNotice")
        var command = generalPart(page, "installShadowedCommand")
        compare(notice.visible, false, "not before the reply")
        if (data.reply !== null)
            answerInstall(page, data.reply, data.exitCode)
        tryCompare(notice, "visible", data.shown)
        compare(command.visible, data.shown)
        compare(notice.text, testCase.settingsInstallNotice)
        compare(notice.type, Kirigami.MessageType.Warning)
        compare(notice.actions.length, 0, "nothing to click")
        compare(command.text, "./scripts/install.sh --remove-script-install")
        compare(command.readOnly, true)
        page.checkInstall()
        // A failed first run is asked once more without -s.
        compare(installCommands(page).length, data.exitCode !== 0 ? 2 : 1, "no more runs")
    }

    function test_installNoticeIsTheFirstSettingsPart() {
        var page = generalPage()
        page.width = Kirigami.Units.gridUnit * 38
        page.height = Kirigami.Units.gridUnit * 30
        answerInstall(page, installReply({user_plasmoid: true}))
        var notice = generalPart(page, "installShadowedNotice")
        tryCompare(notice, "visible", true)
        wait(100)
        var content = page.flickable.contentItem
        var top = notice.mapToItem(content, 0, 0).y
        var above = shownParts(content).filter(function (part) {
            return part.mapToItem(content, 0, 0).y < top - 0.5
        }).map(function (part) { return part.objectName || String(part).split("(")[0] })
        verify(shownParts(content).length > 40, "the walk sees the page")
        compare(above, [], "at the top of Settings → General")
    }

    readonly property var everyTool: ["gocryptfs", "gocryptfs-v2", "kdialog", "fusermount3", "kwallet-query", "qdbus6", "openssl"]

    function test_installHintsPerDistroInSettings_data() {
        return [
            {tag: "unknown", reply: null, vault: "gocryptfs kdialog fusermount3 kwallet-query qdbus6 openssl",
             wallet: "kwallet-query qdbus6 openssl"},
            {tag: "arch", reply: installReply({distro: "arch"}),
             vault: "sudo pacman -S --needed gocryptfs kdialog fuse3 kwallet qt6-tools openssl",
             wallet: "sudo pacman -S --needed kwallet qt6-tools openssl"},
            {tag: "fedora", reply: installReply({distro: "fedora"}),
             vault: "sudo dnf install gocryptfs kdialog fuse3 kf6-kwallet qt6-qttools openssl",
             wallet: "sudo dnf install kf6-kwallet qt6-qttools openssl"},
            {tag: "debian", reply: installReply({distro: "debian"}),
             vault: "sudo apt install gocryptfs kdialog fuse3 kwallet6 qdbus-qt6 openssl",
             wallet: "sudo apt install kwallet6 qdbus-qt6 openssl"},
            {tag: "other", reply: installReply({distro: "other"}),
             vault: "gocryptfs kdialog fusermount3 kwallet-query qdbus6 openssl",
             wallet: "kwallet-query qdbus6 openssl"},
            {tag: "odd reply", reply: installReply({distro: "ubuntu"}),
             vault: "gocryptfs kdialog fusermount3 kwallet-query qdbus6 openssl",
             wallet: "kwallet-query qdbus6 openssl"}
        ]
    }

    function test_installHintsPerDistroInSettings(data) {
        var page = generalPage()
        page.vaultMissing = testCase.everyTool
        if (data.reply !== null)
            answerInstall(page, data.reply)
        compare(generalPart(page, "vaultInstallCommand").text, data.vault)
        compare(generalPart(page, "walletInstallCommand").text, data.wallet)
    }

    function test_installHintsPerDistroInThePopup_data() {
        return [
            {tag: "unknown", reply: null, command: "fusermount3 qdbus6"},
            {tag: "arch", reply: installReply({distro: "arch"}), command: "sudo pacman -S --needed fuse3 qt6-tools"},
            {tag: "fedora", reply: installReply({distro: "fedora"}), command: "sudo dnf install fuse3 qt6-qttools"},
            {tag: "debian", reply: installReply({distro: "debian"}), command: "sudo apt install fuse3 qdbus-qt6"},
            {tag: "other", reply: installReply({distro: "other"}), command: "fusermount3 qdbus6"},
            {tag: "odd reply", reply: installReply({distro: "arch", extra: 1}), command: "fusermount3 qdbus6"}
        ]
    }

    function test_installHintsPerDistroInThePopup(data) {
        var main = loadMain({})
        if (data.reply !== null)
            answerInstall(main, data.reply)
        main.chatVaultMissing = ["qdbus6", "fusermount3"]
        var full = installPopup(main)
        var field = null
        tryVerify(function () {
            field = allNamed(full, "chatInstallCommand")[0] || null
            return field !== null
        }, 5000, "the Chat tab is built")
        compare(field.text, data.command)
    }

    // A late or foreign reply on the source changes nothing.
    function test_installInfoForeignReplyIsIgnored() {
        var main = loadMain({})
        var running = runningOn(main, "--install-info")
        verify(running)
        running.source.newData(running.command + " x", {"exit code": 0, "stdout": installReply({user_helper: true})})
        wait(0)
        compare(main.installShadowed, false)
        answerInstall(main, installReply({}))
        running.source.newData(running.command, {"exit code": 0, "stdout": installReply({user_helper: true})})
        wait(0)
        compare(main.installShadowed, false, "only the first reply counts")
    }

    // --- Install info retry without -s (lab M1) ------------------------------

    // The widget or the settings page, with its Arch hint field.
    function installOwner(kind) {
        if (kind === "main") {
            var main = loadMain({})
            main.chatVaultMissing = ["fusermount3"]
            var full = installPopup(main)
            var field = null
            tryVerify(function () {
                field = allNamed(full, "chatInstallCommand")[0] || null
                return field !== null
            }, 5000, "the Chat tab is built")
            return {owner: main, hint: field, shadowed: function () { return main.installShadowed }}
        }
        var page = generalPage()
        page.vaultMissing = ["fusermount3"]
        var notice = generalPart(page, "installShadowedNotice")
        return {owner: page, hint: generalPart(page, "vaultInstallCommand"),
                shadowed: function () { return notice.visible }}
    }

    function test_installRetryWithoutS_data() {
        return [
            {tag: "widget", kind: "main", reply: installReply({helper: "user", system_helper: false, user_helper: true,
                                                               system_plasmoid: false, user_plasmoid: true}),
             shown: false},
            {tag: "settings", kind: "settings", reply: installReply({helper: "user", system_helper: false,
                                                                     user_helper: true, system_plasmoid: false,
                                                                     user_plasmoid: true}),
             shown: false},
            // The notice comes from the reply that parsed, the retry's.
            {tag: "widget shadowed", kind: "main", reply: installReply({user_plasmoid: true}), shown: true},
            {tag: "settings shadowed", kind: "settings", reply: installReply({user_plasmoid: true}), shown: true}
        ]
    }

    // No system package: the -s run exits 1, the retry without -s answers.
    function test_installRetryWithoutS(data) {
        var shown = installOwner(data.kind)
        compare(shown.hint.text, "fusermount3", "generic before any reply")
        answerInstall(shown.owner, "", 1)
        var commands = installCommands(shown.owner)
        compare(commands.length, 2, "one retry")
        verify(new RegExp(testCase.installPattern).test(commands[0]), commands[0])
        verify(new RegExp(testCase.installRetryPattern).test(commands[1]), commands[1])
        compare(shown.hint.text, "fusermount3", "still generic while the retry runs")
        answerInstall(shown.owner, data.reply)
        compare(shown.owner.installDistro, "arch")
        compare(shown.hint.text, "sudo pacman -S --needed fuse3")
        tryVerify(function () { return shown.shadowed() === data.shown }, 5000, "the notice follows the retry")
        compare(shown.owner.installInfo.known, true)
        shown.owner.checkInstall()
        compare(installCommands(shown.owner).length, 2, "never a third run")
        compare(runningOn(shown.owner, "--install-info"), null, "and done")
    }

    function test_installRetryFailsToo_data() {
        return [{tag: "widget", kind: "main", exitCode: 2}, {tag: "settings", kind: "settings", exitCode: 2},
                {tag: "widget exit 1", kind: "main", exitCode: 1},
                {tag: "settings exit 1", kind: "settings", exitCode: 1}]
    }

    // An old home-folder copy without --install-info: exit 2 again is unknown.
    function test_installRetryFailsToo(data) {
        var shown = installOwner(data.kind)
        answerInstall(shown.owner, "", 1)
        compare(installCommands(shown.owner).length, 2)
        // Even a reply that would say shadowed doesn't count with a failed exit.
        answerInstall(shown.owner, installReply({user_helper: true}), data.exitCode)
        compare(shown.owner.installInfo.known, false)
        compare(shown.owner.installDistro, "other")
        compare(shown.hint.text, "fusermount3")
        wait(50)
        compare(shown.shadowed(), false, "no notice")
        shown.owner.checkInstall()
        compare(installCommands(shown.owner).length, 2, "no third run")
        compare(runningOn(shown.owner, "--install-info"), null, "nothing running")
    }

    function test_installFirstReplyOkNoRetry_data() {
        return [{tag: "widget", kind: "main"}, {tag: "settings", kind: "settings"}]
    }

    function test_installFirstReplyOkNoRetry(data) {
        var shown = installOwner(data.kind)
        answerInstall(shown.owner, installReply({distro: "fedora"}))
        compare(installCommands(shown.owner).length, 1, "no second run")
        compare(runningOn(shown.owner, "--install-info"), null, "nothing running")
        compare(shown.hint.text, "sudo dnf install fuse3")
        // A first reply that parses as unknown (exit 0) is not retried either.
        var other = installOwner(data.kind)
        answerInstall(other.owner, "{\"ok\":false,\"error\":\"os-error\"}")
        compare(installCommands(other.owner).length, 1, "exit 0 is never retried")
        compare(other.owner.installInfo.known, false)
    }

    // --- one profile per site: migration, prepare/prune/keep, per-site clear --

    readonly property var builtIns: ["claude", "chatgpt", "grok", "gemini", "copilot", "mscopilot", "local"]
    readonly property string unlockedReply: JSON.stringify({ok: true, state: "unlocked", wallet: "off"})
    readonly property string okReply: JSON.stringify({ok: true})

    // The Stay signed in helper commands, without the run prefix (checked
    // here: this widget, nothing else in front).
    // main.qml's own sources sit at its top level (see checkStubs); a full
    // walk of a popup's tree on every poll is slow.
    function topSources(owner) {
        var found = []
        for (var index = 0; index < owner.data.length; index++) {
            if (typeof owner.data[index].connectSource === "function")
                found.push(owner.data[index])
        }
        return found
    }

    function storageCommands(owner) {
        wait(0)
        var prefix = new RegExp("^env HEARTHWIRE_RUN=[0-9]+ HEARTHWIRE_APPLET=" + Plasmoid.id
                                + " python3 -P -m hearthwire ")
        var all = []
        topSources(owner).forEach(function (source) { all = all.concat(source.commands) })
        return all.filter(function (command) {
            return / --(web-data|vault) /.test(command)
        }).map(function (command) {
            verify(prefix.test(command), command)
            return command.replace(prefix, "")
        })
    }

    // The same without status checks (main.qml's recheck may come at any
    // time in a longer test).
    function webDataCommands(owner) {
        return storageCommands(owner).filter(function (command) { return command !== "--vault status" })
    }

    function lastStorageCommand(owner) {
        var commands = storageCommands(owner)
        return commands.length > 0 ? commands[commands.length - 1] : ""
    }

    function answerStorage(owner, reply) {
        wait(0)
        var running = null
        topSources(owner).forEach(function (source) {
            source.connectedSources.forEach(function (command) {
                if (/ --(web-data|vault) /.test(command))
                    running = {source: source, command: command}
            })
        })
        verify(running, "a storage step is running")
        running.source.newData(running.command, {"exit code": 0, "stdout": reply})
        wait(0)
    }

    // Answers the running step after checking it is `expected`.
    // main.qml's recheck 2 s after the first prepare may come in between:
    // it is answered (still unlocked) when another step is expected.
    function expectStorage(owner, expected, reply) {
        tryVerify(function () {
            var last = lastStorageCommand(owner)
            if (last === "--vault status" && expected !== last && owner.chatOp === "status"
                    && owner.chatStorageReady)
                answerStorage(owner, testCase.unlockedReply)
            return lastStorageCommand(owner) === expected
        }, 3000, "expected `" + expected + "`, last was `" + lastStorageCommand(owner) + "`")
        answerStorage(owner, reply === undefined ? testCase.okReply : reply)
    }

    function webData(op, rest) {
        return "--web-data " + op + " --store encrypted --applet " + Plasmoid.id + rest
    }

    // Unlocked and prepared for the shown site (claude), keep and prune
    // done; with popup, through the real Chat tab's start. known: the ids
    // prune keeps (the built-ins when left out).
    function unlockedMain(settings, popup, known) {
        var main = loadMain(Object.assign({chatSignInStorage: "encrypted"}, settings || {}))
        compare(main.chatWebSiteId, "claude")
        var generation = main.chatGeneration
        if (popup)
            testCase.chatOpened = chatPopup(main)
        else
            main.chatStorageRequest("open")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        expectStorage(main, webData("remove", " --keep " + generation))
        expectStorage(main, webData("prune", " --generation " + generation + " --known "
                                    + (known || builtIns).join(",")))
        verify(main.chatStorageReady)
        compare(main.chatReadySites, ["claude"])
        return main
    }

    function test_profileLayoutMigration_data() {
        return [
            {tag: "old shared, encrypted", layout: 0, setup: true, mode: "encrypted", generation: 5, next: 1},
            {tag: "old shared, memory", layout: 0, setup: true, mode: "memory", generation: 5, next: 2},
            {tag: "new install, encrypted", layout: 0, setup: false, mode: "encrypted", generation: 5, next: 2},
            {tag: "odd value", layout: 7, setup: true, mode: "encrypted", generation: 5, next: 1},
            {tag: "negative value", layout: -1, setup: true, mode: "memory", generation: 5, next: 2},
            {tag: "notice pending", layout: 1, setup: true, mode: "encrypted", generation: 4, next: 1},
            {tag: "done", layout: 2, setup: true, mode: "encrypted", generation: 4, next: 2},
            {tag: "done, memory", layout: 2, setup: true, mode: "memory", generation: 4, next: 2}
        ]
    }

    // Layout 0 (or anything odd) moves to a new generation once; the
    // notice is owed only for saved sign-ins of a widget set up before.
    function test_profileLayoutMigration(data) {
        var main = loadMain({chatProfileLayout: data.layout, initialSetupComplete: data.setup,
                             chatSignInStorage: data.mode, chatProfileGeneration: 4})
        compare(Plasmoid.configuration.chatProfileLayout, data.next)
        compare(main.chatProfileLayout, data.next)
        compare(main.chatGeneration, data.generation)
        compare(Plasmoid.configuration.chatProfileGeneration, data.generation)
        // Nothing runs the helper for it.
        compare(storageCommands(main), [])
    }

    // A second start (Plasma restart) never moves again.
    function test_profileLayoutMigratesOnce() {
        var first = loadMain({chatSignInStorage: "encrypted", chatProfileGeneration: 4})
        compare(first.chatGeneration, 5)
        compare(Plasmoid.configuration.chatProfileLayout, 1)
        var component = Qt.createComponent(testCase.mainFile)
        var second = createTemporaryObject(component, testCase)
        verify(second)
        compare(second.chatGeneration, 5)
        compare(Plasmoid.configuration.chatProfileGeneration, 5)
        compare(Plasmoid.configuration.chatProfileLayout, 1)
    }

    // After an update, the first unlock's prepare is followed by keep (it
    // deletes the old shared generation folder) and prune.
    function test_unlockPreparesThenKeepsThenPrunes() {
        var main = unlockedMain({chatProfileGeneration: 4})
        compare(main.chatGeneration, 5)
        var commands = storageCommands(main)
        compare(commands, [
            "--vault status",
            webData("prepare", " --generation 5 --sites claude"),
            webData("remove", " --keep 5"),
            webData("prune", " --generation 5 --known claude,chatgpt,grok,gemini,copilot,mscopilot,local")
        ])
        // The prepared generation is never 4 (the old shared folder).
        verify(commands.every(function (command) { return command.indexOf("--generation 4") < 0 }))
        // Lock and unlock again: the same sequence once more.
        main.chatStorageRequest("lock")
        tryVerify(function () { return lastStorageCommand(main) === "--vault lock" }, 3000)
        answerStorage(main, testCase.okReply)
        expectStorage(main, "--vault status", JSON.stringify({ok: true, state: "locked", wallet: "off"}))
        verify(!main.chatStorageReady)
        compare(main.chatReadySites, [])
        main.chatStorageRequest("unlock")
        expectStorage(main, "--vault unlock")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("prepare", " --generation 5 --sites claude"))
        expectStorage(main, webData("remove", " --keep 5"))
        expectStorage(main, webData("prune", " --generation 5 --known " + builtIns.join(",")))
        compare(main.chatReadySites, ["claude"])
    }

    // A site shown later gets its folder then; split view needs both.
    function test_prepareFollowsTheShownSites() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        main.chatSiteId = "gemini"
        // As the web view does for a shown site without a profile.
        main.chatSiteWanted("gemini")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites gemini"))
        compare(main.chatReadySites, ["claude", "gemini"])
        // Back to a prepared site: nothing runs.
        var count = storageCommands(main).length
        main.chatSiteId = "claude"
        wait(20)
        compare(storageCommands(main).length, count)
        // Split view on chatgpt next to claude: only chatgpt is new.
        main.chatSiteIdB = "chatgpt"
        main.setChatSplit(true)
        main.chatSiteWanted("chatgpt")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude,chatgpt"))
        compare(main.chatReadySites, ["claude", "gemini", "chatgpt"])
        // No more keep or prune after these.
        compare(storageCommands(main).filter(function (command) {
            return command.indexOf("--web-data prune") >= 0 || command.indexOf("--web-data remove ") >= 0
        }).length, 2)
        // Ollama never gets a folder.
        main.chatSiteId = "ollama"
        wait(20)
        verify(storageCommands(main).every(function (command) { return command.indexOf("ollama") < 0 }))
    }

    // Memory mode never prepares, keeps or prunes.
    function test_memoryModeRunsNoWebData() {
        var main = loadMain({})
        main.chatStorageRequest("open")
        main.chatSiteId = "gemini"
        main.chatClearSite("gemini")
        wait(50)
        compare(storageCommands(main), ["--vault status"])
        compare(main.chatReadySites, [])
    }

    property var chatFull: null
    property var chatOpened: null

    function chatPopup(main) {
        var full = createTemporaryObject(main.fullRepresentation, main, {width: 900, height: 800})
        verify(full, "the real popup")
        testCase.chatFull = full
        var views = allNamed(full, "chatView")
        compare(views.length, 1, "the real ChatView")
        var chat = views[0]
        chat.webSource = testCase.chatWebStub
        main.popupTab = "chat"
        main.expanded = true
        tryVerify(function () { return chat.started }, 3000)
        return chat
    }

    // Encrypted: the site's views and profile go, then the wait, then only
    // its folder is deleted, and made again for the site still shown.
    function test_clearSiteWithSavedSignIns() {
        var main = unlockedMain({}, true)
        var generation = main.chatGeneration
        var chat = testCase.chatOpened
        tryVerify(function () { return chat.persistentActive }, 3000)
        compare(chat.web.preparedSites, ["claude"])
        compare(chat.web.runtimeDir !== "", true)
        compare(chat.web.storageApplet, Plasmoid.id)
        compare(chat.web.storageGeneration, generation)
        // The toolbar names the site of the pane in use.
        var button = allNamed(testCase.chatFull, "clearSiteButton")
        compare(button.length, 1)
        verify(chat.canClearSite)
        verify(button[0].visible)
        compare(button[0].text, "Clear Claude data…")
        button[0].clicked()
        compare(chat.confirmingClearSite, "claude")
        var text = allNamed(chat, "clearSiteText")[0]
        compare(text.textFormat, Text.PlainText)
        compare(text.text, "Clear Claude data? This signs you out of this site and deletes its saved sign-in. Other sites stay signed in.")
        var count = webDataCommands(main).length
        // The delete it owes is stored before anything is torn down.
        var storedAtTeardown = []
        chat.web.holdRelease = true
        chat.web.clearHook = function (siteId) {
            storedAtTeardown.push(Plasmoid.configuration.chatPendingSiteClears)
        }
        allNamed(chat, "clearSiteConfirm")[0].clicked()
        compare(storedAtTeardown, ["claude"])
        compare(chat.web.clearedSites, ["claude"])
        compare(chat.pendingSiteClears, ["claude"])
        compare(chat.confirmingClearSite, "")
        compare(main.chatReadySites, [], "claude's folder no longer counts")
        compare(chat.web.preparedSites, [])
        // Nothing is deleted, nor waited for, before the profile is gone.
        wait(50)
        compare(webDataCommands(main).length, count)
        verify(main.chatOp !== "wait" && main.chatOp !== "remove-site", main.chatOp)
        compare(main.chatQueue.filter(function (step) { return step !== "status" }), [])
        // The web view destroyed the profile; the shown site then waits.
        chat.web.siteReleased("claude")
        chat.web.siteWanted("claude")
        // Then the wait (the profile closes its files), then the delete.
        tryVerify(function () {
            if (main.chatOp === "status" && main.chatStorageReady)
                answerStorage(main, testCase.unlockedReply)
            return main.chatOp === "wait"
        }, 3000)
        compare(main.chatProfileCloseWait, 1000)
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude")
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"))
        // Only the ok reply ends the debt.
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        compare(main.chatReadySites, ["claude"])
        compare(chat.web.preparedSites, ["claude"])
        // Only that one folder: no remove of the generation, no prune
        // (the recheck's status may come in between).
        var after = webDataCommands(main).slice(count)
        compare(after, [webData("remove-site", " --generation " + generation + " --site claude"),
                        webData("prepare", " --generation " + generation + " --sites claude")])
    }

    // A failed delete keeps the site closed (never re-prepared with its old
    // sign-in) and says so; the next unlock tries again.
    // 028 round 3 (audit M-1): while the app's store refuses saves the owed
    // delete is only in memory, but Clear <site> data goes on exactly as when
    // saving works: the clean-ups run and the delete is queued; the writer
    // only reports "not stored".
    function test_clearSiteWithRefusedSavesStillCleansUpAndQueuesTheDelete() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        verify(main.chatFreshSites.indexOf("claude") >= 0, "claude is prepared")
        main.chatRemoveTried = ["claude"]
        main.chatRemoveRewanted = ["claude"]
        Plasmoid.setSettingsProblem("Settings can't be saved: the folder is open to other users.")
        main.chatClearSite("claude")
        Plasmoid.setSettingsProblem("")
        compare(main.chatPendingClears, ["claude"], "owed in memory")
        compare(main.chatFreshSites.indexOf("claude"), -1)
        compare(main.chatRemoveTried.indexOf("claude"), -1)
        compare(main.chatRemoveRewanted.indexOf("claude"), -1)
        compare(main.chatPendingNotStored, true, "reported, not acted on")
        main.chatSiteReleased("claude")
        main.chatSiteWanted("claude")
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"),
                      testCase.okReply)
    }

    function test_clearSiteFailureKeepsTheSiteClosed() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        main.chatClearSite("claude")
        // As the web view does: profile gone, then the shown site waits.
        main.chatSiteReleased("claude")
        main.chatSiteWanted("claude")
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"),
                      JSON.stringify({ok: false, error: "os-error"}))
        wait(50)
        compare(main.chatStorageNotice, "site-remove-failed")
        compare(main.chatReadySites, [])
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude", "a failed delete stays owed")
        verify(storageCommands(main).every(function (command, index, all) {
            return index < all.length - 1 || command.indexOf("--sites claude") < 0
        }))
        compare(main.chatOp, "")
        // Lock and unlock: prepare leaves claude out, then the delete again.
        main.chatStorageRequest("lock")
        tryVerify(function () { return lastStorageCommand(main) === "--vault lock" }, 3000)
        answerStorage(main, testCase.okReply)
        expectStorage(main, "--vault status", JSON.stringify({ok: true, state: "locked", wallet: "off"}))
        main.chatStorageRequest("unlock")
        expectStorage(main, "--vault unlock")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        // The owed delete comes first; only then is claude prepared.
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"))
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        expectStorage(main, webData("remove", " --keep " + generation))
        expectStorage(main, webData("prune", " --generation " + generation + " --known " + builtIns.join(",")))
        compare(main.chatReadySites, ["claude"])
    }

    // --- L2-r: remove-site busy (Chromium still has files open) ----------

    readonly property string removeBusy: JSON.stringify({ok: false, error: "busy"})

    function countOf(owner, command) {
        return storageCommands(owner).filter(function (each) { return each === command }).length
    }

    // Answers the count-th run of `command` once it runs (the recheck's
    // status may come in between and is answered as still unlocked).
    function expectRun(owner, command, count, reply) {
        tryVerify(function () {
            if (owner.chatOp === "status" && owner.chatStorageReady)
                answerStorage(owner, testCase.unlockedReply)
            return countOf(owner, command) === count && lastStorageCommand(owner) === command
                && owner.chatOp !== "" && owner.chatOp !== "wait"
        }, 3000, "run " + count + " of `" + command + "`")
        answerStorage(owner, reply === undefined ? testCase.okReply : reply)
    }

    // Cleared, profile gone, the shown site waits; the delete runs once.
    function clearedClaude(main, firstReply) {
        main.chatClearSite("claude")
        main.chatSiteReleased("claude")
        main.chatSiteWanted("claude")
        expectRun(main, webData("remove-site", " --generation " + main.chatGeneration + " --site claude"), 1, firstReply)
    }

    function test_removeSiteBusyIsTriedAgainUntilOk() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        main.chatRemoveRetryWait = 100
        var remove = webData("remove-site", " --generation " + generation + " --site claude")
        clearedClaude(main, testCase.removeBusy)
        // No notice, not tried, still owed; the pane keeps waiting.
        compare(main.chatStorageNotice, "")
        compare(main.chatRemoveTried, [])
        compare(main.chatRemoveWaiting, ["claude"])
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude")
        compare(main.chatReadySites, [])
        var prepareClaude = webData("prepare", " --generation " + generation + " --sites claude")
        compare(countOf(main, prepareClaude), 1, "claude is not prepared while its delete is owed")
        // Busy once more, then ok: the debt ends and claude is prepared.
        expectRun(main, remove, 2, testCase.removeBusy)
        compare(main.chatStorageNotice, "")
        expectRun(main, remove, 3)
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        compare(main.chatRemoveWaiting, [])
        compare(main.chatRemoveBusySince, {})
        expectRun(main, prepareClaude, 2)
        compare(main.chatReadySites, ["claude"])
        compare(main.chatStorageNotice, "")
    }

    function test_removeSiteBusyPastTheLimitFails() {
        var main = unlockedMain()
        main.chatRemoveRetryWait = 50
        main.chatRemoveRetryLimit = 400
        var remove = webData("remove-site", " --generation " + main.chatGeneration + " --site claude")
        var started = Date.now()
        clearedClaude(main, testCase.removeBusy)
        var runs = 1
        while (main.chatStorageNotice === "" && runs < 40) {
            runs++
            expectRun(main, remove, runs, testCase.removeBusy)
        }
        compare(main.chatStorageNotice, "site-remove-failed")
        verify(runs >= 3, "tried again before giving up: " + runs)
        verify(Date.now() - started >= main.chatRemoveRetryLimit, "only after the time limit")
        compare(main.chatRemoveTried, ["claude"])
        compare(main.chatRemoveWaiting, [])
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude", "still owed for the next unlock")
        compare(main.chatReadySites, [])
        // Nothing more this round.
        wait(200)
        compare(countOf(main, remove), runs)
    }

    // A lock while the retry waits ends it; the next unlock deletes as usual.
    function test_removeSiteBusyRetryStopsOnLock() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        main.chatRemoveRetryWait = 400
        var remove = webData("remove-site", " --generation " + generation + " --site claude")
        clearedClaude(main, testCase.removeBusy)
        compare(main.chatRemoveWaiting, ["claude"])
        main.chatStorageRequest("lock")
        compare(main.chatRemoveWaiting, [])
        tryVerify(function () { return lastStorageCommand(main) === "--vault lock" }, 3000)
        answerStorage(main, testCase.okReply)
        expectStorage(main, "--vault status", JSON.stringify({ok: true, state: "locked", wallet: "off"}))
        wait(600)
        compare(countOf(main, remove), 1, "no retry after the lock")
        compare(main.chatStorageNotice, "")
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude")
        main.chatStorageRequest("unlock")
        expectStorage(main, "--vault unlock")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectRun(main, remove, 2)
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        wait(600)
        compare(countOf(main, remove), 2, "the old retry never comes back")
    }

    // A busy reply that arrives after a lock began is not tried again.
    function test_removeSiteBusyAfterALockIsNotRetried() {
        var main = unlockedMain()
        main.chatRemoveRetryWait = 50
        var remove = webData("remove-site", " --generation " + main.chatGeneration + " --site claude")
        main.chatClearSite("claude")
        main.chatSiteReleased("claude")
        tryVerify(function () {
            if (main.chatOp === "status" && main.chatStorageReady)
                answerStorage(main, testCase.unlockedReply)
            return main.chatOp === "remove-site"
        }, 3000)
        main.chatStorageRequest("lock")
        answerStorage(main, testCase.removeBusy)
        compare(main.chatRemoveWaiting, [])
        compare(main.chatStorageNotice, "")
        tryVerify(function () { return lastStorageCommand(main) === "--vault lock" }, 3000)
        compare(countOf(main, remove), 1)
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude")
    }

    // --- L1-r: a prepare's say expires when no view took it ---------------

    // The auditor's sequence: ask for gemini, switch to chatgpt before
    // gemini's prepare answers, then open gemini later (5 s in the lab; the
    // expiry is shortened here). That open must run a prepare first.
    function test_unusedFreshSiteExpires() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        main.chatFreshWait = 300
        // The recheck 2 s after the first prepare empties the list too; let
        // it run first, so only the expiry is tested below.
        tryVerify(function () { return main.chatOp === "status" }, 3000)
        answerStorage(main, testCase.unlockedReply)
        compare(main.chatReadySites, [])
        main.chatSiteId = "gemini"
        main.chatSiteWanted("gemini")
        var gemini = webData("prepare", " --generation " + generation + " --sites gemini")
        tryVerify(function () { return lastStorageCommand(main) === gemini && main.chatOp === "prepare" }, 3000)
        main.chatSiteId = "chatgpt"
        main.chatSiteWanted("chatgpt")
        answerStorage(main, testCase.okReply)
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites chatgpt"))
        compare(main.chatReadySites, ["gemini", "chatgpt"])
        var statuses = countOf(main, "--vault status")
        // Later, with no status in between: gone by itself.
        tryVerify(function () { return main.chatReadySites.length === 0 }, 2000)
        compare(countOf(main, "--vault status"), statuses, "the expiry, not a status check")
        verify(main.chatStorageReady, "open profiles stay")
        main.chatSiteId = "gemini"
        main.chatSiteWanted("gemini")
        expectStorage(main, gemini)
        compare(main.chatReadySites, ["gemini"])
        compare(countOf(main, gemini), 2, "the open ran a new prepare")
    }

    function test_freshWaitDefault() {
        var main = loadMain({chatSignInStorage: "encrypted"})
        compare(main.chatFreshWait, 3000)
        compare(main.chatRemoveRetryWait, 2000)
        compare(main.chatRemoveRetryLimit, 90000)
    }

    // I1: each site expires after its own latest prepare; a later prepare
    // for other sites doesn't keep an unused one fresh (the lab's 3 s and
    // 2.5 s, scaled down).
    function test_freshnessIsPerSite() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        main.chatFreshWait = 1000
        tryVerify(function () { return main.chatOp === "status" }, 3000)
        answerStorage(main, testCase.unlockedReply)
        compare(main.chatReadySites, [])
        // gemini is prepared but never shown (grok is the shown site).
        main.chatSiteId = "grok"
        main.chatSiteWanted("gemini")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites grok,gemini"))
        var first = Date.now()
        compare(main.chatReadySites, ["grok", "gemini"])
        wait(800)
        main.chatSiteId = "chatgpt"
        main.chatSiteWanted("chatgpt")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites chatgpt"))
        verify(main.chatReadySites.indexOf("chatgpt") >= 0)
        var statuses = countOf(main, "--vault status")
        tryVerify(function () { return main.chatReadySites.indexOf("gemini") < 0 }, 2000)
        var gone = Date.now() - first
        verify(gone >= 1000 && gone < 1700, "gemini expired after its own prepare: " + gone + " ms")
        compare(main.chatReadySites, ["chatgpt"], "the later prepare's site stays a while")
        tryVerify(function () { return main.chatReadySites.length === 0 }, 2000)
        compare(countOf(main, "--vault status"), statuses, "the expiry, not a status check")
        // Opened now, gemini is prepared again.
        main.chatSiteId = "gemini"
        main.chatSiteWanted("gemini")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites gemini"))
        compare(main.chatReadySites, ["gemini"])
    }

    // L1: an owed site whose delete failed this round, wanted again while
    // ready, gets one more wait and delete; ok ends the debt.
    function test_triedSiteWantedAgainDeletesOnceMore() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        var remove = webData("remove-site", " --generation " + generation + " --site claude")
        clearedClaude(main, JSON.stringify({ok: false, error: "os-error"}))
        tryVerify(function () { return main.chatStorageNotice === "site-remove-failed" }, 3000)
        compare(main.chatRemoveTried, ["claude"])
        main.chatSiteWanted("claude")
        compare(main.chatRemoveTried, [])
        tryVerify(function () { return main.chatOp === "wait" }, 3000)
        expectRun(main, remove, 2)
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        expectRun(main, webData("prepare", " --generation " + generation + " --sites claude"), 2)
        compare(main.chatReadySites, ["claude"])
    }

    // Only once per round: a second failure stays failed until the next
    // unlock, however often the site is wanted.
    function test_triedSiteWantedAgainOnlyOnce() {
        var main = unlockedMain()
        var remove = webData("remove-site", " --generation " + main.chatGeneration + " --site claude")
        var failed = JSON.stringify({ok: false, error: "os-error"})
        clearedClaude(main, failed)
        main.chatSiteWanted("claude")
        expectRun(main, remove, 2, failed)
        compare(main.chatRemoveTried, ["claude"])
        main.chatSiteWanted("claude")
        main.chatSiteWanted("claude")
        wait(main.chatProfileCloseWait + 300)
        compare(countOf(main, remove), 2, "no third delete this round")
        compare(main.chatRemoveRewanted, ["claude"])
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude")
        // Not while locked either.
        main.chatStorageRequest("lock")
        tryVerify(function () {
            // The recheck may still be queued in front of the lock.
            if (main.chatOp === "status")
                answerStorage(main, testCase.unlockedReply)
            return lastStorageCommand(main) === "--vault lock"
        }, 3000)
        main.chatSiteWanted("claude")
        answerStorage(main, testCase.okReply)
        expectStorage(main, "--vault status", JSON.stringify({ok: true, state: "locked", wallet: "off"}))
        wait(50)
        compare(countOf(main, remove), 2)
    }

    // Memory mode: only the site's views and profile go; no helper.
    function test_clearSiteInMemoryMode() {
        var main = loadMain({})
        var chat = chatPopup(main)
        tryVerify(function () { return chat.web !== null }, 3000)
        compare(chat.web.staySignedIn, false)
        verify(chat.canClearSite)
        chat.askClearSite()
        var text = allNamed(chat, "clearSiteText")[0]
        compare(text.text, "Clear Claude data? This signs you out of this site. Other sites stay signed in.")
        allNamed(chat, "clearSiteConfirm")[0].clicked()
        compare(chat.web.clearedSites, ["claude"])
        wait(50)
        // Only the Chat tab's own start (status); no web data at all.
        compare(storageCommands(main), ["--vault status"])
        // Cancel clears nothing.
        chat.askClearSite()
        allNamed(chat, "clearSiteCancel")[0].clicked()
        compare(chat.web.clearedSites, ["claude"])
    }

    // Encrypted but not open (private session, locked): not offered.
    function test_clearSiteNotOfferedWhileLocked() {
        var main = loadMain({chatSignInStorage: "encrypted"})
        var chat = chatPopup(main)
        expectStorage(main, "--vault status", JSON.stringify({ok: true, state: "locked", wallet: "off"}))
        main.chatStorageRequest("private")
        tryVerify(function () { return chat.web !== null }, 3000)
        compare(chat.web.staySignedIn, false)
        verify(!chat.canClearSite)
        verify(!allNamed(testCase.chatFull, "clearSiteButton")[0].visible)
        chat.askClearSite()
        compare(chat.confirmingClearSite, "")
        chat.confirmingClearSite = "claude"
        chat.clearSiteData()
        compare(chat.web.clearedSites, [])
        main.chatClearSite("claude")
        wait(50)
        compare(storageCommands(main), ["--vault status"])
    }

    // The one-time notice: plain text, exact words, gone for good after
    // Got it.
    function test_profileLayoutNoticeAndGotIt() {
        var main = loadMain({chatSignInStorage: "encrypted"})
        compare(Plasmoid.configuration.chatProfileLayout, 1)
        var chat = chatPopup(main)
        var notice = allNamed(chat, "layoutNotice")[0]
        verify(notice.visible)
        var text = allNamed(chat, "layoutNoticeText")[0]
        compare(text.textFormat, Text.PlainText)
        compare(text.text, "Each chat site now keeps its own sign-in, so one site can't use another's. "
                + "Sign in once more to each site. Signing in to Google in Gemini no longer signs you in on "
                + "other sites, and 'Sign in with Google' on Claude, ChatGPT, Grok or Copilot asks for your "
                + "Google account separately.")
        allNamed(chat, "layoutNoticeDone")[0].clicked()
        compare(Plasmoid.configuration.chatProfileLayout, 2)
        verify(!notice.visible)
        // Got it again changes nothing.
        main.chatStorageRequest("layout-notice-done")
        compare(Plasmoid.configuration.chatProfileLayout, 2)
    }

    function test_profileLayoutNoticeOnlyWithSavedSignIns() {
        var main = loadMain({chatProfileLayout: 1})
        var chat = chatPopup(main)
        verify(!allNamed(chat, "layoutNotice")[0].visible)
        // Got it in memory mode never writes 1 → 2 behind its back either way.
        compare(Plasmoid.configuration.chatProfileLayout, 1)
    }

    // Every settings page keeps chatProfileLayout in step, so Apply never
    // writes an old value back.
    function test_pagesKeepTheProfileLayoutInStep_data() {
        return [{tag: "usage", file: testCase.usagePageFile}, {tag: "general", file: testCase.generalPageFile},
                {tag: "chat", file: testCase.chatPageFile}]
    }

    function test_pagesKeepTheProfileLayoutInStep(data) {
        var page = load(data.file, {chatProfileLayout: 1})
        verify("cfg_chatProfileLayout" in page)
        compare(page.cfg_chatProfileLayoutDefault, 0)
        page.cfg_chatProfileLayout = 1
        Plasmoid.configuration.chatProfileLayout = 2
        compare(page.cfg_chatProfileLayout, 2)
    }

    // --- Clear <site> data survives a restart (chatPendingSiteClears) -------

    // Plasma restarted with a delete still owed: the unlock deletes the
    // folder before anything prepares that site.
    function test_restartRunsTheOwedDeleteBeforeAnyPrepare() {
        var main = loadMain({chatSignInStorage: "encrypted", chatPendingSiteClears: "claude"})
        var generation = main.chatGeneration
        compare(main.chatPendingClears, ["claude"])
        main.chatStorageRequest("open")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"))
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        expectStorage(main, webData("remove", " --keep " + generation))
        expectStorage(main, webData("prune", " --generation " + generation + " --known " + builtIns.join(",")))
        compare(main.chatReadySites, ["claude"])
    }

    // The delete fails after a restart: the site stays closed (prepared
    // without it) and owed; the rest goes on.
    function test_restartWithAFailedDeleteKeepsTheSiteClosed() {
        var main = loadMain({chatSignInStorage: "encrypted", chatPendingSiteClears: "claude"})
        var generation = main.chatGeneration
        main.chatStorageRequest("open")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"),
                      JSON.stringify({ok: false, error: "os-error"}))
        expectStorage(main, webData("prepare", " --generation " + generation))
        expectStorage(main, webData("remove", " --keep " + generation))
        expectStorage(main, webData("prune", " --generation " + generation + " --known " + builtIns.join(",")))
        wait(50)
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude")
        compare(main.chatReadySites, [])
        compare(main.chatStorageNotice, "site-remove-failed")
        verify(storageCommands(main).every(function (command) { return command.indexOf("--sites claude") < 0 }))
        verify(main.chatStorageReady)
        // Another site shown meanwhile is prepared; claude never is.
        main.chatSiteId = "gemini"
        main.chatSiteWanted("gemini")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites gemini"))
        compare(main.chatReadySites, ["gemini"])
        compare(Plasmoid.configuration.chatPendingSiteClears, "claude")
    }

    function test_storedClearsAreReadStrictly_data() {
        return [
            {tag: "bad parts dropped", text: "claude,../evil,user-XYZ,gemini,claude,", pending: ["claude", "gemini"]},
            {tag: "spaces", text: "claude, gemini", pending: ["claude"]},
            {tag: "added site", text: "user-0123abcd,ollama", pending: ["user-0123abcd"]},
            {tag: "unreadable", text: "%%%;rm -rf", pending: []},
            {tag: "empty", text: "", pending: []}
        ]
    }

    // Unreadable parts never reach a command and never let a listed site
    // be prepared; every readable id is deleted first.
    function test_storedClearsAreReadStrictly(data) {
        var main = loadMain({chatSignInStorage: "encrypted", chatPendingSiteClears: data.text})
        var generation = main.chatGeneration
        compare(main.chatPendingClears, data.pending)
        main.chatStorageRequest("open")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        var failed = JSON.stringify({ok: false, error: "os-error"})
        data.pending.forEach(function (id) {
            expectStorage(main, webData("remove-site", " --generation " + generation + " --site " + id), failed)
        })
        // claude is shown: prepared only when it isn't listed.
        expectStorage(main, webData("prepare", " --generation " + generation
                                    + (data.pending.indexOf("claude") >= 0 ? "" : " --sites claude")))
        storageCommands(main).forEach(function (command) {
            verify(/^--(vault|web-data) [a-z-]+( --[a-z]+ [a-z0-9,-]+)*$/.test(command), command)
            verify(!/evil|XYZ|ollama|%|;| ,/.test(command), command)
        })
        // A delete that works stores the list back clean.
        if (data.pending.length > 1) {
            main.chatStorageRequest("lock")
            tryVerify(function () { return lastStorageCommand(main) === webData("remove", " --keep " + generation) }, 3000)
            answerStorage(main, testCase.okReply)
            expectStorage(main, webData("prune", " --generation " + generation + " --known " + builtIns.join(",")))
            expectStorage(main, "--vault lock")
            expectStorage(main, "--vault status", JSON.stringify({ok: true, state: "locked", wallet: "off"}))
            main.chatStorageRequest("unlock")
            expectStorage(main, "--vault unlock")
            expectStorage(main, "--vault status", testCase.unlockedReply)
            expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"))
            compare(Plasmoid.configuration.chatPendingSiteClears, "gemini")
        }
    }

    // Every settings page keeps chatPendingSiteClears in step, so Apply
    // never writes an owed delete away.
    function test_pagesKeepThePendingClearsInStep_data() {
        return [{tag: "usage", file: testCase.usagePageFile}, {tag: "general", file: testCase.generalPageFile},
                {tag: "chat", file: testCase.chatPageFile}]
    }

    function test_pagesKeepThePendingClearsInStep(data) {
        var page = load(data.file, {})
        compare(page.cfg_chatPendingSiteClears, "")
        compare(page.cfg_chatPendingSiteClearsDefault, "")
        Plasmoid.configuration.chatPendingSiteClears = "claude"
        compare(page.cfg_chatPendingSiteClears, "claude")
        Plasmoid.configuration.chatPendingSiteClears = ""
        compare(page.cfg_chatPendingSiteClears, "")
    }

    // The owed delete can't be stored (the list is full): nothing is torn
    // down and nothing is deleted, so nothing is half cleared.
    function test_clearSiteNotTornDownWhenItCantBeStored() {
        var main = unlockedMain({}, true)
        var chat = testCase.chatOpened
        tryVerify(function () { return chat.persistentActive }, 3000)
        var full = []
        for (var index = 0; index < 207; index++)
            full.push("user-" + ("0000000" + index.toString(16)).slice(-8))
        Plasmoid.configuration.chatPendingSiteClears = full.join(",")
        var count = webDataCommands(main).length
        chat.askClearSite()
        allNamed(chat, "clearSiteConfirm")[0].clicked()
        compare(chat.web.clearedSites, [])
        compare(Plasmoid.configuration.chatPendingSiteClears, full.join(","))
        verify(!main.chatRemovalPending("claude"))
        wait(50)
        compare(webDataCommands(main).length, count)
        compare(main.chatQueue.filter(function (step) { return step !== "status" }), [])
    }

    function test_clearChatDataEndsTheOwedDeletes_data() {
        return [{tag: "remove ok", reply: JSON.stringify({ok: true}), left: ""},
                {tag: "remove failed", reply: JSON.stringify({ok: false, error: "os-error"}), left: "gemini,claude"}]
    }

    // Clear chat data deletes every generation: once that remove replied
    // ok, no Clear <site> delete is owed; if it failed, the list stays.
    function test_clearChatDataEndsTheOwedDeletes(data) {
        var main = unlockedMain()
        var generation = main.chatGeneration
        // Owed from an earlier failed delete (as if written by an earlier run).
        Plasmoid.configuration.chatPendingSiteClears = "gemini"
        main.chatClearSite("claude")
        main.chatSiteReleased("claude")
        compare(Plasmoid.configuration.chatPendingSiteClears, "gemini,claude")
        tryVerify(function () { return main.chatOp === "" || main.chatOp === "remove-site" }, 3000)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site gemini"),
                      JSON.stringify({ok: false, error: "os-error"}))
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site claude"),
                      JSON.stringify({ok: false, error: "os-error"}))
        compare(Plasmoid.configuration.chatPendingSiteClears, "gemini,claude")
        main.chatStorageRequest("clear-saved")
        compare(main.chatGeneration, generation + 1)
        // Not before the remove step's reply.
        compare(Plasmoid.configuration.chatPendingSiteClears, "gemini,claude")
        expectStorage(main, webData("remove", ""), data.reply)
        compare(Plasmoid.configuration.chatPendingSiteClears, data.left)
        expectStorage(main, "--vault lock")
    }

    // --- SEC-L1: a new saved profile only after a fresh, verified prepare ---

    // Every status check ends what the prepares before it allowed: a site
    // opened after it is prepared again (the helper verifies the mount)
    // before any new saved profile is made for it.
    function test_newSavedProfileNeedsAPrepareAfterTheLastStatus() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        compare(main.chatReadySites, ["claude"])
        main.chatStorageRequest("recheck")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        compare(main.chatReadySites, [], "the check ends the prepare's say")
        verify(main.chatStorageReady, "open profiles stay")
        // The recheck alone runs nothing more.
        wait(50)
        compare(lastStorageCommand(main), "--vault status")
        // A site opened now (even claude again, after its view was gone).
        main.chatSiteId = "gemini"
        main.chatSiteWanted("gemini")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites gemini"))
        compare(main.chatReadySites, ["gemini"])
        main.chatSiteWanted("claude")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites gemini,claude"))
        compare(main.chatReadySites, ["gemini", "claude"])
        // Asking again while fresh runs nothing.
        var count = storageCommands(main).length
        main.chatSiteWanted("claude")
        wait(50)
        compare(storageCommands(main).length, count)
        // A busy status (another widget) counts as a check too.
        main.chatStorageRequest("recheck")
        expectStorage(main, "--vault status", JSON.stringify({ok: false, error: "busy"}))
        compare(main.chatReadySites, [])
    }

    // A prepare that fails (the mount went away) allows nothing.
    function test_failedPrepareAllowsNoNewProfile() {
        var main = unlockedMain()
        var generation = main.chatGeneration
        main.chatStorageRequest("recheck")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        main.chatSiteId = "gemini"
        main.chatSiteWanted("gemini")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites gemini"),
                      JSON.stringify({ok: false, error: "not-verified"}))
        compare(main.chatReadySites, [])
        verify(!main.chatStorageReady)
    }

    // Requests for sites that aren't shown chat web sites are ignored.
    function test_siteWantedIgnoresOddIds() {
        var main = unlockedMain()
        var count = storageCommands(main).length
        ;["ollama", "", "claude2", "user-0123abcd", "__proto__"].forEach(function (id) { main.chatSiteWanted(id) })
        wait(50)
        compare(storageCommands(main).length, count)
        compare(main.chatWantedSites, [])
    }

    // --- Task 017 H2d: the confirmed http sites live in the helper's store ---

    readonly property string warnedRun: "^env HEARTHWIRE_RUN=[0-9]+ python3 -P -m hearthwire --chat-http-warned "

    function warnedCommands(owner) {
        wait(0)
        var all = []
        topSources(owner).forEach(function (source) { all = all.concat(source.commands) })
        return all.filter(function (command) { return command.indexOf("--chat-http-warned") >= 0 })
            .map(function (command) {
                verify(new RegExp(testCase.warnedRun).test(command), command)
                return command.replace(new RegExp(testCase.warnedRun), "")
            })
    }

    function answerWarned(owner, reply, exitCode) {
        wait(0)
        var running = null
        topSources(owner).forEach(function (source) {
            source.connectedSources.forEach(function (command) {
                if (command.indexOf("--chat-http-warned") >= 0)
                    running = {source: source, command: command}
            })
        })
        verify(running, "a confirmed-sites step is running")
        running.source.newData(running.command,
            {"exit code": exitCode === undefined ? 0 : exitCode, "stdout": JSON.stringify(reply)})
        wait(0)
    }

    function expectWarned(owner, expected) {
        tryVerify(function () {
            var all = warnedCommands(owner)
            return all.length > 0 && all[all.length - 1] === expected
        }, 3000, "expected `" + expected + "`, got " + JSON.stringify(warnedCommands(owner)))
    }

    // The list loads at start, through the helper; nothing is confirmed before.
    function test_warnedSitesLoadFromTheHelper() {
        var main = loadMain({})
        expectWarned(main, "list")
        compare(warnedCommands(main).length, 1)
        compare(main.chatHttpWarnedSites, [])
        answerWarned(main, {ok: true, origins: ["http://a.example:80", "http://[::1]:8080"]})
        compare(main.chatHttpWarnedSites, ["http://a.example:80", "http://[::1]:8080"])
        compare(Plasmoid.configuration.chatHttpWarnedSites, [])
    }

    // A bad or failed reply leaves the sites unconfirmed (the warning shows).
    function test_warnedSitesBadReplyConfirmsNothing() {
        var replies = [{ok: false, error: "busy"}, {ok: true, origins: ["https://a.example:443"]},
                       {ok: true, origins: ["http://a.example:80", "http://a.example:80"]},
                       {ok: true, origins: [], extra: 1}, {ok: true}, {ok: false, error: "secret text"}]
        replies.forEach(function (reply) {
            var main = loadMain({})
            expectWarned(main, "list")
            answerWarned(main, reply)
            compare(main.chatHttpWarnedSites, [], JSON.stringify(reply))
        })
        var failed = loadMain({})
        expectWarned(failed, "list")
        answerWarned(failed, {ok: true, origins: ["http://a.example:80"]}, 1)
        compare(failed.chatHttpWarnedSites, [])
    }

    // Open on the insecure-http warning: only a valid origin goes to the
    // helper, single-quoted, and the reply is the new list.
    function test_httpSiteAcknowledgedAddsThroughTheHelper() {
        var main = loadMain({})
        expectWarned(main, "list")
        answerWarned(main, {ok: true, origins: ["http://a.example:80"]})
        ;["", "https://a.example:443", "http://A.example:80", "http://a.example", "javascript:1",
          "http://a.example:80/x", "http://a.example:80'; id", null, 5].forEach(function (origin) {
            main.chatHttpSiteAcknowledged(origin)
        })
        wait(50)
        compare(warnedCommands(main), ["list"])
        main.chatHttpSiteAcknowledged("http://[::1]:8080")
        expectWarned(main, "add --origin 'http://[::1]:8080'")
        answerWarned(main, {ok: true, origins: ["http://a.example:80", "http://[::1]:8080"]})
        compare(main.chatHttpWarnedSites, ["http://a.example:80", "http://[::1]:8080"])
        // Nothing reaches Plasma's config file.
        compare(Plasmoid.configuration.chatHttpWarnedSites, [])
    }

    // An add made while the list is still loading is kept, and runs after it.
    function test_httpSiteAcknowledgedBeforeTheListLoadedIsKept() {
        var main = loadMain({})
        expectWarned(main, "list")
        main.chatHttpSiteAcknowledged("http://b.example:8080")
        main.chatHttpSiteAcknowledged("http://c.example:80")
        wait(50)
        compare(warnedCommands(main), ["list"])
        compare(main.chatHttpWarnedSites, [])
        answerWarned(main, {ok: true, origins: ["http://a.example:80"]})
        compare(main.chatHttpWarnedSites, ["http://a.example:80"])
        expectWarned(main, "add --origin 'http://b.example:8080'")
        answerWarned(main, {ok: true, origins: ["http://a.example:80", "http://b.example:8080"]})
        expectWarned(main, "add --origin 'http://c.example:80'")
        answerWarned(main, {ok: true, origins: ["http://a.example:80", "http://b.example:8080", "http://c.example:80"]})
        compare(main.chatHttpWarnedSites, ["http://a.example:80", "http://b.example:8080", "http://c.example:80"])
        compare(warnedCommands(main).length, 3)
        compare(Plasmoid.configuration.chatHttpWarnedSites, [])
    }

    // An old list in Plasma's file moves over once: import, then the key is
    // emptied and the reply is the list (no separate load).
    function test_warnedSitesMigrationMovesTheOldKey() {
        var main = loadMain({chatHttpWarnedSites: ["http://old.example:80"]})
        expectWarned(main, "import --applet " + Plasmoid.id)
        compare(main.chatHttpWarnedSites, [])
        compare(Plasmoid.configuration.chatHttpWarnedSites, ["http://old.example:80"])
        answerWarned(main, {ok: true, origins: ["http://old.example:80", "http://new.example:80"]})
        compare(Plasmoid.configuration.chatHttpWarnedSites, [])
        compare(main.chatHttpWarnedSites, ["http://old.example:80", "http://new.example:80"])
        wait(50)
        compare(warnedCommands(main), ["import --applet " + Plasmoid.id])
    }

    // A failed import keeps the old key (next start tries again), and the
    // list still loads; no value is logged or shown.
    function test_warnedSitesMigrationErrorKeepsTheOldKey() {
        var main = loadMain({chatHttpWarnedSites: ["http://old.example:80"]})
        expectWarned(main, "import --applet " + Plasmoid.id)
        answerWarned(main, {ok: false, error: "settings-unreadable"})
        compare(Plasmoid.configuration.chatHttpWarnedSites, ["http://old.example:80"])
        expectWarned(main, "list")
        answerWarned(main, {ok: true, origins: ["http://kept.example:80"]})
        compare(main.chatHttpWarnedSites, ["http://kept.example:80"])
        compare(Plasmoid.configuration.chatHttpWarnedSites, ["http://old.example:80"])
        var garbled = loadMain({chatHttpWarnedSites: ["http://old.example:80"]})
        expectWarned(garbled, "import --applet " + Plasmoid.id)
        answerWarned(garbled, {ok: true, origins: ["https://x.example:443"]})
        compare(Plasmoid.configuration.chatHttpWarnedSites, ["http://old.example:80"])
    }

    // The app (Host.isApp) keeps its settings file: no helper call at all.
    function test_warnedSitesInAppModeStayInTheConfiguration() {
        var main = loadMain({chatHttpWarnedSites: ["http://old.example:80", "x"]})
        wait(50)
        var before = warnedCommands(main).length
        main.chatWarnedQueue = []
        main.chatWarnedViaHelper = false
        main.chatWarnedStart()
        main.chatHttpSiteAcknowledged("http://b.example:8080")
        wait(50)
        compare(warnedCommands(main).length, before)
        compare(main.chatHttpWarnedSites, ["http://old.example:80", "http://b.example:8080"])
        compare(Plasmoid.configuration.chatHttpWarnedSites, ["http://old.example:80", "http://b.example:8080"])
        Plasmoid.configuration.chatHttpWarnedSites = ["x", "http://a.example:80", "https://c.example:443"]
        compare(main.chatHttpWarnedSites, ["http://a.example:80"])
    }

    // The real Chat tab forwards its web view's request, only with saved
    // sign-ins open.
    function test_chatTabForwardsTheSiteRequest() {
        var main = unlockedMain({}, true)
        var generation = main.chatGeneration
        var chat = testCase.chatOpened
        tryVerify(function () { return chat.persistentActive }, 3000)
        main.chatSiteId = "gemini"
        chat.web.siteWanted("gemini")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites gemini"))
        verify(main.chatReadySites.indexOf("gemini") >= 0)
        compare(chat.web.preparedSites.indexOf("gemini") >= 0, true)
    }

    // --- task 005: added sites ----------------------------------------------

    readonly property var lechat: ({id: "user-3fa9c01b", name: "Le Chat", url: "https://chat.mistral.ai/chat"})
    readonly property var pi: ({id: "user-0000beef", name: "Pi", url: "https://pi.ai/talk"})

    function userSites(list) {
        return JSON.stringify(list)
    }

    // Both added sites, on, next to claude.
    function addedSettings(extra) {
        return Object.assign({
            chatUserSites: userSites([testCase.lechat, testCase.pi]),
            chatSites: JSON.stringify(["claude", "chatgpt", "user-3fa9c01b", "user-0000beef"])
        }, extra || {})
    }

    readonly property var knownWithAdded: builtIns.concat(["user-3fa9c01b", "user-0000beef"])

    function test_addedSitesJoinTheChatTab() {
        var main = loadMain(addedSettings({chatSiteOrder: JSON.stringify(["user-0000beef", "claude"])}))
        verify(main.chatUserSitesOk)
        compare(main.chatSiteIds, ["user-0000beef", "claude", "chatgpt", "user-3fa9c01b"])
        compare(main.chatKnownSites, knownWithAdded)
        compare(main.chatUserSiteIdsSeen, ["user-3fa9c01b", "user-0000beef"])
        // Ollama follows the order too.
        Plasmoid.configuration.chatSites = JSON.stringify(["claude", "user-0000beef", "ollama"])
        Plasmoid.configuration.chatSiteOrder = JSON.stringify(["ollama", "user-0000beef"])
        compare(main.chatSiteIds, ["ollama", "user-0000beef", "claude"])
        compare(main.chatWebSiteIds, ["user-0000beef", "claude"])
    }

    // An added site shown with Stay signed in gets its own folder.
    function test_addedSiteIsPreparedWithSavedSignIns() {
        var main = unlockedMain(addedSettings(), false, knownWithAdded)
        var generation = main.chatGeneration
        main.chatSiteId = "user-3fa9c01b"
        main.chatSiteWanted("user-3fa9c01b")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites user-3fa9c01b"))
        compare(main.chatReadySites, ["claude", "user-3fa9c01b"])
        // An added id the settings don't have is never prepared.
        main.chatSiteWanted("user-00c0ffee")
        wait(50)
        verify(storageCommands(main).every(function (command) { return command.indexOf("user-00c0ffee") < 0 }))
    }

    // Unlocked, with the real Chat tab: the owed delete is stored before
    // the tab drops the site; after the wait only its folder is deleted, a
    // busy answer is tried again.
    function test_removedSiteUnlockedIsDeletedAfterTheTeardown() {
        var main = unlockedMain(addedSettings(), true, knownWithAdded)
        var generation = main.chatGeneration
        var chat = testCase.chatOpened
        tryVerify(function () { return chat.persistentActive }, 3000)
        verify(main.chatWebLoaded)
        main.chatRemoveRetryWait = 100
        main.chatSiteId = "user-3fa9c01b"
        main.chatSiteWanted("user-3fa9c01b")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites user-3fa9c01b"))
        compare(main.chatReadySites, ["claude", "user-3fa9c01b"])
        var signalled = []
        main.chatUserSitesRemoved.connect(function (ids) {
            signalled.push({ids: ids, pending: Plasmoid.configuration.chatPendingSiteClears,
                            fresh: main.chatFreshSites.slice()})
        })
        var storedAtTeardown = []
        chat.web.holdRelease = true
        chat.web.clearHook = function (siteId) { storedAtTeardown.push(Plasmoid.configuration.chatPendingSiteClears) }
        var count = webDataCommands(main).length
        Plasmoid.configuration.chatUserSites = userSites([testCase.pi])
        compare(signalled, [{ids: ["user-3fa9c01b"], pending: "user-3fa9c01b", fresh: ["claude"]}])
        compare(chat.web.clearedSites, ["user-3fa9c01b"])
        compare(storedAtTeardown, ["user-3fa9c01b"])
        compare(main.chatKnownSites, builtIns.concat(["user-0000beef"]))
        // Nothing deleted before the web view released the profile.
        wait(50)
        compare(webDataCommands(main).length, count)
        chat.web.siteReleased("user-3fa9c01b")
        var remove = webData("remove-site", " --generation " + generation + " --site user-3fa9c01b")
        expectRun(main, remove, 1, testCase.removeBusy)
        compare(Plasmoid.configuration.chatPendingSiteClears, "user-3fa9c01b")
        expectRun(main, remove, 2)
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        // Only that folder; the removed site is never prepared again.
        var after = webDataCommands(main).slice(count)
        verify(after.every(function (command) {
            return command === remove || command.indexOf("--web-data prepare") === 0
        }), JSON.stringify(after))
        verify(after.every(function (command) { return command.indexOf("--sites user-3fa9c01b") < 0 }))
    }

    // Without a web view no profile exists: the removed site is released
    // at once, and its folder deleted after the wait.
    function test_removedSiteWithoutAWebViewIsReleasedAtOnce() {
        var main = unlockedMain(addedSettings(), false, knownWithAdded)
        var generation = main.chatGeneration
        verify(!main.chatWebLoaded)
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat])
        compare(Plasmoid.configuration.chatPendingSiteClears, "user-0000beef")
        tryVerify(function () { return main.chatOp === "wait" }, 3000)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site user-0000beef"))
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
    }

    // Locked: the debt is stored and nothing runs; the next unlock deletes
    // the folder first, then prepares, keeps and prunes with the ids left.
    function test_removedSiteWhileLockedIsDeletedAtTheNextUnlock() {
        var main = loadMain(addedSettings({chatSignInStorage: "encrypted"}))
        var generation = main.chatGeneration
        main.chatStorageRequest("open")
        expectStorage(main, "--vault status", JSON.stringify({ok: true, state: "locked", wallet: "off"}))
        var count = storageCommands(main).length
        Plasmoid.configuration.chatUserSites = userSites([testCase.pi])
        compare(Plasmoid.configuration.chatPendingSiteClears, "user-3fa9c01b")
        wait(1200)
        compare(storageCommands(main).length, count, "nothing runs while locked")
        main.chatStorageRequest("unlock")
        expectStorage(main, "--vault unlock")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site user-3fa9c01b"))
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        expectStorage(main, webData("remove", " --keep " + generation))
        expectStorage(main, webData("prune", " --generation " + generation + " --known "
                                    + builtIns.concat(["user-0000beef"]).join(",")))
    }

    // A restart with a debt (e.g. removed while the widget wasn't running):
    // the same order at the first unlock.
    function test_owedAddedSiteDeleteAtStart() {
        var main = loadMain(addedSettings({chatSignInStorage: "encrypted", chatPendingSiteClears: "user-00c0ffee"}))
        var generation = main.chatGeneration
        main.chatStorageRequest("open")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site user-00c0ffee"))
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
    }

    // Memory mode: nothing on disk, no helper command, nothing stored.
    function test_removedSiteInMemoryModeRunsNothing() {
        var main = loadMain(addedSettings())
        var removed = []
        main.chatUserSitesRemoved.connect(function (ids) { removed.push(ids) })
        Plasmoid.configuration.chatUserSites = "[]"
        compare(removed, [["user-3fa9c01b", "user-0000beef"]])
        wait(1200)
        compare(storageCommands(main), [])
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        compare(main.chatSiteIds, ["claude", "chatgpt"])
    }

    // A damaged chatUserSites deletes nothing: no prune can be built, no
    // removal is worked out from it, no debt is stored, the zoom stays.
    function test_damagedUserSitesDeleteNothing() {
        var damaged = JSON.stringify([testCase.lechat, Object.assign({local: true}, testCase.pi)])
        var zoom = JSON.stringify({"user-3fa9c01b": 1.5, claude: 1.25})
        var main = loadMain(addedSettings({chatSignInStorage: "encrypted", chatUserSites: damaged,
                                           chatSiteZoom: zoom}))
        var generation = main.chatGeneration
        verify(!main.chatUserSitesOk)
        compare(main.chatKnownSites, [])
        compare(main.chatUserSiteIdsSeen, null)
        // Its valid entry still shows.
        compare(main.chatSiteIds, ["claude", "chatgpt", "user-3fa9c01b"])
        var removed = []
        main.chatUserSitesRemoved.connect(function (ids) { removed.push(ids) })
        main.chatStorageRequest("open")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        expectStorage(main, webData("remove", " --keep " + generation))
        wait(100)
        verify(storageCommands(main).every(function (command) { return command.indexOf("--web-data prune") < 0 }),
               "no prune without an ok read")
        var before = JSON.stringify(main.chatZoom)
        // Another damaged value without Le Chat: still nothing removed.
        Plasmoid.configuration.chatUserSites = "[{"
        compare(removed, [])
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        compare(JSON.stringify(main.chatZoom), before)
        compare(Plasmoid.configuration.chatSiteZoom, zoom)
        // The first ok read only starts the list; it removes nothing.
        Plasmoid.configuration.chatUserSites = userSites([testCase.pi])
        compare(removed, [])
        compare(main.chatUserSiteIdsSeen, ["user-0000beef"])
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        // From then on a removal counts.
        Plasmoid.configuration.chatUserSites = "[]"
        compare(removed, [["user-0000beef"]])
    }

    // A removed site's zoom goes, stored only through the zoom timer.
    function test_removedSiteZoomIsPrunedByTheTimer() {
        var zoom = JSON.stringify({claude: 1.25, "user-0000beef": 0.8, "user-3fa9c01b": 1.5})
        var main = loadMain(addedSettings({chatSiteZoom: zoom}))
        compare(main.chatZoom, {claude: 1.25, "user-0000beef": 0.8, "user-3fa9c01b": 1.5})
        Plasmoid.configuration.chatUserSites = userSites([testCase.pi])
        compare(main.chatZoom, {claude: 1.25, "user-0000beef": 0.8})
        compare(Plasmoid.configuration.chatSiteZoom, zoom, "not written at once")
        tryVerify(function () {
            return Plasmoid.configuration.chatSiteZoom === JSON.stringify({claude: 1.25, "user-0000beef": 0.8})
        }, 3000)
        // Nothing to prune: no write.
        Plasmoid.configuration.chatUserSites = userSites([testCase.pi, testCase.lechat])
        wait(1300)
        compare(Plasmoid.configuration.chatSiteZoom, JSON.stringify({claude: 1.25, "user-0000beef": 0.8}))
        // An added site's own zoom works like a built-in's.
        main.setSiteZoom("user-3fa9c01b", 1.1)
        compare(main.chatZoom["user-3fa9c01b"], 1.1)
    }

    // Middle-click on an added site; once it is removed: Refresh. The
    // setting itself is left alone.
    function test_middleClickOnARemovedSiteRefreshes() {
        var main = loadMain(addedSettings({middleClickOpens: "user-0000beef"}))
        compare(main.middleClickTarget, "user-0000beef")
        main.middleClick()
        compare(main.expanded, true)
        compare(main.chatSiteId, "user-0000beef")
        main.expanded = false
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat])
        compare(main.middleClickTarget, "refresh")
        compare(Plasmoid.configuration.middleClickOpens, "user-0000beef")
        main.refreshQueued = false
        var runs = main.refreshRun
        main.middleClick()
        verify(main.refreshRun > runs || main.refreshQueued, "a refresh ran or queued")
        compare(main.expanded, false)
    }

    // The real picker: in order, added sites with their badge, names as
    // plain text.
    function test_pickerShowsAddedSitesInOrder() {
        var main = loadMain(addedSettings({chatSiteOrder: JSON.stringify(["user-0000beef", "claude"])}))
        var full = createTemporaryObject(main.fullRepresentation, main, {width: 900, height: 800})
        verify(full)
        var views = allNamed(full, "chatView")
        views[0].webSource = testCase.chatWebStub
        compare(views[0].userSites, main.chatUserSites)
        compare(main.chatSites.map(function (site) { return site.id }),
                ["user-0000beef", "claude", "chatgpt", "user-3fa9c01b"])
        compare(main.chatSites[0].name, "Pi")
        compare(main.chatSites[0].user, true)
    }

    // --- Settings → Chat: the site table ----------------------------------

    // A settings page as Plasma opens it: the applied settings, and its cfg_
    // values taken from them.
    function pageWith(file, settings) {
        var page = load(file, settings || {})
        for (var key in settings || {})
            page["cfg_" + key] = settings[key]
        return page
    }

    function chatPage(settings) {
        return pageWith(testCase.chatPageFile, settings)
    }

    function rowOf(page, siteId) {
        var rows = allNamed(page, "siteRow").filter(function (row) { return row.siteId === siteId })
        return rows.length === 1 ? rows[0] : null
    }

    function rowIds(page) {
        return allNamed(page, "siteRow").filter(function (row) { return row.visible })
            .map(function (row) { return row.siteId })
    }

    function partOf(item, objectName) {
        var found = allNamed(item, objectName)
        verify(found.length > 0, objectName + " exists")
        return found[0]
    }

    function test_settingsTableRows() {
        var page = chatPage(addedSettings())
        tryVerify(function () { return rowIds(page).length === 10 }, 3000)
        compare(rowIds(page), builtIns.concat(["user-3fa9c01b", "user-0000beef", "ollama"]))
        var lechat = rowOf(page, "user-3fa9c01b")
        compare(partOf(lechat, "siteName").text, "Le Chat")
        compare(partOf(lechat, "siteName").textFormat, Text.PlainText)
        compare(partOf(lechat, "siteAddress").text, "chat.mistral.ai")
        compare(partOf(lechat, "siteAddress").textFormat, Text.PlainText)
        compare(partOf(lechat, "editSite").text, "Edit Le Chat")
        compare(partOf(lechat, "moveUp").text, "Move Le Chat up")
        compare(partOf(lechat, "moveDown").text, "Move Le Chat down")
        compare(partOf(lechat, "removeSite").text, "Remove Le Chat")
        verify(partOf(lechat, "removeSite").enabled)
        verify(!partOf(rowOf(page, "claude"), "removeSite").enabled, "built-ins can't be removed")
        verify(!partOf(rowOf(page, "claude"), "moveUp").enabled, "first row")
        verify(!partOf(rowOf(page, "ollama"), "moveDown").enabled, "last row")
        compare(partOf(rowOf(page, "claude"), "siteAddress").text, "claude.ai")
        var badges = allNamed(lechat, "").filter(function (item) { return item.name === "Le Chat" && item.radius > 0 })
        verify(badges.length === 1 && badges[0].visible, "a letter badge")
        compare(badges[0].Accessible.ignored, true)
        compare(partOf(page, "removalWarning").visible, false)
    }

    function test_settingsAddSite() {
        var page = chatPage({chatSites: JSON.stringify(["claude", "ollama"])})
        partOf(page, "addSite").clicked()
        compare(page.editingId, "new")
        var name = partOf(page, "editorName")
        var address = partOf(page, "editorAddress")
        // Invalid: a fixed message, nothing written.
        name.text = "Le <b>Chat</b>"
        address.text = "https://chat.mistral.ai/"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text,
                "Names can't contain <, >, &, control characters or invisible formatting characters.")
        compare(partOf(page, "editorError").textFormat, Text.PlainText)
        compare(page.cfg_chatUserSites, "[]")
        name.text = "  Le Chat "
        address.text = "http://chat.mistral.ai/"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text,
                "http is allowed only for this computer (localhost, 127.0.0.1, [::1]) and home-network IP addresses such as 192.168.1.20.")
        compare(page.cfg_chatUserSites, "[]")
        address.text = " https://chat.mistral.ai/chat "
        partOf(page, "editorSave").clicked()
        compare(page.editingId, "", "closed")
        var read = ChatSites.parseUserSites(page.cfg_chatUserSites)
        verify(read.ok)
        compare(read.sites.length, 1)
        compare(read.sites[0].name, "Le Chat", "trimmed")
        compare(read.sites[0].url, "https://chat.mistral.ai/chat")
        var id = read.sites[0].id
        verify(ChatSites.isUserSiteId(id))
        // On, at the end above Ollama: still the default order.
        compare(JSON.parse(page.cfg_chatSites), ["claude", "ollama", id])
        compare(page.cfg_chatSiteOrder, "")
        compare(rowIds(page).slice(-2), [id, "ollama"])
        // Moving Ollama up, then adding: the new site goes last.
        page.moveSite("ollama", -1)
        compare(page.saveUserSite("new", "Pi", "https://pi.ai/talk"), "")
        compare(page.tableIds.slice(-3), ["ollama", id, ChatSites.parseUserSites(page.cfg_chatUserSites).sites[1].id])
        // A taken name.
        compare(page.saveUserSite("new", "pi", "https://other.example/"), "name-taken")
        compare(page.saveUserSite("new", "Claude", "https://other.example/"), "name-taken")
    }

    // Task 006: the note under Address follows the typed text; http and
    // loopback addresses save; the table shows http:// and a port.
    function test_settingsHomeNetworkSites() {
        var page = chatPage({chatSites: JSON.stringify(["claude", "ollama"])})
        partOf(page, "addSite").clicked()
        var name = partOf(page, "editorName")
        var address = partOf(page, "editorAddress")
        var note = partOf(page, "editorNote")
        var help = partOf(page, "editorNoteHelp")
        compare(note.textFormat, Text.PlainText)
        verify(!note.visible)
        address.text = "http://192.168.1.20:3000"
        tryVerify(function () { return note.visible }, 3000)
        compare(note.text, "Not encrypted on your network. https is recommended.")
        verify(help.visible)
        verify(help.toolTipText.indexOf("Anyone on your network can read and change this traffic.") === 0)
        verify(help.toolTipText.indexOf("For a server on this computer, use localhost") > 0, "LOW-2")
        address.text = "https://192.168.1.20:3000"
        tryVerify(function () { return note.text === "For a server on this computer, use localhost." }, 3000)
        verify(note.visible)
        verify(!help.visible)
        address.text = "http://localhost:3000"
        tryVerify(function () { return note.visible }, 3000)
        compare(note.text, "Checked before loading: the program on this port must be yours or the system's.")
        verify(!help.visible)
        address.text = "https://127.0.0.1:8443"
        verify(note.visible)
        address.text = "https://chat.mistral.ai/"
        tryVerify(function () { return !note.visible }, 3000)
        address.text = "http://192.168.1.020/"
        verify(!note.visible, "no note for an invalid address")
        // The new error texts.
        name.text = "NAS chat"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text,
                "Write the IP address as four numbers, like 192.168.1.20, or IPv6 in its short form, like [fd00::1].")
        address.text = "http://169.254.169.254/"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text,
                "Link-local and cloud metadata addresses (169.254.x.x, fe80::, fd00:ec2::) can't be added.")
        address.text = "http://[fd00:ec2::254]/"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text,
                "Link-local and cloud metadata addresses (169.254.x.x, fe80::, fd00:ec2::) can't be added.")
        // REV L-1: a short name is most likely a device on the network.
        var shortName = "http is allowed only for this computer (localhost, 127.0.0.1, [::1]) or a home-network IP address like 192.168.1.20. Other names need https and a full name, like nas.example.org."
        ;["http://nas:3000/", "https://nas/", "http://NAS/"].forEach(function (url) {
            address.text = url
            partOf(page, "editorSave").clicked()
            compare(partOf(page, "editorError").text, shortName, url)
        })
        ;["http://3232235777/", "http://0x7f000001/", "http://ip6-localhost/", "http://localhost./",
          "http://foo.localhost/"].forEach(function (url) {
            address.text = url
            partOf(page, "editorSave").clicked()
            compare(partOf(page, "editorError").text, "On this computer, use localhost, 127.0.0.1 or [::1].", url)
        })
        address.text = "https://8.8.8.8/"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text,
                "Use the site's name. IP addresses are allowed only on your home network (10.x, 172.16–31.x, 192.168.x, fc00::/7).")
        address.text = "http://127.0.0.2/"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text, "On this computer, use localhost, 127.0.0.1 or [::1].")
        address.text = "ftp://192.168.1.20/"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text, "Use an address that starts with https:// or http://.")
        compare(page.cfg_chatUserSites, "[]")
        // Saves.
        address.text = "http://192.168.1.20:3000"
        partOf(page, "editorSave").clicked()
        compare(page.editingId, "", "closed")
        compare(page.saveUserSite("new", "My UI", "http://localhost:3000"), "")
        compare(page.saveUserSite("new", "Secure NAS", "https://10.0.0.5:8443/"), "")
        compare(page.saveUserSite("new", "Secure default", "https://10.0.0.6:443/"), "")
        compare(page.saveUserSite("new", "V6", "http://[fd00::20]:80/"), "")
        var sites = ChatSites.parseUserSites(page.cfg_chatUserSites)
        verify(sites.ok)
        compare(sites.sites.map(function (site) { return site.url }),
                ["http://192.168.1.20:3000", "http://localhost:3000", "https://10.0.0.5:8443/",
                 "https://10.0.0.6:443/", "http://[fd00::20]:80/"])
        var shown = sites.sites.map(function (site) {
            var text = partOf(rowOf(page, site.id), "siteAddress")
            compare(text.textFormat, Text.PlainText)
            return text.text
        })
        compare(shown, ["http://192.168.1.20:3000", "http://localhost:3000", "10.0.0.5:8443", "10.0.0.6",
                        "http://[fd00::20]"])
        compare(partOf(rowOf(page, "claude"), "siteAddress").text, "claude.ai")
        // A port change on the same IPv6 host is the same site (M-H); another
        // literal is another site (M1).
        var v6 = sites.sites[4].id
        verify(!page.hostChanges(v6, "https://[fd00::20]:8443/"))
        verify(page.hostChanges(v6, "http://[fd00::21]/"))
        // Local's help points to Add site….
        var local = rowOf(page, "local")
        var helps = allNamed(local, "").filter(function (item) {
            return typeof item.toolTipText === "string" && item.toolTipText.indexOf("Add site…") >= 0
        })
        compare(helps.length, 1)
    }

    // Every code userSiteUrlError can return has its own text.
    function test_settingsEveryAddressCodeHasAText() {
        var page = chatPage({})
        var fallback = page.userSiteError("no-such-code")
        ;["url-empty", "too-long", "whitespace", "url-chars", "userinfo", "scheme", "http-not-allowed",
          "loopback-not-allowed", "ip-literal", "ip-form", "link-local"].forEach(function (code) {
            verify(page.userSiteError(code) !== fallback, code)
            verify(page.userSiteError(code) !== "", code)
        })
        compare(page.userSiteError("malformed"), "This isn't a valid web address.")
    }

    function test_settingsAddCap() {
        var list = []
        for (var index = 0; index < 200; index++)
            list.push({id: "user-" + ("0000000" + index.toString(16)).slice(-8), name: "S" + index,
                       url: "https://s" + index + ".example.org/"})
        var page = chatPage({chatUserSites: userSites(list)})
        verify(!page.canAddSite)
        partOf(page, "addSite").clicked()
        tryVerify(function () { return partOf(page, "editorFull").visible }, 3000)
        compare(partOf(page, "editorFull").text, "Can't add more sites.")
        compare(page.saveUserSite("new", "One more", "https://more.example/"), "full")
        compare(ChatSites.parseUserSites(page.cfg_chatUserSites).sites.length, 200)
    }

    function test_settingsEditAddedSite() {
        var page = chatPage(addedSettings({chatDefaultSite: "user-3fa9c01b"}))
        page.openEditor("user-3fa9c01b")
        var name = partOf(page, "editorName")
        var address = partOf(page, "editorAddress")
        compare(name.text, "Le Chat")
        compare(address.text, "https://chat.mistral.ai/chat")
        // Same host: same id, profile and data.
        name.text = "Mistral"
        address.text = "https://chat.mistral.ai/other"
        compare(partOf(page, "editorHostChange").visible, false)
        partOf(page, "editorSave").clicked()
        var sites = ChatSites.parseUserSites(page.cfg_chatUserSites).sites
        compare(sites[0], {id: "user-3fa9c01b", name: "Mistral", url: "https://chat.mistral.ai/other"})
        compare(partOf(page, "removalWarning").visible, false)
        // Another host (M1): warned, then a new id at the same place; the
        // old one counts as removed.
        page.openEditor("user-3fa9c01b")
        address = partOf(page, "editorAddress")
        address.text = "https://le-chat.example.org/"
        var warning = partOf(page, "editorHostChange")
        tryVerify(function () { return warning.visible }, 3000)
        compare(warning.text, "This is another site: Hearthwire signs you out of Mistral and deletes its site data.")
        compare(warning.textFormat, Text.PlainText)
        partOf(page, "editorSave").clicked()
        sites = ChatSites.parseUserSites(page.cfg_chatUserSites).sites
        compare(sites.length, 2)
        verify(sites[0].id !== "user-3fa9c01b" && ChatSites.isUserSiteId(sites[0].id))
        compare(sites[0].name, "Mistral")
        compare(sites[0].url, "https://le-chat.example.org/")
        compare(sites[1].id, "user-0000beef")
        compare(JSON.parse(page.cfg_chatSites), ["claude", "chatgpt", sites[0].id, "user-0000beef"])
        compare(page.cfg_chatDefaultSite, sites[0].id)
        compare(page.tableIds.indexOf(sites[0].id), 7)
        var removal = partOf(page, "removalWarning")
        compare(removal.visible, true)
        compare(removal.text, "When you apply, 1 removed site is signed out and its site data is deleted.")
        compare(removal.textFormat, Text.PlainText)
        // Escape or Cancel close the editor unchanged.
        var before = page.cfg_chatUserSites
        page.openEditor("user-0000beef")
        partOf(page, "editorName").text = "Changed"
        partOf(page, "editorCancel").clicked()
        compare(page.editingId, "")
        compare(page.cfg_chatUserSites, before)
    }

    function test_settingsRemoveSite() {
        var page = chatPage(addedSettings({chatDefaultSite: "user-0000beef",
                                           chatSiteOrder: JSON.stringify(["user-0000beef", "claude"])}))
        var row = rowOf(page, "user-0000beef")
        partOf(row, "removeSite").clicked()
        compare(page.confirmingRemove, "user-0000beef")
        var text = partOf(row, "removeText")
        compare(text.visible, true)
        compare(text.textFormat, Text.PlainText)
        compare(text.text, "Remove Pi? This also signs you out of Pi and deletes its site data.")
        partOf(row, "removeCancel").clicked()
        compare(page.confirmingRemove, "")
        compare(ChatSites.parseUserSites(page.cfg_chatUserSites).sites.length, 2)
        partOf(row, "removeSite").clicked()
        partOf(row, "removeConfirm").clicked()
        compare(ChatSites.parseUserSites(page.cfg_chatUserSites).sites, [testCase.lechat])
        compare(JSON.parse(page.cfg_chatSites), ["claude", "chatgpt", "user-3fa9c01b"])
        compare(page.cfg_chatSiteOrder, JSON.stringify(["claude"].concat(builtIns.slice(1), ["user-3fa9c01b", "ollama"]))
                === page.cfg_chatSiteOrder ? page.cfg_chatSiteOrder : "")
        verify(page.cfg_chatSiteOrder.indexOf("user-0000beef") < 0)
        compare(page.cfg_chatDefaultSite, "claude", "the first enabled one in table order")
        compare(page.cfg_middleClickOpens, "refresh", "not written")
        var removal = partOf(page, "removalWarning")
        compare(removal.visible, true)
        compare(removal.text, "When you apply, 1 removed site is signed out and its site data is deleted.")
        // Nothing reached the configuration (Apply does that).
        compare(Plasmoid.configuration.chatUserSites, userSites([testCase.lechat, testCase.pi]))
    }

    // Defaults removes the added sites, behind the same warning (§12).
    function test_settingsDefaultsWarnBeforeApply() {
        var page = chatPage(addedSettings())
        page.cfg_chatUserSites = page.cfg_chatUserSitesDefault
        page.cfg_chatSiteOrder = page.cfg_chatSiteOrderDefault
        compare(page.cfg_chatUserSitesDefault, "[]")
        compare(page.cfg_chatSiteOrderDefault, "")
        var removal = partOf(page, "removalWarning")
        compare(removal.visible, true)
        compare(removal.text, "When you apply, 2 removed sites are signed out and their site data is deleted.")
        compare(rowIds(page), builtIns.concat(["ollama"]))
    }

    function test_settingsReorder() {
        var page = chatPage(addedSettings())
        partOf(rowOf(page, "user-0000beef"), "moveUp").clicked()
        compare(JSON.parse(page.cfg_chatSiteOrder),
                builtIns.concat(["user-0000beef", "user-3fa9c01b", "ollama"]))
        partOf(rowOf(page, "user-0000beef"), "moveDown").clicked()
        compare(page.cfg_chatSiteOrder, "", "the default order again")
        partOf(rowOf(page, "claude"), "moveDown").clicked()
        compare(JSON.parse(page.cfg_chatSiteOrder).slice(0, 2), ["chatgpt", "claude"])
        // Reorder changes no site.
        compare(page.cfg_chatUserSites, userSites([testCase.lechat, testCase.pi]))
        // Open first follows the order.
        compare(page.enabledIds, ["chatgpt", "claude", "user-3fa9c01b", "user-0000beef"])
    }

    // Built-in and Ollama addresses: written only on Save, only when valid.
    function test_settingsSaveWritesOnlyValidAddresses() {
        var page = chatPage({})
        page.openEditor("claude")
        var address = partOf(page, "editorAddress")
        compare(address.placeholderText, "https://claude.ai/new")
        address.text = "https://admin:1234@claude.example.org/"
        compare(page.cfg_chatCustomUrls, "{}", "never while typing")
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text, "Addresses with a user name or password aren't allowed.")
        compare(page.cfg_chatCustomUrls, "{}")
        address.text = "https://claude.example.org/"
        partOf(page, "editorSave").clicked()
        compare(page.cfg_chatCustomUrls, JSON.stringify({claude: "https://claude.example.org/"}))
        compare(partOf(rowOf(page, "claude"), "siteAddress").text, "claude.example.org")
        page.openEditor("claude")
        compare(partOf(page, "editorAddress").text, "https://claude.example.org/")
        partOf(page, "editorUseDefault").clicked()
        partOf(page, "editorSave").clicked()
        compare(page.cfg_chatCustomUrls, "{}")
        // Ollama.
        page.openEditor("ollama")
        address = partOf(page, "editorAddress")
        address.text = "http://192.168.1.2:11434"
        partOf(page, "editorSave").clicked()
        compare(partOf(page, "editorError").text, "Only this computer is allowed: 127.0.0.1, localhost or [::1].")
        compare(page.cfg_chatOllamaUrl, "http://127.0.0.1:11434")
        address.text = "http://[::1]:11434/"
        partOf(page, "editorSave").clicked()
        compare(page.cfg_chatOllamaUrl, "http://[::1]:11434")
    }

    // A new id is never one the page has seen or one still owing a delete.
    function test_settingsNewIdsAvoidOwedOnes() {
        var page = chatPage(addedSettings({chatPendingSiteClears: "user-00c0ffee"}))
        var id = page.newSiteId()
        verify(ChatSites.isUserSiteId(id))
        verify(["user-3fa9c01b", "user-0000beef", "user-00c0ffee"].indexOf(id) < 0)
        verify(page.seenUserSiteIds.indexOf(id) >= 0)
        verify(page.seenUserSiteIds.indexOf("user-3fa9c01b") >= 0)
    }

    // --- Settings → General: middle-click list and backups ----------------

    function test_settingsMiddleClickListsAddedSitesInOrder() {
        var page = pageWith(testCase.generalPageFile, addedSettings({
            chatSiteOrder: JSON.stringify(["user-0000beef", "claude"]), middleClickOpens: "user-0000beef"}))
        compare(page.middleClickChoices.map(function (choice) { return choice.value }),
                ["refresh", "usage", "ollama", "user-0000beef", "claude", "chatgpt", "grok", "gemini", "copilot",
                 "mscopilot", "local", "user-3fa9c01b"])
        compare(page.middleClickChoices[3].text, "Pi")
        compare(page.middleClickChoices[3].user, true)
        compare(generalPart(page, "middleClickChoice").currentValue, "user-0000beef")
    }

    function test_backupImportListsAddedSites() {
        var page = backupPage()
        page.cfg_chatUserSites = userSites([testCase.lechat])
        importing(page, {chatUserSites: userSites([testCase.pi]), popupSize: "large"})
        var label = generalPart(page, "backupAddressChanges")
        compare(label.visible, true)
        compare(label.textFormat, Text.PlainText)
        // Removed sites first, then added ones (round 2, SEC I-4).
        compare(label.text, ["This changes 2 chat sites or addresses:",
                             "Removes Le Chat and deletes its site data when you apply",
                             "Adds Pi (pi.ai)"].join("\n"))
    }

    // Replace sets both keys; a list without the applied sites warns.
    function test_backupApplySetsTheAddedSites() {
        var page = backupPage()
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat])
        page.cfg_chatUserSites = userSites([testCase.lechat])
        compare(generalPart(page, "removalWarning").visible, false)
        importing(page, {chatUserSites: userSites([testCase.pi]),
                         chatSiteOrder: JSON.stringify(["user-0000beef", "claude"]),
                         chatSites: JSON.stringify(["claude", "user-0000beef"]),
                         middleClickOpens: "user-3fa9c01b"})
        compare(page.backupPlan.dropped, 1, "an id the backup's own list doesn't have")
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        compare(page.cfg_chatUserSites, userSites([testCase.pi]))
        compare(page.cfg_chatSiteOrder, JSON.stringify(["user-0000beef", "claude"]))
        compare(page.cfg_chatSites, JSON.stringify(["claude", "user-0000beef"]))
        compare(page.cfg_middleClickOpens, "refresh")
        var removal = generalPart(page, "removalWarning")
        compare(removal.visible, true)
        compare(removal.textFormat, Text.PlainText)
        compare(removal.text, "When you apply, 1 removed site is signed out and its site data is deleted.")
    }

    function test_pagesDeclareTheSiteTableKeys_data() {
        return [{tag: "usage", file: testCase.usagePageFile}, {tag: "general", file: testCase.generalPageFile},
                {tag: "chat", file: testCase.chatPageFile}]
    }

    function test_pagesDeclareTheSiteTableKeys(data) {
        var page = load(data.file, {})
        compare(page.cfg_chatUserSites, "[]")
        compare(page.cfg_chatUserSitesDefault, "[]")
        compare(page.cfg_chatSiteOrder, "")
        compare(page.cfg_chatSiteOrderDefault, "")
        compare(Plasmoid.configuration.chatUserSites, "[]", "main.xml default")
        compare(Plasmoid.configuration.chatSiteOrder, "", "main.xml default")
    }

    // --- task 005 round 2 ----------------------------------------------------

    Component {
        id: keyCatcher
        Item {
            property int returns: 0
            property int enters: 0
            width: 900
            height: 700
            Keys.onReturnPressed: returns++
            Keys.onEnterPressed: enters++
        }
    }

    // REV M-1: Enter in an editor field saves that editor only; the
    // dialog's own Return (OK, which would apply everything) never sees it.
    function test_settingsEnterSavesOnlyTheEditor() {
        var catcher = createTemporaryObject(keyCatcher, testCase)
        var page = chatPage({chatSites: JSON.stringify(["claude"])})
        page.parent = catcher
        partOf(page, "addSite").clicked()
        var name = partOf(page, "editorName")
        var address = partOf(page, "editorAddress")
        name.text = "Bad"
        address.text = "http://10.0.0.1./"
        address.forceActiveFocus()
        tryVerify(function () { return address.activeFocus }, 3000)
        keyClick(Qt.Key_Return)
        compare(catcher.returns, 0, "OK never fires")
        compare(partOf(page, "editorError").visible, true)
        compare(partOf(page, "editorError").text,
                "Write the IP address as four numbers, like 192.168.1.20, or IPv6 in its short form, like [fd00::1].")
        compare(page.cfg_chatUserSites, "[]")
        keyClick(Qt.Key_Enter)
        compare(catcher.enters, 0, "keypad Enter too")
        // The name field as well; a valid value is saved, still no OK.
        address.text = "https://chat.mistral.ai/"
        name.forceActiveFocus()
        tryVerify(function () { return name.activeFocus }, 3000)
        keyClick(Qt.Key_Return)
        compare(catcher.returns, 0)
        compare(page.editingId, "")
        compare(ChatSites.parseUserSites(page.cfg_chatUserSites).sites[0].name, "Bad")
        // A built-in's address field too.
        page.openEditor("claude")
        var builtIn = partOf(page, "editorAddress")
        builtIn.text = "https://user@claude.example.org/"
        builtIn.forceActiveFocus()
        tryVerify(function () { return builtIn.activeFocus }, 3000)
        keyClick(Qt.Key_Return)
        compare(catcher.returns, 0)
        compare(page.cfg_chatCustomUrls, "{}")
    }

    readonly property string damagedList: JSON.stringify([
        {id: "user-3fa9c01b", name: "Le Chat", url: "https://chat.mistral.ai/chat"},
        {id: "user-00c0ffee", name: "NAS", url: "http://10.0.0.5/", local_kind: "private"}
    ])

    // SEC M-2 / REV L-1: a list this version can't read whole can't be
    // changed here, so no write can drop the unreadable entry.
    function test_settingsDamagedListIsLocked() {
        var page = chatPage({chatUserSites: damagedList,
                             chatSites: JSON.stringify(["claude", "user-3fa9c01b", "user-00c0ffee"])})
        verify(!page.userSitesReadable)
        var message = partOf(page, "damagedSites")
        compare(message.visible, true)
        compare(message.textFormat, Text.PlainText)
        compare(partOf(page, "addSite").enabled, false)
        var row = rowOf(page, "user-3fa9c01b")
        verify(row !== null, "the readable entry still shows")
        ;["editSite", "removeSite", "moveUp", "moveDown"].forEach(function (name) {
            compare(partOf(row, name).enabled, false, name)
        })
        compare(partOf(rowOf(page, "claude"), "editSite").enabled, true, "built-ins stay editable")
        compare(page.saveUserSite("new", "Pi", "https://pi.ai/"), "damaged")
        compare(page.saveUserSite("user-3fa9c01b", "Mistral", "https://chat.mistral.ai/chat"), "damaged")
        page.removeUserSite("user-3fa9c01b")
        page.moveSite("user-3fa9c01b", 1)
        compare(page.cfg_chatUserSites, damagedList, "never rewritten")
        compare(page.cfg_chatSiteOrder, "")
        // Built-in changes still work and keep the unreadable id on.
        compare(page.saveCustomUrl("claude", "https://claude.example.org/"), "")
        page.setEnabled("chatgpt", true)
        compare(JSON.parse(page.cfg_chatSites), ["claude", "chatgpt", "user-3fa9c01b", "user-00c0ffee"])
        compare(partOf(page, "removalWarning").visible, false)
        // A write elsewhere (a backup Replace) that drops it: counted.
        page.cfg_chatUserSites = userSites([testCase.lechat])
        var removal = partOf(page, "removalWarning")
        compare(removal.visible, true)
        compare(removal.text, "When you apply, 1 removed site is signed out and its site data is deleted.")
        page.cfg_chatUserSites = "[]"
        compare(removal.text, "When you apply, 2 removed sites are signed out and their site data is deleted.")
    }

    function test_generalWarningCountsUnreadableEntries() {
        var page = backupPage()
        Plasmoid.configuration.chatUserSites = damagedList
        page.cfg_chatUserSites = damagedList
        compare(generalPart(page, "removalWarning").visible, false)
        importing(page, {chatUserSites: userSites([testCase.lechat])})
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        var removal = generalPart(page, "removalWarning")
        compare(removal.visible, true)
        compare(removal.text, "When you apply, 1 removed site is signed out and its site data is deleted.")
    }

    // Popups (tooltips) hang in `data`, not `children`.
    function inData(item, objectName) {
        if (!item)
            return null
        if (item.objectName === objectName)
            return item
        var lists = [item.data || [], item.children || []]
        for (var at = 0; at < lists.length; at++) {
            for (var index = 0; index < lists[at].length; index++) {
                var found = inData(lists[at][index], objectName)
                if (found)
                    return found
            }
        }
        return item.contentItem && item.contentItem !== item ? inData(item.contentItem, objectName) : null
    }

    // SEC L-1: the address tooltip never reads an address as markup.
    function test_settingsAddressTooltipIsPlainText() {
        var rich = "https://claude.example.org/<h1>big</h1>&amp;"
        verify(ChatSites.validateCustomUrl("claude", rich).ok, "a custom address may hold < > &")
        var page = chatPage({chatCustomUrls: JSON.stringify({claude: rich})})
        var tip = inData(rowOf(page, "claude"), "siteAddressTip")
        verify(tip !== null, "the address tooltip")
        compare(tip.text, rich)
        compare(tip.contentItem.objectName, "plainToolTipText")
        compare(tip.contentItem.textFormat, Text.PlainText)
        compare(tip.contentItem.text, rich)
        // Every tooltip naming a site is plain too.
        var edit = inData(partOf(rowOf(page, "claude"), "editSite"), "plainToolTipText")
        verify(edit !== null)
        compare(edit.textFormat, Text.PlainText)
    }

    readonly property var lechatMoved: ({id: "user-3fa9c01b", name: "Le Chat", url: "https://other.example.org/chat"})

    // SEC L-2: the same id on another host is another site: removed (its
    // data deleted) and shown again with a new profile.
    function test_movedSiteIsRemovedThenAdded() {
        var main = loadMain(addedSettings())
        var removed = []
        main.chatUserSitesRemoved.connect(function (ids) { removed.push(ids) })
        // Same host: nothing.
        Plasmoid.configuration.chatUserSites = userSites([
            {id: "user-3fa9c01b", name: "Mistral", url: "https://chat.mistral.ai/other"}, testCase.pi])
        compare(removed, [])
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechatMoved, testCase.pi])
        compare(removed, [["user-3fa9c01b"]])
        compare(main.chatSiteIds, ["claude", "chatgpt", "user-3fa9c01b", "user-0000beef"], "still a site")
        compare(main.chatUserSiteHostsSeen, {"user-3fa9c01b": "other.example.org", "user-0000beef": "pi.ai"})
        // Also when the rest of the value can't be read: the moved entry
        // itself is readable before and after.
        Plasmoid.configuration.chatUserSites = JSON.stringify([testCase.lechat,
            Object.assign({local: true}, testCase.pi)])
        compare(removed, [["user-3fa9c01b"], ["user-3fa9c01b"]])
        compare(main.chatUserSiteIdsSeen, ["user-3fa9c01b", "user-0000beef"], "a damaged read removes nothing else")
    }

    function test_movedSiteWithSavedSignInsIsDeletedBeforeItsNextPrepare() {
        var main = unlockedMain(addedSettings(), false, knownWithAdded)
        var generation = main.chatGeneration
        main.chatSiteId = "user-3fa9c01b"
        main.chatSiteWanted("user-3fa9c01b")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites user-3fa9c01b"))
        compare(main.chatReadySites, ["claude", "user-3fa9c01b"])
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechatMoved, testCase.pi])
        compare(Plasmoid.configuration.chatPendingSiteClears, "user-3fa9c01b")
        compare(main.chatReadySites, ["claude"], "its old folder no longer counts")
        tryVerify(function () { return main.chatOp === "wait" }, 3000)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site user-3fa9c01b"))
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        // Shown again: a new folder, made after the delete.
        main.chatSiteWanted("user-3fa9c01b")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites user-3fa9c01b"))
        compare(main.chatKnownSites, knownWithAdded, "the id itself stays")
    }

    // SEC L-2 on import: shown as Removes and Adds, applied with a new id.
    function test_backupMovedSiteIsRemovedAndAdded() {
        var page = backupPage()
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat])
        page.cfg_chatUserSites = userSites([testCase.lechat])
        importing(page, {chatUserSites: userSites([testCase.lechatMoved]),
                         chatSites: JSON.stringify(["claude", "user-3fa9c01b"])})
        compare(generalPart(page, "backupAddressChanges").text,
                ["This changes 2 chat sites or addresses:",
                 "Removes Le Chat and deletes its site data when you apply",
                 "Adds Le Chat (other.example.org)"].join("\n"))
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        var sites = ChatSites.parseUserSites(page.cfg_chatUserSites).sites
        compare(sites.length, 1)
        verify(sites[0].id !== "user-3fa9c01b" && ChatSites.isUserSiteId(sites[0].id))
        compare(sites[0].url, testCase.lechatMoved.url)
        compare(JSON.parse(page.cfg_chatSites), ["claude", sites[0].id])
        compare(generalPart(page, "removalWarning").visible, true)
    }

    // SEC INFO-3: an add shows a port that isn't the scheme's default.
    function test_backupAddsShowANonDefaultPort() {
        var page = backupPage()
        Plasmoid.configuration.chatUserSites = "[]"
        page.cfg_chatUserSites = "[]"
        importing(page, {chatUserSites: userSites([
            {id: "user-0000a001", name: "NAS", url: "http://192.168.77.10:3000/"},
            {id: "user-0000a002", name: "V6", url: "http://[fd00:77::10]:80/"},
            {id: "user-0000a003", name: "Secure", url: "https://10.0.0.5:8443/"},
            {id: "user-0000a004", name: "Plain", url: "https://chat.example.org:443/x"}])})
        compare(generalPart(page, "backupAddressChanges").text,
                ["This changes 4 chat sites or addresses:",
                 "Adds NAS (192.168.77.10:3000, not encrypted)",
                 "Adds V6 ([fd00:77::10], not encrypted)",
                 "Adds Secure (10.0.0.5:8443)",
                 "Adds Plain (chat.example.org)"].join("\n"))
    }

    // Task 006: an http add says "not encrypted".
    function test_importSaysNotEncryptedForHttpAdds() {
        var page = backupPage()
        var lines = page.addressChangeText([
            {kind: "add", id: "user-0000a001", name: "NAS", host: "192.168.77.10", http: true},
            {kind: "add", id: "user-0000a002", name: "Safe", host: "10.0.0.5", http: false},
            {kind: "add", id: "user-0000a003", name: "Old", host: "a.example"}
        ]).split("\n")
        compare(lines.slice(1), ["Adds NAS (192.168.77.10, not encrypted)", "Adds Safe (10.0.0.5)",
                                 "Adds Old (a.example)"])
    }

    // Another host, and a new name: the question shows where the address now
    // leads, port and plain http included, and names both names.
    function test_backupImportShowsNewHostAndNewName() {
        var page = backupPage()
        var before = [{id: "user-0000a001", name: "NAS chat", url: "http://192.168.1.5/"},
                      {id: "user-0000a002", name: "Work AI", url: "https://ai.example/"}]
        Plasmoid.configuration.chatUserSites = userSites(before)
        page.cfg_chatUserSites = userSites(before)
        page.cfg_chatOllamaUrl = "http://127.0.0.1:11434"
        // Two long hosts that are shown alike are still two hosts.
        var end = "a".repeat(50) + ".host.example"
        var longHost = function (first) { return "https://" + first.repeat(60) + "." + end + "/x" }
        page.cfg_chatCustomUrls = JSON.stringify({claude: longHost("b")})
        importing(page, {chatCustomUrls: JSON.stringify({claude: longHost("c")}),
                         chatUserSites: userSites([
                             {id: "user-0000a001", name: "Work AI", url: "http://192.168.1.5/"},
                             {id: "user-0000a002", name: "NAS chat", url: "https://ai.example/"}]),
                         chatOllamaUrl: "http://[::1]:11434"})
        compare(generalPart(page, "backupAddressChanges").text,
                ["This changes 4 chat sites or addresses:",
                 "Renames \"NAS chat\" to \"Work AI\"",
                 "Renames \"Work AI\" to \"NAS chat\"",
                 "Claude: \u2026" + end + " \u2192 \u2026" + end,
                 "Ollama: http://127.0.0.1:11434 \u2192 http://[::1]:11434"].join("\n"))
    }

    // Each rename has its line: after the removed and added sites, before the
    // addresses, never cut and not counted among the rest.
    function test_importListsEveryRename() {
        var page = backupPage()
        var changes = []
        for (var index = 0; index < 10; index++)
            changes.push({id: "claude", from: "a.example", to: "b.example"})
        for (var renamed = 0; renamed < 12; renamed++)
            changes.push({kind: "rename", id: "user-0000000" + renamed.toString(16),
                          from: "Old " + renamed, to: "New " + renamed})
        changes.push({kind: "add", id: "user-10000000", name: "Fresh", host: "s.example"})
        changes.push({kind: "remove", id: "user-10000001", name: "Gone"})
        var lines = page.addressChangeText(changes).split("\n")
        compare(lines[1], "Removes Gone and deletes its site data when you apply")
        compare(lines[2], "Adds Fresh (s.example)")
        compare(lines[3], "Renames \"Old 0\" to \"New 0\"")
        compare(lines[14], "Renames \"Old 11\" to \"New 11\"")
        compare(lines.slice(15, 23).every(function (line) { return line.indexOf("Claude: ") === 0 }), true)
        compare(lines[23], "\u2026and 2 more.")
        compare(lines.length, 24)
    }

    // SEC I-4: every added and removed site is listed, first; only the
    // address changes are capped.
    function test_importListsEverySiteChangeFirst() {
        var page = backupPage()
        var changes = []
        for (var index = 0; index < 10; index++)
            changes.push({id: "claude", from: "https://a.example.org/", to: "https://b.example.org/"})
        for (var add = 0; add < 12; add++)
            changes.push({kind: "add", id: "user-0000000" + add.toString(16), name: "Site " + add, host: "s.example"})
        for (var gone = 0; gone < 3; gone++)
            changes.push({kind: "remove", id: "user-1000000" + gone, name: "Old " + gone})
        var lines = page.addressChangeText(changes).split("\n")
        compare(lines[0], "This changes 25 chat sites or addresses:")
        compare(lines.slice(1, 4), ["Removes Old 0 and deletes its site data when you apply",
                                    "Removes Old 1 and deletes its site data when you apply",
                                    "Removes Old 2 and deletes its site data when you apply"])
        compare(lines[4], "Adds Site 0 (s.example)")
        compare(lines[15], "Adds Site 11 (s.example)")
        compare(lines.slice(16, 24).every(function (line) { return line.indexOf("Claude: ") === 0 }), true)
        compare(lines[24], "…and 2 more.")
        compare(lines.length, 25)
    }

    // N-3: every row of the middle-click list keeps the icon's room.
    function test_settingsMiddleClickRowsLineUp() {
        var page = pageWith(testCase.generalPageFile, addedSettings())
        var combo = generalPart(page, "middleClickChoice")
        combo.popup.open()
        var slots = []
        tryVerify(function () {
            slots = allNamed(combo.popup.contentItem, "middleClickIcon")
            return slots.length === page.middleClickChoices.length
        }, 3000, "an icon slot in every row")
        slots.forEach(function (slot) {
            compare(slot.width, Kirigami.Units.iconSizes.small)
            compare(slot.visible, true)
        })
        combo.popup.close()
    }

    // N-2: the editor's fields end before the actions column.
    function test_settingsEditorLeavesTheActionsColumn() {
        var page = chatPage({})
        verify(page.actionsColumnWidth > 0)
        compare(page.actionsColumnWidth, allNamed(rowOf(page, "claude"), "moveUp")[0].parent.implicitWidth)
        page.openEditor("claude")
        var address = partOf(page, "editorAddress")
        var right = address.mapToItem(page, address.width, 0).x
        var actions = partOf(rowOf(page, "claude"), "moveUp").mapToItem(page, 0, 0).x
        verify(right <= actions, right + " <= " + actions)
    }

    // Round 2c (1): a move through a damaged value is still a move. The
    // damaged read keeps the last known host of the entry it can't read.
    function test_movedSiteThroughADamagedValueIsStillMoved() {
        var main = loadMain(addedSettings())
        var removed = []
        main.chatUserSitesRemoved.connect(function (ids) { removed.push(ids) })
        // Le Chat unreadable for one read: nothing removed, its host kept.
        Plasmoid.configuration.chatUserSites = JSON.stringify([Object.assign({local: true}, testCase.lechat),
                                                              testCase.pi])
        compare(removed, [])
        compare(main.chatUserSiteHostsSeen, {"user-3fa9c01b": "chat.mistral.ai", "user-0000beef": "pi.ai"})
        // Back, on another host: moved.
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechatMoved, testCase.pi])
        compare(removed, [["user-3fa9c01b"]])
        compare(main.chatUserSiteHostsSeen, {"user-3fa9c01b": "other.example.org", "user-0000beef": "pi.ai"})
        // Back on its own host after a damaged read: not moved.
        Plasmoid.configuration.chatUserSites = "[{"
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechatMoved, testCase.pi])
        compare(removed, [["user-3fa9c01b"]])
        // An ok read without the id forgets its host.
        Plasmoid.configuration.chatUserSites = userSites([testCase.pi])
        compare(main.chatUserSiteHostsSeen, {"user-0000beef": "pi.ai"})
    }

    // Round 2c (2): a move on a damaged read prunes only the moved site's
    // zoom, never that of the entries the read can't see.
    function test_movedSiteOnADamagedReadPrunesOnlyItsZoom() {
        var zoom = JSON.stringify({claude: 1.25, "user-0000beef": 0.8, "user-3fa9c01b": 1.5})
        var main = loadMain(addedSettings({chatSiteZoom: zoom}))
        // Le Chat moved; Pi unreadable in the same value.
        Plasmoid.configuration.chatUserSites = JSON.stringify([testCase.lechatMoved,
                                                              Object.assign({icon: "x"}, testCase.pi)])
        compare(main.chatZoom, {claude: 1.25, "user-0000beef": 0.8})
        tryVerify(function () {
            return Plasmoid.configuration.chatSiteZoom === JSON.stringify({claude: 1.25, "user-0000beef": 0.8})
        }, 3000)
    }

    // --- task 005 round 3 ----------------------------------------------------

    function checkFollowsTheSetting(page, siteId) {
        var box = partOf(rowOf(page, siteId), "siteOn")
        compare(box.checked, page.enabledIds.indexOf(siteId) >= 0, siteId + "'s checkbox")
        return box
    }

    // R2-M1: a readable added site turns off and on like any other.
    // (click(): the row lies outside the test window; it toggles and
    // emits toggled as a user click does.)
    function test_settingsAddedSiteTurnsOff() {
        var page = chatPage(addedSettings())
        var box = partOf(rowOf(page, "user-3fa9c01b"), "siteOn")
        compare(box.checked, true)
        box.click()
        compare(JSON.parse(page.cfg_chatSites), ["claude", "chatgpt", "user-0000beef"])
        compare(page.enabledIds.indexOf("user-3fa9c01b"), -1)
        checkFollowsTheSetting(page, "user-3fa9c01b")
        box.click()
        compare(JSON.parse(page.cfg_chatSites), ["claude", "chatgpt", "user-3fa9c01b", "user-0000beef"])
        checkFollowsTheSetting(page, "user-3fa9c01b")
    }

    // R2-M1 with a damaged list: the unreadable id stays, the readable one
    // can be turned off.
    function test_settingsDamagedListAddedSiteTurnsOff() {
        var page = chatPage({chatUserSites: damagedList,
                             chatSites: JSON.stringify(["claude", "user-3fa9c01b", "user-00c0ffee"])})
        verify(!page.userSitesReadable)
        var box = partOf(rowOf(page, "user-3fa9c01b"), "siteOn")
        box.click()
        compare(JSON.parse(page.cfg_chatSites), ["claude", "user-00c0ffee"])
        checkFollowsTheSetting(page, "user-3fa9c01b")
        // Only the unreadable id left on: Open first stays as it was.
        page.setEnabled("claude", false)
        compare(JSON.parse(page.cfg_chatSites), ["user-00c0ffee"])
        compare(page.cfg_chatDefaultSite, "claude")
        compare(page.cfg_chatUserSites, damagedList, "never rewritten")
    }

    readonly property var piEvil: ({id: "user-0000beef", name: "Pi", url: "https://evil.example/"})

    // SEC L-2b at runtime. An unreadable entry whose url still parses keeps
    // that host: back on the same host it keeps its data, on another host it
    // is moved. An unreadable entry with no host at all is moved once it is
    // readable. An unreadable or absent id is never removed.
    function test_unreadableEntryKeepsTheHostItsUrlNames() {
        var main = loadMain(addedSettings({chatUserSites: JSON.stringify([testCase.lechat,
            Object.assign({local: true}, testCase.pi)])}))
        compare(main.chatUserSiteHostsSeen, {"user-3fa9c01b": "chat.mistral.ai", "user-0000beef": "pi.ai"})
        compare(main.chatUserSiteUnreadableSeen, [])
        var removed = []
        main.chatUserSitesRemoved.connect(function (ids) { removed.push(ids) })
        // Readable again on its own host (a downgrade and upgrade): kept.
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat, testCase.pi])
        compare(removed, [])
        // Unreadable again, then back on another host: moved.
        Plasmoid.configuration.chatUserSites = JSON.stringify([testCase.lechat,
            Object.assign({icon: "x"}, testCase.pi)])
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat, testCase.piEvil])
        compare(removed, [["user-0000beef"]])
    }

    // The host known from before wins over the one an unreadable entry
    // names, so a move made while it was unreadable is still seen.
    function test_moveWhileUnreadableIsStillSeen() {
        var main = loadMain(addedSettings())
        var removed = []
        main.chatUserSitesRemoved.connect(function (ids) { removed.push(ids) })
        Plasmoid.configuration.chatUserSites = JSON.stringify([testCase.lechat,
            Object.assign({icon: "x"}, testCase.piEvil)])
        compare(main.chatUserSiteHostsSeen["user-0000beef"], "pi.ai")
        compare(removed, [])
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat, testCase.piEvil])
        compare(removed, [["user-0000beef"]])
    }

    // No host at all (its url can't be read): moved once readable.
    function test_unreadableEntryWithoutAHostComesBackAsAnotherSite() {
        var main = loadMain(addedSettings({chatUserSites: JSON.stringify([testCase.lechat,
            {id: "user-0000beef", name: "Pi", url: 7}])}))
        compare(main.chatUserSiteUnreadableSeen, ["user-0000beef"])
        var removed = []
        main.chatUserSitesRemoved.connect(function (ids) { removed.push(ids) })
        Plasmoid.configuration.chatUserSites = "[{"
        compare(removed, [])
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat, testCase.pi])
        compare(removed, [["user-0000beef"]])
        compare(main.chatUserSiteUnreadableSeen, [])
        compare(main.chatSiteIds.indexOf("user-0000beef") >= 0, true, "still a site, with a new profile")
    }

    // The review's harness proof: with saved sign-ins its old folder is
    // owed a delete and deleted before it is prepared again.
    function test_unreadableSinceStartWithSavedSignInsIsDeleted() {
        var damaged = JSON.stringify([testCase.lechat, Object.assign({local: true}, testCase.pi)])
        var main = loadMain(addedSettings({chatSignInStorage: "encrypted", chatUserSites: damaged}))
        var generation = main.chatGeneration
        main.chatStorageRequest("open")
        expectStorage(main, "--vault status", testCase.unlockedReply)
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites claude"))
        expectStorage(main, webData("remove", " --keep " + generation))
        Plasmoid.configuration.chatUserSites = userSites([testCase.lechat, testCase.piEvil])
        compare(Plasmoid.configuration.chatPendingSiteClears, "user-0000beef")
        tryVerify(function () { return main.chatOp === "wait" || main.chatOp === "remove-site" }, 3000)
        expectStorage(main, webData("remove-site", " --generation " + generation + " --site user-0000beef"))
        compare(Plasmoid.configuration.chatPendingSiteClears, "")
        main.chatSiteId = "user-0000beef"
        main.chatSiteWanted("user-0000beef")
        expectStorage(main, webData("prepare", " --generation " + generation + " --sites user-0000beef"))
    }

    // The review's import proof: an unreadable applied entry restored on
    // another host is added with a new id; the old one is warned about.
    function test_backupUnreadableEntryIsRenewed() {
        var damaged = JSON.stringify([testCase.lechat, Object.assign({local: true}, testCase.pi)])
        var page = backupPage()
        Plasmoid.configuration.chatUserSites = damaged
        page.cfg_chatUserSites = damaged
        importing(page, {chatUserSites: userSites([testCase.lechat, testCase.piEvil])})
        compare(generalPart(page, "backupAddressChanges").text,
                ["This changes 1 chat site or address:", "Adds Pi (evil.example)"].join("\n"))
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        var sites = ChatSites.parseUserSites(page.cfg_chatUserSites).sites
        compare(sites.length, 2)
        compare(sites[0], testCase.lechat)
        verify(sites[1].id !== "user-0000beef" && ChatSites.isUserSiteId(sites[1].id))
        var removal = generalPart(page, "removalWarning")
        compare(removal.visible, true)
        compare(removal.text, "When you apply, 1 removed site is signed out and its site data is deleted.")
    }

    // The same host the unreadable entry names: it keeps its id and data.
    function test_backupUnreadableEntryOnItsOwnHostKeepsItsId() {
        var damaged = JSON.stringify([testCase.lechat, Object.assign({local: true}, testCase.pi)])
        var page = backupPage()
        Plasmoid.configuration.chatUserSites = damaged
        page.cfg_chatUserSites = damaged
        importing(page, {chatUserSites: userSites([testCase.lechat, testCase.pi])})
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        compare(page.cfg_chatUserSites, userSites([testCase.lechat, testCase.pi]))
        compare(generalPart(page, "removalWarning").visible, false)
    }

    // No host at all: renewed whatever the backup's host.
    function test_backupUnreadableEntryWithoutAHostIsRenewed() {
        var damaged = JSON.stringify([testCase.lechat, {id: "user-0000beef", name: "Pi", url: 7}])
        var page = backupPage()
        Plasmoid.configuration.chatUserSites = damaged
        page.cfg_chatUserSites = damaged
        importing(page, {chatUserSites: userSites([testCase.lechat, testCase.pi])})
        generalPart(page, "backupImportConfirm").actions[0].trigger()
        var sites = ChatSites.parseUserSites(page.cfg_chatUserSites).sites
        verify(sites[1].id !== "user-0000beef" && ChatSites.isUserSiteId(sites[1].id))
        compare(sites[1].url, testCase.pi.url)
    }

    // 013 build-10 O1: a folder deleted from Settings while the popup stays
    // open (the app's window never collapses) must reach the Chat tab: the
    // known state is read again when the Chat tab is shown again.
    function test_chatTabShownAgainReadsTheFolderState() {
        var main = loadMain({chatSignInStorage: "encrypted", chatSites: JSON.stringify(["claude"]),
                             showUsageTab: true, showChatTab: true, popupDefaultTab: "chat"})
        main.popupTab = "usage"
        main.chatFinish("status", {ok: true, state: "locked", missing: []})
        tryCompare(main, "chatOp", "")
        compare(main.chatVaultState, "locked")
        compare(main.chatQueue, [])
        main.popupTab = "chat"
        tryCompare(main, "chatOp", "status")
    }

    function test_chatTabShownAgainWithoutAStateAsksNothingExtra() {
        var main = loadMain({chatSignInStorage: "memory", chatSites: JSON.stringify(["claude"]),
                             showUsageTab: true, showChatTab: true, popupDefaultTab: "chat"})
        main.popupTab = "usage"
        wait(50)
        main.popupTab = "chat"
        wait(50)
        compare(main.chatOp, "")
        compare(main.chatQueue, [])
    }

    // 013 build-10 O1 (rest): Settings closing says the folder may have
    // changed; the known state is read again.
    function test_vaultMayHaveChangedReadsTheState() {
        var main = loadMain({chatSignInStorage: "encrypted", chatSites: JSON.stringify(["claude"]),
                             showUsageTab: true, showChatTab: true, popupDefaultTab: "chat"})
        main.chatFinish("status", {ok: true, state: "locked", missing: []})
        tryCompare(main, "chatOp", "")
        main.vaultMayHaveChanged()
        tryCompare(main, "chatOp", "status")
    }

    // 013 review S1: a status already running must not swallow the re-read
    // after Settings closes (it may carry the pre-delete answer).
    function test_vaultMayHaveChangedQueuesFreshWhileAStatusRuns() {
        var main = loadMain({chatSignInStorage: "encrypted", chatSites: JSON.stringify(["claude"]),
                             showUsageTab: true, showChatTab: true, popupDefaultTab: "chat"})
        main.chatFinish("status", {ok: true, state: "locked", missing: []})
        tryCompare(main, "chatOp", "")
        main.chatEnqueue(["status"], true)
        tryCompare(main, "chatOp", "status")
        main.vaultMayHaveChanged()
        compare(main.chatQueue, ["status"])
    }

    // An Unlock on a folder deleted meanwhile: the card is Create, quiet.
    function test_unlockOnAnAbsentFolderShowsTheCreateCard() {
        var main = loadMain({chatSignInStorage: "encrypted", chatSites: JSON.stringify(["claude"]),
                             showUsageTab: true, showChatTab: true, popupDefaultTab: "chat"})
        main.chatFinish("status", {ok: true, state: "locked", missing: []})
        tryCompare(main, "chatOp", "")
        main.chatFinish("unlock", {ok: false, error: "absent"})
        main.chatFinish("status", {ok: true, state: "absent", missing: []})
        compare(main.chatCard.view, "create")
        compare(main.chatCard.message, "")
    }

    // --- Stay signed in: the drawn choice is the page's value ------------

    // The first item below item that test accepts, or null.
    function findItem(item, test, seen) {
        seen = seen || []
        if (!item || seen.indexOf(item) >= 0)
            return null
        seen.push(item)
        if (test(item))
            return item
        var kids = (item.data || []).length ? item.data : item.children || []
        for (var index = 0; index < kids.length; index++) {
            var found = findItem(kids[index], test, seen)
            if (found)
                return found
        }
        return item.contentItem ? findItem(item.contentItem, test, seen) : null
    }

    function stayRadio(page, text) {
        var found = findItem(page, function (item) { return item.text === text && item.autoExclusive !== undefined })
        verify(found, text)
        return found
    }

    function stayShown(page) {
        return (stayRadio(page, "Off").checked ? "Off" : "") + (stayRadio(page, "Encrypted").checked ? "Encrypted" : "")
    }

    function pressStay(page, text) {
        var button = stayRadio(page, text)
        button.forceActiveFocus()
        verify(button.activeFocus, "focus")
        keyClick(Qt.Key_Space)
    }

    // The page as the dialog opens it: the value is there from the start.
    function stayPage(mode) {
        verify(Plasmoid.loadSchema(testCase.schema), "main.xml is readable")
        Plasmoid.configuration.chatSignInStorage = mode
        var component = Qt.createComponent(testCase.generalPageFile)
        compare(component.status, Component.Ready, component.errorString())
        var page = createTemporaryObject(component, testCase, {cfg_chatSignInStorage: mode})
        verify(page, "created")
        wait(0)
        return page
    }

    // The "Turn off Stay signed in?" message's two actions.
    function stayQuestion(page) {
        var found = findItem(page, function (item) {
            return item.actions !== undefined && item.actions.length === 2
                && item.actions[0].text === "Turn off and delete"
        })
        verify(found, "question")
        return found
    }

    function test_stayChoiceFollowsTheKeyboard() {
        var page = stayPage("memory")
        compare(stayShown(page), "Off")
        pressStay(page, "Encrypted")
        compare(page.cfg_chatSignInStorage, "encrypted")
        compare(stayShown(page), "Encrypted")
        pressStay(page, "Off")
        compare(page.cfg_chatSignInStorage, "memory")
        compare(stayShown(page), "Off")
    }

    function test_stayChoiceAfterTheTurnOffQuestion() {
        var page = stayPage("encrypted")
        compare(stayShown(page), "Encrypted")
        pressStay(page, "Off")
        compare(stayShown(page), "Encrypted", "while asking")
        stayQuestion(page).actions[0].trigger()
        compare(page.cfg_chatSignInStorage, "memory")
        compare(stayShown(page), "Off")
    }

    function test_stayChoiceFollowsAValueSetFromOutside() {
        var page = stayPage("memory")
        page.cfg_chatSignInStorage = "encrypted"
        compare(stayShown(page), "Encrypted")
        page.cfg_chatSignInStorage = page.cfg_chatSignInStorageDefault
        compare(stayShown(page), "Off")
    }

    // Apply or OK stores the page's value while it stays open: turning it off
    // then deletes a folder again, so it asks again, also after Cancel.
    function test_stayTurnOffAsksAfterApply() {
        var page = stayPage("memory")
        pressStay(page, "Encrypted")
        applyPage(page)
        compare(Plasmoid.configuration.chatSignInStorage, "encrypted")
        for (var round = 0; round < 2; round++) {
            pressStay(page, "Off")
            var question = stayQuestion(page)
            compare(page.confirmingOff, true, "asked")
            compare(page.cfg_chatSignInStorage, "encrypted", "nothing changes before the answer")
            compare(stayShown(page), "Encrypted")
            question.actions[1].trigger()
            compare(page.confirmingOff, false)
        }
    }

    // Nothing was applied, so there is nothing to delete and no question.
    function test_stayTurnOffWithoutApplyDoesNotAsk() {
        var page = stayPage("memory")
        pressStay(page, "Encrypted")
        pressStay(page, "Off")
        compare(page.confirmingOff, false)
        compare(page.cfg_chatSignInStorage, "memory")
    }

    // An Apply that failed to store (saveConfig ran, the value didn't): the
    // folder is still there, so choosing Off later asks.
    function test_stayTurnOffAsksAfterAFailedApply_data() {
        return [{tag: "of Off", opened: "encrypted"}, {tag: "of Encrypted", opened: "memory"}]
    }

    function test_stayTurnOffAsksAfterAFailedApply(data) {
        var page = stayPage(data.opened)
        if (data.opened === "encrypted") {
            pressStay(page, "Off")
            stayQuestion(page).actions[0].trigger()
        } else {
            pressStay(page, "Encrypted")
        }
        page.saveConfig()
        if (data.opened === "encrypted")
            pressStay(page, "Encrypted")
        pressStay(page, "Off")
        compare(page.confirmingOff, true)
        compare(page.cfg_chatSignInStorage, "encrypted")
    }
}
