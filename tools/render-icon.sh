#!/bin/bash
# ---------------------------------------------------------------------------
# render-icon.sh - regenerates assets/icon.ico from the SVGs.
#
#   assets/icon.svg        the detailed drawing  -> 48 / 64 / 256
#   assets/icon-small.svg  the small drawing     -> 16 / 24 / 32
#
# Headless Chrome rasterises the SVGs (no ImageMagick needed), and a
# throwaway crate (tools/icopack) packs the PNGs into one multi-image
# .ico. Run from the repo root after editing either SVG:
#
#   bash tools/render-icon.sh
#
# Chrome's path is the standard install; override with CHROME=... .
# ---------------------------------------------------------------------------
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
CHROME="${CHROME:-/c/Program Files/Google/Chrome/Application/chrome.exe}"
root="$(cygpath -m "$PWD")"
work=target/icon; mkdir -p "$work" assets

render() { # render <svg> <size> <out.png>
  local svg=$1 size=$2 out=$3
  cat > "$work/page-$size.html" <<HTML
<!doctype html><html><body style="margin:0;background:transparent">
<img src="file:///$root/$svg" style="width:${size}px;height:${size}px;display:block">
</body></html>
HTML
  "$CHROME" --headless=new --disable-gpu --hide-scrollbars \
    --default-background-color=00000000 --window-size=$size,$size \
    --screenshot="$root/$out" "file:///$root/$work/page-$size.html" 2>/dev/null
}

for s in 16 24 32;  do render assets/icon-small.svg $s "$work/small-$s.png"; done
for s in 48 64 256; do render assets/icon.svg        $s "$work/detailed-$s.png"; done

(cd tools/icopack && cargo build --release -q)
./tools/icopack/target/release/icopack.exe pack assets/icon.ico \
  "$work/small-16.png" "$work/small-24.png" "$work/small-32.png" \
  "$work/detailed-48.png" "$work/detailed-64.png" "$work/detailed-256.png"

echo "Rebuild (cargo build --release) to re-embed."
