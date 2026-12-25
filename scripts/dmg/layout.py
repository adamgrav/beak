"""Makes the disk image with its Finder window, or checks the one that is mounted at a folder.

    layout.py build APP BACKGROUND IMAGE
    layout.py verify BACKGROUND FOLDER
"""
import sys
from pathlib import Path

from dmgbuild import build_dmg
from ds_store import DSStore

ICONS = {
    "Beak Blood.app": (116, 262),
    "Applications": (508, 190),
    # Below what shows, for those who have Finder show hidden files.
    ".background.tiff": (116, 610),
    ".VolumeIcon.icns": (508, 610),
}
SIZE = (660, 454)

action, *paths = sys.argv[1:]
if action == "build":
    app, background, image = paths
    build_dmg(image, "Beak Blood", settings={
        # Compressed the most.
        "format": "ULMO",
        "files": [app],
        "symlinks": {"Applications": "/Applications"},
        "background": background,
        "icon": f"{app}/Contents/Resources/Beak.icns",
        "window_rect": ((160, 160), SIZE),
        "icon_locations": ICONS,
        "text_size": 13,
        "icon_size": 112,
        "default_view": "icon-view",
    })
elif action == "verify":
    background, root = map(Path, paths)
    assert (root / "Applications").readlink() == Path("/Applications")
    assert (root / ".background.tiff").read_bytes() == background.read_bytes()
    with DSStore.open(str(root / ".DS_Store"), "r") as store:
        window, view = store["."]["bwsp"], store["."]["icvp"]
        assert window["WindowBounds"].endswith("{%d, %d}}" % SIZE)
        assert not window["ShowToolbar"] and not window["ShowSidebar"]
        assert view["backgroundImageAlias"] and view["backgroundType"] == 2
        assert all(store[name]["Iloc"] == place for name, place in ICONS.items())
else:
    sys.exit(__doc__)
