#!/usr/bin/env python3
"""Builds emoji.tsv, the emoji and symbol picker's table, from Unicode CLDR annotations.

Usage: emoji-gen.py <cldr>/common <emoji-test.txt> <max emoji version> > emoji.tsv

Sources (Unicode License V3, see emoji-LICENSE): CLDR common/annotations/{en,tr}.xml and
common/annotationsDerived/{en,tr}.xml for names and keywords, emoji-test.txt for the order. Emoji come
first in emoji-test order (fully qualified, no skin tone variants, nothing newer than the emoji font
supports), then the other annotated non-ASCII symbols in code point order.

One line per character: char, English name, English keywords, Turkish name, Turkish keywords
(tab-separated; keywords '|'-separated, the name left out of them).
"""
import re
import sys
import xml.etree.ElementTree as ET

common, test_file, max_version = sys.argv[1], sys.argv[2], float(sys.argv[3])
SKIN = set(range(0x1F3FB, 0x1F400))


def key(s):
    return s.replace("️", "")


def load(lang):
    names, words = {}, {}
    for kind in ("annotations", "annotationsDerived"):
        root = ET.parse(f"{common}/{kind}/{lang}.xml").getroot()
        for a in root.iter("annotation"):
            cp, text = key(a.get("cp")), (a.text or "").strip()
            if not text or text == "↑↑↑":
                continue
            if a.get("type") == "tts":
                names.setdefault(cp, text)
            else:
                words.setdefault(cp, [w.strip() for w in text.split("|") if w.strip()])
    return names, words


en_names, en_words = load("en")
tr_names, tr_words = load("tr")


def row(ch):
    k = key(ch)
    if k not in en_names:
        return None
    cols = [ch]
    for names, words in ((en_names, en_words), (tr_names, tr_words)):
        name = names.get(k, en_names[k])
        cols += [name, "|".join(w for w in words.get(k, []) if w.lower() != name.lower())]
    return "\t".join(c.replace("\t", " ") for c in cols)


seen = set()
# Every emoji in the test file, also those left out: the symbol pass must not add them back.
every_emoji = set()
out = []
line_re = re.compile(r"^([0-9A-F ]+?)\s*;\s*([a-z-]+)\s*#\s*\S+\s+E(\d+\.\d+)")
group = ""
for line in open(test_file, encoding="utf-8"):
    if line.startswith("# group:"):
        group = line.split(":", 1)[1].strip()
    m = line_re.match(line)
    if not m:
        continue
    cps = [int(c, 16) for c in m.group(1).split()]
    every_emoji.add(key("".join(map(chr, cps))))
    if m.group(2) != "fully-qualified" or group == "Component" or float(m.group(3)) > max_version:
        continue
    if any(c in SKIN for c in cps):
        continue
    ch = "".join(map(chr, cps))
    r = row(ch)
    if r and key(ch) not in seen:
        seen.add(key(ch))
        out.append(r)

for k in sorted((k for k in en_names if k not in every_emoji), key=lambda s: [ord(c) for c in s]):
    if len(k) == 1 and ord(k) > 0x7F:
        r = row(k)
        if r:
            out.append(r)

sys.stdout.buffer.write(("\n".join(out) + "\n").encode("utf-8"))
