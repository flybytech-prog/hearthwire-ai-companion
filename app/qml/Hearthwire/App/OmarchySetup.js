.pragma library

// The Omarchy page's pure logic (task 015 phase C). Nothing here starts
// anything: the page runs the commands built here through the app's
// DataSource (ProcessRunner, which runs only the helper) and keeps what
// parseReply() gives back. Every reply is untrusted: it is reduced to
// checked values, and an error is only ever one of the fixed codes below,
// never the helper's text.
//
// - The key grammar mirrors src/OmarchyGrammar.h and the helper
//   (tests/fixtures/omarchy_keys.json): the picker only builds keys that
//   pass it, and the command builders check again.
// - Commands carry fixed words, a catalog id list and a checked key, never
//   free text. The env word HEARTHWIRE_RUN only makes each source name
//   unique (HelperCommand allows it; the helper ignores it).

// The provider ids in catalog order, and their names (ProviderCatalog.js;
// tst_omarchy_setup.qml compares them).
var CATALOG_IDS = ["claude", "codex", "cursor", "antigravity", "copilot", "devin", "grok"]
var DISPLAY_NAMES = {
    claude: "Claude Code", codex: "Codex", cursor: "Cursor", antigravity: "Antigravity",
    copilot: "GitHub Copilot", devin: "Devin", grok: "Grok"
}

var DEFAULT_KEY = "SUPER+CTRL+ALT+U"
var MODIFIERS = ["SUPER", "CTRL", "ALT", "SHIFT"]
var MAX_KEY_LENGTH = 24
// A..Z, 0..9, F1..F12: the only keys the picker lists.
var KEY_CHOICES = (function () {
    var list = []
    for (var c = 65; c <= 90; c++)
        list.push(String.fromCharCode(c))
    for (var d = 0; d <= 9; d++)
        list.push(String(d))
    for (var f = 1; f <= 12; f++)
        list.push("F" + f)
    return list
})()

var KEY_PATTERN = /^(SUPER\+)?(CTRL\+)?(ALT\+)?(SHIFT\+)?([A-Z]|[0-9]|F[1-9]|F1[0-2])$/
var FUNCTION_KEY = /^F([1-9]|1[0-2])$/

// The helper's error codes the page has a sentence for. "timeout" and
// "failed" are the app's own (the time limit; anything unreadable).
var ERROR_CODES = ["not-omarchy", "unsafe-file", "key-taken", "bad-key", "config-error-restored", "missing-tool",
                   "os-error", "interrupted"]
var MAX_REPLY = 64 * 1024
var MAX_INT = 2147483648
var HYPRLAND_KINDS = ["lua", "conf", "none"]

// ---- the key ---------------------------------------------------------------

function isValidKey(key) {
    return parseKey(key) !== null
}

// {mods: {SUPER, CTRL, ALT, SHIFT}, key} for a canonical key, else null.
function parseKey(key) {
    if (typeof key !== "string" || key.length > MAX_KEY_LENGTH)
        return null
    var match = KEY_PATTERN.exec(key)
    if (match === null)
        return null
    var mods = { SUPER: !!match[1], CTRL: !!match[2], ALT: !!match[3], SHIFT: !!match[4] }
    if (keyProblem(mods, match[5]) !== "")
        return null
    return { mods: mods, key: match[5] }
}

// Why a choice is no shortcut: "" (it is one), "no-key", "no-modifier" (at
// least one of SUPER, CTRL, ALT) or "console-switch" (CTRL+ALT+F1..F12).
// A modifier counts only when it is exactly true.
function keyProblem(mods, key) {
    if (typeof key !== "string" || KEY_CHOICES.indexOf(key) < 0)
        return "no-key"
    var held = mods !== null && typeof mods === "object" ? mods : {}
    if (held.SUPER !== true && held.CTRL !== true && held.ALT !== true)
        return "no-modifier"
    if (held.CTRL === true && held.ALT === true && FUNCTION_KEY.test(key))
        return "console-switch"
    return ""
}

