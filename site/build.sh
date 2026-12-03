#!/usr/bin/env bash
# Assembles the GitHub Pages site into _site/. The pages workflow runs it; run it locally the same
# way and open _site/index.html to preview.
set -euo pipefail
cd "$(dirname "$0")/.."
out=_site
rm -rf "$out"
mkdir -p "$out"
cp site/index.html site/og.png site/robots.txt site/sitemap.xml "$out"/
cp docs/demo.gif docs/suggest.gif docs/dir.gif "$out"/
cp llms.txt "$out"/llms.txt
# llms-full.txt: the whole user documentation in one file, for tools that read only one URL.
# Relative links point into the repository, so they become absolute GitHub URLs.
python3 - README.md docs/install.md docs/configuration.md docs/how-it-works.md > "$out"/llms-full.txt <<'PY'
import posixpath, re, sys

BLOB = "https://github.com/paveg/abx/blob/main/"
RAW = "https://raw.githubusercontent.com/paveg/abx/main/"


def absolute(base, m):
    target = m.group(1)
    if re.match(r"[a-z]+:|#", target):
        return m.group(0)
    path, _, frag = target.partition("#")
    path = posixpath.normpath(posixpath.join(base, path))
    prefix = RAW if path.endswith((".gif", ".png", ".svg")) else BLOB
    return "](" + prefix + path + ("#" + frag if frag else "") + ")"


pages = []
for name in sys.argv[1:]:
    base = posixpath.dirname(name)
    text = open(name, encoding="utf-8").read()
    pages.append(re.sub(r"\]\(([^)\s]+)\)", lambda m: absolute(base, m), text).rstrip("\n"))
sys.stdout.write("\n\n---\n\n".join(pages) + "\n")
PY
