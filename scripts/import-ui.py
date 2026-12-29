"""Import Beak's macOS UI baseline from a pristine, pinned Blood checkout.

Use a new empty directory. Compare that with vendor/ to see Beak's changes.
"""
from pathlib import Path
import re, shutil, subprocess, sys
REV = '5e39bf1df33b6f948a10ad29dc8060682bf0233d'

def copy_ui(src, dest):
    if dest.exists():
        raise SystemExit('Choose a new directory for the baseline')
    def git(*args):
        return subprocess.check_output(['git', '-C', src, *args])
    if git('rev-parse', 'HEAD').decode().strip() != REV:
        raise SystemExit(f'Expected Blood {REV}')
    if git('status', '--porcelain', '--', 'pkg/ui', 'pkg/vt', 'LICENSE'):
        raise SystemExit('Use a clean checkout of Blood')
    files = git('ls-files', '-z', 'pkg/ui', 'pkg/vt').decode().strip('\0').split('\0')
    nested = {Path(p).parent for p in files if Path(p).name == 'package.blood'}
    wanted = {'ui', 'ui.app', 'ui.authority', 'ui.desktop', 'ui.doc', 'ui.handoff',
              'ui.render_plan', 'ui.tokens', 'vt'}
    for rel in files:
        base = next(parent for parent in Path(rel).parents if parent in nested)
        package = '.'.join(base.relative_to('pkg').parts)
        p = Path(rel).relative_to(base)
        if package not in wanted:
            continue
        if p.name.endswith('_tests.blood'):
            continue
        if not (p.suffix == '.blood' or p.parent == Path('.') and p.suffix == '.h'
                or str(p) == 'linux/wayland_stubs.c'
                or str(p) in ('darwin/keychain_darwin.h', 'darwin/keychain_darwin.m')
                or p.parent == Path('mac') and p.suffix in ('.m', '.h', '.metallib', '.inc')
                and p.name not in ('smoke_mac.m', 'desktop_mac_tests.m')):
            continue
        target = dest / package / p
        target.parent.mkdir(parents=True, exist_ok=True)
        if p.name != 'package.blood':
            shutil.copyfile(src / rel, target)
            continue
        manifest = (src / rel).read_text()
        manifest = re.sub(r'^    test_(?:caps|deps):.*\n', '', manifest, flags=re.MULTILINE)
        if package == 'ui.desktop':
            manifest = manifest[:manifest.index('        linux: Link')] + '    }\n}\n'
        if package == 'ui':
            manifest = manifest[:manifest.index('        // Optional Linux desktop')] + '    } }\n}\n'
            manifest = '/// The macOS UI host and layout engine from Blood.\n' + manifest[manifest.index('Package {'):]
        manifest = re.sub(r'Dep \{ name: "(abi|color|gpu|motion)"', r'Dep { name: "\1", source: .Blood', manifest)
        target.write_text(manifest.rstrip() + '\n')
    shutil.copyfile(src / 'LICENSE', dest / 'LICENSE')

if __name__ == '__main__':
    copy_ui(Path(sys.argv[1]), Path(sys.argv[2]))
