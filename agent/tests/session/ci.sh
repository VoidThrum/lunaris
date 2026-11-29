#!/usr/bin/env bash
# The real session on a machine that is thrown away afterwards (GitHub's):
# nothing there needs protecting, so without bwrap, and with Google Chrome.
#
# Usage: agent/tests/session/ci.sh <pholink>
set -euo pipefail
D="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
test -n "${CI:-}" || { echo "only on a machine nobody uses: run run.sh here" >&2; exit 1; }
BIN="$(mktemp -d)"
cat > "$BIN/dev-chrome" <<'S'
#!/usr/bin/env bash
case "$1" in
start) google-chrome --no-first-run --no-default-browser-check --disable-gpu --remote-debugging-port=19333 --user-data-dir="$(mktemp -d)" about:blank >/dev/null 2>&1 &
    for _ in $(seq 60); do curl -s http://127.0.0.1:19333/json/version >/dev/null && exit 0; sleep 0.5; done; exit 1 ;;
port) echo 19333 ;;
stop) pkill -f remote-debugging-port=19333 || true ;;
esac
S
chmod +x "$BIN/dev-chrome"
PATH="$BIN:$PATH" PHOLINK_DISPOSABLE=1 bash "$D/run.sh" "$1"
