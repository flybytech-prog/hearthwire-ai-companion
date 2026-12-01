# Bundled fallback icons (hearthwire-hyprland)

Single-colour 24x24 stroke icons, one per freedesktop icon name the app's QML
uses. The app draws them only when the user's icon theme lacks that name
(src/IconSupport.h); a theme icon always wins. Stock Omarchy's theme lacks
most of them.

- Drawn for this project on 2026-12-01 by the Hearthwire contributors (simple
  geometric strokes, no third-party artwork), licensed with the project: MIT
  (see ../../LICENSE).
- Hearthwire's own icons (hearthwire, hearthwire-settings-*) come from
  ../../assets/ and are compiled in from there, not copied.
- The stroke colour (#7f7f7f) is only a default: Qt Quick Controls tint button
  icons with the text colour, and the Kirigami.Icon stand-in tints bundled
  icons with the theme's text colour.
- Every icon name the QML uses must have a file here or an entry in
  tests/check_icons.py's ALLOWED list (ctest app_icons).
