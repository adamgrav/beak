"""Collects the licences of everything that is built into Beak, which have to come with the app.

    python3 scripts/licences.py BLOOD FILE

BLOOD is the folder with the compiler, whose library and packages are part of the app.
"""
import pathlib, re, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
KIT = ROOT / "packages/kit"
HIGHLIGHTS = ROOT / "packages/highlights/vendor"
blood, out = map(pathlib.Path, sys.argv[1:])

parts = [
    # Parts of Beak are written after Rune, by the same people under the same terms.
    ("Blood, its standard library and packages, and Rune", (blood / "LICENSE").read_text()),
    ("What Blood is made with", (blood / "THIRD-PARTY-NOTICES.md").read_text()),
    ("Unicode's data", (blood / "UNICODE-LICENSE.txt").read_text()),
    ("Pierre's file icons", "MIT License" + (KIT / "LICENSES.md").read_text().split("MIT License", 1)[1]),
]
icons = (KIT / "LICENSE-APACHE").read_text()
lexers = (HIGHLIGHTS / "LICENSE.md").read_text()
name = "@pierre/highlights 0.7.0 (lexers translated to Blood)"
if icons == lexers:
    parts.append((f"Pierre's change icons and {name}", icons))
else:
    parts.extend([("Pierre's change icons", icons), (name, lexers)])
text = "Beak is made with the following open source software.\n"
for name, terms in parts:
    terms = re.sub(r"[ \t]+\n", "\n", terms.replace("\r", "")).strip()
    text += f"\n{'=' * 80}\n{name}\n\n{terms}\n"
out.write_text(text)
print(f"{len(parts)} licences")
