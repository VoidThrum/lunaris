#!/usr/bin/env bash
# PhoLink: the X11 capture on X servers of its own (no GPU, no real screen).
# Needs: Xvfb, xsetroot, xrandr, bwrap, ipcs. Run from the repository.
set -u
T="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; BAD=0
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: $2, not $3"; BAD=1; fi; }
run() { # depth, width, height, frames
    Xvfb :93 -noreset -screen 0 "1280x720x$1" -nolisten tcp >/dev/null 2>&1 & X=$!; sleep 1
    DISPLAY=:93 xsetroot -solid '#12ab34'
    bwrap --unshare-user --unshare-net --dev-bind / / --dev /dev --tmpfs /run --die-with-parent --clearenv --setenv PATH "$PATH" --setenv HOME /tmp --setenv DISPLAY :93 \
        --setenv X11_W "$2" --setenv X11_H "$3" --setenv X11_FRAMES "$4" "$T" --ignored --exact capture::linux_x11::tests::on_a_server --nocapture > "$OUT" 2>&1 & P=$!
    [ -n "${DURING:-}" ] && { sleep 1; eval "$DURING"; }
    wait $P; CODE=$?; kill $X; wait $X 2>/dev/null
}
OUT="$(mktemp)"; trap 'rm -f "$OUT"' EXIT
of() { grep -o "$1" "$OUT" | tail -1; }
run 24 1280 720 3; check "the screen's size" "$CODE $(of 'first .*')" '0 first [34, ab, 12] last [34, ab, 12] shm true grab (1280, 720)'
run 24 1920 1080 3; check "more than there is" "$CODE $(of 'first .*')" '0 first [34, ab, 12] last [00, 00, 00] shm true grab (1280, 720)'
run 24 8192 8192 2; check "much more" "$CODE $(of 'to the end')" '0 to the end'
run 24 640 360 3; check "less" "$CODE $(of 'first .*')" '0 first [34, ab, 12] last [34, ab, 12] shm true grab (640, 360)'
run 16 1280 720 3; check "16 bits: refused, no crash" "$CODE $(of 'started .*')" '0 started false'
PERMS=''; DURING='PERMS="$(ipcs -m | awk "\$5 == 3686400 {print \$4}" | sort -u)"'; run 24 1280 720 20; check "nobody else's to read" "$PERMS" 600
DURING='DISPLAY=:93 xrandr --newmode s 25 640 656 752 800 480 490 492 525; DISPLAY=:93 xrandr --addmode screen s; DISPLAY=:93 xrandr --output screen --mode s'; run 24 1280 720 30
check "the screen becomes smaller" "$CODE $(of 'to the end') $(grep -o 'grab .*' "$OUT" | uniq | tr '\n' ' ')" '0 to the end grab (1280, 720) grab (640, 480) '
exit $BAD
