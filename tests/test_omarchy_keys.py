"""Task 015: tests/fixtures/omarchy_keys.json, the key vectors the helper and the app share.

pytest (tests/test_omarchy_setup.py) runs every vector through
``--omarchy-setup add --keybind``; the app's key-vector ctest reads the same
file, so both refuse and accept exactly the same keys. Here: the file's shape,
and the rows the plan requires are there (dropping one is a deliberate edit).
"""

import json

from conftest import fixture

VECTORS = json.loads(fixture("omarchy_keys.json").read_text(encoding="utf-8"))

# Plan "Keybind value": invalid rows at least these (fullwidth plus is U+FF0B).
REQUIRED_INVALID = [
    "", "super+u", "SHIFT+SUPER+U", "SUPER+SUPER+U", "SHIFT+U", "U", 'SUPER+SHIFT+U"', "SUPER+SHIFT+U\n", "SUPER+]",
    "SUPER+..", 'SUPER+U") os.execute("x', "SUPER+U--", "SUPER+Ü", "SUPER＋U", "SUPER + U", "SUPER+F13",
    "CTRL+ALT+F2",
]
# SUPER+CTRL+ALT+U: the default key (user decision K1).
REQUIRED_VALID = ["SUPER+SHIFT+U", "SUPER+SHIFT+H", "SUPER+CTRL+U", "SUPER+W", "SUPER+CTRL+ALT+U"]


def test_the_vector_file_shape():
    assert set(VECTORS) == {"valid", "invalid"}
    for name in ("valid", "invalid"):
        assert isinstance(VECTORS[name], list) and VECTORS[name]
        assert all(isinstance(value, str) for value in VECTORS[name])
        assert len(set(VECTORS[name])) == len(VECTORS[name]), f"duplicate {name} vector"
    assert not set(VECTORS["valid"]) & set(VECTORS["invalid"])


def test_the_plan_rows_are_there():
    assert [row for row in REQUIRED_INVALID if row not in VECTORS["invalid"]] == []
    assert [row for row in REQUIRED_VALID if row not in VECTORS["valid"]] == []
    assert any(len(row) >= 25 for row in VECTORS["invalid"])
    # Every console switch, also under SUPER or SHIFT.
    assert {f"CTRL+ALT+F{number}" for number in (1, 2, 12)} <= set(VECTORS["invalid"])
    assert {"SUPER+CTRL+ALT+F1", "CTRL+ALT+SHIFT+F3"} <= set(VECTORS["invalid"])


def test_the_valid_vectors_are_plain_ascii():
    for value in VECTORS["valid"]:
        assert value.isascii() and value.isprintable() and " " not in value and len(value) <= 24