// The canonical key for a choice (SUPER, CTRL, ALT, SHIFT, then the key), or
// "" when it is not a valid one. The picker emits nothing else.
function composeKey(mods, key) {
    if (keyProblem(mods, key) !== "")
        return ""
    var parts = []
    for (var i = 0; i < MODIFIERS.length; i++) {
        if (mods[MODIFIERS[i]] === true)
            parts.push(MODIFIERS[i])
    }
    parts.push(key)
    var composed = parts.join("+")
    return isValidKey(composed) ? composed : ""
}

// "SUPER+CTRL+ALT+U" shown as "SUPER + CTRL + ALT + U"; "" for a bad key.
function displayKey(key) {
    return isValidKey(key) ? key.split("+").join(" + ") : ""
}

// The lines to add to a Hyprland config by hand (plain Hyprland, or a Lua
// config Hearthwire can't change), for the key (the default if it is not a
// valid one). Hyprland 0.53+ rule syntax.
function manualLines(key) {
    var parsed = parseKey(key) || parseKey(DEFAULT_KEY)
    var held = []
    for (var i = 0; i < MODIFIERS.length; i++) {
        if (parsed.mods[MODIFIERS[i]])
            held.push(MODIFIERS[i])
    }
    var lines = ["bind = " + held.join(" ") + ", " + parsed.key + ", exec, /usr/bin/hearthwire-hyprland --toggle"]
    var classes = ["hearthwire-hyprland", "hearthwire-askpass"]
    for (var c = 0; c < classes.length; c++) {
        lines.push("windowrule = float on, match:class ^(" + classes[c] + ")$")
        lines.push("windowrule = center on, match:class ^(" + classes[c] + ")$")
    }
    return lines
}

// ---- commands -----------------------------------------------------------------

function validRun(run) {
    return typeof run === "number" && Number.isInteger(run) && run >= 0 && run <= MAX_INT
}

function prefix(run) {
    return validRun(run) ? "env HEARTHWIRE_RUN=" + run + " python3 -P -m hearthwire" : ""
}

function statusCommand(run) {
    var p = prefix(run)
    return p === "" ? "" : p + " --omarchy-setup status"
}

// op: add | remove; item: keybind | autostart | bar. The key is used (and
// required) only by add keybind. Anything off gives "" and nothing runs.
function setupCommand(run, op, item, key) {
    var p = prefix(run)
    if (p === "" || (op !== "add" && op !== "remove"))
        return ""
    if (item !== "keybind" && item !== "autostart" && item !== "bar")
        return ""
    var command = p + " --omarchy-setup " + op + " --" + item
    if (op === "add" && item === "keybind") {
        if (!isValidKey(key))
            return ""
        command += " --key " + key
    }
    return command
}

// --agents-panel clear. keep: undefined/null = remove all of ours; an array
// = keep the records of those ids ([] = none).
function clearCommand(run, keep) {
    var p = prefix(run)
    if (p === "")
        return ""
    var command = p + " --agents-panel clear"
    if (Array.isArray(keep)) {
        var ids = CATALOG_IDS.filter(function (id) {
            return keep.indexOf(id) >= 0
        })
        command += " --keep-providers=" + (ids.length === 0 ? "none" : ids.join(","))
    }
    return command
}

// The page's own time limit per call, in ms, above the helper's own worst
// cases so the helper always ends (and undoes) a slow call itself. Each
// helper run has one deadline that its lock wait, every tool call and wait
// and the status it replies with share; only an undo runs past it
// (docs/provider-contracts.md "Time bounds"):
// - add --bar: deadline 64 s + 0.3 s to stop a cut call + an undo of about
//   4.3 s = about 68.6 s, so 75 s;
// - remove --bar: deadline 54 s + 0.3 s, about 54.3 s, so 60 s;
// - keybind and autostart add/change/remove: deadline 53 s + one 1 s write
//   gap + an undo of about 4.3 s = about 58.3 s, so 65 s;
// - status: deadline 14 s + 0.3 s, so 20 s; clear runs no tool: 20 s.
// A status cut short by the deadline says keyConflict null (can't tell).
// The app's general limit (ProcessRunner, 180 s) is only the last backstop.
function timeoutMs(op, item) {
    if (op === "add" && item === "bar")
        return 75000
    if (op === "remove" && item === "bar")
        return 60000
    if (op === "status" || op === "clear")
        return 20000
    return 65000
}

