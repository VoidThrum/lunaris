#!/usr/bin/env bash
# Regenerates the icons from assets/brand/pholink.svg. Needs rsvg-convert, python3.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SVG="$ROOT/assets/brand/pholink.svg"
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
png() { rsvg-convert -w "$1" -h "$1" "$SVG" -o "$2"; }
png 256 "$ROOT/agent/icons/128x128@2x.png"
png 128 "$ROOT/agent/icons/128x128.png"
png 32 "$ROOT/agent/icons/32x32.png"
png 256 "$ROOT/approval-helper/qml/icons/icon.png"
for n in 16 24 32 48 64 128 256; do png "$n" "$WORK/$n.png"; done
python3 -I - "$WORK" "$ROOT/agent/icons/icon.ico" <<'PY'
import struct, sys
sizes = [16, 24, 32, 48, 64, 128, 256]
data = [open(f"{sys.argv[1]}/{n}.png", "rb").read() for n in sizes]
at, head = 6 + 16 * len(sizes), struct.pack("<HHH", 0, 1, len(sizes))
for n, d in zip(sizes, data):
    head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(d), at)
    at += len(d)
open(sys.argv[2], "wb").write(head + b"".join(data))
PY
