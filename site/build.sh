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
{
  cat README.md
  for page in docs/install.md docs/configuration.md docs/how-it-works.md; do
    printf '\n\n---\n\n'
    cat "$page"
  done
} > "$out"/llms-full.txt
