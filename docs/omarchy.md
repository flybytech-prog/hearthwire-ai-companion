# Omarchy extras

These extras are for `hearthwire-hyprland` on Omarchy. They are all off until
you turn them on in **Settings → Omarchy**. Each one has a Remove button.
Each one changes only files that belong to Hearthwire, plus one marked block in
your `hyprland.lua`. See [Privacy](privacy.md#omarchy-extras-hearthwire-hyprland)
for exactly what is written, and
[Provider contracts](provider-contracts.md#omarchy-extras-task-015) for the
helper's commands.

## What you can turn on

- **Keep running in the background.** Closing the window hides it instead of
  quitting. The app keeps refreshing usage. Open it again with the key or the
  launcher. To quit, turn this switch off and close the window, or choose
  Quit in the tray icon's menu (see below). Logging out, or `kill` (SIGTERM or
  SIGINT), ends the app cleanly with exit status 0.
- **Start at login.** The app starts hidden when you log in. It needs "Keep
  running in the background". Turning the background off turns this off too.
- **Tray icon.** Shows the Hearthwire icon in the system tray. It needs "Keep
  running in the background" and a running tray, and it is off by default.
  Turning the background off turns this off too. If no tray is running, the
  switch says so and can't be turned on (it can still be turned off). Left click shows or hides the window. The
  right-click menu has Show or Hide, Refresh, Settings and Quit. A small dot on
  the icon shows your warning or critical usage colour when a provider is at
  warning or critical. The icon itself is drawn in the theme's text colour. The
  tooltip says "Hearthwire", then one line per provider with its percentages
  (no amounts or credits). In Omarchy, hover the tray drawer to open it. The
  tray item's title shows as "hearthwire-hyprland", while Omarchy's tooltip
  shows "Hearthwire".
- **Shortcut.** One key shows and hides the window. While the shortcut
  is set, the app and its passphrase window open floating and centered.
- **Show in Omarchy's Agents panel.** Hearthwire adds its own entries, named
  for example "Claude Code (Hearthwire)", next to Omarchy's. You switch on each
  provider you want.
- **Bar module.** A small usage readout in the Omarchy bar. Its buttons are
  "Add bar module", "Update" and "Remove".

## The key

The default key is `SUPER+CTRL+ALT+U`. It is an unusual combination on
purpose, so it rarely clashes.

To pick another key, tick the modifiers (SUPER, CTRL, ALT, SHIFT) and choose
the key from the list. Then press "Add keybind and window rules", or "Change
key" when one is installed. You need at least one of SUPER, CTRL and ALT. The keys
are A to Z, 0 to 9 and F1 to F12. You can't type a key by hand. CTRL+ALT with
F1 to F12 is not offered, because it switches the console.

If the key is already used, Hearthwire does not install a key you chose and
tells you so. Pick another one. If the default key clashes, it is installed and
the page warns you. Pick another key above and press "Change key". Keys with SUPER and a digit
are Omarchy's workspace keys and are always refused.

Before the change, Hearthwire saves a copy of `~/.config/hypr/hyprland.lua`.
After the change, it asks Hyprland for config errors. If there is a new one,
your old file is put back and the page says so.

If your Hyprland config already shows an error, Hearthwire's changes avoid
reloading twice: Hyprland 0.56.2 has a known problem that can freeze the
compositor on reloads in quick succession while the red error overlay is shown.

## Agents panel

Omarchy may already show a provider. The first time you turn the feature on,
a provider's switch starts off where Omarchy already shows it, and on
everywhere else. If you turn on a provider Omarchy already shows, you get a
second entry from Hearthwire next to Omarchy's own. If every switch is off,
the panel shows nothing new.

Turning one provider off, or the whole feature off, first deletes the entries
(one, or all of them). The switch goes off only when that worked. If it
fails, the page shows an error and you can try again. You can always turn a
switch off. If you turn the feature on again later, the choices you made
before are kept.

An entry written while there is no usage data (offline or not signed in)
does not show in Omarchy's Agents panel until it has readings.

Claude's and Codex's windows show as Session and Weekly. When a reading is
older than 20 minutes as it is written, Omarchy shows its "not current" mark
beside the entry; hover it for the reason. Entries are written only while the
app runs. With the app closed, the panel keeps the last numbers and shows no
mark, so turn on "Keep running in the background" for current numbers.

## Bar module

"Add bar module" installs a plugin into Omarchy's shell and switches it on.
The bar shows the highest percent used over all your tracked providers. It
is coloured by how full it is. The tooltip lists each provider. After 125
minutes without an update (two of the longest, 1 hour, refresh
intervals plus a margin) it shows `–`.

The bar is updated only while the app runs. For a useful bar, turn on "Keep
running in the background".

"Update" appears after a Hearthwire upgrade that changes the plugin. "Remove"
switches the module off and deletes its files.

## Removing

Press Remove for each item you turned on. Then uninstall the package.

Run Remove first. Uninstalling the package does not touch your home folder,
so the key block, the autostart file and the bar module would stay behind.

## Removing by hand

Use this if the helper refuses a Remove (usually because you edited one of the
files), or the app is already gone. If you use `XDG_CONFIG_HOME` or
`XDG_STATE_HOME`, replace `~/.config` and `~/.local/state` with those folders.

**Key and window rules.**

1. Open `~/.config/hypr/hyprland.lua`.
2. Delete the lines from `-- >>> hearthwire (remove: …) >>>` to
   `-- <<< hearthwire <<<`. That is three lines, with one blank line before
   them.
3. Delete `~/.config/hypr/hearthwire.lua`.
4. Hyprland reloads by itself. Or run `hyprctl reload`.
5. Optional: delete the copies
   `~/.config/hypr/*.hearthwire-backup-*`.

**Start at login.** Delete `~/.config/autostart/hearthwire-hyprland.desktop`.

**Bar module.** Order matters.

1. Run `omarchy plugin disable hearthwire.usage`.
2. Delete the folder `~/.config/omarchy/plugins/hearthwire-usage/`.
3. Delete the folder `~/.local/state/hearthwire/bar/`.

If you deleted the folder first, Omarchy keeps an entry for the module and its
`disable` can't remove it. Either put the folder back (press "Add bar module"
again, then Remove), or open `~/.config/omarchy/shell.json`, make a copy, and
delete the entry `{"id": "hearthwire.usage"}` from the bar layout by hand.

