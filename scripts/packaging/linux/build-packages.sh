#!/usr/bin/env bash
# Builds the .deb in a clean ubuntu:24.04 container (runs on Ubuntu 24.04+ and
# Debian 13+, checked on each by smoke-deb.sh).
#
# Usage (as root in the container, repo at the working directory):
#   scripts/packaging/linux/build-packages.sh <output dir>
# Env: FFMPEG_PREFIX  where the static FFmpeg is built/cached (default /opt/lunaris-ffmpeg)
#      PHOLINK_TEST=1  also run the unit tests
#      CARGO_TARGET_DIR  cargo target dir (default ./target)
set -euo pipefail

OUT="$(mkdir -p "$1" && cd "$1" && pwd)"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
FFMPEG_PREFIX="${FFMPEG_PREFIX:-/opt/lunaris-ffmpeg}"
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
RUST_TOOLCHAIN=nightly-2026-04-17
cd "$ROOT"
# Absolute: make-deb.sh and stage.sh use it from other directories.
TARGET="$(mkdir -p "$TARGET" && cd "$TARGET" && pwd)"

install_deps() {
    export DEBIAN_FRONTEND=noninteractive
    for i in 1 2 3 4 5; do apt-get -o Acquire::Retries=5 update && break; sleep 20; done
    apt-get install -y --no-install-recommends \
        build-essential clang libclang-dev cmake meson ninja-build nasm pkg-config git curl \
        ca-certificates python3 file dpkg-dev \
        libva-dev libdrm-dev libpipewire-0.3-dev libspa-0.2-dev libasound2-dev libopus-dev \
        libssl-dev libx11-dev libxtst-dev libxfixes-dev libxext-dev libxrandr-dev libegl-dev \
        libgl-dev libgbm-dev libudev-dev libdbus-1-dev \
        qt6-base-dev qt6-base-private-dev qt6-declarative-dev
}

install_rust() {
    if ! command -v cargo >/dev/null; then
        # rustup-init 1.29.3, verified against its published SHA-256 (not piped into a shell)
        local triple sha tmp
        case "$(uname -m)" in
            x86_64)  triple=x86_64-unknown-linux-gnu;  sha=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55 ;;
            aarch64) triple=aarch64-unknown-linux-gnu; sha=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282 ;;
            *) echo "no pinned rustup-init for $(uname -m); install rust first" >&2; exit 1 ;;
        esac
        tmp=$(mktemp -d)
        curl --proto '=https' --tlsv1.2 -fsSLo "$tmp/rustup-init" "https://static.rust-lang.org/rustup/archive/1.29.3/$triple/rustup-init"
        echo "$sha  $tmp/rustup-init" | sha256sum -c -
        chmod +x "$tmp/rustup-init"
        "$tmp/rustup-init" -y --profile minimal --default-toolchain "$RUST_TOOLCHAIN"
        rm -rf "$tmp"
    fi
    # shellcheck disable=SC1091
    [[ -f "$HOME/.cargo/env" ]] && . "$HOME/.cargo/env"
}

build_ffmpeg() {
    if [[ -f "$FFMPEG_PREFIX/lib/pkgconfig/libavcodec.pc" ]]; then
        echo "Using cached static FFmpeg in $FFMPEG_PREFIX"
    else
        bash scripts/packaging/build-ffmpeg-static.sh "$FFMPEG_PREFIX"
    fi
}

build_binaries() {
    export PKG_CONFIG_PATH="$FFMPEG_PREFIX/lib/pkgconfig" QMAKE=/usr/bin/qmake6
    cargo build --release --locked -p agent -p approval-helper --features agent/static-ffmpeg --target-dir "$TARGET"
    if ldd "$TARGET/release/pholink" | grep -qE 'libav(codec|util)|libx264|libQt6'; then
        echo "error: pholink links FFmpeg dynamically, or Qt" >&2; exit 1
    fi
}

# With no display, sound or input: nothing of the machine is touched.
test_all() {
    if [[ $EUID = 0 ]]; then
        local of; of=$(rustc -vV | sed -n 's/^host: //p' | tr a-z- A-Z_)
        export "CARGO_TARGET_${of}_RUNNER=sh $PWD/scripts/packaging/linux/as-nobody.sh"
    fi
    env -u DISPLAY -u WAYLAND_DISPLAY LUNARIS_TEST_NO_LOCAL_INPUT=1 \
        cargo test --release --locked -p agent -p approval-channel -p approval-helper -p common -p updater --lib --bins \
        --features agent/static-ffmpeg --target-dir "$TARGET"
}

install_deps; install_rust; build_ffmpeg; build_binaries
if [[ "${PHOLINK_TEST:-}" = 1 ]]; then test_all; fi
bash scripts/packaging/linux/make-deb.sh "$TARGET" "$OUT" "$FFMPEG_PREFIX"
