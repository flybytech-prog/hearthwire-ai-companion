import QtQuick
import QtTest
import org.kde.kirigami as Kirigami
import "../../plasmoid/contents/ui"
import "../../plasmoid/contents/ui/Host.js" as Host

// Task 014 phase B. The widget says KDE Wallet everywhere; the app (Host.isApp,
// its build rewrites Host.js) says keyring and warns while the keyring is not
// encrypted. The chat card runs in both suites. The settings page can't be
// created outside an applet in the widget suite, so its rows run under the
// app's stand-ins only (as in tst_host_rows.qml).
TestCase {
    id: testCase
    name: "KeyringWording"
    width: 400
    height: 400
    visible: true
    when: windowShown

    readonly property bool standIns: Qt.application.arguments.length > 0
        && /hearthwire-qmltests$/.test(String(Qt.application.arguments[0]))

    // Plasma injects i18n(); a stand-in that fills %1, %2...
    function i18n(text) {
        var result = text
        for (var index = 1; index < arguments.length; index++)
            result = result.replace("%" + index, String(arguments[index]))
        return result
    }

    property var requests: []

    Component {
        id: viewComponent
        ChatView {
            anchors.fill: parent
            current: false
            webSource: Qt.resolvedUrl("ChatWebStub.qml")
            onStorageRequest: (action) => testCase.requests.push(action)
        }
    }

    function init() {
        testCase.requests = []
    }

    function findByName(item, name) {
        if (item.objectName === name)
            return item
        var lists = [item.children, item.data]
        for (var l = 0; l < lists.length; l++) {
            if (!lists[l])
                continue
            for (var i = 0; i < lists[l].length; i++) {
                var child = lists[l][i]
                if (!child || child.objectName === undefined)
                    continue
                var found = findByName(child, name)
                if (found)
                    return found
            }
        }
        return null
    }

    function makeView(properties) {
        var view = createTemporaryObject(viewComponent, testCase, properties || {})
        verify(view !== null)
        return view
    }

    function page() {
        var component = Qt.createComponent("../../plasmoid/contents/ui/configGeneral.qml")
        compare(component.status, Component.Ready, component.errorString())
        var item = createTemporaryObject(component, testCase)
        verify(item !== null)
        return item
    }

    function status(storage) {
        return {ok: true, state: "locked", wallet: "off", missing: [],
                keyring: "secret-service", keyringStorage: storage}
    }

    // --- the chat card (both suites) ------------------------------------------

    function test_cardWording_data() {
        return [
            {message: "not-set-up", widget: "KDE Wallet has no key for the encrypted folder. Set it up again, or use your passphrase.",
             app: "The keyring has no key for the encrypted folder. Set it up again, or use your passphrase."},
            {message: "wallet-mismatch", widget: "The key in KDE Wallet no longer opens the encrypted folder. Set it up again, or use your passphrase.",
             app: "The key in the keyring no longer opens the encrypted folder. Set it up again, or use your passphrase."},
            {message: "wallet-disabled", widget: "KDE Wallet is turned off. Use your passphrase instead.",
             app: "No keyring is running. Use your passphrase instead."},
            {message: "wallet-failed", widget: "Couldn't get the key from KDE Wallet. Use your passphrase instead.",
             app: "Couldn't get the key from the keyring. Use your passphrase instead."},
            {message: "wallet-write-failed", widget: "Couldn't save the key in KDE Wallet. Use your passphrase.",
             app: "Couldn't save the key in the keyring. Use your passphrase."}
        ]
    }

    function test_cardWording(data) {
        var view = makeView({storageMode: "encrypted", card: {view: "unlock", message: data.message}})
        compare(view.storageText(data.message), Host.isApp ? data.app : data.widget)
        // The other front end's word never shows.
        verify(Host.isApp ? view.storageText(data.message).indexOf("KDE Wallet") < 0
                          : view.storageText(data.message).indexOf("keyring") < 0)
    }

    function test_busyWording() {
        var view = makeView({storageMode: "encrypted", card: {view: "busy", message: "x"}})
        compare(view.storageText("unlock-wallet"), Host.isApp
            ? "Unlocking with the keyring… If it asks for its password, answer its window."
            : "Unlocking with KDE Wallet… If KDE Wallet asks for its password, answer its window.")
        compare(view.storageText("auto-unlock"), Host.isApp ? "Unlocking with the keyring…" : "Unlocking with KDE Wallet…")
        compare(view.storageText("add-key"), Host.isApp
            ? "Setting up the keyring… Answer the passphrase window."
            : "Setting up KDE Wallet… Answer the passphrase window.")
    }

    function test_unlockButtons() {
        var view = makeView({current: true, storageMode: "encrypted", card: {view: "unlock", message: ""}})
        view.unlockMethod = "wallet"
        compare(findByName(view, "unlockButton").text, Host.isApp ? "Unlock with keyring" : "Unlock with KDE Wallet")
        view.walletChosen = true
        view.card = {view: "unlock", message: "not-set-up"}
        compare(findByName(view, "walletSetupButton").text, Host.isApp ? "Set up keyring again…" : "Set up KDE Wallet again…")
        view.walletNotApplied = true
        view.card = {view: "unlock", message: ""}
        compare(findByName(view, "walletNotAppliedNote").text, Host.isApp
            ? "A keyring key is set up but not applied. Apply the keyring under Settings → General → Privacy to use it, or remove the key there."
            : "A KDE Wallet key is set up but not applied. Apply KDE Wallet under Settings → General → Privacy to use it, or remove the key there.")
    }

    // 013 build-10 O3: the app has no Plasma session.
    function test_sessionWording_data() {
        return [
            {view: "create", method: "passphrase",
             widget: "Your sign-ins are kept in an encrypted folder. You choose its passphrase now and enter it once per Plasma session. If you forget it, the saved data can't be recovered.",
             app: "Your sign-ins are kept in an encrypted folder. You choose its passphrase now and enter it once per sign-in. If you forget it, the saved data can't be recovered."},
            {view: "unlock", method: "passphrase",
             widget: "Enter your passphrase to open them for this Plasma session.",
             app: "Enter your passphrase to open them for this session."},
            {view: "unlock", method: "wallet",
             widget: "Open them with KDE Wallet for this Plasma session.",
             app: "Open them with the keyring."}
        ]
    }

    function test_sessionWording(data) {
        var view = makeView({current: true, storageMode: "encrypted", card: {view: data.view, message: ""}})
        view.unlockMethod = data.method
        var text = findByName(view, "storageCardText").text
        compare(text, Host.isApp ? data.app : data.widget)
        verify(!Host.isApp || text.indexOf("Plasma") < 0)
    }

    // --- the settings page (app stand-ins only) ---------------------------------

    function test_choiceReadsKeyringInTheApp() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        var choice = findByName(general, "unlockChoice")
        verify(choice !== null)
        compare(choice.model[1].value, "wallet")
        compare(choice.model[1].text, "Keyring (Secret Service)")
        compare(choice.model[0].text, "Passphrase")
    }

    function test_warningUnderTheRowWhileNotEncrypted() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        var warning = findByName(general, "keyringWarning")
        verify(warning !== null)
        verify(!warning.visible)
        general.finishVault("status", status("plain"))
        compare(general.keyringWarning, "plain")
        verify(warning.visible)
        general.finishVault("status", status("unknown"))
        compare(general.keyringWarning, "unknown")
        verify(warning.visible)
        general.finishVault("status", status("encrypted"))
        compare(general.keyringWarning, "")
        verify(!warning.visible)
        // A reply without the fields (e.g. no folder yet) shows nothing.
        general.finishVault("status", {ok: true, state: "absent"})
        verify(!warning.visible)
    }

    function test_choosingItWhilePlainOpensTheConfirmAndRunsNothing() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        var confirm = findByName(general, "keyringOnConfirm")
        verify(confirm !== null)
        verify(!confirm.visible)
        var storages = ["plain", "unknown"]
        storages.forEach(function (storage) {
            general.finishVault("status", status(storage))
            general.chooseUnlock("wallet")
            verify(confirm.visible, storage)
            // Cancel is the default: nothing was set up and Cancel comes first.
            compare(general.vaultOp, "", storage)
            compare(general.vaultSourceName, "", storage)
            compare(confirm.actions[0].text, "Cancel")
            compare(confirm.actions[1].text, "Continue")
            general.confirmingKeyringOn = false
        })
    }

    function test_confirmWordingPlainVersusUnknown() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        var confirm = findByName(general, "keyringOnConfirm")
        general.finishVault("status", status("plain"))
        general.chooseUnlock("wallet")
        verify(confirm.text.indexOf("Your keyring has no password, so the key") === 0)
        general.confirmingKeyringOn = false
        general.finishVault("status", status("unknown"))
        general.chooseUnlock("wallet")
        verify(confirm.visible)
        verify(confirm.text.indexOf("Hearthwire can't tell whether your keyring has a password. If it has none,") === 0)
        verify(confirm.text.indexOf("Your keyring has no password") < 0)
        general.confirmingKeyringOn = false
        // Not loaded yet (no status): hedged too.
        general.finishVault("status", {ok: false})
        general.chooseUnlock("wallet")
        verify(confirm.text.indexOf("can't tell") > 0)
    }

    function test_encryptedRefreshClosesTheConfirmWithoutRunningAddKey() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        var confirm = findByName(general, "keyringOnConfirm")
        general.finishVault("status", status("plain"))
        general.chooseUnlock("wallet")
        verify(confirm.visible)
        general.finishVault("status", status("encrypted"))
        verify(!confirm.visible)
        compare(general.vaultOp, "")
        compare(general.vaultSourceName, "")
        // A refresh that still says plain leaves it open.
        general.finishVault("status", status("plain"))
        general.chooseUnlock("wallet")
        general.finishVault("status", status("plain"))
        verify(confirm.visible)
    }

    function test_cancelDropsTheConfirmAndSetsNothingUp() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        general.finishVault("status", status("plain"))
        general.chooseUnlock("wallet")
        var confirm = findByName(general, "keyringOnConfirm")
        verify(confirm.visible)
        confirm.actions[0].trigger()
        verify(!confirm.visible)
        compare(general.vaultOp, "")
        compare(general.cfg_chatVaultUnlock, "passphrase")
    }

    function test_continueSetsTheKeyringUp() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        general.finishVault("status", status("plain"))
        general.chooseUnlock("wallet")
        var confirm = findByName(general, "keyringOnConfirm")
        confirm.actions[1].trigger()
        verify(!confirm.visible)
        compare(general.vaultOp, "add-key")
    }

    function test_encryptedKeyringAsksNothing() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        general.finishVault("status", status("encrypted"))
        general.chooseUnlock("wallet")
        verify(!findByName(general, "keyringOnConfirm").visible)
        compare(general.vaultOp, "add-key")
    }

    function test_appErrorWording() {
        if (!testCase.standIns)
            skip("the widget suite can't create the pages outside an applet; tests/mainqml checks the real files")
        var general = page()
        compare(general.vaultText("wallet-on"), "The keyring is set up. Apply to unlock with it.")
        compare(general.vaultText("wallet-failed"), "The keyring didn't answer or was cancelled. Try again.")
        compare(general.vaultText("wallet-write-failed"), "Couldn't set up the keyring. The passphrase still unlocks the folder.")
        verify(general.vaultText("wallet-disabled").indexOf("KDE Wallet") < 0)
        compare(general.vaultText("deleted-wallet-left"),
                "The encrypted folder was deleted, but its key could not be removed from the keyring (item encrypted-chat-folder of application hearthwire). Remove it in your keyring manager.")
    }
}