**Agents panel.** Delete
`~/.local/state/omarchy/agents/usage/hearthwire-*.json`. Do not delete any
other file in that folder. They are Omarchy's.

**The record of what was installed.** After the steps above, delete
`~/.local/state/hearthwire/omarchy-setup.json` and
`~/.local/state/hearthwire/omarchy-setup.lock`. Delete them last. Without
them the helper no longer knows what it installed.

## If something goes wrong

The page shows one of these sentences. The page always shows the state it
read from the helper. Press **Check again** to read it again.

- "This doesn't look like Omarchy with a Lua Hyprland config, so nothing was
  changed." Only Hyprland's Lua config is supported. For another config the
  page shows the lines to add by hand.
- "... is a link, belongs to someone else, or was edited by hand, so nothing
  was changed." A file is not safe to change. The sentence says what to delete
  by hand (see above). Then try again.
- "That key is already used by Omarchy or Hyprland. Pick another key. Nothing
  was changed."
- "That key isn't allowed. Pick another one. Nothing was changed."
- "Hyprland reported an error with the new setup, so your old config was put
  back. Nothing was changed."
- "A program that is needed (hyprctl or omarchy) wasn't found. Nothing was
  changed." Hearthwire looks for it on your `PATH`.
- "A file couldn't be written. The step was undone where possible. Check the
  state shown here."
- "The change was stopped before it finished. What it had done was undone."
- "This took too long and was stopped. Check the state shown here, then try
  again."
- "That didn't work. Check the state shown here, then try again."

Each call has a time limit: reading the state and clearing the Agents panel
20 s, adding, changing or removing the key or Start at login 65 s, removing
the bar module 60 s, adding it 75 s. If removing the bar module fails, the
page reads the state again and sets the bar setting from it. The page says "Installing the bar module. This can take a
minute or more." while it works.
