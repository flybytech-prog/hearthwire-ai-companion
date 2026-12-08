"""The README's pictures: every docs/*.png is shown with alt text, every picture
named exists, and no PNG carries metadata (text, EXIF, time stamp).

Only the chunks that draw the picture (and its color handling) are allowed: a
screenshot's text chunks can hold a user name, a host name or a path.
"""

import re
import struct
from html.parser import HTMLParser
from pathlib import Path

import pytest


ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
README = ROOT / "README.md"

SIGNATURE = b"\x89PNG\r\n\x1a\n"
ALLOWED_CHUNKS = {b"IHDR", b"PLTE", b"IDAT", b"IEND", b"sRGB", b"gAMA", b"pHYs"}
# Chunks that would carry metadata. Named here so a failure says what was found.
METADATA_CHUNKS = {b"tEXt", b"zTXt", b"iTXt", b"eXIf", b"tIME"}


class _Images(HTMLParser):
    def __init__(self):
        super().__init__()
        self.found = []

    def handle_starttag(self, tag, attrs):
        if tag == "img":
            self.found.append(dict(attrs))


def readme_images(text):
    """The (src, alt) of every <img> in the README's HTML and every ![alt](src) in its Markdown."""
    parser = _Images()
    parser.feed(text)
    images = [(found.get("src") or "", found.get("alt") or "") for found in parser.found]
    images += [(src, alt) for alt, src in re.findall(r"!\[([^\]]*)\]\(([^)\s]+)[^)]*\)", text)]
    return images


def doc_pictures(text):
    """README pictures that live in docs/, as {file name: [alt, ...]}."""
    pictures = {}
    for src, alt in readme_images(text):
        if src.startswith("docs/") and src.endswith(".png"):
            pictures.setdefault(src.removeprefix("docs/"), []).append(alt)
    return pictures


def picture_problems(text, files):
    """What is wrong between the README text and the PNG file names in docs/."""
    pictures = doc_pictures(text)
    problems = [f"{name} is named in the README but missing" for name in sorted(pictures) if name not in files]
    problems += [f"{name} is not used in the README" for name in sorted(files) if name not in pictures]
    problems += [f"{name} has an empty alt text" for name, alts in sorted(pictures.items())
                 if any(not alt.strip() for alt in alts)]
    return problems


def chunk_names(data):
    """The chunk types of a PNG, in order. Raises ValueError for a file that is not a well-formed PNG."""
    if not data.startswith(SIGNATURE):
        raise ValueError("not a PNG")
    names, at = [], len(SIGNATURE)
    while at < len(data):
        if at + 12 > len(data):
            raise ValueError("a chunk is cut off")
        (length,) = struct.unpack(">I", data[at:at + 4])
        names.append(data[at + 4:at + 8])
        at += 12 + length
    if at != len(data):
        raise ValueError("a chunk is cut off")
    if not names or names[0] != b"IHDR" or names[-1] != b"IEND":
        raise ValueError("a PNG starts with IHDR and ends with IEND")
    return names


def metadata_problems(data):
    names = chunk_names(data)
    return [f"chunk {name.decode('ascii', 'replace')}" for name in names if name not in ALLOWED_CHUNKS]


def make_png(extra=(), width=1, height=1):
    """A valid one-pixel (or larger) gray PNG with the extra (type, payload) chunks before IDAT."""
    import zlib

    def chunk(kind, payload):
        return struct.pack(">I", len(payload)) + kind + payload + struct.pack(">I", zlib.crc32(kind + payload))

    header = struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0)
    raw = b"".join(b"\x00" + b"\x80" * width for _ in range(height))
    body = chunk(b"IHDR", header) + b"".join(chunk(kind, payload) for kind, payload in extra)
    return SIGNATURE + body + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def docs_pngs():
    return sorted(DOCS.glob("*.png"))


# --- the README and docs/ -------------------------------------------------------------------------------


def test_every_picture_in_the_readme_exists_has_alt_text_and_every_png_is_used():
    files = {path.name for path in docs_pngs()}
    assert files, "no screenshots found"
    assert picture_problems(README.read_text(encoding="utf-8"), files) == []


def test_the_readme_shows_the_app_screenshots():
    pictures = doc_pictures(README.read_text(encoding="utf-8"))
    assert {"app-usage.png", "app-chat.png", "app-tray.png", "app-omarchy-bar.png",
            "app-settings-omarchy.png"} <= set(pictures)
    # The tray picture is the menu alone; the tooltip variant is not shipped.
    assert "app-tray-tooltip.png" not in pictures


@pytest.mark.parametrize("path", docs_pngs(), ids=lambda path: path.name)
def test_a_screenshot_has_no_metadata_chunks(path):
    assert metadata_problems(path.read_bytes()) == []


# --- must-fail proofs -------------------------------------------------------------------------------------


def test_proof_a_missing_unused_or_alt_less_picture_is_caught():
    text = ('<img src="docs/a.png" alt="A thing"><br>\n'
            '<img src="docs/b.png" alt="  ">\n'
            '![Third](docs/c.png)\n'
            '<img src="docs/gone.png" alt="Gone">\n')
    files = {"a.png", "b.png", "c.png", "unused.png"}
    assert picture_problems(text, files) == [
        "gone.png is named in the README but missing",
        "unused.png is not used in the README",
        "b.png has an empty alt text",
    ]
    assert picture_problems(text.replace('alt="  "', 'alt=""'), files)[-1] == "b.png has an empty alt text"
    assert picture_problems('<img src="docs/a.png">', {"a.png"}) == ["a.png has an empty alt text"]
    assert picture_problems('<img src="docs/a.png" alt="A">', {"a.png"}) == []


@pytest.mark.parametrize("kind", sorted(METADATA_CHUNKS))
def test_proof_a_png_with_a_metadata_chunk_is_caught(kind):
    clean = make_png()
    assert metadata_problems(clean) == []
    payload = b"Author\x00someone" if kind in (b"tEXt",) else b"x" * 12
    dirty = make_png(extra=[(kind, payload)])
    assert metadata_problems(dirty) == [f"chunk {kind.decode()}"]


def test_proof_a_png_with_a_text_chunk_fails_the_same_check_the_screenshots_use(tmp_path):
    path = tmp_path / "shot.png"
    path.write_bytes(make_png(extra=[(b"tEXt", b"Comment\x00/home/someone/project")]))
    with pytest.raises(AssertionError):
        assert metadata_problems(path.read_bytes()) == []


def test_proof_the_allowed_chunks_pass_and_a_broken_file_is_refused():
    allowed = make_png(extra=[(b"sRGB", b"\x00"), (b"gAMA", b"\x00\x01\x86\xa0"),
                              (b"pHYs", b"\x00\x00\x0b\x13\x00\x00\x0b\x13\x01")])
    assert metadata_problems(allowed) == []
    for broken in (b"", b"GIF89a", make_png()[:-5], make_png() + b"junk", make_png()[:8]):
        with pytest.raises(ValueError):
            chunk_names(broken)
    # An unknown chunk is refused too: nothing outside the list is trusted.
    assert metadata_problems(make_png(extra=[(b"vpAg", b"\x00" * 9)])) == ["chunk vpAg"]
