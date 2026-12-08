1.2.1 is the first published release of this line: GitHub could not publish the v1.2.0 tag, so the same changes ship as 1.2.1. There is no 1.2.0 release.

Hearthwire 1.2.1 adds `hearthwire-hyprland`, Hearthwire as a Qt app for
Hyprland and Omarchy, next to the KDE Plasma widget. It has the same Usage
and Chat tabs, and runs with no Plasma and no bar. On Arch the helper is now
its own package, `hearthwire-helper`, which the widget and the app both use.

## What's new

- **The Hyprland / Omarchy app.** Usage with the meters, plans and reset
  times, and Chat, in a window of its own. Single instance, desktop
  notifications for usage alerts, an Omarchy-matching theme, and a command
  line to show, hide or open a tab from a key.
- **Chat in the app.** Claude, ChatGPT, Grok, Gemini, Copilot, a local web UI
  and the built-in Ollama chat, in Qt WebEngine with Chromium's sandbox on.
  The same privacy rules as in the widget: in-memory profiles by default,
  every permission denied, links open in your browser only after you
  confirm. Qt WebEngine gets Chrome's security fixes a few weeks late, so
  keep `qt6-webengine` updated (6.140.1 is due) and use Chat only with
  sites you trust.
- **A passphrase window of its own.** For Stay signed in the app uses
  `hearthwire-askpass`, a small hardened window installed under
  `/usr/lib/hearthwire-hyprland/`. The helper runs it only while the file and
  every folder above it belong to root.
- **Unlock with your keyring.** The encrypted chat folder can open with a key
  in your Secret Service keyring (gnome-keyring on Omarchy), as the widget
  does with KDE Wallet. The app warns when the keyring is a plain file. The
  passphrase always still works.
- **Omarchy extras, all off until you turn them on** in Settings → Omarchy,
  each with Remove: a key and window rules, keep running in the background,
  start at login, entries in Omarchy's Agents panel, and a usage module in the
  bar.
- **Tray icon**, opt in: left click shows or hides the window, the menu has
  Refresh, Settings and Quit, and the tooltip shows each provider's percent.
  The app also quits cleanly on a logout or `kill`, and ships its own icons.
- **In the Plasma widget:** Settings no longer opens by itself when you
  first add the widget. A page's `http://` link now shows a "not secure"
  warning before it opens in your browser, once per site. The sites you
  confirmed are kept by the helper in a private file that only you can read
  (`~/.local/share/hearthwire/chat-http-warned/`), never in Plasma's config
  or a settings backup.
- **New helper options:** `--omarchy-setup` and `--agents-panel` for the
  app, and `--chat-http-warned` for the widget's confirmed http sites (all
  documented in the provider contracts). No usage option or JSON field
  changed.
- **Packaging.** The Arch recipe is split into `hearthwire-helper` and
  `hearthwire`; the app has its own recipe, `PKGBUILD-hearthwire-hyprland`,
  with a hardened Release build (PIE, full RELRO, immediate binding,
  fortified, stack protection, no QML debugging).

## Download

Pick the package for your system:

- **Arch Linux, CachyOS, Manjaro** (Plasma widget): two files,
  `hearthwire-helper-1.2.1-1-any.pkg.tar.zst` and
  `hearthwire-1.2.1-1-any.pkg.tar.zst`, installed together
  ```bash
  sudo pacman -U ./hearthwire-helper-1.2.1-1-any.pkg.tar.zst ./hearthwire-1.2.1-1-any.pkg.tar.zst
  ```
- **Fedora KDE** (Fedora 43 and 44): `hearthwire-1.2.1-1.fc44.noarch.rpm`
  ```bash
  sudo dnf install ./hearthwire-1.2.1-1.fc44.noarch.rpm
  ```
- **Kubuntu / Ubuntu 26.04 LTS** with Plasma 6: `hearthwire_1.2.1-1_all.deb`
  ```bash
  sudo apt install ./hearthwire_1.2.1-1_all.deb
  ```
