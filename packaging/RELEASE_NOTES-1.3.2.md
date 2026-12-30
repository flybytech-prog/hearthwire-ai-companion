Hearthwire 1.3.2 fixes the look of the Hyprland / Omarchy app under another
Qt theme, the question before a settings import, **Stay signed in** in the
settings, and clearing chat data. It
changes no package layout: install it the same way as 1.3.1.

## Fixes

Since 1.3.1:

- **Hyprland / Omarchy app.** The app keeps its own look when the desktop's
  Qt theme sets another style (Omarchy with qtengine): tab icons, boxes,
  switches and tooltips are readable again, and hover effects and tooltips
  work.
- **Settings import.** Before you confirm, the list shows the end of a long
  new host name, and each renamed chat site has its own line.
- **Stay signed in.** The settings show the choice you made. Before, they
  could keep showing the old one, and then **Off** could not be chosen.
- **Stay signed in.** Turning it off also asks first right after you applied
  **Encrypted**, before the settings window was closed.
- **Clear \<site\> data** also works for very large saved profiles (#35).
- **Deleting chat data.** Clearing a site's data, clearing chat data or
  deleting the encrypted folder no longer reports success when files were
  left behind. This could happen only with Python 3.11 or 3.12, not with
  these packages (#38).

## Download

Pick the package for your system:

- **Arch Linux, CachyOS, Manjaro** (Plasma widget):
  `hearthwire-1.3.2-1-any.pkg.tar.zst`
  ```bash
  sudo pacman -U ./hearthwire-1.3.2-1-any.pkg.tar.zst
  ```
- **Hyprland / Omarchy app** (Arch-based; also the Plasma widget when Plasma
  is installed): `hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst`. Update
  your system first: it needs Qt 6.12 or newer (see Compatibility).
  ```bash
  omarchy update          # on Omarchy (it refuses a direct pacman -Syu)
  sudo pacman -Syu        # on other Arch-based systems, instead
  sudo pacman -U ./hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst
  ```
- **Fedora KDE** (Fedora 43 and 44): `hearthwire-1.3.2-1.fc44.noarch.rpm`
  ```bash
  sudo dnf install ./hearthwire-1.3.2-1.fc44.noarch.rpm
  ```
- **Kubuntu / Ubuntu 26.04 LTS** with Plasma 6: `hearthwire_1.3.2-1_all.deb`
  ```bash
  sudo apt install ./hearthwire_1.3.2-1_all.deb
  ```
- **Other files:** `hearthwire-1.3.2.tar.gz` (the source),
  `PKGBUILD-hearthwire` (the widget package's recipe) and
  `PKGBUILD-hearthwire-hyprland` (the app's recipe), to build either
  yourself with `makepkg -si` next to the tarball, and `SHA256SUMS`.

Checking a download is recommended. Without the check you rely only on the
download coming from GitHub over HTTPS: pacman checks no signature on a file
you install with `pacman -U`, so a changed file would be installed as root,
its install scripts included. One command checks one file, here the app
package (the same command works for every file, with its name):

```bash
gh attestation verify ./hearthwire-hyprland-1.3.2-1-x86_64.pkg.tar.zst \
  --repo flybytech-prog/hearthwire-ai-companion \
  --signer-workflow flybytech-prog/hearthwire-ai-companion/.github/workflows/release.yml \
  --source-ref refs/tags/v1.3.2 --deny-self-hosted-runners
```

It shows which workflow run built the file from which commit, and fails for
a changed file, another tag or a self-hosted runner. To check several files
at once, verify `SHA256SUMS` the same way, then run
`sha256sum --check --ignore-missing SHA256SUMS`. The two `PKGBUILD-*` files
carry the sha256 of `hearthwire-1.3.2.tar.gz`, so `makepkg` refuses any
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

The move from 1.3.x (or 1.2.x) to 1.3.2 is a manual `pacman -U` (or `dnf install`,
`apt install`), like every release.

- **From 1.3.x**: install the new file for your system. pacman asks nothing
  more. Restart Plasma, or the app, afterwards. The steps below are for
  1.2.x.
- **Arch, the widget** (`hearthwire` and `hearthwire-helper` 1.2.x): install
  `hearthwire-1.3.2-1-any.pkg.tar.zst`. pacman asks "… are in conflict.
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
- The source archive is larger than before because it already holds the code
  of the coming 2.0 helper. The packages don't use it.
