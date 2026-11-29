#!/usr/bin/env bash
# The window's tests: Qt's qmltestrunner and its QtTest module (Ubuntu:
# qt6-declarative-dev-tools, qml6-module-qttest).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
runner="$(command -v qmltestrunner6 || command -v /usr/lib/qt6/bin/qmltestrunner)"
QT_QPA_PLATFORM=offscreen QT_QUICK_BACKEND=software LC_ALL=C.UTF-8 "$runner" -import . -input tst_window.qml
