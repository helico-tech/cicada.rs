#!/usr/bin/env bash
# The TypeScript package (ADR 0108): its locked packages, its types and its tests. Run from the repository root
# (scripts/gate.py, policy full). `npm ci` needs the network. Node 26 or later must be the `node` on PATH: a missing
# or older node fails the check, it never skips.
set -euo pipefail
if ! command -v node > /dev/null; then
    echo "typescript: node not found on PATH; install Node 26 or later" >&2
    exit 1
fi
major=$(node -p 'process.versions.node.split(".")[0]')
if [ "$major" -lt 26 ]; then
    echo "typescript: node $(node --version) is older than 26; install Node 26 or later" >&2
    exit 1
fi
cd typescript
# The gate fails a check that leaves files behind, ignored ones too: remove what this run creates, and keep a
# developer's own installation and build.
trap 'rm -rf $created' EXIT
created=
for path in node_modules dist; do
    [ -e "$path" ] || created="$created $path"
done
npm ci --no-audit --no-fund
npm run check
npm test
