#!/usr/bin/env bash
# Builds pholink_<ver>_<arch>.deb (Ubuntu 24.04+, Debian 13+): the agent,
# its services and the window, in one package. Run on the build distro:
# dpkg-shlibdeps computes the shared-library dependencies against it.
#
# The window's Qt is recommended, not required: apt installs it on a desktop
# and leaves it out where recommendations are off (a server); the agent runs
# either way. smoke-deb.sh installs and starts the result both ways.
#
# Usage: make-deb.sh <cargo target dir> <output dir> <static ffmpeg prefix>
set -euo pipefail

TARGET="$1"; OUT="$(mkdir -p "$2" && cd "$2" && pwd)"; FFMPEG="$3"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
ARCH="$(dpkg --print-architecture)"

# Loaded at runtime (QML imports, Qt platform plugins), so invisible to shlibdeps.
QML="qml6-module-qtquick, qml6-module-qtquick-controls, qml6-module-qtquick-layouts, \
qml6-module-qtquick-templates, qml6-module-qtquick-window, qml6-module-qtqml-workerscript, \
qt6-qpa-plugins, qt6-wayland"

# Ubuntu 24.04 ships the Qt libraries as libqt6gui6t64, libqt6widgets6t64,
# libqt6opengl6t64 ...; Ubuntu 26.04 (Qt 6.10) and Debian 13 (Qt 6.8) name them
# libqt6gui6, libqt6widgets6, libqt6opengl6 again, with no Provides for the old
# names (libqt6core6t64 kept its name). Without the second name apt refuses the
# package there: "Depends: libqt6gui6t64 but it is not installable". The
# libraries are the same public Qt 6 ABI on 64-bit, so either name will do:
#   libqt6gui6t64 (>= 6.1.2)  ->  libqt6gui6t64 (>= 6.1.2) | libqt6gui6 (>= 6.1.2)
qt_package_alternatives() {
    sed -E 's/(libqt6[a-z0-9-]+)t64( \([^)]*\))?/\1t64\2 | \1\2/g'
}

# Wayland capture through the portal needs xdg-desktop-portal and PipeWire,
# hardware encoding the VA-API drivers (Intel's own is not installed by
# default on Ubuntu): only where there is a screen.
DESKTOP="xdg-desktop-portal, libnotify-bin, pipewire, mesa-va-drivers, intel-media-va-driver | intel-media-va-driver-non-free"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
ROOTFS="$WORK/pholink"
bash "$HERE/stage.sh" "$TARGET" "$ROOTFS" "$FFMPEG"
strip --strip-unneeded "$ROOTFS/usr/bin/pholink" "$ROOTFS/usr/bin/pholink-helper"

mkdir -p "$WORK/debian" "$ROOTFS/DEBIAN"
printf 'Source: pholink\n' > "$WORK/debian/control"
shlibs() { (cd "$WORK" && dpkg-shlibdeps -O -e "$1" 2>/dev/null | sed -n 's/^shlibs:Depends=//p'); }
DEPENDS="$(shlibs "$ROOTFS/usr/bin/pholink")"
WINDOW="$(shlibs "$ROOTFS/usr/bin/pholink-helper")"
if grep -qi 'qt6' <<<"$DEPENDS"; then
    echo "error: pholink links Qt ($DEPENDS); it must not" >&2
    exit 1
fi
# A dependency on Qt's private ABI pins the package to the exact Qt version of
# the build distro; the alternatives would then promise too much.
if grep -q 'private-abi' <<<"$WINDOW"; then
    echo "error: the window uses Qt private API ($WINDOW)" >&2
    exit 1
fi
WINDOW="$(qt_package_alternatives <<<"$WINDOW")"

cat > "$ROOTFS/DEBIAN/control" <<EOF
Package: pholink
Version: $VERSION
Architecture: $ARCH
Maintainer: PhoLink <noreply@lunaris.invalid>
Section: net
Priority: optional
Homepage: https://github.com/VoidThrum/pholink
Installed-Size: $(du -sk "$ROOTFS" | cut -f1)
Depends: $DEPENDS
Recommends: $WINDOW, $QML, $DESKTOP
Description: control this computer from a browser on the LAN or VPN
 Serves a page on https port 6868 that shows this computer's screen and takes
 mouse and keyboard, for browsers paired at this computer. A fork of Lunaris.
EOF

cat > "$ROOTFS/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = configure ]; then
    if command -v systemd-sysusers >/dev/null; then
        systemd-sysusers pholink.conf >/dev/null 2>&1 || true
    fi
    if ! getent passwd pholink >/dev/null; then
        adduser --system --group --home /var/lib/pholink --no-create-home \
            --shell /usr/sbin/nologin pholink >/dev/null 2>&1 || true
        for g in video render input; do
            if getent group "$g" >/dev/null; then adduser pholink "$g" >/dev/null 2>&1 || true; fi
        done
    fi
    modprobe uinput 2>/dev/null || true
    if command -v udevadm >/dev/null; then
        udevadm control --reload-rules 2>/dev/null || true
        udevadm trigger --subsystem-match=misc --sysname-match=uinput 2>/dev/null || true
    fi
    if [ -d /run/systemd/system ]; then
        systemctl daemon-reload >/dev/null 2>&1 || true
        # The capture service (root) is for who turns it on. Before 0.9.7 the
        # package did: that is taken back once.
        if [ -n "$2" ] && dpkg --compare-versions "$2" lt 0.9.7; then
            systemctl disable --now pholink-capture.service >/dev/null 2>&1 || true
        fi
        if [ -n "$2" ]; then
            # Upgrade: keep the admin's choices, run the new binary. (Agents
            # run by users restart themselves once their file is replaced.)
            # The capture service runs while enabled, also when something
            # stopped it (try-restart alone would leave it off).
            if systemctl -q is-enabled pholink-capture.service 2>/dev/null; then
                systemctl restart pholink-capture.service >/dev/null 2>&1 || true
            fi
            systemctl try-restart pholink-system.service >/dev/null 2>&1 || true
        fi
    fi
fi
EOF
cat > "$ROOTFS/DEBIAN/prerm" <<'EOF'
#!/bin/sh
set -e
if [ "$1" = remove ] && [ -d /run/systemd/system ]; then
    systemctl disable --now pholink-capture.service pholink-system.service >/dev/null 2>&1 || true
fi
EOF
cat > "$ROOTFS/DEBIAN/postrm" <<'EOF'
#!/bin/sh
set -e
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload >/dev/null 2>&1 || true
fi
# Purge: the system service's data (its certificate and paired devices) goes
# too; the users' own configs (~/.config/pholink) stay.
if [ "$1" = purge ]; then
    rm -rf /var/lib/pholink
fi
EOF
chmod 755 "$ROOTFS/DEBIAN/postinst" "$ROOTFS/DEBIAN/prerm" "$ROOTFS/DEBIAN/postrm"
# Files under /etc are the admin's to change (and to keep on upgrades).
(cd "$ROOTFS" && find etc -type f -printf '/%p\n') > "$ROOTFS/DEBIAN/conffiles"

DEB="$OUT/pholink_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "$ROOTFS" "$DEB" >/dev/null
echo "Built $DEB"
dpkg-deb --field "$DEB" Depends Recommends
