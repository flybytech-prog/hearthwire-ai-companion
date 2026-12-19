import QtQuick
import QtTest
import "../../plasmoid/contents/ui/ChatSites.js" as ChatSites
import "../../plasmoid/contents/ui/ChatStorage.js" as ChatStorage

TestCase {
    name: "ChatStorage"

    function test_normalizeMode() {
        compare(ChatStorage.normalizeMode("encrypted"), "encrypted")
        compare(ChatStorage.normalizeMode("memory"), "memory")
        compare(ChatStorage.normalizeMode("folder"), "memory")
        compare(ChatStorage.normalizeMode("Encrypted"), "memory")
        compare(ChatStorage.normalizeMode(" encrypted"), "memory")
        compare(ChatStorage.normalizeMode(""), "memory")
        compare(ChatStorage.normalizeMode(undefined), "memory")
        compare(ChatStorage.normalizeMode(null), "memory")
        compare(ChatStorage.normalizeMode(true), "memory")
    }

    function test_validInt() {
        compare(ChatStorage.validInt(0), 0)
        compare(ChatStorage.validInt(42), 42)
        compare(ChatStorage.validInt(2147483648), 2147483648)
        compare(ChatStorage.validInt(2147483649), -1)
        compare(ChatStorage.validInt(-1), -1)
        compare(ChatStorage.validInt(1.5), -1)
        compare(ChatStorage.validInt("3"), -1)
        compare(ChatStorage.validInt(NaN), -1)
        compare(ChatStorage.validInt(Infinity), -1)
        compare(ChatStorage.validInt(null), -1)
    }

    function test_generations() {
        compare(ChatStorage.normalizeGeneration(7), 7)
        compare(ChatStorage.normalizeGeneration(-3), 0)
        compare(ChatStorage.normalizeGeneration("7"), 0)
        compare(ChatStorage.nextGeneration(0), 1)
        compare(ChatStorage.nextGeneration(41), 42)
        compare(ChatStorage.nextGeneration(2147483648), 0)
        // SEC-I3: wraps after 2**31 - 1, never to 2**31.
        compare(ChatStorage.nextGeneration(2147483646), 2147483647)
        compare(ChatStorage.nextGeneration(2147483647), 0)
        compare(ChatStorage.nextGeneration(-1), 0)
    }

    function test_profileName() {
        compare(ChatStorage.profileName(12, 3), "applet-12-g3")
        compare(ChatStorage.profileName(12, -1), "")
        compare(ChatStorage.profileName("12", 0), "")
        compare(ChatStorage.profileName(1.5, 0), "")
    }

    function test_vaultCommands() {
        compare(ChatStorage.vaultCommand("status", 3, 12),
                "env HEARTHWIRE_RUN=3 HEARTHWIRE_APPLET=12 python3 -P -m hearthwire --vault status")
        var ops = ["status", "create", "unlock", "lock", "change-passphrase", "destroy"]
        for (var index = 0; index < ops.length; index++)
            compare(ChatStorage.vaultCommand(ops[index], 1, 0),
                    "env HEARTHWIRE_RUN=1 HEARTHWIRE_APPLET=0 python3 -P -m hearthwire --vault " + ops[index])
    }

    function test_vaultCommandRejectsAnythingElse() {
        compare(ChatStorage.vaultCommand("purge", 1, 1), "")
        compare(ChatStorage.vaultCommand("status; rm -rf ~", 1, 1), "")
        compare(ChatStorage.vaultCommand("STATUS", 1, 1), "")
        compare(ChatStorage.vaultCommand("", 1, 1), "")
        compare(ChatStorage.vaultCommand(undefined, 1, 1), "")
        compare(ChatStorage.vaultCommand("leave-destroy", 1, 1), "")
        compare(ChatStorage.vaultCommand("status", -1, 1), "")
        compare(ChatStorage.vaultCommand("status", "1", 1), "")
        compare(ChatStorage.vaultCommand("status", 1.5, 1), "")
        // The applet word is an integer too.
        compare(ChatStorage.vaultCommand("status", 1), "")
        compare(ChatStorage.vaultCommand("status", 1, "1"), "")
        compare(ChatStorage.vaultCommand("status", 1, -1), "")
        compare(ChatStorage.vaultCommand("status", 1, "1 rm"), "")
    }

    function test_runNumbers() {
        compare(ChatStorage.firstRun(0, 0), 0)
        compare(ChatStorage.firstRun(1730000000123, 0), 1730000000123 % 2147483648)
        compare(ChatStorage.firstRun(5, 0.5), 5 + 1073741824)
        var samples = [[1730000000123, 0.999999], [-7, 0.25], [NaN, 0.5], [undefined, 2], [Infinity, -1]]
        for (var index = 0; index < samples.length; index++) {
            var run = ChatStorage.firstRun(samples[index][0], samples[index][1])
            verify(ChatStorage.validInt(run) === run, "run " + run)
            verify(run < 2147483648, "run " + run)
        }
        compare(ChatStorage.nextRun(7), 8)
        compare(ChatStorage.nextRun(2147483648), 0)
        compare(ChatStorage.nextRun(-1), 0)
        // Two widgets or a widget and its settings page started together.
        verify(ChatStorage.vaultCommand("status", 1, 5) !== ChatStorage.vaultCommand("status", 1, 6))
    }

    function test_webDataCommands() {
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, 2, null, 9),
                "env HEARTHWIRE_RUN=9 HEARTHWIRE_APPLET=5 python3 -P -m hearthwire --web-data prepare --store encrypted --applet 5 --generation 2")
        compare(ChatStorage.webDataCommand("remove", "encrypted", 5, null, 2, 9),
                "env HEARTHWIRE_RUN=9 HEARTHWIRE_APPLET=5 python3 -P -m hearthwire --web-data remove --store encrypted --applet 5 --keep 2")
        compare(ChatStorage.webDataCommand("remove", "encrypted", 5, null, null, 9),
                "env HEARTHWIRE_RUN=9 HEARTHWIRE_APPLET=5 python3 -P -m hearthwire --web-data remove --store encrypted --applet 5")
        compare(ChatStorage.webDataCommand("remove", "encrypted", 5, null, undefined, 9),
                "env HEARTHWIRE_RUN=9 HEARTHWIRE_APPLET=5 python3 -P -m hearthwire --web-data remove --store encrypted --applet 5")
    }

    function test_webDataCommandRejectsAnythingElse() {
        // No plaintext store and no purge, ever.
        compare(ChatStorage.webDataCommand("prepare", "folder", 5, 2, null, 1), "")
        compare(ChatStorage.webDataCommand("purge", "encrypted", 5, 2, null, 1), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", "5", 2, null, 1), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, "2", null, 1), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, -1, null, 1), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, null, null, 1), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", -5, 2, null, 1), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 2147483649, 2, null, 1), "")
        compare(ChatStorage.webDataCommand("remove", "encrypted", 5, null, -2, 1), "")
        compare(ChatStorage.webDataCommand("remove", "encrypted", 5, null, "2 --x", 1), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, 2, null, -1), "")
    }

    function test_parseReplyOk() {
        compare(ChatStorage.parseReply("{\"ok\":true}"), {ok: true})
        // An older reply without "wallet" never offers the wallet.
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"locked\"}"),
                {ok: true, state: "locked", wallet: "unavailable", missing: []})
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"unlocked\",\"wallet\":\"set-up\"}\n"),
                {ok: true, state: "unlocked", wallet: "set-up", missing: []})
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"absent\"}"), {ok: true, state: "absent"})
    }

    function test_parseReplyUnavailableKeepsKnownTools() {
        compare(ChatStorage.parseReply(
            "{\"ok\":true,\"state\":\"unavailable\",\"missing\":[\"kdialog\",\"/usr/bin/x\",\"gocryptfs\"]}"),
            {ok: true, state: "unavailable", missing: ["gocryptfs", "kdialog"]})
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"unavailable\",\"missing\":\"gocryptfs\"}"),
                {ok: true, state: "unavailable", missing: ["gocryptfs"]})
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"unavailable\"}"),
                {ok: true, state: "unavailable", missing: ["gocryptfs"]})
    }

    function test_parseReplyErrors() {
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"wrong-passphrase\"}"),
                {ok: false, error: "wrong-passphrase"})
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"busy\"}"), {ok: false, error: "busy"})
        // Unknown or odd codes never reach the UI as they are.
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"/home/me/secret\"}"),
                {ok: false, error: "failed"})
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":7}"), {ok: false, error: "failed"})
        compare(ChatStorage.parseReply("{\"ok\":false}"), {ok: false, error: "failed"})
    }

    function test_parseReplyBad() {
        var bad = {ok: false, error: "bad-reply"}
        compare(ChatStorage.parseReply(""), bad)
        compare(ChatStorage.parseReply(undefined), bad)
        compare(ChatStorage.parseReply("Traceback (most recent call last)"), bad)
        compare(ChatStorage.parseReply("[]"), bad)
        compare(ChatStorage.parseReply("null"), bad)
        compare(ChatStorage.parseReply("{\"ok\":\"true\"}"), bad)
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"mounted\"}"), bad)
        compare(ChatStorage.replyFor(2, "{\"ok\":true}"), bad)
        compare(ChatStorage.replyFor(undefined, "{\"ok\":true}"), bad)
        compare(ChatStorage.replyFor(0, "{\"ok\":true}"), {ok: true})
    }

    // The helper refuses a mismatched pair with exit 2 and bad-frontend (M2):
    // only that exact reply is read at a nonzero exit.
    function test_replyForReadsOnlyBadFrontendAtExitTwo() {
        var bad = {ok: false, error: "bad-reply"}
        var refused = "{\"ok\":false,\"error\":\"bad-frontend\"}\n"
        compare(ChatStorage.replyFor(2, refused), {ok: false, error: "bad-frontend"})
        compare(ChatStorage.replyFor(0, refused), {ok: false, error: "bad-frontend"})
        compare(ChatStorage.replyFor(2, "{\"ok\":false,\"error\":\"legacy-data\"}"), bad)
        compare(ChatStorage.replyFor(2, "{\"ok\":false,\"error\":\"nonsense\"}"), bad)
        compare(ChatStorage.replyFor(2, "{\"ok\":false}"), bad)
        compare(ChatStorage.replyFor(2, "{\"ok\":true,\"error\":\"bad-frontend\"}"), bad)
        compare(ChatStorage.replyFor(2, "not json"), bad)
        compare(ChatStorage.replyFor(2, ""), bad)
        // Other nonzero exits never read it.
        compare(ChatStorage.replyFor(1, refused), bad)
        compare(ChatStorage.replyFor(3, refused), bad)
        compare(ChatStorage.replyFor(-1, refused), bad)
        compare(ChatStorage.replyFor("2", refused), bad)
        compare(ChatStorage.replyFor(undefined, refused), bad)
    }

    function test_localPath() {
        compare(ChatStorage.localPath("file:///run/user/1000"), "/run/user/1000")
        compare(ChatStorage.localPath("/run/user/1000/"), "/run/user/1000")
        compare(ChatStorage.localPath("file:///tmp/a%20b"), "/tmp/a b")
        compare(ChatStorage.localPath(""), "")
        compare(ChatStorage.localPath(undefined), "")
        compare(ChatStorage.localPath("/"), "")
        compare(ChatStorage.localPath("file:///"), "")
        compare(ChatStorage.localPath("run/user/1000"), "")
        compare(ChatStorage.localPath("file:///run/../etc"), "")
        compare(ChatStorage.localPath("/run/./user"), "")
        compare(ChatStorage.localPath("file:///run/%E0%A4%A"), "")
        compare(ChatStorage.localPath("/run/user\n/1000"), "")
        compare(ChatStorage.localPath("https://example.com/x"), "")
    }

    function test_profilePath() {
        compare(ChatStorage.profilePath("file:///run/user/1000", 7, 3),
                "/run/user/1000/hearthwire/vault/web/applet-7-g3")
        compare(ChatStorage.profilePath("", 7, 3), "")
        compare(ChatStorage.profilePath("file:///run/user/1000", -1, 3), "")
        compare(ChatStorage.profilePath("file:///run/user/1000", 7, "3"), "")
    }

    // The "own sign-in per site" notice is owed only to a widget set up
    // before; the app never had the old shared profile.
    function test_migrationSetupDone() {
        compare(ChatStorage.migrationSetupDone(true, false), true)
        compare(ChatStorage.migrationSetupDone(true, true), false)
        compare(ChatStorage.migrationSetupDone(false, false), false)
        compare(ChatStorage.migrationSetupDone(false, true), false)
        compare(ChatStorage.migrationSetupDone("yes", false), false)
        compare(ChatStorage.migrationSetupDone(undefined, false), false)
    }

    // wallet-missing (add-key, KDE Wallet has no wallet file yet) is a known
    // helper code: it must reach the settings page, not become "failed".
    function test_parseReplyKeepsWalletMissing() {
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"wallet-missing\"}"),
                {ok: false, error: "wallet-missing"})
        compare(ChatStorage.replyFor(0, "{\"ok\":false,\"error\":\"wallet-missing\"}"),
                {ok: false, error: "wallet-missing"})
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"wallet-nope\"}"),
                {ok: false, error: "failed"})
    }

    // The store's problem text, "" for the widget (no such key) and any odd value.
    function test_settingsProblem() {
        compare(ChatStorage.settingsProblem({settingsProblem: "Folder open"}), "Folder open")
        compare(ChatStorage.settingsProblem({settingsProblem: ""}), "")
        compare(ChatStorage.settingsProblem({}), "")
        compare(ChatStorage.settingsProblem({settingsProblem: 5}), "")
        compare(ChatStorage.settingsProblem(null), "")
        compare(ChatStorage.settingsProblem(undefined), "")
    }

    function test_installCommand() {
        compare(ChatStorage.installCommand(["gocryptfs"], "arch"), "sudo pacman -S --needed gocryptfs")
        compare(ChatStorage.installCommand(["gocryptfs-v2"], "arch"), "sudo pacman -S --needed gocryptfs")
        compare(ChatStorage.installCommand(["fusermount3", "gocryptfs", "kdialog", "gocryptfs-v2"], "arch"),
                "sudo pacman -S --needed gocryptfs kdialog fuse3")
        compare(ChatStorage.installCommand([], "arch"), "sudo pacman -S --needed gocryptfs")
        compare(ChatStorage.installCommand(["evil; rm"], "arch"), "sudo pacman -S --needed gocryptfs")
        compare(ChatStorage.installCommand(null, "arch"), "sudo pacman -S --needed gocryptfs")
        compare(ChatStorage.installNeedsGocryptfs(["hearthwire-askpass"]), false)
        compare(ChatStorage.installNeedsGocryptfs(["kdialog", "gocryptfs-v2"]), true)
        compare(ChatStorage.installNeedsGocryptfs([]), true)
        compare(ChatStorage.installNeedsGocryptfs(null), true)
    }

    // Each family's own package manager and package names (the packaging
    // files' optdepends / Suggests).
    function test_installCommandPerDistro() {
        var every = ["gocryptfs", "gocryptfs-v2", "kdialog", "fusermount3", "kwallet-query", "qdbus6", "openssl"]
        compare(ChatStorage.installCommand(every, "arch"),
                "sudo pacman -S --needed gocryptfs kdialog fuse3 kwallet qt6-tools openssl")
        compare(ChatStorage.installCommand(every, "fedora"),
                "sudo dnf install gocryptfs kdialog fuse3 kf6-kwallet qt6-qttools openssl")
        compare(ChatStorage.installCommand(every, "debian"),
                "sudo apt install gocryptfs kdialog fuse3 kwallet6 qdbus-qt6 openssl")
        compare(ChatStorage.installCommand(every, "other"),
                "gocryptfs kdialog fusermount3 kwallet-query qdbus6 openssl")
        // The app's passphrase window (hearthwire-hyprland on Arch).
        compare(ChatStorage.MISSING_TOOLS, ["gocryptfs", "gocryptfs-v2", "kdialog", "hearthwire-askpass", "fusermount3"])
        var app = ["hearthwire-askpass"]
        compare(ChatStorage.installCommand(app, "arch"), "sudo pacman -S --needed hearthwire-hyprland")
        compare(ChatStorage.installCommand(app, "fedora"), "sudo dnf install hearthwire-askpass")
        compare(ChatStorage.installCommand(app, "debian"), "sudo apt install hearthwire-askpass")
        compare(ChatStorage.installCommand(app, "other"), "hearthwire-askpass")
        compare(ChatStorage.parseReply(
            "{\"ok\":true,\"state\":\"unavailable\",\"missing\":[\"hearthwire-askpass\",\"gocryptfs\"]}"),
            {ok: true, state: "unavailable", missing: ["gocryptfs", "hearthwire-askpass"]})
        compare(ChatStorage.installCommand(["qdbus6"], "fedora"), "sudo dnf install qt6-qttools")
        compare(ChatStorage.installCommand(["qdbus6"], "debian"), "sudo apt install qdbus-qt6")
        compare(ChatStorage.installCommand([], "fedora"), "sudo dnf install gocryptfs")
        compare(ChatStorage.installCommand([], "other"), "gocryptfs")
        compare(ChatStorage.installCommand(["evil; rm"], "debian"), "sudo apt install gocryptfs")
    }

    // Not known yet or not a known family: only the tool names, no command.
    function test_installDistroFallback() {
        compare(ChatStorage.installDistro("arch"), "arch")
        compare(ChatStorage.installDistro("fedora"), "fedora")
        compare(ChatStorage.installDistro("debian"), "debian")
        var odd = ["other", "", undefined, null, "Arch", " arch", "ubuntu", "__proto__", "constructor",
                   "hasOwnProperty", "toString", 1, true, ["arch"], {}]
        odd.forEach(function (value) {
            compare(ChatStorage.installDistro(value), "other", String(value))
            compare(ChatStorage.hasInstallCommand(value), false, String(value))
            compare(ChatStorage.installCommand(["qdbus6"], value), "qdbus6", String(value))
        })
        compare(ChatStorage.installCommand(["qdbus6"]), "qdbus6", "no distro given")
        compare(ChatStorage.hasInstallCommand("arch"), true)
        compare(ChatStorage.hasInstallCommand("fedora"), true)
        compare(ChatStorage.hasInstallCommand("debian"), true)
    }

    // Every family covers every tool the helper can report missing.
    function test_toolPackagesCoverEveryTool() {
        var tools = ChatStorage.MISSING_TOOLS.concat(ChatStorage.WALLET_TOOLS)
        compare(Object.keys(ChatStorage.TOOL_PACKAGES).sort(), ["arch", "debian", "fedora", "other"])
        Object.keys(ChatStorage.TOOL_PACKAGES).forEach(function (family) {
            compare(Object.keys(ChatStorage.TOOL_PACKAGES[family]).sort(), tools.slice().sort(), family)
        })
    }

    function test_messageFor() {
        compare(ChatStorage.messageFor("cancelled"), "")
        compare(ChatStorage.messageFor("empty-passphrase"), "")
        compare(ChatStorage.messageFor(""), "")
        // A folder that is gone shows its own card, not a failure.
        compare(ChatStorage.messageFor("absent"), "")
        compare(ChatStorage.messageFor("wrong-passphrase"), "wrong-passphrase")
        compare(ChatStorage.messageFor("busy"), "busy")
        compare(ChatStorage.messageFor("lock-busy"), "lock-busy")
        compare(ChatStorage.messageFor("init-failed"), "failed")
        compare(ChatStorage.messageFor("not-verified"), "mount-failed")
        compare(ChatStorage.messageFor("stale-mount"), "mount-failed")
        compare(ChatStorage.messageFor("os-error"), "failed")
        compare(ChatStorage.messageFor("bad-reply"), "failed")
        compare(ChatStorage.messageFor("something-new"), "failed")
    }

    // Unmigrated data of the previous version: setup, unlock and the web
    // data steps refuse with a word of their own, shown as is.
    function test_legacyDataIsKept() {
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"legacy-data\"}"),
                {ok: false, error: "legacy-data"})
        compare(ChatStorage.replyFor(0, "{\"ok\":false,\"error\":\"legacy-data\"}\n"),
                {ok: false, error: "legacy-data"})
        compare(ChatStorage.messageFor("legacy-data"), "legacy-data")
        // The helper refused the app's frontend request (011).
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"bad-frontend\"}"),
                {ok: false, error: "bad-frontend"})
        compare(ChatStorage.messageFor("bad-frontend"), "bad-frontend")
        compare(card({state: "locked", error: "bad-frontend"}), {view: "unlock", message: "bad-frontend"})
        compare(card({state: "absent", error: "legacy-data"}), {view: "create", message: "legacy-data"})
        compare(card({state: "locked", error: "legacy-data"}), {view: "unlock", message: "legacy-data"})
        compare(card({state: "unlocked", error: "legacy-data"}), {view: "retry", message: "legacy-data"})
    }

    function card(fields) {
        return ChatStorage.cardFor(Object.assign({
            mode: "encrypted", state: "", op: "", error: "", hold: false,
            privateSession: false, ready: false
        }, fields))
    }

    function test_cardMemoryModeAlwaysWeb() {
        compare(card({mode: "memory"}).view, "web")
        compare(card({mode: "folder", state: "locked"}).view, "web")
        compare(card({mode: undefined}).view, "web")
        compare(ChatStorage.cardFor(null).view, "web")
    }

    function test_cardEncrypted() {
        compare(card({}), {view: "busy", message: "status"})
        compare(card({op: "unlock", state: "locked"}), {view: "busy", message: "unlock"})
        compare(card({state: "absent"}), {view: "create", message: ""})
        compare(card({state: "locked"}), {view: "unlock", message: ""})
        compare(card({state: "locked", error: "wrong-passphrase"}),
                {view: "unlock", message: "wrong-passphrase"})
        compare(card({state: "locked", error: "cancelled"}), {view: "unlock", message: ""})
        compare(card({state: "unavailable"}).view, "install")
        compare(card({state: "unlocked"}), {view: "retry", message: "prepare-failed"})
        compare(card({state: "unlocked", hold: true, error: "lock-busy"}),
                {view: "held", message: "lock-busy"})
        compare(card({state: "error"}), {view: "retry", message: "failed"})
        compare(card({state: "error", error: "no-runtime-dir"}), {view: "retry", message: "failed"})
    }

    function test_cardReadyOrPrivateShowsWeb() {
        compare(card({state: "unlocked", ready: true}).view, "web")
        compare(card({state: "unlocked", ready: true, op: "status"}).view, "web")
        compare(card({state: "locked", privateSession: true}).view, "web")
        compare(card({state: "unavailable", privateSession: true}).view, "web")
        // Only literal true counts.
        compare(card({state: "locked", privateSession: "yes"}).view, "unlock")
        compare(card({state: "locked", ready: 1}).view, "unlock")
    }

    // --- Step queue ---------------------------------------------------------

    readonly property var leaveSteps:
        ["leave-wait", "leave-remove", "leave-lock", "leave-status", "leave-destroy"]

    // Runs `queue` through nextStep like main.qml does, with `context` fixed;
    // returns the steps that would run.
    function drain(queue, context) {
        var ran = []
        var rest = queue
        while (true) {
            var next = ChatStorage.nextStep(rest, context)
            rest = next.queue
            if (next.step === "")
                break
            ran.push(next.step)
        }
        compare(rest, [])
        return ran
    }

    function test_enqueueDedupsStatus() {
        compare(ChatStorage.enqueueSteps([], ["status"], ""), ["status"])
        compare(ChatStorage.enqueueSteps(["status"], ["status"], ""), ["status"])
        compare(ChatStorage.enqueueSteps([], ["status"], "status"), [])
        // A fresh status is queued even while an earlier one runs.
        compare(ChatStorage.enqueueSteps([], ["status"], "status", true), ["status"])
        compare(ChatStorage.enqueueSteps(["status"], ["status"], "status", true), ["status"])
        // A leave status never hides a real one (and the other way round).
        compare(ChatStorage.enqueueSteps(["leave-status"], ["status"], ""), ["leave-status", "status"])
        compare(ChatStorage.enqueueSteps([], ["status"], "leave-status"), ["status"])
        compare(ChatStorage.enqueueSteps(["status"], ["leave-status"], ""), ["status", "leave-status"])
        // Leave steps aren't queued twice; other steps are kept in order.
        compare(ChatStorage.enqueueSteps(leaveSteps, leaveSteps, ""), leaveSteps)
        compare(ChatStorage.enqueueSteps(["keep"], ["wait", "lock"], ""), ["keep", "wait", "lock"])
        // Odd input is ignored, never thrown.
        compare(ChatStorage.enqueueSteps(null, ["status", "", 3, null], ""), ["status"])
        compare(ChatStorage.enqueueSteps(["lock"], undefined, ""), ["lock"])
        // The input queue is not changed.
        var queue = ["lock"]
        ChatStorage.enqueueSteps(queue, ["status"], "")
        compare(queue, ["lock"])
    }

    function test_leaveStepsRunOnlyWhileOff() {
        var off = {mode: "memory", state: "locked", wantsSaved: false}
        compare(drain(leaveSteps, off), leaveSteps)
        var on = {mode: "encrypted", state: "locked", wantsSaved: false}
        compare(drain(leaveSteps, on), [])
        compare(drain(["leave-remove", "status", "leave-destroy"], on), ["status"])
    }

    function test_leaveDestroySkipsAbsentOrUnavailableFolders() {
        compare(drain(["leave-destroy"], {mode: "memory", state: "absent"}), [])
        compare(drain(["leave-destroy"], {mode: "memory", state: "unavailable"}), [])
        compare(drain(["leave-destroy"], {mode: "memory", state: "error"}), ["leave-destroy"])
        compare(drain(["leave-destroy"], {mode: "memory", state: "unlocked"}), ["leave-destroy"])
    }

    function test_encryptedOnlyStepsDropWhileOff() {
        var off = {mode: "memory", state: "locked", wantsSaved: true}
        compare(drain(["create", "unlock", "prepare", "keep", "status", "lock", "remove", "wait"], off),
                ["status", "lock", "remove", "wait"])
        compare(ChatStorage.queueForMode(["unlock", "status", "keep", "lock"], "memory"), ["status", "lock"])
        compare(ChatStorage.queueForMode(["leave-wait", "status", "leave-destroy", "lock"], "encrypted"),
                ["status", "lock"])
        compare(ChatStorage.queueForMode(null, "encrypted"), [])
    }

    function test_prepareOnlyWhenSavedIsWanted() {
        compare(drain(["prepare"], {mode: "encrypted", state: "unlocked", wantsSaved: false}), [])
        compare(drain(["prepare"], {mode: "encrypted", state: "unlocked", wantsSaved: "yes"}), [])
        compare(drain(["prepare"], {mode: "encrypted", state: "unlocked", wantsSaved: true}), ["prepare"])
    }

    function test_nextStepOneAtATime() {
        var context = {mode: "memory", state: "locked"}
        var next = ChatStorage.nextStep(leaveSteps, context)
        compare(next, {step: "leave-wait", queue: leaveSteps.slice(1)})
        compare(ChatStorage.nextStep([], context), {step: "", queue: []})
        compare(ChatStorage.nextStep(undefined, context), {step: "", queue: []})
    }

    // Encrypted → Off: the leave steps are queued; turning it back on before
    // they run keeps the folder and asks for a fresh status.
    function test_scenarioEncryptedOffEncryptedQuickly() {
        var queue = ChatStorage.queueForMode([], "memory")
        queue = ChatStorage.enqueueSteps(queue, leaveSteps, "")
        // leave-wait starts.
        var next = ChatStorage.nextStep(queue, {mode: "memory", state: "unlocked"})
        compare(next.step, "leave-wait")
        var running = next.step
        queue = next.queue
        // Back to Encrypted while it waits.
        queue = ChatStorage.queueForMode(queue, "encrypted")
        queue = ChatStorage.enqueueSteps(queue, ["status"], running, true)
        compare(queue, ["status"])
        compare(drain(queue, {mode: "encrypted", state: ""}), ["status"])
    }

    // Same, but the steps were queued and not trimmed: they are still dropped
    // when they come up.
    function test_scenarioLeaveStepsDroppedAtRunTime() {
        var queue = ChatStorage.enqueueSteps(leaveSteps, ["status"], "leave-wait", true)
        compare(drain(queue, {mode: "encrypted", state: "unlocked"}), ["status"])
    }

    // Off → Encrypted quickly (a widget that was never on): only a status runs.
    function test_scenarioOffToEncryptedQuickly() {
        var queue = ChatStorage.queueForMode(["status"], "encrypted")
        queue = ChatStorage.enqueueSteps(queue, ["status"], "status", true)
        compare(queue, ["status"])
        compare(drain(queue, {mode: "encrypted", state: ""}), ["status"])
    }

    // Encrypted → Off → Encrypted → Off: one set of leave steps runs.
    function test_scenarioTogglingTwiceRunsLeaveStepsOnce() {
        var queue = ChatStorage.enqueueSteps([], leaveSteps, "")
        queue = ChatStorage.queueForMode(queue, "encrypted")
        queue = ChatStorage.enqueueSteps(queue, ["status"], "", true)
        queue = ChatStorage.queueForMode(queue, "memory")
        queue = ChatStorage.enqueueSteps(queue, leaveSteps, "")
        compare(queue, ["status"].concat(leaveSteps))
    }

    // Leave destroy then a status: the folder is known to be gone, so a later
    // switch back to Encrypted offers Create, never Unlock.
    function test_scenarioDestroyThenStatus() {
        compare(ChatStorage.afterDestroy({ok: true}), {state: "absent", steps: []})
        compare(ChatStorage.afterDestroy({ok: false, error: "busy"}), {state: "", steps: ["status"]})
        compare(ChatStorage.afterDestroy({ok: false, error: "not-locked"}), {state: "", steps: ["status"]})
        compare(ChatStorage.afterDestroy(null), {state: "", steps: ["status"]})
        compare(ChatStorage.afterDestroy({ok: "true"}), {state: "", steps: ["status"]})
        compare(card({state: ChatStorage.afterDestroy({ok: true}).state}).view, "create")
        // A failed destroy queues a status behind whatever else is waiting.
        var queue = ChatStorage.enqueueSteps(["leave-status"],
                                             ChatStorage.afterDestroy({ok: false}).steps, "leave-destroy")
        compare(queue, ["leave-status", "status"])
    }

    function test_stepOperation() {
        compare(ChatStorage.stepOperation("leave-wait"), "wait")
        compare(ChatStorage.stepOperation("leave-remove"), "remove")
        compare(ChatStorage.stepOperation("leave-lock"), "lock")
        compare(ChatStorage.stepOperation("leave-status"), "status")
        compare(ChatStorage.stepOperation("leave-destroy"), "destroy")
        compare(ChatStorage.stepOperation("unlock"), "unlock")
        compare(ChatStorage.stepOperation(undefined), "")
        // Leave operations show the same busy card as the plain ones.
        compare(card({op: ChatStorage.stepOperation("leave-lock")}), {view: "busy", message: "lock"})
    }

    // A code or state the plasmoid doesn't know fails closed: the Try again
    // card, never the saved profile.
    function test_unknownHelperCodesFailClosed() {
        var unknownError = ChatStorage.parseReply("{\"ok\":false,\"error\":\"corrupted\"}")
        compare(unknownError, {ok: false, error: "failed"})
        compare(card({state: "error", error: unknownError.error}), {view: "retry", message: "failed"})
        var unknownState = ChatStorage.parseReply("{\"ok\":true,\"state\":\"corrupted\"}")
        compare(unknownState, {ok: false, error: "bad-reply"})
        compare(card({state: "error", error: unknownState.error}), {view: "retry", message: "failed"})
        compare(card({state: "corrupted"}), {view: "retry", message: "failed"})
    }

    // Cipher folder with files but no gocryptfs.conf.
    function test_damagedFolder() {
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"damaged\"}"), {ok: true, state: "damaged"})
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"damaged\"}"), {ok: false, error: "damaged"})
        compare(ChatStorage.messageFor("damaged"), "damaged")
        compare(card({state: "damaged"}), {view: "damaged", message: ""})
        compare(card({state: "damaged", error: "damaged"}), {view: "damaged", message: ""})
        compare(card({state: "damaged", error: "busy"}), {view: "damaged", message: "busy"})
        compare(card({state: "damaged", error: "bad-reply"}), {view: "damaged", message: "failed"})
        compare(card({state: "damaged", op: "destroy"}), {view: "busy", message: "destroy"})
        compare(card({state: "damaged", privateSession: true}).view, "web")
        compare(card({mode: "memory", state: "damaged"}).view, "web")
        // Never the saved profile, even if something claimed ready.
        compare(card({state: "absent", error: "damaged"}), {view: "create", message: "damaged"})
    }

    // The Chat tab's destroy step only runs on a damaged folder, in either mode.
    function test_destroyStepOnlyForDamagedFolders() {
        compare(drain(["destroy"], {mode: "encrypted", state: "damaged"}), ["destroy"])
        compare(drain(["destroy"], {mode: "memory", state: "damaged"}), ["destroy"])
        var others = ["", "absent", "locked", "unlocked", "unavailable", "error", undefined]
        for (var index = 0; index < others.length; index++)
            compare(drain(["destroy"], {mode: "encrypted", state: others[index]}), [])
        compare(drain(["destroy", "status"], {mode: "encrypted", state: "locked"}), ["status"])
    }

    // Delete the damaged folder → status → Create.
    function test_scenarioDeleteDamagedThenCreate() {
        var queue = ChatStorage.enqueueSteps([], ["destroy"], "")
        var next = ChatStorage.nextStep(queue, {mode: "encrypted", state: "damaged"})
        compare(next.step, "destroy")
        var after = ChatStorage.afterDestroy({ok: true})
        compare(after.state, "absent")
        queue = ChatStorage.enqueueSteps(next.queue, ["status"], "")
        compare(drain(queue, {mode: "encrypted", state: after.state}), ["status"])
        compare(card({state: "absent"}).view, "create")
        // A failed delete re-checks and stays on the damaged card.
        compare(ChatStorage.afterDestroy({ok: false, error: "busy"}).state, "")
        compare(card({state: "damaged", error: "busy"}).view, "damaged")
    }

    function test_normalizeAutoLock() {
        var allowed = [0, 1, 5, 15, 30, 60, 480, 1440]
        compare(ChatStorage.AUTO_LOCK_MINUTES, allowed)
        for (var index = 0; index < allowed.length; index++)
            compare(ChatStorage.normalizeAutoLock(allowed[index]), allowed[index])
        // Anything else is "never": harmless, the folder just isn't locked by itself.
        var odd = [2, 10, 59, 61, 1441, -1, 1.5, "5", NaN, Infinity, null, undefined, true, {}, [5]]
        for (index = 0; index < odd.length; index++)
            compare(ChatStorage.normalizeAutoLock(odd[index]), 0, String(odd[index]))
    }

    function test_autoLockIntervals() {
        compare(ChatStorage.autoLockInterval(0), 0)
        compare(ChatStorage.autoLockInterval(1), 60000)
        compare(ChatStorage.autoLockInterval(60), 3600000)
        compare(ChatStorage.autoLockInterval(1440), 86400000)
        compare(ChatStorage.autoLockInterval(7), 0)
        compare(ChatStorage.autoLockCheckInterval(0), 0)
        compare(ChatStorage.autoLockCheckInterval(1), 15000)
        compare(ChatStorage.autoLockCheckInterval(5), 30000)
        compare(ChatStorage.autoLockCheckInterval(1440), 30000)
        compare(ChatStorage.autoLockCheckInterval("x"), 0)
    }

    function test_autoLockStep() {
        var minute = 60000
        function step(extra) {
            return ChatStorage.autoLockStep(Object.assign(
                {armed: true, minutes: 5, idleSince: 1000, now: 1000 + 5 * minute, busy: false}, extra))
        }
        compare(step({}), "lock")
        compare(step({now: 1000 + 5 * minute - 1}), "")
        compare(step({now: 1000 + 8 * 60 * minute}), "lock")
        compare(step({busy: true}), "wait")
        // Never while Chat is shown, never for "Never", never without a start time.
        compare(step({armed: false}), "")
        compare(step({armed: 1}), "")
        compare(step({minutes: 0}), "")
        compare(step({minutes: 7}), "")
        compare(step({idleSince: 0}), "")
        compare(step({idleSince: "1000"}), "")
        compare(step({now: NaN}), "")
        compare(step({now: undefined}), "")
        // The clock went back: start counting again.
        compare(step({now: 999}), "restart")
        compare(ChatStorage.autoLockStep(undefined), "")
    }

    function test_autoLockedMessage() {
        compare(ChatStorage.messageFor("auto-locked"), "auto-locked")
        compare(card({state: "locked", error: "auto-locked", hold: true}),
                {view: "unlock", message: "auto-locked"})
    }

    // --- R3: KDE Wallet unlock ---------------------------------------------------

    function test_unlockMethods() {
        compare(ChatStorage.UNLOCK_METHODS, ["passphrase", "wallet"])
        compare(ChatStorage.normalizeUnlockMethod("wallet"), "wallet")
        var others = ["passphrase", "fido2", "Wallet", "", null, undefined, 1, "wallet "]
        for (var index = 0; index < others.length; index++)
            compare(ChatStorage.normalizeUnlockMethod(others[index]), "passphrase", String(others[index]))
        compare(ChatStorage.effectiveUnlockMethod("wallet", "set-up"), "wallet")
        compare(ChatStorage.effectiveUnlockMethod("wallet", "off"), "passphrase")
        compare(ChatStorage.effectiveUnlockMethod("wallet", "unavailable"), "passphrase")
        compare(ChatStorage.effectiveUnlockMethod("wallet", ""), "passphrase")
        compare(ChatStorage.effectiveUnlockMethod("passphrase", "set-up"), "passphrase")
    }

    function test_walletVaultCommands() {
        var prefix = "env HEARTHWIRE_RUN=3 HEARTHWIRE_APPLET=5 python3 -P -m hearthwire --vault "
        compare(ChatStorage.vaultCommand("unlock", 3, 5), prefix + "unlock")
        compare(ChatStorage.vaultCommand("unlock", 3, 5, "passphrase"), prefix + "unlock")
        compare(ChatStorage.vaultCommand("unlock", 3, 5, "wallet"), prefix + "unlock --method wallet")
        compare(ChatStorage.vaultCommand("add-key", 3, 5, "wallet"), prefix + "add-key --method wallet")
        compare(ChatStorage.vaultCommand("remove-key", 3, 5, "wallet"), prefix + "remove-key --method wallet")
        compare(ChatStorage.vaultCommand("auto-unlock", 3, 5), prefix + "auto-unlock")
        // add-key and remove-key need wallet; nothing else takes a method.
        compare(ChatStorage.vaultCommand("add-key", 3, 5), "")
        compare(ChatStorage.vaultCommand("add-key", 3, 5, "passphrase"), "")
        compare(ChatStorage.vaultCommand("remove-key", 3, 5, "fido2"), "")
        compare(ChatStorage.vaultCommand("unlock", 3, 5, "fido2"), "")
        compare(ChatStorage.vaultCommand("unlock", 3, 5, "wallet --x"), "")
        compare(ChatStorage.vaultCommand("status", 3, 5, "wallet"), "")
        compare(ChatStorage.vaultCommand("auto-unlock", 3, 5, "wallet"), "")
        compare(ChatStorage.vaultCommand("lock", 3, 5, "passphrase"), "")
    }

    function test_walletStatusReply() {
        compare(ChatStorage.parseReply(
            "{\"ok\":true,\"state\":\"locked\",\"wallet\":\"off\",\"missing\":[\"openssl\",\"x\",\"qdbus6\",\"kwallet-query\"]}"),
            {ok: true, state: "locked", wallet: "off", missing: ["kwallet-query", "qdbus6", "openssl"]})
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"locked\",\"wallet\":\"maybe\"}").wallet,
                "unavailable")
        // Only locked/unlocked carry the wallet.
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"absent\",\"wallet\":\"set-up\"}"),
                {ok: true, state: "absent"})
        compare(ChatStorage.installCommand(["kwallet-query", "qdbus6", "openssl"], "arch"),
                "sudo pacman -S --needed kwallet qt6-tools openssl")
        compare(ChatStorage.installCommand(["qdbus6"], "arch"), "sudo pacman -S --needed qt6-tools")
    }

    function test_walletErrors() {
        var codes = ["not-set-up", "wallet-disabled", "wallet-failed", "wallet-mismatch", "wallet-write-failed"]
        for (var index = 0; index < codes.length; index++) {
            compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"" + codes[index] + "\"}"),
                    {ok: false, error: codes[index]})
            compare(ChatStorage.messageFor(codes[index]), codes[index])
        }
        // A closed wallet at Plasma start says nothing; the card offers Unlock.
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"wallet-closed\"}").error, "wallet-closed")
        compare(ChatStorage.messageFor("wallet-closed"), "")
        compare(card({state: "locked", error: "wallet-mismatch"}), {view: "unlock", message: "wallet-mismatch"})
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"wallet-other\"}").error, "failed")
    }

    function test_autoUnlockOnlyForALockedFolderWithAWalletSlot() {
        var base = {mode: "encrypted", state: "locked", wallet: "set-up", hold: false}
        verify(!ChatStorage.dropStep("auto-unlock", base))
        verify(ChatStorage.dropStep("auto-unlock", Object.assign({}, base, {state: "unlocked"})))
        verify(ChatStorage.dropStep("auto-unlock", Object.assign({}, base, {state: ""})))
        verify(ChatStorage.dropStep("auto-unlock", Object.assign({}, base, {wallet: "off"})))
        verify(ChatStorage.dropStep("auto-unlock", Object.assign({}, base, {wallet: "unavailable"})))
        verify(ChatStorage.dropStep("auto-unlock", Object.assign({}, base, {hold: true})))
        verify(ChatStorage.dropStep("auto-unlock", Object.assign({}, base, {mode: "memory"})))
        // Status first, then the unlock only when it says so.
        var next = ChatStorage.nextStep(["status", "auto-unlock"], {mode: "encrypted", state: ""})
        compare(next.step, "status")
        compare(ChatStorage.nextStep(next.queue, {mode: "encrypted", state: "locked", wallet: "off"}).step, "")
        compare(ChatStorage.nextStep(next.queue, base).step, "auto-unlock")
        // Wallet steps go when Stay signed in is turned off.
        compare(ChatStorage.queueForMode(["unlock-wallet", "auto-unlock", "add-key", "status"], "memory"),
                ["status"])
    }

    function test_walletStepOperations() {
        compare(ChatStorage.stepOperation("unlock-wallet"), "unlock")
        compare(ChatStorage.stepMethod("unlock-wallet"), "wallet")
        compare(ChatStorage.stepOperation("auto-unlock"), "auto-unlock")
        compare(ChatStorage.stepMethod("auto-unlock"), "")
        compare(ChatStorage.stepOperation("add-key"), "add-key")
        compare(ChatStorage.stepMethod("add-key"), "wallet")
        compare(ChatStorage.stepMethod("unlock"), "")
        compare(ChatStorage.vaultCommand(ChatStorage.stepOperation("unlock-wallet"), 1, 1,
                ChatStorage.stepMethod("unlock-wallet")),
                "env HEARTHWIRE_RUN=1 HEARTHWIRE_APPLET=1 python3 -P -m hearthwire --vault unlock --method wallet")
    }

    // M1: Unlock with shows the real slot, and a slot not applied.
    // --- 014 phase B: the app's keyring (Secret Service) ---------------------

    function test_keyringTool() {
        compare(ChatStorage.WALLET_TOOLS, ["kwallet-query", "qdbus6", "openssl", "secret-tool"])
        compare(ChatStorage.TOOL_PACKAGES.arch["secret-tool"], "libsecret")
        compare(ChatStorage.TOOL_PACKAGES.fedora["secret-tool"], "libsecret")
        compare(ChatStorage.TOOL_PACKAGES.debian["secret-tool"], "libsecret-tools")
        compare(ChatStorage.TOOL_PACKAGES.other["secret-tool"], "secret-tool")
        compare(ChatStorage.installCommand(["secret-tool"], "arch"), "sudo pacman -S --needed libsecret")
        compare(ChatStorage.installCommand(["secret-tool"], "fedora"), "sudo dnf install libsecret")
        compare(ChatStorage.installCommand(["secret-tool"], "debian"), "sudo apt install libsecret-tools")
        compare(ChatStorage.installCommand(["secret-tool"], "other"), "secret-tool")
        compare(ChatStorage.installCommand(["secret-tool", "openssl"], "arch"), "sudo pacman -S --needed openssl libsecret")
    }

    function test_keyringStatusReply() {
        // Missing tools keep the table's order (secret-tool last).
        compare(ChatStorage.parseReply(
            "{\"ok\":true,\"state\":\"locked\",\"wallet\":\"off\",\"keyring\":\"secret-service\",\"keyringStorage\":\"plain\",\"missing\":[\"secret-tool\",\"openssl\"]}"),
            {ok: true, state: "locked", wallet: "off", missing: ["openssl", "secret-tool"],
             keyring: "secret-service", keyringStorage: "plain"})
        compare(ChatStorage.parseReply(
            "{\"ok\":true,\"state\":\"unlocked\",\"wallet\":\"set-up\",\"keyring\":\"secret-service\",\"keyringStorage\":\"encrypted\"}"),
            {ok: true, state: "unlocked", wallet: "set-up", missing: [],
             keyring: "secret-service", keyringStorage: "encrypted"})
        // An odd storage word is "unknown"; an odd keyring word is dropped.
        compare(ChatStorage.parseReply(
            "{\"ok\":true,\"state\":\"locked\",\"wallet\":\"off\",\"keyring\":\"secret-service\",\"keyringStorage\":\"evil\"}").keyringStorage,
            "unknown")
        compare(ChatStorage.parseReply(
            "{\"ok\":true,\"state\":\"locked\",\"wallet\":\"off\",\"keyring\":\"kwallet\",\"keyringStorage\":\"plain\"}"),
            {ok: true, state: "locked", wallet: "off", missing: []})
        // A Plasma reply has neither field.
        compare(ChatStorage.parseReply("{\"ok\":true,\"state\":\"locked\",\"wallet\":\"off\"}"),
                {ok: true, state: "locked", wallet: "off", missing: []})
    }

    function test_keyringWarning() {
        compare(ChatStorage.keyringWarning("secret-service", "plain"), "plain")
        compare(ChatStorage.keyringWarning("secret-service", "unknown"), "unknown")
        compare(ChatStorage.keyringWarning("secret-service", "encrypted"), "")
        // Odd, missing or empty storage words warn as unknown (fail closed).
        compare(ChatStorage.keyringWarning("secret-service", ""), "unknown")
        compare(ChatStorage.keyringWarning("secret-service", undefined), "unknown")
        compare(ChatStorage.keyringWarning("secret-service", "Plain"), "unknown")
        // Anything but the exact keyring word never warns (the widget).
        compare(ChatStorage.keyringWarning("", "plain"), "")
        compare(ChatStorage.keyringWarning(undefined, "plain"), "")
        compare(ChatStorage.keyringWarning(null, "unknown"), "")
        compare(ChatStorage.keyringWarning("kwallet", "plain"), "")
        compare(ChatStorage.keyringWarning("Secret-Service", "plain"), "")
    }

    function test_keyringNeedsConfirm() {
        compare(ChatStorage.keyringNeedsConfirm("plain"), true)
        compare(ChatStorage.keyringNeedsConfirm("unknown"), true)
        compare(ChatStorage.keyringNeedsConfirm(""), true)
        compare(ChatStorage.keyringNeedsConfirm(undefined), true)
        compare(ChatStorage.keyringNeedsConfirm("Encrypted"), true)
        compare(ChatStorage.keyringNeedsConfirm("encrypted"), false)
    }

    // The keyring changes no unlock word and no error code.
    function test_keyringKeepsTheUnlockContract() {
        compare(ChatStorage.UNLOCK_METHODS, ["passphrase", "wallet"])
        compare(ChatStorage.vaultCommand("add-key", 1, 2, "wallet"),
                "env HEARTHWIRE_RUN=1 HEARTHWIRE_APPLET=2 python3 -P -m hearthwire --vault add-key --method wallet")
        compare(ChatStorage.parseReply("{\"ok\":false,\"error\":\"wallet-closed\"}"), {ok: false, error: "wallet-closed"})
    }

    function test_walletChoice() {
        compare(ChatStorage.walletChoice("wallet", "set-up"), { shown: "wallet", notApplied: false })
        compare(ChatStorage.walletChoice("passphrase", "set-up"), { shown: "wallet", notApplied: true })
        compare(ChatStorage.walletChoice("odd", "set-up"), { shown: "wallet", notApplied: true })
        compare(ChatStorage.walletChoice("wallet", "off"), { shown: "passphrase", notApplied: false })
        compare(ChatStorage.walletChoice("passphrase", "off"), { shown: "passphrase", notApplied: false })
        compare(ChatStorage.walletChoice("wallet", "unavailable"), { shown: "passphrase", notApplied: false })
        compare(ChatStorage.walletChoice("wallet", ""), { shown: "passphrase", notApplied: false })
    }

    // --- one profile per site (policy 3c) ----------------------------------

    readonly property string run: "/run/user/1000"
    readonly property var validIds: ChatStorage.BUILTIN_SITE_IDS.concat(
        ["user-00000000", "user-0123abcd", "user-ffffffff", "user-deadbeef"])
    readonly property var invalidIds: [
        "", "ollama", "Claude", "claude ", " claude", "claude,chatgpt", "claude2", "local/..",
        "user-", "user-1234567", "user-123456789", "user-ABCDEF12", "user-0123abcg", "user_01234567",
        "xuser-01234567", "user-01234567\n", "site-claude", "../claude", "toString", "__proto__",
        "constructor", null, undefined, 7, ["claude"], {id: "claude"}
    ]

    // The grammar is exactly the built-in web sites of ChatSites.js
    // (Ollama is not one) plus user- and 8 lowercase hex digits.
    function test_siteIdGrammar() {
        compare(ChatStorage.BUILTIN_SITE_IDS, ChatSites.siteIds())
        compare(ChatStorage.BUILTIN_SITE_IDS, ["claude", "chatgpt", "grok", "gemini", "copilot", "mscopilot", "local"])
        validIds.forEach(function (id) { verify(ChatStorage.isSiteId(id), String(id)) })
        invalidIds.forEach(function (id) { verify(!ChatStorage.isSiteId(id), String(id)) })
    }

    function test_siteProfileNamesAndPaths() {
        compare(ChatStorage.siteProfileName(7, 3, "claude"), "applet-7-g3-claude")
        compare(ChatStorage.siteProfilePath("file:///run/user/1000", 7, 3, "claude"),
                "/run/user/1000/hearthwire/vault/web/applet-7-g3/site-claude")
        compare(ChatStorage.siteProfileName(7, 3, "user-0123abcd"), "applet-7-g3-user-0123abcd")
        compare(ChatStorage.siteProfilePath(run, 7, 3, "user-0123abcd"),
                "/run/user/1000/hearthwire/vault/web/applet-7-g3/site-user-0123abcd")
        // Bad parts other than the id give "" too.
        compare(ChatStorage.siteProfileName(-1, 3, "claude"), "")
        compare(ChatStorage.siteProfileName(7, "3", "claude"), "")
        compare(ChatStorage.siteProfilePath("", 7, 3, "claude"), "")
        compare(ChatStorage.siteProfilePath("run/user", 7, 3, "claude"), "")
        compare(ChatStorage.siteProfilePath(run, 7, -1, "claude"), "")
    }

    // Every pair of distinct valid ids: different names and paths. None
    // is the old shared name or the container; every path ends in
    // /site-<id>, every name in -<id>.
    function test_siteProfilesNeverShareStorage_data() {
        var rows = []
        for (var a = 0; a < validIds.length; a++) {
            for (var b = 0; b < validIds.length; b++) {
                if (a !== b)
                    rows.push({tag: validIds[a] + "/" + validIds[b], first: validIds[a], second: validIds[b]})
            }
        }
        return rows
    }

    function test_siteProfilesNeverShareStorage(data) {
        var shared = ChatStorage.profileName(7, 3)
        var container = ChatStorage.profilePath(run, 7, 3)
        var names = [data.first, data.second].map(function (id) { return ChatStorage.siteProfileName(7, 3, id) })
        var paths = [data.first, data.second].map(function (id) { return ChatStorage.siteProfilePath(run, 7, 3, id) })
        verify(names[0] !== names[1], names.join(" = "))
        verify(paths[0] !== paths[1], paths.join(" = "))
        ;[data.first, data.second].forEach(function (id, index) {
            verify(names[index] !== "" && paths[index] !== "")
            verify(names[index] !== shared, names[index])
            verify(paths[index] !== container, paths[index])
            verify(paths[index] !== ChatStorage.profilePath(run, 7, 3) + "/", paths[index])
            compare(paths[index].slice(-("/site-" + id).length), "/site-" + id)
            compare(paths[index], container + "/site-" + id)
            compare(names[index].slice(-("-" + id).length), "-" + id)
            // One folder level below the container, nothing else.
            compare(paths[index].split("/").length, container.split("/").length + 1)
        })
        // Other applets and generations never meet either.
        verify(ChatStorage.siteProfilePath(run, 7, 4, data.first) !== paths[0])
        verify(ChatStorage.siteProfilePath(run, 8, 3, data.first) !== paths[0])
        verify(ChatStorage.siteProfileName(7, 4, data.first) !== names[0])
    }

    function test_invalidSiteIdsHaveNoProfile_data() {
        return invalidIds.map(function (id, index) { return {tag: index + ": " + JSON.stringify(id), id: id} })
    }

    function test_invalidSiteIdsHaveNoProfile(data) {
        compare(ChatStorage.siteProfileName(7, 3, data.id), "")
        compare(ChatStorage.siteProfilePath(run, 7, 3, data.id), "")
        compare(ChatStorage.webDataCommand("remove-site", "encrypted", 7, 3, null, 1, data.id), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 7, 3, null, 1, ["claude", data.id]), "")
        compare(ChatStorage.webDataCommand("prune", "encrypted", 7, 3, null, 1, [data.id]), "")
    }

    readonly property string prefix: "env HEARTHWIRE_RUN=9 HEARTHWIRE_APPLET=5 python3 -P -m hearthwire --web-data "

    function test_siteWebDataCommands() {
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, 2, null, 9, ["claude", "user-0123abcd"]),
                prefix + "prepare --store encrypted --applet 5 --generation 2 --sites claude,user-0123abcd")
        // No sites: only the generation folder.
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, 2, null, 9, []),
                prefix + "prepare --store encrypted --applet 5 --generation 2")
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, null, 9, ChatStorage.BUILTIN_SITE_IDS),
                prefix + "prune --store encrypted --applet 5 --generation 2 "
                + "--known claude,chatgpt,grok,gemini,copilot,mscopilot,local")
        compare(ChatStorage.webDataCommand("remove-site", "encrypted", 5, 2, null, 9, "gemini"),
                prefix + "remove-site --store encrypted --applet 5 --generation 2 --site gemini")
        var many = []
        for (var index = 0; index < 207; index++)
            many.push("user-" + ("0000000" + index.toString(16)).slice(-8))
        verify(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, null, 9, many) !== "")
    }

    function test_siteWebDataCommandsRejectAnythingElse() {
        // prune never runs without a list: it would delete every site.
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, null, 9, []), "")
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, null, 9), "")
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, null, 9, "claude"), "")
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, null, null, 9, ["claude"]), "")
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, 1, 9, ["claude"]), "")
        compare(ChatStorage.webDataCommand("prune", "folder", 5, 2, null, 9, ["claude"]), "")
        // Twice the same id, or too many.
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, 2, null, 9, ["claude", "claude"]), "")
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, null, 9, ["local", "local"]), "")
        var many = []
        for (var index = 0; index < 208; index++)
            many.push("user-" + ("0000000" + index.toString(16)).slice(-8))
        compare(ChatStorage.webDataCommand("prune", "encrypted", 5, 2, null, 9, many), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, 2, null, 9, many), "")
        compare(ChatStorage.webDataCommand("prepare", "encrypted", 5, 2, null, 9, "claude"), "")
        // remove-site: exactly one checked id and a generation.
        compare(ChatStorage.webDataCommand("remove-site", "encrypted", 5, 2, null, 9, ["claude"]), "")
        compare(ChatStorage.webDataCommand("remove-site", "encrypted", 5, 2, null, 9), "")
        compare(ChatStorage.webDataCommand("remove-site", "encrypted", 5, null, null, 9, "claude"), "")
        compare(ChatStorage.webDataCommand("remove-site", "encrypted", 5, 2, null, -1, "claude"), "")
        // remove takes no sites.
        compare(ChatStorage.webDataCommand("remove", "encrypted", 5, null, 2, 9, ["claude"]), "")
    }

    function test_siteStepsOnlyWhileEncrypted() {
        ["prune", "remove-site"].forEach(function (step) {
            verify(ChatStorage.dropStep(step, {mode: "memory"}), step)
            verify(!ChatStorage.dropStep(step, {mode: "encrypted", state: "unlocked"}), step)
            compare(ChatStorage.queueForMode(["wait", step], "memory"), ["wait"])
            compare(ChatStorage.stepOperation(step), step)
        })
    }

    function test_pendingClears() {
        compare(ChatStorage.parsePendingClears(""), [])
        compare(ChatStorage.parsePendingClears("claude"), ["claude"])
        compare(ChatStorage.parsePendingClears("claude,user-0123abcd"), ["claude", "user-0123abcd"])
        // Strict: only whole valid ids, each once; the rest is dropped.
        compare(ChatStorage.parsePendingClears("claude,claude,../x,ollama, gemini,gemini ,,local"),
                ["claude", "local"])
        compare(ChatStorage.parsePendingClears(null), [])
        compare(ChatStorage.parsePendingClears(7), [])
        compare(ChatStorage.parsePendingClears(["claude"]), [])
        compare(ChatStorage.pendingClearsText([]), "")
        compare(ChatStorage.pendingClearsText(["claude", "gemini"]), "claude,gemini")
        compare(ChatStorage.pendingClearsText(["claude", "claude"]), null)
        compare(ChatStorage.pendingClearsText(["ollama"]), null)
        compare(ChatStorage.pendingClearsText("claude"), null)
        var many = []
        for (var index = 0; index < 208; index++)
            many.push("user-" + ("0000000" + index.toString(16)).slice(-8))
        compare(ChatStorage.pendingClearsText(many), null)
        compare(ChatStorage.pendingClearsText(many.slice(0, 207)), many.slice(0, 207).join(","))
        // Round trip.
        compare(ChatStorage.parsePendingClears(ChatStorage.pendingClearsText(many.slice(0, 207))), many.slice(0, 207))
    }

    // A site's delete runs only while the folder is unlocked; else it stays owed.
    function test_removeSiteOnlyWhileUnlocked() {
        verify(ChatStorage.dropStep("remove-site", {mode: "encrypted", state: "locked"}))
        verify(ChatStorage.dropStep("remove-site", {mode: "encrypted", state: ""}))
        verify(!ChatStorage.dropStep("remove-site", {mode: "encrypted", state: "unlocked"}))
    }

    // A list from C++ (QVariantList) is no JS Array.
    QtObject {
        id: holder
        property list<string> ids: ["claude", "user-0123abcd"]
    }

    // SEC-I1: lists from C++ work, anything else holds nothing.
    function test_listHas() {
        verify(!Array.isArray(holder.ids), "the case under test really is no Array")
        verify(ChatStorage.listHas(holder.ids, "claude"))
        verify(ChatStorage.listHas(holder.ids, "user-0123abcd"))
        verify(!ChatStorage.listHas(holder.ids, "gemini"))
        verify(ChatStorage.listHas(["claude"], "claude"))
        verify(!ChatStorage.listHas(["claude"], "Claude"))
        verify(!ChatStorage.listHas("claude", "claude"))
        verify(!ChatStorage.listHas("xclaudex", "c"))
        verify(!ChatStorage.listHas({claude: true}, "claude"))
        verify(!ChatStorage.listHas({length: 1, 0: "claude"}, "gemini"))
        verify(!ChatStorage.listHas({length: -1}, "claude"))
        verify(!ChatStorage.listHas({length: "1", 0: "claude"}, "claude"))
        verify(!ChatStorage.listHas(null, "claude"))
        verify(!ChatStorage.listHas(undefined, "claude"))
        verify(!ChatStorage.listHas(7, "claude"))
    }

    // SEC-I4: at most 207 kept, so the list after a delete always stores.
    function test_pendingClearsAreCapped() {
        var many = []
        for (var index = 0; index < 300; index++)
            many.push("user-" + ("0000000" + index.toString(16)).slice(-8))
        var parsed = ChatStorage.parsePendingClears(many.join(","))
        compare(parsed.length, 207)
        compare(parsed, many.slice(0, 207))
        verify(ChatStorage.pendingClearsText(parsed) !== null)
        verify(ChatStorage.pendingClearsText(parsed.slice(1)) !== null)
        // Bad parts don't count against the cap.
        compare(ChatStorage.parsePendingClears(["x", "claude"].concat(many).join(",")).length, 207)
        compare(ChatStorage.parsePendingClears(["x", "claude"].concat(many).join(","))[0], "claude")
    }
}
