Hearthwire 1.3.0 makes the Arch packages simpler: one Hearthwire package per
computer. The Plasma widget package now has its helper inside (no separate
`hearthwire-helper` package any more), and the Hyprland / Omarchy app
package carries the widget too. Fedora and Ubuntu already had one package and
keep it.

## What's new

- **One package per computer on Arch.** `hearthwire` is the Plasma widget
  with its helper inside. `hearthwire-hyprland` is the app with the same
  helper and the widget's files, which do nothing without Plasma; with
  Plasma, it is the widget too. Install one of the two, never both: pacman
  refuses the second and offers to remove the first.
- **The `hearthwire-helper` package is gone.** Both Arch packages take its
  place; pacman asks once to remove it (see Upgrading).

## Fixes

Since 1.2.2:

- **Text size (#22).** The Hyprland / Omarchy app now follows the desktop's
  text scaling factor, live.
- **Helper.** Provider fixes: a rate-limited Devin reply, a Grok week without
  a percentage and an expired Antigravity token are now reported correctly;
  Claude's credentials file stays valid JSON after a refresh; a refused early
  Cursor refresh no longer signs you out; used % stays within 0 to 100. A
  missing KDE Wallet is reported as such instead of a timeout, and the
  Omarchy key-conflict check no longer flags Hearthwire's own SUPER+Y bind.
- **Widget and app.** A clear message when KDE Wallet has no wallet yet;
  local chat sites are checked again when the popup reopens; Clear site data
  cleans up even when saving fails; the app's settings recover after you fix
  a folder permission, without a restart and without losing a pending
  deletion; layout binding loops in the pickers are gone.

## Download

Pick the package for your system:

- **Arch Linux, CachyOS, Manjaro** (Plasma widget):
  `hearthwire-1.3.0-1-any.pkg.tar.zst`
  ```bash
  sudo pacman -U ./hearthwire-1.3.0-1-any.pkg.tar.zst
  ```
- **Hyprland / Omarchy app** (Arch-based; also the Plasma widget when Plasma
  is installed): `hearthwire-hyprland-1.3.0-1-x86_64.pkg.tar.zst`. Update
  your system first: it needs Qt 6.12 or newer (see Compatibility).
  ```bash
  omarchy update          # on Omarchy (it refuses a direct pacman -Syu)
  sudo pacman -Syu        # on other Arch-based systems, instead
  sudo pacman -U ./hearthwire-hyprland-1.3.0-1-x86_64.pkg.tar.zst
  ```
- **Fedora KDE** (Fedora 43 and 44): `hearthwire-1.3.0-1.fc44.noarch.rpm`
  ```bash
  sudo dnf install ./hearthwire-1.3.0-1.fc44.noarch.rpm
  ```
- **Kubuntu / Ubuntu 26.04 LTS** with Plasma 6: `hearthwire_1.3.0-1_all.deb`
  ```bash
  sudo apt install ./hearthwire_1.3.0-1_all.deb
  ```
- **Other files:** `hearthwire-1.3.0.tar.gz` (the source),
  `PKGBUILD-hearthwire` (the widget package's recipe) and
  `PKGBUILD-hearthwire-hyprland` (the app's recipe), to build either
  yourself with `makepkg -si` next to the tarball, and `SHA256SUMS`.

Checking a download is recommended. Without the check you rely only on the
download coming from GitHub over HTTPS: pacman checks no signature on a file
you install with `pacman -U`, so a changed file would be installed as root,
its install scripts included. One command checks one file, here the app
package (the same command works for every file, with its name):

```bash
gh attestation verify ./hearthwire-hyprland-1.3.0-1-x86_64.pkg.tar.zst \
  --repo flybytech-prog/hearthwire-ai-companion \
  --signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml \
  --source-ref refs/tags/v1.3.0 --deny-self-hosted-runners
```

It shows which workflow run built the file from which commit, and fails for
a changed file, another tag or a self-hosted runner. To check several files
at once, verify `SHA256SUMS` the same way, then run
`sha256sum --check --ignore-missing SHA256SUMS`. The two `PKGBUILD-*` files
carry the sha256 of `hearthwire-1.3.0.tar.gz`, so `makepkg` refuses any
other source file (after checking the `PKGBUILD-*` file the same way).

## Compatibility

Each package is built for its system's Python version:

- **Fedora**: 43 and 44 (Python 3.14). It does not install on Fedora 45,
  which moves to Python 3.15.
- **Arch, CachyOS, Manjaro** (the widget package and the app): built for
  Python 3.14. They must be rebuilt when Arch moves to Python 3.15.
- **Ubuntu**: 26.04 LTS. Its helper sits in Ubuntu's shared Python folder,
  so a later Python update there doesn't need a rebuild.

The app package is built against Arch's Qt 6.12 and needs Qt 6.12 or newer:
pacman refuses it on an older Qt, so update first (`omarchy update` on Omarchy,
`sudo pacman -Syu` on other Arch-based systems). It uses no
private Qt interfaces, so later Qt updates don't need a new package.
Building the app from source still works with Qt 6.8 or newer.

## Upgrading

The move from 1.2.x to 1.3.0 is a manual `pacman -U` (or `dnf install`,
`apt install`), like every release.

- **Arch, the widget** (`hearthwire` and `hearthwire-helper` 1.2.x): install
  `hearthwire-1.3.0-1-any.pkg.tar.zst`. pacman asks "… are in conflict.
  Remove hearthwire-helper? [y/N]": answer **y** (a second question,
  "Proceed with installation? [Y/n]", follows). Restart Plasma afterwards.
- **Arch, the app alone** (1.2.2): install the new app file; pacman asks
  nothing more.
- **Arch, the app and the widget**: install only the new app file. pacman
  asks "… are in conflict. Remove hearthwire? [y/N]": answer **y**. The
  widget keeps running from the app package; restart Plasma afterwards.
- **Arch, an app you built yourself with the 1.2.1 `hearthwire-helper`
  package**: answer **y** the same way when pacman offers to remove
  `hearthwire-helper` (and `hearthwire`, if the widget is installed too).
- **Arch, from 1.1.0** (one `hearthwire` package): install the new widget
  file; pacman asks nothing more.
- **Fedora, Ubuntu**: install the new file as usual.

Your settings, sign-ins, history and Omarchy extras stay as they are.

## Known limits

- The app is for Arch-based systems only (Omarchy is one); there is no
  Fedora or Ubuntu app package.
- The packages are not in a pacman repository, so `pacman -Syu` does not
  upgrade them: install each new release's file with `pacman -U`.

## Good to know

- The packages install files only: no install script runs, and removing a
  package never deletes your data in your home folder.
- The release workflow saves the release as a draft on the Releases page,
  and a maintainer checks and publishes it by hand.
