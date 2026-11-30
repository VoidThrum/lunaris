#!/bin/bash
# A real session, isolated: the agent on a virtual screen (Xvfb), a Chrome of
# its own on another, and a window that writes down what reaches it. The real
# screen, mouse, config and /dev/uinput are out of reach (bwrap).
#
# Usage: agent/tests/session/run.sh <release pholink>
# Needs: Xvfb, bwrap, python3-tk, node, dev-chrome
D="$(cd "$(dirname "$0")" && pwd)"; H="$HOME/.cache/pholink-session"
rm -rf "$H"; mkdir -p "$H/run" "$H/cfg"; chmod 700 "$H/run"; cp "$1" "$H/lm"; echo "PS1='$ '" > "$H/.zshrc"
Xvfb :99 -screen 0 1280x720x24 -nolisten tcp >/dev/null 2>&1 & X1=$!
Xvfb :98 -screen 0 1400x900x24 -nolisten tcp >/dev/null 2>&1 & X2=$!
sleep 1
DISPLAY=:99 python3 "$D/target.py" "$H/events" & T=$!
if [ "${PHOLINK_DISPOSABLE:-}" = 1 ]; then APART=(env -i PATH="$PATH" HOME="$H" XDG_RUNTIME_DIR="$H/run" DISPLAY=:99 XDG_SESSION_TYPE=x11); else
APART=(bwrap --dev-bind / / --bind /dev/null /dev/uinput --tmpfs /dev/input --die-with-parent --clearenv
    --setenv PATH "$PATH" --setenv HOME "$H" --setenv XDG_RUNTIME_DIR "$H/run" --setenv DISPLAY :99 --setenv XDG_SESSION_TYPE x11); fi
"${APART[@]}" "$H/lm" --cli --config "$H/cfg/agent_config.json" --port 16868 > "$H/log" 2>&1 & A=$!
sleep 3
export DEV_CHROME_SLOT=lm; DISPLAY=:98 dev-chrome start about:blank >/dev/null; sleep 2
BAD=0
[ "${PHOLINK_DISPOSABLE:-}" = 1 ] || timeout 220 node "$D/session.mjs" "$H" "$(dev-chrome port)" "$H/events"
timeout 500 node "$D/direct.mjs" "$H" "$(dev-chrome port)" "$D/../../src/web/page" || BAD=1
timeout 120 node "$D/races.mjs" "$(dev-chrome port)" "$D/../../src/web/page" || BAD=1
dev-chrome stop >/dev/null; kill $A $T $X1 $X2 2>/dev/null
exit $BAD
