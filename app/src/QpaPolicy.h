// What Qt's platform layer may be told from outside, for both programs:
// hearthwire-hyprland (main.cpp) and hearthwire-askpass (askpass/main.cpp,
// Askpass.cpp). One list, so the two can't drift apart (013 P2 round 4).
// Plain C++ only (no Qt WebEngine), so askpass can include it.
//
// - The platform: QT_QPA_PLATFORM unset, empty (Qt then picks its default,
//   as when unset) or exactly one of hwPlatforms, without ":options". vnc
//   would serve the window over the network with no authentication; eglfs,
//   linuxfb, minimal and the like would draw where nobody sees it. offscreen
//   stays: it opens nothing and the tests use it. A program checks it before
//   QGuiApplication exists and does not start otherwise. Neither program
//   changes the value: the app hands it on to the helper (ProcessRunner)
//   as it got it, and askpass checks it again.
// - The command line: -platform and -plugin (one or two dashes, alone or
//   with =value) are QGuiApplication's own options for the same things, and
//   it takes them out of argv before the app's parser sees them: refused.
// - Qt's generic input plugins: QGuiApplication loads every plugin
//   QT_QPA_GENERIC_PLUGINS names, on any platform (tuiotouch listens on UDP
//   port 3333 for touch events from anyone on the network;
//   review-5-security N-1). That name and the settings of the evdev, tslib
//   and linuxfb input code (QT_QPA_EVDEV_*, QT_QPA_TSLIB*, QT_QPA_FB_*) are
//   dropped before QGuiApplication.
#pragma once

#include <string_view>

// The QT_QPA_PLATFORM values allowed (exactly; no options).
inline constexpr std::string_view hwPlatforms[] = {
    "wayland", "wayland-egl", "xcb", "wayland;xcb", "xcb;wayland", "offscreen",
};

// Whether `value` (QT_QPA_PLATFORM, nullptr when unset) is allowed.
inline bool hwPlatformAllowed(const char *value)
{
    if (!value || !*value)
        return true;
    for (const std::string_view platform : hwPlatforms) {
        if (platform == value)
            return true;
    }
    return false;
}

// Qt's generic input plugin variable, and the prefixes of its settings.
inline constexpr std::string_view hwInputPluginsVariable = "QT_QPA_GENERIC_PLUGINS";
inline constexpr std::string_view hwInputPrefixes[] = {"QT_QPA_EVDEV_", "QT_QPA_TSLIB", "QT_QPA_FB_"};

// Whether `name` is one of the input variables dropped before QGuiApplication.
inline bool hwInputVariable(std::string_view name)
{
    if (name == hwInputPluginsVariable)
        return true;
    for (const std::string_view prefix : hwInputPrefixes) {
        if (name.substr(0, prefix.size()) == prefix)
            return true;
    }
    return false;
}

// Whether argv holds Qt's option `option` ("platform", "plugin"): one or
// two dashes, alone or with =value. The program does not start then.
inline bool hwRefusedQtOption(int argc, char **argv, std::string_view option)
{
    for (int i = 1; i < argc; ++i) {
        if (!argv[i])
            continue;
        std::string_view word(argv[i]);
        if (word.substr(0, 2) == "--")
            word.remove_prefix(2);
        else if (word.substr(0, 1) == "-")
            word.remove_prefix(1);
        else
            continue;
        if (word.substr(0, word.find('=')) == option)
            return true;
    }
    return false;
}
