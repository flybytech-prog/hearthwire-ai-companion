import QtQuick
import Quickshell
import Quickshell.Io
import "BarLogic.js" as BarLogic

// Hearthwire usage bar widget (task 015, phase P).
// Reads one file, the bar file the Hearthwire helper writes, and shows its
// text with a colour for its class and its tooltip on hover. No click action,
// no commands, no network, no writes. Everything shown is plain text.
Item {
    id: root

    // Injected by the Omarchy shell at load time.
    property var bar: null
    property string moduleName: ""
    property var settings: null

    // The clock the staleness check uses; the timer below moves it on.
    property double nowMs: Date.now()
    property string content: ""
    readonly property var view: BarLogic.evaluate(content, nowMs)
    readonly property string barPath: BarLogic.barFilePath(Quickshell.env("HOME"), Quickshell.env("XDG_STATE_HOME"))

    implicitWidth: label.implicitWidth + 8
    implicitHeight: root.bar ? root.bar.barSize : 26

    // Known limit (L1): FileView loads the whole file before BarLogic checks the 4 KiB cap.
    // The helper writes at most 4 KiB into a 0700 folder; only the same user could plant a
    // huge file or a link, which gains nothing they do not already have.
    FileView {
        id: file
        path: root.barPath
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            root.nowMs = Date.now()
            root.content = text()
        }
        onLoadFailed: {
            root.nowMs = Date.now()
            root.content = ""
        }
    }

    Timer {
        interval: BarLogic.reloadInterval(root.view.state)
        running: true
        repeat: true
        onTriggered: {
            root.nowMs = Date.now()
            file.reload()
        }
    }

    Text {
        id: label
        anchors.centerIn: parent
        text: root.view.text
        textFormat: Text.PlainText
        color: BarLogic.colorFor(root.view.role, root.bar)
        opacity: BarLogic.opacityFor(root.view.role)
        font.family: root.bar ? root.bar.fontFamily : ""
        font.pixelSize: 12
    }

    HoverHandler {
        id: hover
        onHoveredChanged: {
            if (!root.bar) return
            if (hovered) root.bar.showTooltip(root, root.view.tooltip)
            else root.bar.hideTooltip(root)
        }
    }
}