// ---- replies --------------------------------------------------------------------

function boolOr(value, fallback) {
    return typeof value === "boolean" ? value : fallback
}

function normalizeCollectors(value) {
    if (!Array.isArray(value))
        return []
    return CATALOG_IDS.filter(function (id) {
        return value.indexOf(id) >= 0
    })
}

// A setup/status reply reduced to checked values; null when it has no
// boolean "omarchy". Missing fields read as the safe value (bar: null =
// can't tell).
function normalizeStatus(reply) {
    if (typeof reply.omarchy !== "boolean")
        return null
    return {
        omarchy: reply.omarchy,
        hyprland: HYPRLAND_KINDS.indexOf(reply.hyprland) >= 0 ? reply.hyprland : "none",
        keybind: boolOr(reply.keybind, false),
        key: isValidKey(reply.key) ? reply.key : null,
        keyConflict: boolOr(reply.keyConflict, null),
        autostart: boolOr(reply.autostart, false),
        bar: boolOr(reply.bar, null),
        barOutdated: boolOr(reply.barOutdated, false),
        barOrphan: boolOr(reply.barOrphan, false),
        collectors: normalizeCollectors(reply.collectors)
    }
}

// {ok, error, status, removed} for one helper call. error is "" or one of
// ERROR_CODES, "timeout" (the app stopped it) or "failed" (anything else:
// no or unreadable answer, an unknown code). status is the reduced setup
// state (null when the reply has none); removed is the count of an
// `--agents-panel clear` reply, else -1. The helper's own text is never
// passed on.
function parseReply(exitCode, stdout) {
    var result = { ok: false, error: "failed", status: null, removed: -1 }
    var reply = null
    if (typeof stdout === "string" && stdout.length > 0 && stdout.length <= MAX_REPLY) {
        try {
            var parsed = JSON.parse(stdout)
            if (parsed !== null && typeof parsed === "object" && !Array.isArray(parsed))
                reply = parsed
        } catch (error) {
            reply = null
        }
    }
    if (reply !== null && reply.ok === false && ERROR_CODES.indexOf(reply.error) >= 0) {
        result.error = reply.error
        return result
    }
    if (exitCode === 143) {
        result.error = "interrupted"
        return result
    }
    if (exitCode === 124) {
        result.error = "timeout"
        return result
    }
    if (reply === null || reply.ok !== true || exitCode !== 0)
        return result
    result.ok = true
    result.error = ""
    result.status = normalizeStatus(reply)
    if (typeof reply.removed === "number" && Number.isInteger(reply.removed) && reply.removed >= 0
            && reply.removed <= MAX_INT)
        result.removed = reply.removed
    return result
}

// ---- derived state --------------------------------------------------------------

// "off" | "on" | "outdated" | "orphan" | "unknown" (can't tell).
function barState(status) {
    if (status === null || typeof status !== "object")
        return "unknown"
    if (status.barOrphan === true)
        return "orphan"
    if (status.bar === null)
        return "unknown"
    if (status.bar === false)
        return "off"
    return status.barOutdated === true ? "outdated" : "on"
}

// The per-provider switches when the feature is first turned on: off where
// Omarchy has a collector of its own, on elsewhere.
function panelDefaults(collectors) {
    var covered = normalizeCollectors(collectors)
    var map = {}
    for (var i = 0; i < CATALOG_IDS.length; i++)
        map[CATALOG_IDS[i]] = covered.indexOf(CATALOG_IDS[i]) < 0
    return map
}

// The ids switched on in a {id: bool} map, in catalog order.
function panelList(map) {
    if (map === null || typeof map !== "object")
        return []
    return CATALOG_IDS.filter(function (id) {
        return map[id] === true
    })
}

// The tracked providers (the plasmoid's trackedProviders, a JSON list), in
// catalog order; every provider when it can't be read.
function trackedIds(json) {
    try {
        var parsed = JSON.parse(json || "")
        if (Array.isArray(parsed)) {
            return CATALOG_IDS.filter(function (id) {
                return parsed.indexOf(id) >= 0
            })
        }
    } catch (error) {
    }
    return CATALOG_IDS.slice()
}
