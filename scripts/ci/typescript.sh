#!/usr/bin/env bash
# The TypeScript package (ADR 0108): its locked packages, its types, its tests, and its worker before the referee
# (docs/how-to/test-a-worker.md). Run from the repository root (scripts/gate.py, policy full). `npm ci` needs the
# network. Node 26 or later must be the `node` on PATH: a missing or older node fails the check, it never skips.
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
report=$(mktemp)
created=
trap 'rm -rf $created "$report"' EXIT
for path in node_modules dist; do
    [ -e "$path" ] || created="$created $path"
done
npm ci --no-audit --no-fund
npm run check
npm test
# The referee fails for a rule that fails. One that nothing judged passes there, and not here.
cargo run --quiet -p cicada-conformance --bin cicada-conformance -- \
    --command 'exec node conformance/main.ts' --report "$report"
node -e '
    const { rules } = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8"));
    const open = rules.filter(rule => rule.verdict !== "pass").map(rule => `${rule.id} ${rule.verdict}`);
    if (rules.length !== 12 || open.length > 0) throw new Error(`${rules.length} rules, not passed: ${open.join(", ")}`);
' "$report"