- **Hyprland / Omarchy app** (Arch-based only, built on your computer, no
  prebuilt package): download `PKGBUILD-hearthwire-hyprland`,
  `hearthwire-1.2.1.tar.gz` and
  `hearthwire-helper-1.2.1-1-any.pkg.tar.zst`, install the helper with
  `sudo pacman -U`, rename the PKGBUILD to `PKGBUILD` and run `makepkg -si`
  next to the tarball. If the 1.1.0 Plasma widget is installed, install the
  helper together with the 1.2.1 widget in one command instead (pacman
  refuses the helper alone):
  ```bash
  sudo pacman -U ./hearthwire-helper-1.2.1-1-any.pkg.tar.zst ./hearthwire-1.2.1-1-any.pkg.tar.zst
  ```
  The README's "Hyprland / Omarchy app" section has the steps, later
  upgrades, and how to uninstall.
- **Other files:** `PKGBUILD-hearthwire` (the recipe for the two Arch
  packages above) and `hearthwire-1.2.1.tar.gz` (the source they are built
  from).

Check every download first. Both steps are required, in this order:

```bash
# 1. The release workflow signed SHA256SUMS (needs the GitHub CLI)
gh attestation verify ./SHA256SUMS --repo flybytech-prog/hearthwire-ai-companion \
  --signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml \
  --source-ref refs/tags/v1.2.1 --deny-self-hosted-runners

# 2. Every file you downloaded matches the checked SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
```

Step 1 shows which workflow run built `SHA256SUMS` from which commit, and
fails for a changed file, another tag or a self-hosted runner; step 2 ties
the other files to it. `sha256sum` alone only catches a broken download.
Every file has its own build provenance record too (the same command with
its name). The two `PKGBUILD-*` files carry the sha256 of
`hearthwire-1.2.1.tar.gz`, so `makepkg` refuses any other source file.

## Compatibility

Each package is built for its system's Python version:

- **Fedora**: 43 and 44 (Python 3.14). It does not install on Fedora 45,
  which moves to Python 3.15.
- **Arch, CachyOS, Manjaro**: built for Python 3.14. It must be rebuilt when
  Arch moves to Python 3.15.
- **Ubuntu**: 26.04 LTS. Its helper sits in Ubuntu's shared Python folder,
  so a later Python update there doesn't need a rebuild.

## Upgrading

On Arch, 1.1.0 was one `hearthwire` package; 1.2.1 moves the helper into
`hearthwire-helper`. Install both 1.2.1 files in one `pacman -U` (as
above): pacman then moves the helper's files from the old package to the new
one, and restart Plasma. Fedora and Ubuntu keep one `hearthwire` package.
The app needs the 1.2.1 helper first; with the 1.1.0 widget installed, that
is the same one `pacman -U` with the helper and the 1.2.1 widget.

Later app upgrades: the app, the widget and the helper must have the same
version, so build the new app first (`makepkg --nodeps`, after installing
its build tools), then install the new helper, the new widget (if you use
it) and the app in one `sudo pacman -U`. The README's "Upgrading" section
has the exact commands.

To go back to 1.1.0 on Arch, remove the 1.2.1 packages first
(`sudo pacman -R hearthwire-hyprland hearthwire hearthwire-helper`, leaving
out those you don't have), then install the 1.1.0 package. Your data stays.

## Known limits

- The app is for Arch-based systems only (Omarchy is one) and is built from
  the PKGBUILD; there is no Fedora or Ubuntu app package.
- Hyprland 0.56.2 can freeze the compositor when its config reloads twice in
  quick succession while the red config-error overlay is shown (issue #16).
  Hearthwire avoids a second reload, but fix a config error before you
  change the key or the other extras.

## Good to know

- The packages install files only: no install script runs, and removing a
  package never deletes your data in your home folder.
- The release workflow saves the release as a draft on the Releases page,
  and a maintainer checks and publishes it by hand.
