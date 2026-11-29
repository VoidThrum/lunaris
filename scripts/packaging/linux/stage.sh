#!/usr/bin/env bash
# Lays out the files of the Linux package under a staging root.
#
# Usage: stage.sh <cargo target dir> <destdir> [<ffmpeg prefix with share/licenses>]
set -euo pipefail

TARGET="$1"; DEST="$2"; FFMPEG_PREFIX="${3:-}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
HOST="$ROOT/scripts/linux-host"

install -Dm755 "$TARGET/release/pholink" "$DEST/usr/bin/pholink"
install -Dm755 "$TARGET/release/pholink-helper" "$DEST/usr/bin/pholink-helper"
install -Dm755 "$HERE/start-session" "$DEST/usr/lib/pholink/start-session"
install -Dm644 "$HERE/pholink.service" "$DEST/usr/lib/systemd/user/pholink.service"
install -Dm644 "$HERE/pholink-system.service" "$DEST/usr/lib/systemd/system/pholink-system.service"
install -Dm644 "$HERE/pholink.sysusers" "$DEST/usr/lib/sysusers.d/pholink.conf"
# Remote keyboard and mouse through /dev/uinput.
install -Dm644 "$HOST/60-pholink-input.rules" "$DEST/usr/lib/udev/rules.d/60-pholink-input.rules"
install -Dm644 "$HOST/60-pholink.conf" "$DEST/usr/lib/modules-load.d/pholink.conf"
# Screen capture on Wayland without the portal's prompt, see
# docs/linux-capture-service.md.
install -Dm644 "$HOST/pholink-capture.service" "$DEST/usr/lib/systemd/system/pholink-capture.service"
# ufw knows it by name: `ufw allow pholink`. Not opened by itself.
install -Dm644 "$HERE/ufw-profile" "$DEST/etc/ufw/applications.d/pholink"
install -Dm644 "$ROOT/approval-helper/pholink-helper.desktop" "$DEST/etc/xdg/autostart/pholink.desktop"
install -Dm644 "$ROOT/approval-helper/pholink.desktop" "$DEST/usr/share/applications/pholink.desktop"
install -Dm644 "$ROOT/approval-helper/qml/icons/icon.png" "$DEST/usr/share/icons/hicolor/256x256/apps/pholink.png"

DOC="$DEST/usr/share/doc/pholink"
install -Dm644 "$ROOT/LICENSE" "$DOC/copyright"
install -Dm644 "$ROOT/scripts/packaging/THIRD-PARTY-NOTICES.md" "$DOC/THIRD-PARTY-NOTICES.md"
if [[ -n "$FFMPEG_PREFIX" && -d "$FFMPEG_PREFIX/share/licenses" ]]; then
    mkdir -p "$DOC/bundled"
    cp -r "$FFMPEG_PREFIX/share/licenses/." "$DOC/bundled/"
fi
chmod -R go-w "$DEST"
