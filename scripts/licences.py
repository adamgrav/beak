"""Collects the licences of everything that is built into Beak, which have to come with the app.

    python3 scripts/licences.py FILE

Fails if something has none, so that it can be looked into.
"""
import collections, json, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
ICONS = ROOT / "crates/beak/src/icons"
RUST = """Copyright (c) The Rust Project Contributors

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE."""

meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "aarch64-apple-darwin"],
    cwd=ROOT, check=True, capture_output=True).stdout)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}


def built_in():
    """The packages that end up in the app, not those that only help to build it."""
    todo, seen = [i for i, p in packages.items() if p["name"] == "beak"], set()
    while todo:
        i = todo.pop()
        if i in seen or any("proc-macro" in t["kind"] for t in packages[i]["targets"]):
            continue
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return sorted((packages[i] for i in seen if i not in meta["workspace_members"]), key=lambda p: p["name"])


def licences(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    named = re.compile("licen[sc]e|copying|notice|unlicense|copyright", re.I)
    own = [f for f in sorted(folder.iterdir()) if f.is_file() and named.match(f.name)]
    if not own and (package["source"] is None or package["source"].startswith("git")):
        own = [f for f in [folder.parent.parent / "LICENSE"] if f.is_file()]
    # One will do where there is a choice.
    mit = [f for f in own if "MIT" in f.name.upper()]
    if mit and " OR " in (package["license"] or ""):
        own = mit
    fonts = [f for f in sorted(folder.glob("assets/*")) if "LICENSE" in f.name]
    return own, fonts


texts, missing, sources = collections.defaultdict(set), [], []


def add(name, text):
    texts[re.sub(r"[ \t]+\n", "\n", text.replace("\r", "")).strip()].add(name)


for p in built_in():
    own, fonts = licences(p)
    if not own:
        missing.append(f"{p['name']} ({p['license']})")
    for f in own:
        add(p["name"], f.read_text(errors="replace"))
    for f in fonts:
        add(f"the font {f.name.split('-')[0]}", f.read_text(errors="replace"))
    if "MPL" in (p["license"] or ""):
        sources.append(f"The source of {p['name']} {p['version']} is at {p['repository']}.")
if missing:
    sys.exit("No licence found for " + ", ".join(missing))
add("Rust's standard library", RUST)
add("Pierre's file icons", "MIT License" + (ICONS / "LICENSES.md").read_text().split("MIT License", 1)[1])
add("Pierre's change icons", (ICONS / "LICENSE-APACHE").read_text())

out = "Beak is made with the following open source software.\n"
out += "".join(f"{s}\n" for s in sources)
for text, names in sorted(texts.items(), key=lambda t: sorted(t[1], key=str.lower)[0].lower()):
    out += f"\n{'=' * 80}\n{', '.join(sorted(names, key=str.lower))}\n\n{text}\n"
pathlib.Path(sys.argv[1]).write_text(out)
print(f"{len(texts)} licences of {len(built_in())} packages")
