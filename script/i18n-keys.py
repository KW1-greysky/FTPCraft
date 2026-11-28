#!/usr/bin/env python3
"""Print every translatable English key found in the sources (one per line).
With --missing: only keys without a German translation in crates/i18n/src/de.rs."""
import re, sys, pathlib
root = pathlib.Path(__file__).resolve().parent.parent
keys = set()
pats = [r'\btrf?\(\s*"((?:[^"\\]|\\.)*)"', r'spec!\(\s*"[^"]+",\s*"((?:[^"\\]|\\.)*)"',
        r'\bu\(\s*"[^"]+",\s*"((?:[^"\\]|\\.)*)"', r'^\s*\(\s*"([A-Z][a-z]+)",\s*&\[',
        r'\(\s*SortCol::\w+,\s*"([^"]+)"', r'=> "([^"]+…)",']
for f in list(root.glob('crates/*/src/**/*.rs')) + list(root.glob('apps/*/src/**/*.rs')):
    if f.name == 'de.rs':
        continue
    src = f.read_text()
    for p in pats:
        for m in re.finditer(p, src, re.M):
            keys.add(m.group(1).replace('\\"', '"'))
keys.discard('this key does not exist')
if '--missing' in sys.argv:
    de = (root / 'crates/i18n/src/de.rs').read_text()
    have = {m.group(1).replace('\\"', '"') for m in re.finditer(r'\(\s*"((?:[^"\\]|\\.)*)"\s*,\s*"', de, re.M)}
    keys -= have
for k in sorted(keys):
    print(k)
