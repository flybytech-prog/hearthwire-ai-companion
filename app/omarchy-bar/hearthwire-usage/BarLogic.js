.pragma library

// Pure logic of the Hearthwire Omarchy bar widget (task 015, phase P).
// No I/O here: the widget hands in file text and the clock, and shows what
// comes back. The widget reads one file, the bar file the helper writes
// (plan "Bar file"): {"format":"hearthwire-bar","version":1,"updatedAt":
// "YYYY-MM-DDTHH:MM:SSZ","text":S,"tooltip":S,"class":C}.
// Everything that does not match exactly is refused and the widget shows the
// "no usage" state. Strings are plain text only (markup defence, ledger row 29).

var MAX_BYTES = 4096
var FORMAT = "hearthwire-bar"
var VERSION = 1
// The app refreshes every 1, 5, 15, 30 or 60 min. 125 min = two 60 min refreshes
// (one may be missed) plus 5 min slack; check_omarchy_bar.py ties it to that list.
var STALE_AFTER_MS = 125 * 60 * 1000
var FUTURE_SLACK_MS = 5 * 60 * 1000
var DASH = "\u2013"
var NO_USAGE_TOOLTIP = "Hearthwire: no usage yet"
var CHARSET_EXTRA = " %:.,()/+\n-"
// The shape YYYY-MM-DDTHH:MM:SSZ, one character class per position:
// d = digit, anything else = that exact character.
var STAMP_SHAPE = "dddd-dd-ddTdd:dd:ddZ"
var CLASSES = ["normal", "warn", "critical", "none"]
var KEYS = ["class", "format", "text", "tooltip", "updatedAt", "version"]
var MAX_TEXT = 8
// How often the widget re-reads the file (and re-checks the clock): fast while no valid
// file has been read yet (the file may appear after the widget loaded), slow afterwards.
var FAST_RELOAD_MS = 5000
var SLOW_RELOAD_MS = 60000

function noUsage() {
    return { state: "nousage", text: DASH, tooltip: NO_USAGE_TOOLTIP, cls: "none", role: "dim" }
}

// Length of `s` in UTF-8 bytes (the cap is on bytes, not UTF-16 units).
function utf8Length(s) {
    var n = 0
    for (var i = 0; i < s.length; i++) {
        var c = s.charCodeAt(i)
        if (c < 0x80) n += 1
        else if (c < 0x800) n += 2
        else if (c >= 0xD800 && c <= 0xDBFF) { n += 4; i++ }
        else n += 3
    }
    return n
}

// The bar charset (same as the helper's): A-Z a-z 0-9 and " %:.,()/+\n-".
// Written as a loop: this plugin source has no regular expressions.
function isPlainString(v) {
    if (typeof v !== "string") return false
    for (var i = 0; i < v.length; i++) {
        var c = v.charCodeAt(i)
        var ok = (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122)
        if (!ok && CHARSET_EXTRA.indexOf(v.charAt(i)) < 0) return false
    }
    return true
}

function isStamp(v) {
    if (typeof v !== "string" || v.length !== STAMP_SHAPE.length) return false
    for (var i = 0; i < v.length; i++) {
        var c = v.charCodeAt(i)
        if (STAMP_SHAPE.charAt(i) === "d") {
            if (c < 48 || c > 57) return false
        } else if (v.charAt(i) !== STAMP_SHAPE.charAt(i)) {
            return false
        }
    }
    return true
}

// The bar file's absolute path. `home` and `xdgState` are the values of HOME
// and XDG_STATE_HOME. An XDG value is used only when it starts with "/"; a
// HOME that does not start with "/" gives "" (no path, nothing is read).
function barFilePath(home, xdgState) {
    var base = ""
    if (typeof xdgState === "string" && xdgState.charAt(0) === "/") {
        base = xdgState
    } else if (typeof home === "string" && home.charAt(0) === "/") {
        base = home + "/.local/state"
    } else {
        return ""
    }
    while (base.length > 1 && base.charAt(base.length - 1) === "/") base = base.slice(0, -1)
    if (base === "/") base = ""
    return base + "/hearthwire/bar/usage.json"
}

function pad2(n) {
    return (n < 10 ? "0" : "") + n
}

// "HH:MM" of a time stamp in the local zone.
function clock(ms) {
    var d = new Date(ms)
    return pad2(d.getHours()) + ":" + pad2(d.getMinutes())
}

// Parse and validate the file text. `nowMs` is Date.now(). Returns
// {state: "ok"|"stale"|"nousage", text, tooltip, cls, role}; text and
// tooltip are always charset-checked strings (or the fixed ones above).
function evaluate(content, nowMs) {
    if (typeof content !== "string" || content.length === 0) return noUsage()
    if (utf8Length(content) > MAX_BYTES) return noUsage()
    var obj
    try {
        obj = JSON.parse(content)
    } catch (e) {
        return noUsage()
    }
    if (obj === null || typeof obj !== "object" || Array.isArray(obj)) return noUsage()
    var keys = Object.keys(obj).sort()
    if (keys.length !== KEYS.length) return noUsage()
    for (var i = 0; i < KEYS.length; i++) {
        if (keys[i] !== KEYS[i]) return noUsage()
    }
    if (obj.format !== FORMAT || obj.version !== VERSION) return noUsage()
    if (!isPlainString(obj.text) || !isPlainString(obj.tooltip)) return noUsage()
    if (obj.text.length > MAX_TEXT || obj.text.indexOf("\n") >= 0) return noUsage()
    if (typeof obj.class !== "string" || CLASSES.indexOf(obj.class) < 0) return noUsage()
    if (!isStamp(obj.updatedAt)) return noUsage()
    var at = Date.parse(obj.updatedAt)
    if (isNaN(at) || typeof nowMs !== "number" || isNaN(nowMs)) return noUsage()
    // An impossible date (2026-02-31) rolls over in Date.parse: refuse it.
    if (new Date(at).toISOString().slice(0, 19) + "Z" !== obj.updatedAt) return noUsage()

    var age = nowMs - at
    if (age > STALE_AFTER_MS || age < -FUTURE_SLACK_MS) {
        return { state: "stale", text: DASH, tooltip: "Hearthwire: not updated since " + clock(at),
                 cls: "none", role: "dim" }
    }
    var text = obj.text === "" ? DASH : obj.text
    var tooltip = obj.tooltip === "" ? NO_USAGE_TOOLTIP : obj.tooltip
    return { state: "ok", text: text, tooltip: tooltip, cls: obj.class, role: roleFor(obj.class, obj.text) }
}

// Colour role of a class: "normal" and "dim" use the bar foreground (dim is
// shown faded), "warn" a fixed amber, "critical" the bar's urgent colour.
function roleFor(cls, text) {
    if (cls === "critical") return "critical"
    if (cls === "warn") return "warn"
    if (cls === "none" || text === "") return "dim"
    return "normal"
}

var WARN_COLOR = "#e0af68"

function colorFor(role, bar) {
    var fg = (bar && bar.foreground) ? bar.foreground : "#cccccc"
    if (role === "critical") return (bar && bar.urgent) ? bar.urgent : "#f7768e"
    if (role === "warn") return WARN_COLOR
    return fg
}

function opacityFor(role) {
    return role === "dim" ? 0.6 : 1.0
}

// Timer interval for a view state: "ok" and "stale" mean a valid file was read.
function reloadInterval(state) {
    return (state === "ok" || state === "stale") ? SLOW_RELOAD_MS : FAST_RELOAD_MS
}
