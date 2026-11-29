#!/usr/bin/env bash
# The page's tests that need no browser (node only).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../src/web/page"
for f in *.js; do node --input-type=module --check < "$f"; done
cd ../../../tests/page
node --test *.test.mjs
