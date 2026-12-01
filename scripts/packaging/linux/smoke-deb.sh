#!/usr/bin/env bash
# Installs and starts the .deb in a bare container of every release it claims
# to support (ubuntu:24.04, ubuntu:26.04, debian:13), as root: first without
# recommendations (a server), then with the window's Qt.
#
# usage: smoke-deb.sh <dir with pholink_*.deb>
set -uo pipefail

DIR="$(readlink -f "${1:?usage: smoke-deb.sh <dir with the .deb>}")"
FORBIDDEN='is not installed|failed to load component|is not a type|Could not find the Qt platform plugin|no Qt platform plugin|Could not load|Cannot load library|error while loading shared libraries|symbol lookup error|undefined symbol|Failed to create RHI|ReferenceError|TypeError'
fail() { echo "smoke: FAILED: $*" >&2; exit 1; }

shopt -s nullglob
DEBS=("$DIR"/pholink_*.deb)
[[ ${#DEBS[@]} -eq 1 ]] || fail "exactly one pholink_*.deb expected in $DIR"
. /etc/os-release
echo "smoke: $PRETTY_NAME: ${DEBS[0]##*/}"

export DEBIAN_FRONTEND=noninteractive
for _ in 1 2 3 4 5; do apt-get -o Acquire::Retries=5 update -qq && break; sleep 20; done
# apt reads a local package as the _apt user: give it a copy it can reach.
STAGE="$(mktemp -d)"; chmod 755 "$STAGE"; cp "${DEBS[0]}" "$STAGE/"
apt-get install -y --no-install-recommends curl "$STAGE"/*.deb >"$STAGE/apt.log" 2>&1 || { tail -40 "$STAGE/apt.log"; fail "does not install"; }
ldd -r /usr/bin/pholink 2>&1 | grep -E 'not found|undefined symbol' && fail "pholink misses libraries"

useradd -m smoke
RUN=/tmp/smoke-run; mkdir -m 700 "$RUN"; chown smoke "$RUN"
as() { runuser -u smoke -- env -i HOME=/home/smoke PATH=/usr/bin:/bin LANG=C.UTF-8 XDG_RUNTIME_DIR="$RUN" QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software QT_FORCE_STDERR_LOGGING=1 "$@"; }
as /usr/bin/pholink --cli >"$STAGE/agent.log" 2>&1 &
for _ in $(seq 20); do curl -ks -o /dev/null https://127.0.0.1:6868/ && break; sleep 0.5; done
code() { curl -ks -m 5 -o /dev/null -w '%{http_code}' "$@"; }
[[ "$(code https://127.0.0.1:6868/)" == 200 ]] || { cat "$STAGE/agent.log"; fail "the page is not served"; }
[[ "$(code https://127.0.0.1:6868/api/session)" == 401 ]] || fail "a session without signing in"
[[ "$(code -H 'Host: evil.example:6868' https://127.0.0.1:6868/)" == 421 ]] || fail "another host's name is served"
[[ "$(code http://127.0.0.1:6868/)" == 000 ]] || fail "answers plain http"
grep -q 'Running:   yes' <<<"$(as pholink status)" || fail "status does not see it"
grep -q '^Password: ' <<<"$(as pholink password --random)" || fail "no password"
[[ "$(stat -c %a /home/smoke/.config/pholink/web_access.json)" == 600 ]] || fail "the devices' file can be read by others"
echo "smoke: OK: the agent, without recommendations"

# The capture service (root): never turned on by the package; turned off once
# where an earlier package did; kept where somebody turned it on since.
SAID="$STAGE/systemctl.log"
mkdir -p /run/systemd/system
printf '#!/bin/sh\necho "$*" >> "%s"\ncase "$*" in *is-enabled*) exit 0;; esac\n' "$SAID" > /usr/local/bin/systemctl
chmod 755 /usr/local/bin/systemctl; hash -r
configured() { : > "$SAID"; sh /var/lib/dpkg/info/pholink.postinst configure "$@" || fail "postinst"; grep -E '^(enable|disable|restart) .*pholink-capture' "$SAID" | tr '\n' ';'; }
OFF='disable --now pholink-capture.service;'; KEPT='restart pholink-capture.service;'
[[ "$(configured "")" == "" ]] || fail "the capture service is turned on when it is installed"
[[ "$(configured 0.9.6)" == "$OFF"* ]] || fail "the capture service of an earlier package stays on"
[[ "$(configured 0.9.7)" == "$KEPT" ]] || fail "the capture service somebody turned on is not kept"
rm /usr/local/bin/systemctl; rmdir /run/systemd/system; hash -r
echo "smoke: OK: the capture service"

# With the window.
apt-get install -y --no-install-recommends $(dpkg-deb -f "${DEBS[0]}" Recommends | tr ',' '\n' | grep -i qt | sed 's/(.*)//; s/|.*//; s/ //g' | while read -r p; do if apt-cache policy "$p" | grep -q "Candidate: [0-9]"; then echo "$p"; else echo "${p/t64/}"; fi; done) >"$STAGE/apt.log" 2>&1 || { tail -40 "$STAGE/apt.log"; fail "the window's Qt does not install"; }
ldd -r /usr/bin/pholink-helper 2>&1 | grep -E 'not found|undefined symbol' && fail "the window misses libraries"
as timeout --kill-after=5 10 /usr/bin/pholink-helper --show >"$STAGE/helper.log" 2>&1
[[ $? -eq 124 ]] || { cat "$STAGE/helper.log"; fail "the window exited by itself"; }
grep -E "$FORBIDDEN" "$STAGE/helper.log" && fail "the window printed an error"
grep -q 'Connected to the agent' "$STAGE/helper.log" || { cat "$STAGE/helper.log"; fail "the window did not reach the agent"; }
kill %1 2>/dev/null
echo "smoke: OK: the window"

apt-get purge -y pholink >/dev/null 2>&1 || fail "does not purge"
[[ -e /usr/bin/pholink || -d /var/lib/pholink ]] && fail "purge left files"
echo "smoke: OK on $PRETTY_NAME"
