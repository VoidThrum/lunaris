#!/usr/bin/env bash
# Installs and starts the .deb in a bare container of every release it claims
# to support (ubuntu:24.04, ubuntu:26.04, debian:13), as root: first without
# recommendations (a server), then with the window's Qt.
#
# usage: smoke-deb.sh <dir with lunaris-mini_*.deb>
set -uo pipefail

DIR="$(readlink -f "${1:?usage: smoke-deb.sh <dir with the .deb>}")"
FORBIDDEN='is not installed|failed to load component|is not a type|Could not find the Qt platform plugin|no Qt platform plugin|Could not load|Cannot load library|error while loading shared libraries|symbol lookup error|undefined symbol|Failed to create RHI|ReferenceError|TypeError'
fail() { echo "smoke: FAILED: $*" >&2; exit 1; }

shopt -s nullglob
DEBS=("$DIR"/lunaris-mini_*.deb)
[[ ${#DEBS[@]} -eq 1 ]] || fail "exactly one lunaris-mini_*.deb expected in $DIR"
. /etc/os-release
echo "smoke: $PRETTY_NAME: ${DEBS[0]##*/}"

export DEBIAN_FRONTEND=noninteractive
for _ in 1 2 3 4 5; do apt-get -o Acquire::Retries=5 update -qq && break; sleep 20; done
# apt reads a local package as the _apt user: give it a copy it can reach.
STAGE="$(mktemp -d)"; chmod 755 "$STAGE"; cp "${DEBS[0]}" "$STAGE/"
apt-get install -y --no-install-recommends curl "$STAGE"/*.deb >"$STAGE/apt.log" 2>&1 || { tail -40 "$STAGE/apt.log"; fail "does not install"; }
ldd -r /usr/bin/lunaris-mini 2>&1 | grep -E 'not found|undefined symbol' && fail "lunaris-mini misses libraries"

useradd -m smoke
RUN=/tmp/smoke-run; mkdir -m 700 "$RUN"; chown smoke "$RUN"
as() { runuser -u smoke -- env -i HOME=/home/smoke PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$RUN" QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software QT_FORCE_STDERR_LOGGING=1 "$@"; }
as /usr/bin/lunaris-mini --cli >"$STAGE/agent.log" 2>&1 &
for _ in $(seq 20); do curl -ks -o /dev/null https://127.0.0.1:6868/ && break; sleep 0.5; done
code() { curl -ks -m 5 -o /dev/null -w '%{http_code}' "$@"; }
[[ "$(code https://127.0.0.1:6868/)" == 200 ]] || { cat "$STAGE/agent.log"; fail "the page is not served"; }
[[ "$(code https://127.0.0.1:6868/api/session)" == 401 ]] || fail "a session without signing in"
[[ "$(code -H 'Host: evil.example:6868' https://127.0.0.1:6868/)" == 421 ]] || fail "another host's name is served"
[[ "$(code http://127.0.0.1:6868/)" == 000 ]] || fail "answers plain http"
grep -q 'Running:   yes' <<<"$(as lunaris-mini status)" || fail "status does not see it"
grep -q '^Password: ' <<<"$(as lunaris-mini password --random)" || fail "no password"
[[ "$(stat -c %a /home/smoke/.config/lunaris-mini/web_access.json)" == 600 ]] || fail "the devices' file can be read by others"
echo "smoke: OK: the agent, without recommendations"

# With the window.
apt-get install -y --no-install-recommends $(dpkg-deb -f "${DEBS[0]}" Recommends | tr ',' '\n' | grep -i qt | sed 's/(.*)//; s/|.*//; s/ //g' | while read -r p; do if apt-cache policy "$p" | grep -q "Candidate: [0-9]"; then echo "$p"; else echo "${p/t64/}"; fi; done) >"$STAGE/apt.log" 2>&1 || { tail -40 "$STAGE/apt.log"; fail "the window's Qt does not install"; }
ldd -r /usr/bin/lunaris-mini-helper 2>&1 | grep -E 'not found|undefined symbol' && fail "the window misses libraries"
as timeout --kill-after=5 10 /usr/bin/lunaris-mini-helper --show >"$STAGE/helper.log" 2>&1
[[ $? -eq 124 ]] || { cat "$STAGE/helper.log"; fail "the window exited by itself"; }
grep -E "$FORBIDDEN" "$STAGE/helper.log" && fail "the window printed an error"
grep -q 'Connected to the agent' "$STAGE/helper.log" || { cat "$STAGE/helper.log"; fail "the window did not reach the agent"; }
kill %1 2>/dev/null
echo "smoke: OK: the window"

apt-get purge -y lunaris-mini >/dev/null 2>&1 || fail "does not purge"
[[ -e /usr/bin/lunaris-mini || -d /var/lib/lunaris-mini ]] && fail "purge left files"
echo "smoke: OK on $PRETTY_NAME"
