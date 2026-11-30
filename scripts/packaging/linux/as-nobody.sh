#!/bin/sh
# cargo's test runner in a container, where everything is root's: the test
# program as a user of no rank (a terminal is never opened as root).
set -e
home=$(mktemp -d)
cp "$1" "$home/test"
shift
mkdir "$home/run"
chown -R 65534:65534 "$home"
exec setpriv --reuid=65534 --regid=65534 --clear-groups --no-new-privs \
    env HOME="$home" XDG_RUNTIME_DIR="$home/run" "$home/test" "$@"
