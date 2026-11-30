// The hearthwire-askpass window (task 013 P2, Askpass.h). Title and prompt
// are plain text. The passphrase field never gives its text away: it is a
// password field (no copy, no cut), its context menu is off, the copy and
// cut keys do nothing, and input methods are told it is sensitive. Paste
// into it works. OK (or Enter) hands the text to askpass.accept(), which
// refuses it inline or writes it and ends the program; Cancel, Escape and
// closing the window cancel.
import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Layouts

ApplicationWindow {
    id: window

    // Askpass.h; made by the program, never by QML.
    required property AskpassDialog askpass

    property string problem: ""
    property bool done: false

    title: window.askpass.title
    flags: Qt.Dialog
    visible: true
    readonly property int fittedHeight: Math.ceil(column.implicitHeight) + 2 * column.anchors.margins

    width: 460
    height: window.fittedHeight
    minimumWidth: 360
    minimumHeight: window.fittedHeight

    Material.theme: window.askpass.dark ? Material.Dark : Material.Light
    Material.accent: window.askpass.accent
    Material.background: window.askpass.background
    Material.foreground: window.askpass.foreground

    // Problem codes of AskpassDialog.accept() (Askpass::Problem).
    function problemText(code: int): string {
        switch (code) {
        case 1: return qsTr("Enter a passphrase.")
        case 2: return qsTr("The passphrase is too long (at most 1024 bytes).")
        case 3: return qsTr("The passphrase can't contain a line break or a NUL character.")
        case 4: return qsTr("The two passphrases don't match.")
        default: return ""
        }
    }

    function clearFields() {
        passphraseField.clear()
        repeatField.clear()
    }

    function submit() {
        if (window.done)
            return
        const repeat = window.askpass.newPassword ? repeatField.text : passphraseField.text
        const code = window.askpass.accept(passphraseField.text, repeat)
        if (code === 0) {
            window.done = true
            window.clearFields()
        } else {
            window.problem = window.problemText(code)
        }
    }

    function dismiss() {
        if (window.done)
            return
        window.done = true
        window.clearFields()
        window.askpass.cancel()
    }

    onClosing: window.dismiss()

    Shortcut {
        sequence: "Escape"
        onActivated: window.dismiss()
    }

    // Its text is only ever typed, pasted or cleared, never set from code
    // (no text: binding, text = or insert()): Qt sends a text set from code
    // to accessibility in clear text (tst_askpass checks this file).
    // Drag-out is impossible by construction: Qt Quick's TextInput has no
    // drag of selected text, so there is nothing to turn off.
    component PassphraseField: TextField {
        Layout.fillWidth: true
        echoMode: TextInput.Password
        inputMethodHints: Qt.ImhSensitiveData | Qt.ImhHiddenText | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
        persistentSelection: false
        ContextMenu.menu: null
        // A password field copies nothing; these keys are swallowed too.
        Keys.onPressed: (event) => {
            if (event.matches(StandardKey.Copy) || event.matches(StandardKey.Cut))
                event.accepted = true
        }
    }

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: 20
        spacing: 12

        Label {
            objectName: "prompt"
            Layout.fillWidth: true
            text: window.askpass.prompt
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }

        PassphraseField {
            id: passphraseField
            objectName: "passphrase"
            placeholderText: window.askpass.newPassword ? qsTr("New passphrase") : qsTr("Passphrase")
            focus: true
            onAccepted: window.submit()
            onTextEdited: window.problem = ""
        }

        PassphraseField {
            id: repeatField
            objectName: "repeat"
            visible: window.askpass.newPassword
            placeholderText: qsTr("Repeat the passphrase")
            onAccepted: window.submit()
            onTextEdited: window.problem = ""
        }

        Label {
            objectName: "problem"
            Layout.fillWidth: true
            visible: window.problem.length > 0
            text: window.problem
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            color: window.Material.color(Material.Red)
        }

        RowLayout {
            Layout.alignment: Qt.AlignRight
            spacing: 8

            Button {
                objectName: "cancel"
                text: qsTr("Cancel")
                flat: true
                onClicked: window.dismiss()
            }
            Button {
                objectName: "ok"
                text: qsTr("OK")
                highlighted: true
                onClicked: window.submit()
            }
        }
    }

    Component.onCompleted: {
        passphraseField.forceActiveFocus()
        window.requestActivate()
    }
}
