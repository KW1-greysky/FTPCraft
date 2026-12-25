#!/usr/bin/env bash
# Render every clickdummy scene in light and dark mode to docs/screenshots/.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q -p ftpcraft
bin=target/debug/ftpcraft
scenes=${SCENES:-"empty main conflict hostkey cert password vault unlock palette site settings delete permissions jobs jobsdone tabs log edits editconflict compare syncsetup syncpreview reconnect import preview newfile pairs paireditor publish syncbrowse updateconsent update updateloading updateready"}
for scene in $scenes; do
  for theme in light dark; do
    "$bin" --scene "$scene" --theme "$theme" --lang "${LANG_UI:-de}" --size 1440x900 \
      --screenshot "docs/screenshots/${scene}-${theme}.png"
  done
done
