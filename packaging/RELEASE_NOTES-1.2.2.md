Hearthwire 1.2.2 makes the Hyprland / Omarchy app easy to install: it is now
one prebuilt package, `hearthwire-hyprland`, with the helper inside. No
building on your computer and no separate helper package: download one file
and install it with `pacman -U`. Nothing changes in the Plasma widget.

## What's new

- **The app as one prebuilt package.** `hearthwire-hyprland` now holds the
  app and its helper and is attached to the release, checked and attested
  like every other package. It provides `hearthwire-helper` of its own
  version, so the Plasma widget installs next to it without a separate
  helper package, and it replaces an installed `hearthwire-helper` (pacman
  asks first).
- **Checking the download is one command.** `gh attestation verify` on the
  package file itself; see Download.
- **Building from source still works**: `PKGBUILD-hearthwire-hyprland` and
  the source tarball are attached as before, and `makepkg -si` no longer
  needs the helper package first.

## Download

Pick the package for your system:

- **Hyprland / Omarchy app** (Arch-based):
  `hearthwire-hyprland-1.2.2-1-x86_64.pkg.tar.zst`. Update your system
  first: it needs Qt 6.12 or newer (see Compatibility).
  ```bash
  omarchy update          # on Omarchy (it refuses a direct pacman -Syu)
  sudo pacman -Syu        # on other Arch-based systems, instead
  sudo pacman -U ./hearthwire-hyprland-1.2.2-1-x86_64.pkg.tar.zst
  ```
  With the Plasma widget on the same computer, install both in one command
  (no `hearthwire-helper` package; the widget uses the app's helper):
  ```bash
  sudo pacman -U ./hearthwire-1.2.2-1-any.pkg.tar.zst ./hearthwire-hyprland-1.2.2-1-x86_64.pkg.tar.zst
  ```
  If `hearthwire-helper` is installed (the widget's own helper), pacman asks
  "… are in conflict. Remove hearthwire-helper? [y/N]": answer **y**.
- **Arch Linux, CachyOS, Manjaro** (Plasma widget only): two files,
  `hearthwire-helper-1.2.2-1-any.pkg.tar.zst` and
  `hearthwire-1.2.2-1-any.pkg.tar.zst`, installed together
  ```bash
  sudo pacman -U ./hearthwire-helper-1.2.2-1-any.pkg.tar.zst ./hearthwire-1.2.2-1-any.pkg.tar.zst
  ```
- **Fedora KDE** (Fedora 43 and 44): `hearthwire-1.2.2-1.fc44.noarch.rpm`
  ```bash
  sudo dnf install ./hearthwire-1.2.2-1.fc44.noarch.rpm
  ```
- **Kubuntu / Ubuntu 26.04 LTS** with Plasma 6: `hearthwire_1.2.2-1_all.deb`
  ```bash
  sudo apt install ./hearthwire_1.2.2-1_all.deb
  ```
- **Other files:** `hearthwire-1.2.2.tar.gz` (the source),
  `PKGBUILD-hearthwire` (the recipe for the two Arch widget packages) and
  `PKGBUILD-hearthwire-hyprland` (the app's recipe, to build it yourself with
  `makepkg -si` next to the tarball).

Checking a download is recommended. Without the check you rely only on the
download coming from GitHub over HTTPS: pacman checks no signature on a file
you install with `pacman -U`, so a changed file would be installed as root,
its install scripts included. One command checks one file, here the app
package (the same command works for every file, with its name):

```bash
gh attestation verify ./hearthwire-hyprland-1.2.2-1-x86_64.pkg.tar.zst \
  --repo flybytech-prog/hearthwire-ai-companion \
  --signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml \
  --source-ref refs/tags/v1.2.2 --deny-self-hosted-runners
```

It shows which workflow run built the file from which commit, and fails for
a changed file, another tag or a self-hosted runner. To check several files
at once, verify `SHA256SUMS` the same way, then run
`sha256sum --check --ignore-missing SHA256SUMS`. The two `PKGBUILD-*` files
carry the sha256 of `hearthwire-1.2.2.tar.gz`, so `makepkg` refuses any
other source file (after checking the `PKGBUILD-*` file the same way).

## Compatibility

Each package is built for its system's Python version:

- **Fedora**: 43 and 44 (Python 3.14). It does not install on Fedora 45,
  which moves to Python 3.15.
- **Arch, CachyOS, Manjaro** (the widget packages and the app): built for
  Python 3.14. They must be rebuilt when Arch moves to Python 3.15.
- **Ubuntu**: 26.04 LTS. Its helper sits in Ubuntu's shared Python folder,
  so a later Python update there doesn't need a rebuild.

The app package is built against Arch's Qt 6.12 and needs Qt 6.12 or newer:
pacman refuses it on an older Qt, so update first (`omarchy update` on Omarchy,
`sudo pacman -Syu` on other Arch-based systems). It uses no
private Qt interfaces, so later Qt updates don't need a new package.
Building the app from source still works with Qt 6.8 or newer.

## Upgrading

- **From 1.2.1 with the app** (the `hearthwire-helper` package and an app
  you built yourself, or only the widget and you now add the app):
  `omarchy update` (Omarchy) or `sudo pacman -Syu` (other Arch-based
  systems), then `sudo pacman -U` the new app file. pacman asks
  whether to remove `hearthwire-helper`, because the helper is now inside
  the app ("… are in conflict. Remove hearthwire-helper? [y/N]"): answer
  **y** (a second question, "Proceed with installation? [Y/n]", follows).
  If the widget is installed too, put the 1.2.2 widget file in the same
  command.
- **From 1.1.0** (one `hearthwire` widget package): install the 1.2.2
  widget together with the helper package, or with the app package if you
  want the app, in one `pacman -U`. pacman moves the helper's files from
  the old package to the new one only within one transaction. Restart Plasma
  afterwards.
- **Widget only** (Arch, Fedora, Ubuntu): install the new files as usual.

To remove the app while the widget stays, install `hearthwire-helper` from
the same release with `sudo pacman -U` and let pacman remove
`hearthwire-hyprland`; or remove both. The README's "Hyprland / Omarchy app"
section has every step.

## Known limits

- The app is for Arch-based systems only (Omarchy is one); there is no
  Fedora or Ubuntu app package.
- The packages are not in a pacman repository, so `pacman -Syu` does not
  upgrade them: install each new release's file with `pacman -U`.
- Hyprland 0.56.2 can freeze the compositor when its config reloads twice in
  quick succession while the red config-error overlay is shown (issue #16).
  Hearthwire avoids a second reload, but fix a config error before you
  change the key or the other extras.

## Good to know

- The packages install files only: no install script runs, and removing a
  package never deletes your data in your home folder.
- The release workflow saves the release as a draft on the Releases page,
  and a maintainer checks and publishes it by hand.
