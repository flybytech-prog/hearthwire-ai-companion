import QtQuick
import QtTest
import "../../omarchy-bar/hearthwire-usage/BarLogic.js" as BarLogic

// Task 015 phase P: BarLogic.js, the pure logic of the Omarchy bar widget.
TestCase {
    id: tc
    name: "OmarchyBarLogic"

    readonly property double now: Date.parse("2026-11-30T12:00:00Z")

    function file(over) {
        var o = { format: "hearthwire-bar", version: 1, updatedAt: "2026-11-30T11:59:00Z",
                  text: "72%", tooltip: "Claude: 5-hour 72%, 7-day 10%", "class": "warn" }
        for (var k in over) {
            if (over[k] === undefined) delete o[k]
            else o[k] = over[k]
        }
        return JSON.stringify(o)
    }

    function isNoUsage(v) {
        compare(v.state, "nousage")
        compare(v.text, "–")
        compare(v.tooltip, "Hearthwire: no usage yet")
        compare(v.role, "dim")
    }

    function test_valid() {
        var v = BarLogic.evaluate(file({}), now)
        compare(v.state, "ok")
        compare(v.text, "72%")
        compare(v.tooltip, "Claude: 5-hour 72%, 7-day 10%")
        compare(v.cls, "warn")
        compare(v.role, "warn")
    }

    function test_classes() {
        compare(BarLogic.evaluate(file({ "class": "normal", text: "10%" }), now).role, "normal")
        compare(BarLogic.evaluate(file({ "class": "critical", text: "90%" }), now).role, "critical")
        var none = BarLogic.evaluate(file({ "class": "none", text: "", tooltip: "Hearthwire: no usage yet" }), now)
        compare(none.state, "ok")
        compare(none.text, "–")
        compare(none.role, "dim")
        isNoUsage(BarLogic.evaluate(file({ "class": "urgent" }), now))
        isNoUsage(BarLogic.evaluate(file({ "class": 1 }), now))
    }

    function test_multiline_tooltip() {
        var v = BarLogic.evaluate(file({ tooltip: "A: x 1%\nB: y 2%" }), now)
        compare(v.state, "ok")
        compare(v.tooltip, "A: x 1%\nB: y 2%")
    }

    function test_oversize() {
        var big = BarLogic.evaluate(file({ tooltip: new Array(4200).join("a") }), now)
        isNoUsage(big)
        // The cap is on bytes: just under passes, at 4097 bytes it does not.
        var base = file({ tooltip: "" })
        var room = 4096 - base.length
        var fits = file({ tooltip: new Array(room + 1).join("a") })
        compare(fits.length, 4096)
        compare(BarLogic.evaluate(fits, now).state, "ok")
        var over = file({ tooltip: new Array(room + 2).join("a") })
        compare(over.length, 4097)
        isNoUsage(BarLogic.evaluate(over, now))
        // multi-byte characters count as bytes (and fail the charset anyway)
        compare(BarLogic.utf8Length("é"), 2)
        compare(BarLogic.utf8Length("€"), 3)
        compare(BarLogic.utf8Length("😀"), 4)
    }

    function test_bad_json() {
        isNoUsage(BarLogic.evaluate("", now))
        isNoUsage(BarLogic.evaluate("not json", now))
        isNoUsage(BarLogic.evaluate("{", now))
        isNoUsage(BarLogic.evaluate("[]", now))
        isNoUsage(BarLogic.evaluate("null", now))
        isNoUsage(BarLogic.evaluate("\"x\"", now))
        isNoUsage(BarLogic.evaluate(undefined, now))
        isNoUsage(BarLogic.evaluate(null, now))
        isNoUsage(BarLogic.evaluate(5, now))
    }

    function test_bad_charset() {
        var bad = ["<", ">", "&", "\"", "'", "\\", "\t", "\r", "\u0000", "\u001b", "`", "$", ";", "{", "}", "[", "]",
                   "|", "*", "=", "@", "#", "~", "_", "é", "€", "😀", " "]
        for (var i = 0; i < bad.length; ++i) {
            isNoUsage(BarLogic.evaluate(file({ tooltip: "a" + bad[i] + "b" }), now))
            if (bad[i] !== "\r") isNoUsage(BarLogic.evaluate(file({ text: bad[i] }), now))
        }
    }

    function test_markup_refused() {
        isNoUsage(BarLogic.evaluate(file({ tooltip: "<i>Claude</i>: 5%" }), now))
        isNoUsage(BarLogic.evaluate(file({ tooltip: "Claude &lt;b&gt; 5%" }), now))
        isNoUsage(BarLogic.evaluate(file({ text: "<b>5%</b>" }), now))
        isNoUsage(BarLogic.evaluate(file({ text: "&lt;" }), now))
        // JSON escapes decode to the characters and are refused the same way
        isNoUsage(BarLogic.evaluate(file({}).replace("Claude:", "\\u003ci\\u003e"), now))
        isNoUsage(BarLogic.evaluate(file({}).replace("Claude:", "\\u0026lt;"), now))
    }

    function test_text_shape() {
        isNoUsage(BarLogic.evaluate(file({ text: "123456789" }), now))
        isNoUsage(BarLogic.evaluate(file({ text: "1\n2" }), now))
        isNoUsage(BarLogic.evaluate(file({ text: 72 }), now))
        isNoUsage(BarLogic.evaluate(file({ tooltip: 5 }), now))
        isNoUsage(BarLogic.evaluate(file({ tooltip: null }), now))
    }

    function test_format_and_version() {
        isNoUsage(BarLogic.evaluate(file({ format: "other" }), now))
        isNoUsage(BarLogic.evaluate(file({ format: undefined }), now))
        isNoUsage(BarLogic.evaluate(file({ version: 2 }), now))
        isNoUsage(BarLogic.evaluate(file({ version: "1" }), now))
        isNoUsage(BarLogic.evaluate(file({ version: 0 }), now))
    }

    function test_missing_and_extra_keys() {
        var keys = ["format", "version", "updatedAt", "text", "tooltip", "class"]
        for (var i = 0; i < keys.length; ++i) {
            var o = {}
            o[keys[i]] = undefined
            isNoUsage(BarLogic.evaluate(file(o), now))
        }
        isNoUsage(BarLogic.evaluate(file({ extra: "x" }), now))
        isNoUsage(BarLogic.evaluate("{}", now))
    }

    function test_stamp_shape() {
        var bad = ["2026-11-30 11:59:00Z", "2026-11-30T11:59:00", "2026-11-30T11:59:00+00:00", "2026-13-30T11:59:00Z",
                   "2026-11-30T25:59:00Z", "2026-11-30T11:59:00.000Z", "yesterday", "", 5]
        for (var i = 0; i < bad.length; ++i)
            isNoUsage(BarLogic.evaluate(file({ updatedAt: bad[i] }), now))
    }

    function test_impossible_dates() {
        var bad = ["2026-02-31T11:59:00Z", "2026-02-29T11:59:00Z", "2026-04-31T11:59:00Z", "2026-11-31T11:59:00Z",
                   "2026-11-30T24:00:00Z", "2026-11-30T11:60:00Z", "2026-11-30T11:59:60Z", "2026-00-10T11:59:00Z",
                   "2026-11-00T11:59:00Z"]
        for (var i = 0; i < bad.length; ++i)
            isNoUsage(BarLogic.evaluate(file({ updatedAt: bad[i] }), Date.parse(bad[i].slice(0, 10) + "T12:00:00Z")))
        // a real leap day is fine
        var leap = BarLogic.evaluate(file({ updatedAt: "2028-02-29T11:59:00Z" }), Date.parse("2028-02-29T12:00:00Z"))
        compare(leap.state, "ok")
    }

    function test_stale() {
        var min = 60 * 1000
        var edge = BarLogic.evaluate(file({ updatedAt: "2026-11-30T09:55:00Z" }), now)
        compare(edge.state, "ok")
        // a file one 1 h refresh old (and one missed) is still shown
        compare(BarLogic.evaluate(file({ updatedAt: "2026-11-30T10:00:00Z" }), now).state, "ok")
        var old = BarLogic.evaluate(file({ updatedAt: "2026-11-30T09:54:59Z" }), now)
        compare(old.state, "stale")
        compare(old.text, "–")
        compare(old.role, "dim")
        var d = new Date(Date.parse("2026-11-30T09:54:59Z"))
        var hh = (d.getHours() < 10 ? "0" : "") + d.getHours()
        var mm = (d.getMinutes() < 10 ? "0" : "") + d.getMinutes()
        compare(old.tooltip, "Hearthwire: not updated since " + hh + ":" + mm)
        compare(BarLogic.evaluate(file({ updatedAt: "2025-01-01T00:00:00Z" }), now).state, "stale")
    }

    function test_stale_limit_exceeds_longest_refresh() {
        // The longest selectable refresh is 60 min; the limit must hold two of them.
        compare(BarLogic.STALE_AFTER_MS, 125 * 60 * 1000)
        verify(BarLogic.STALE_AFTER_MS >= 2 * 60 * 60 * 1000)
    }

    function test_future() {
        compare(BarLogic.evaluate(file({ updatedAt: "2026-11-30T12:05:00Z" }), now).state, "ok")
        var fut = BarLogic.evaluate(file({ updatedAt: "2026-11-30T12:05:01Z" }), now)
        compare(fut.state, "stale")
        compare(fut.text, "–")
        verify(fut.tooltip.indexOf("Hearthwire: not updated since ") === 0)
    }

    function test_bad_clock() {
        isNoUsage(BarLogic.evaluate(file({}), NaN))
        isNoUsage(BarLogic.evaluate(file({}), "now"))
    }

    function test_stale_hides_content() {
        // A stale file's own strings never reach the widget.
        var v = BarLogic.evaluate(file({ updatedAt: "2020-01-01T00:00:00Z", text: "99%", tooltip: "secret words" }), now)
        compare(v.state, "stale")
        compare(v.text, "–")
        verify(v.tooltip.indexOf("secret") < 0)
    }

    function test_path() {
        compare(BarLogic.barFilePath("/users/a", ""), "/users/a/.local/state/hearthwire/bar/usage.json")
        compare(BarLogic.barFilePath("/users/a", undefined), "/users/a/.local/state/hearthwire/bar/usage.json")
        compare(BarLogic.barFilePath("/users/a", "/x/state"), "/x/state/hearthwire/bar/usage.json")
        compare(BarLogic.barFilePath("/users/a", "/x/state/"), "/x/state/hearthwire/bar/usage.json")
        // a relative XDG value is ignored
        compare(BarLogic.barFilePath("/users/a", "rel/state"), "/users/a/.local/state/hearthwire/bar/usage.json")
        compare(BarLogic.barFilePath("/users/a", "~/s"), "/users/a/.local/state/hearthwire/bar/usage.json")
        // no usable base: no path
        compare(BarLogic.barFilePath("", ""), "")
        compare(BarLogic.barFilePath("home/a", ""), "")
        compare(BarLogic.barFilePath(undefined, undefined), "")
        compare(BarLogic.barFilePath(null, null), "")
    }

    function test_reload_interval() {
        compare(BarLogic.FAST_RELOAD_MS, 5000)
        compare(BarLogic.SLOW_RELOAD_MS, 60000)
        // no valid file read yet (missing, unreadable, invalid): fast
        compare(BarLogic.reloadInterval("nousage"), 5000)
        compare(BarLogic.reloadInterval(""), 5000)
        compare(BarLogic.reloadInterval(undefined), 5000)
        compare(BarLogic.reloadInterval("other"), 5000)
        // a valid file was read (fresh or stale): slow
        compare(BarLogic.reloadInterval("ok"), 60000)
        compare(BarLogic.reloadInterval("stale"), 60000)
        // the states evaluate() really returns
        compare(BarLogic.reloadInterval(BarLogic.evaluate("", now).state), 5000)
        compare(BarLogic.reloadInterval(BarLogic.evaluate(file({}), now).state), 60000)
        compare(BarLogic.reloadInterval(BarLogic.evaluate(file({ updatedAt: "2020-01-01T00:00:00Z" }), now).state), 60000)
    }

    function test_colors() {
        var bar = { foreground: "#111111", urgent: "#ff0000" }
        compare(BarLogic.colorFor("normal", bar), "#111111")
        compare(BarLogic.colorFor("dim", bar), "#111111")
        compare(BarLogic.colorFor("critical", bar), "#ff0000")
        compare(BarLogic.colorFor("warn", bar), "#e0af68")
        compare(BarLogic.colorFor("normal", null), "#cccccc")
        compare(BarLogic.colorFor("critical", null), "#f7768e")
        compare(BarLogic.opacityFor("dim"), 0.6)
        compare(BarLogic.opacityFor("normal"), 1.0)
    }
}
