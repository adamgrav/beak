#!/usr/bin/env python3
"""Compare Beak's Rust and Blood command tables without launching either app.

The parsers check each table against its declared length. A new source shape
should fail loudly instead of silently omitting commands. Action behavior,
conditional availability and menu presentation still need runtime checks.
"""
import argparse
import difflib
import json
import re
import sys
from pathlib import Path

STRING = r'"(?:[^"\\]|\\.)*"'
VALUE = fr'({STRING}|[A-Z_]+)'


def decode(token):
    token = re.sub(r'\\u\{([0-9a-fA-F]+)\}', lambda m: chr(int(m[1], 16)), token)
    return json.loads(token)


def resolve(text):
    known = {name: decode(value) for name, value in
             re.findall(r'const\s+(\w+)\s*:\s*(?:&str|str)\s*=\s*(' + STRING + r')', text)}
    return lambda x: decode(x) if x.startswith('"') else known[x]


def entries(rows, expected, what):
    if len(rows) != int(expected) or len({r[1] for r in rows}) != len(rows):
        raise ValueError(f"{what} has {len(rows)} entries for {expected} commands or duplicate titles")
    return rows


def rust(root):
    text = (root / 'crates/beak/src/commands.rs').read_text(encoding="utf-8")
    fields = resolve(text)
    count, group = re.search(r'static COMMANDS: \[Command; (\d+)\] = \[(.*?)\n\];', text, re.S).groups()
    titles, owners = re.search(r'const FOR_OWNER: \[&str; (\d+)\] = \[(.*?)\n\];', text, re.S).groups()
    owner = {fields(v) for v in re.findall(VALUE, owners)}
    if len(owner) != int(titles):
        raise ValueError('Check Rust owner list')
    rows = []
    for args in re.findall(fr'\bcommand\(\s*{VALUE},\s*{VALUE},\s*{VALUE},', group):
        menu, title, keys = map(fields, args)
        rows.append((menu, title, keys, title in owner))
    if sum(r[-1] for r in rows) != len(owner):
        raise ValueError('Unknown owner action')
    return entries(rows, count, 'Rust')


def blood(root):
    text = (root / 'packages/beak/src/commands.blood').read_text(encoding="utf-8")
    fields = resolve(text)
    count, group = re.search(r'const COMMANDS: \[Command; (\d+)\] = \[(.*?)\n\]', text, re.S).groups()
    scope = re.search(r'fn Do\.is_for_owner\((.*?)=> true', text, re.S)
    if scope is None:
        raise ValueError('Check Blood owner routing')
    owner = set(re.findall(r'\.(\w+)', scope.group(1)))
    rows = []
    pattern = r'Command\s*\{\s*what:\s*\.(\w+),\s*menu:\s*' + VALUE + r',\s*title:\s*' + VALUE + r',\s*keys:\s*' + VALUE + r'\s*\}'
    for name, menu, title, keys in re.findall(pattern, group):
        rows.append((fields(menu), fields(title), fields(keys), name in owner))
    if sum(r[-1] for r in rows) != len(owner):
        raise ValueError('Unknown Blood owner action')
    return entries(rows, count, 'Blood')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference', type=Path)
    parser.add_argument('candidate', type=Path, nargs='?', default=Path(__file__).resolve().parents[1])
    parser.add_argument('--json', action='store_true')
    a = parser.parse_args()
    expected = rust(a.reference)
    observed = blood(a.candidate)
    if expected != observed:
        for line in difflib.unified_diff(list(map(repr, expected)), list(map(repr, observed)), fromfile='Rust', tofile='Blood', lineterm=''):
            print(line, file=sys.stderr)
        sys.exit(1)
    if a.json:
        print(json.dumps([dict(menu=m, title=t, shortcut=k, owner=o) for m,t,k,o in observed], indent=2, ensure_ascii=False))
    else:
        print(f"Matched {len(observed)} commands in order, {sum(bool(r[2]) for r in observed)} shortcuts and {sum(r[3] for r in observed)} owner actions.")
