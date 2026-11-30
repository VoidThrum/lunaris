#!/usr/bin/env bash
# Takes the pictures of the README anew. Run it after every change of the page
# or the window, and look at what comes out.
#
# A computer (192.168.1.10) and a phone (192.168.1.20), each in a network of its
# own, so no address or name of the real machine is in a picture. The screens
# are virtual; the real one, the mouse and the config are out of reach.
#
# Usage: docs/images/make/run.sh <pholink> <pholink-helper>
# Needs: Xvfb, bwrap, unshare, ip, ffmpeg, python3-tk, python3-pil, node, dev-chrome
set -u
D="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; export D
export H="$HOME/.cache/pholink-pictures" DEV_CHROME_SLOT=lm
if [ "${1:-}" = --phone ]; then
    while ! ip link show v1 >/dev/null 2>&1; do sleep .1; done
    ip link set lo up; ip addr add 192.168.1.20/24 dev v1; ip link set v1 up; ip route add default via 192.168.1.10
    DISPLAY=:98 setpriv --ambient-caps=-all --inh-caps=-all dev-chrome start about:blank >/dev/null; sleep 2
    timeout 150 node "$D/pictures.mjs" "$H" "$(dev-chrome port)" "$D/../../../agent/src/web/page"; R=$?
    dev-chrome stop >/dev/null; exit $R
fi
if [ "${1:-}" != --computer ]; then
    rm -rf "$H"; mkdir -p "$H/run" "$H/cfg"; chmod 700 "$H/run"; cp "$1" "$H/lm"; cp "$2" "$H/hp"; echo "PS1='$ '" > "$H/.zshrc"
    exec unshare --map-current-user --keep-caps -n "${BASH_SOURCE[0]}" --computer
fi
low() { setpriv --ambient-caps=-all --inh-caps=-all "$@"; }
ip link set lo up; ip link add v0 type veth peer name v1; ip addr add 192.168.1.10/24 dev v0; ip link set v0 up; ip route add default via 192.168.1.20
Xvfb :99 -screen 0 1280x720x24 -nolisten tcp >/dev/null 2>&1 & X1=$!
Xvfb :98 -screen 0 1400x900x24 -nolisten tcp >/dev/null 2>&1 & X2=$!
Xvfb :97 -screen 0 520x960x24 -nolisten tcp >/dev/null 2>&1 & X3=$!
sleep 1
DISPLAY=:99 python3 -I "$D/desktop.py" & T=$!
low bwrap --unshare-user --unshare-uts --hostname office-pc --dev-bind / / --bind /dev/null /dev/uinput --tmpfs /dev/input --die-with-parent --clearenv \
    --setenv PATH "$PATH" --setenv HOME "$H" --setenv XDG_RUNTIME_DIR "$H/run" --setenv DISPLAY :99 --setenv XDG_SESSION_TYPE x11 \
    "$H/lm" --cli --config "$H/cfg/agent_config.json" --port 16868 > "$H/log" 2>&1 & A=$!
sleep 3
low env -i PATH="$PATH" HOME="$H" XDG_RUNTIME_DIR="$H/run" DISPLAY=:97 XDG_SESSION_TYPE=x11 LANG=C.UTF-8 LC_ALL=C.UTF-8 QT_QUICK_BACKEND=software "$H/hp" --show > "$H/hlog" 2>&1 & P=$!
unshare -n "${BASH_SOURCE[0]}" --phone & W=$!
sleep .5; ip link set v1 netns $W; wait $W; R=$?
kill $P $A $T $X1 $X2 $X3 2>/dev/null
[ $R = 0 ] && python3 -I "$D/save.py" "$H" "$D/.."
exit $R
