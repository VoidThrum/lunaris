#!/usr/bin/env bash
# Lays out the files of the Linux package under a staging root.
#
# Usage: stage.sh <cargo target dir> <destdir> [<ffmpeg prefix with share/licenses>]
set -euo pipefail

TARGET="$1"; DEST="$2"; FFMPEG_PREFIX="${3:-}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
HOST="$ROOT/scripts/linux-host"

install -Dm755 "$TARGET/release/lunaris-mini" "$DEST/usr/bin/lunaris-mini"
install -Dm755 "$TARGET/release/lunaris-mini-helper" "$DEST/usr/bin/lunaris-mini-helper"
install -Dm755 "$HERE/start-session" "$DEST/usr/lib/lunaris-mini/start-session"
install -Dm644 "$HERE/lunaris-mini.service" "$DEST/usr/lib/systemd/user/lunaris-mini.service"
install -Dm644 "$HERE/lunaris-mini-system.service" "$DEST/usr/lib/systemd/system/lunaris-mini-system.service"
install -Dm644 "$HERE/lunaris-mini.sysusers" "$DEST/usr/lib/sysusers.d/lunaris-mini.conf"
# Remote keyboard and mouse through /dev/uinput.
install -Dm644 "$HOST/60-lunaris-input.rules" "$DEST/usr/lib/udev/rules.d/60-lunaris-mini-input.rules"
install -Dm644 "$HOST/60-lunaris.conf" "$DEST/usr/lib/modules-load.d/lunaris-mini.conf"
# Screen capture on Wayland without the portal's prompt, see
# docs/linux-capture-service.md.
install -Dm644 "$HOST/lunaris-mini-capture.service" "$DEST/usr/lib/systemd/system/lunaris-mini-capture.service"
# ufw knows it by name: `ufw allow lunaris-mini`. Not opened by itself.
install -Dm644 "$HERE/ufw-profile" "$DEST/etc/ufw/applications.d/lunaris-mini"
install -Dm644 "$ROOT/approval-helper/lunaris-mini-helper.desktop" "$DEST/etc/xdg/autostart/lunaris-mini.desktop"
install -Dm644 "$ROOT/approval-helper/lunaris-mini.desktop" "$DEST/usr/share/applications/lunaris-mini.desktop"
install -Dm644 "$ROOT/approval-helper/qml/icons/icon.png" "$DEST/usr/share/icons/hicolor/256x256/apps/lunaris-mini.png"

DOC="$DEST/usr/share/doc/lunaris-mini"
install -Dm644 "$ROOT/LICENSE" "$DOC/copyright"
install -Dm644 "$ROOT/scripts/packaging/THIRD-PARTY-NOTICES.md" "$DOC/THIRD-PARTY-NOTICES.md"
if [[ -n "$FFMPEG_PREFIX" && -d "$FFMPEG_PREFIX/share/licenses" ]]; then
    mkdir -p "$DOC/bundled"
    cp -r "$FFMPEG_PREFIX/share/licenses/." "$DOC/bundled/"
fi
chmod -R go-w "$DEST"
