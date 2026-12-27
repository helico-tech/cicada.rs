#!/usr/bin/env bash
# The TypeScript package (ADR 0108, ADR 0145): its locked packages, its types, its tests, those against a real node
# among them, and its worker before the referee (docs/how-to/test-a-worker.md), on Node and on Bun. Run from the
# repository root (scripts/gate.py, policy full). `npm ci` needs the network. Node 26 or later must be the `node` on
# PATH, and Bun as old as `engines.bun` of typescript/package.json the `bun`: a missing or older one fails the check, it
# never skips.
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
# The oldest Bun is written in one place, as Node's is: `engines` of the package.
bun_min=$(sed -n 's/^ *"bun": *">=\([0-9][0-9.]*\)".*/\1/p' typescript/package.json)
if [ -z "$bun_min" ]; then
    echo "typescript: typescript/package.json has no engines.bun" >&2
    exit 1
fi
if ! command -v bun > /dev/null; then
    echo "typescript: bun not found on PATH; install Bun $bun_min or later" >&2
    exit 1
fi
bun_now=$(bun --version)
if [ "$(printf '%s\n%s\n' "$bun_min" "$bun_now" | sort -t. -k1,1n -k2,2n -k3,3n | head -n 1)" != "$bun_min" ]; then
    echo "typescript: bun $bun_now is older than $bun_min; install Bun $bun_min or later" >&2
    exit 1
fi
cd typescript
# The gate fails a check that leaves files or processes behind, ignored files too: remove what this run creates, stop
# its node, and keep a developer's own installation and build.
scratch=$(mktemp -d "${TMPDIR:-/tmp}/cicada-typescript.XXXXXX")
created=
node=
stop_node() {
    [ -n "$node" ] || return 0
    kill "$node" 2> /dev/null || true
    wait "$node" || true
    node=
}
finish() {
    status=$?
    trap '' INT TERM HUP
    # A signal to this script alone leaves its command running: end that before its folder goes.
    while pkill -P $$; do sleep 0.1; done
    if [ "$status" -ne 0 ] && [ -n "$node" ]; then
        echo "typescript: the output of the sample node:" >&2
        cat "$scratch/node.log" >&2
    fi
    stop_node
    rm -rf $created "$scratch"
}
trap finish EXIT
for path in node_modules dist; do
    [ -e "$path" ] || created="$created $path"
done

# Starts a sample node with the arguments, on SQLite in the scratch folder and on a free port; $server is its URL. The
# caller's own settings of a node do not reach it, nor do the old variables that the sample node refuses (OLD_VARIABLES
# in sample-service/src/config.rs).
start_node() {
    local manifest="$PWD/../Cargo.toml"
    (
        unset ${!CICADA_@} API_TOKEN SAMPLE_TOKENS OTEL_EXPORTER_OTLP_ENDPOINT
        unset PORT NODE_ID HOSTED_TYPES DATABASE_URL DATABASE_SCHEMA DATABASE_POOL_SIZE SQLITE_PATH LEASE_TTL \
            HEARTBEAT_INTERVAL POLL_INTERVAL SHUTDOWN_GRACE_PERIOD MAX_TURN CONCURRENCY
        cd "$scratch"
        RUST_LOG=warn exec cargo run --quiet --manifest-path "$manifest" -p cicada-sample-service -- \
            "$@" --listen 127.0.0.1:0
    ) > "$scratch/node.log" 2>&1 &
    node=$!
    for _ in {1..300}; do
        server=$(sed -n 's/^Listening on //p' "$scratch/node.log")
        if [ -n "$server" ] && curl --silent --fail --noproxy '*' --output /dev/null "$server/health"; then
            return
        fi
        kill -0 "$node" 2> /dev/null || break
        sleep 0.2
    done
    echo "typescript: the sample node did not start: $*" >&2
    return 1
}

# Runs the tests, or those of the given files, against $server, with the binary of the stock server for the tests of
# startDevNode. No test may skip here, whatever its condition. Their own temporary folders are in the scratch folder, as
# an interrupted test does not remove them. The runtime is node or bun: Bun runs all files in one process and stops a
# test after 5 seconds, so it gets a limit of its own, and it hides the names of the tests that it skips when CLAUDECODE
# is set, so that is unset for it.
run_tests() {
    local runtime=$1
    shift
    if [ "$runtime" = node ]; then
        TMPDIR="$scratch" CICADA_SERVER="$server" CICADA_SERVER_BIN="$server_bin" CICADA_TOKEN= npm test -- \
            --test-reporter=spec --test-reporter-destination=stdout \
            --test-reporter=tap --test-reporter-destination="$scratch/tests.tap" "$@"
        if ! grep -q '^# skipped 0$' "$scratch/tests.tap"; then
            echo "typescript: every test must run here, and these were skipped:" >&2
            grep ' # SKIP' "$scratch/tests.tap" >&2
            return 1
        fi
    else
        TMPDIR="$scratch" CICADA_SERVER="$server" CICADA_SERVER_BIN="$server_bin" CICADA_TOKEN= env -u CLAUDECODE bun test \
            --timeout 120000 "$@" 2>&1 | tee "$scratch/tests.bun"
        if grep -Eq '^ *[0-9]+ (skip|todo)$' "$scratch/tests.bun"; then
            echo "typescript: every test must run here, and these were skipped on bun:" >&2
            grep -E '^\(skip\)|^\(todo\)' "$scratch/tests.bun" >&2 || true
            return 1
        fi
    fi
}

npm ci --no-audit --no-fund
npm run check
cargo build --quiet -p cicada-sample-service -p cicada-server
server_bin="$(cargo metadata --format-version 1 --no-deps | node -p 'JSON.parse(require("node:fs").readFileSync(0, "utf8")).target_directory')/debug/cicada-server"
for runtime in node bun; do
    start_node serve --store "$scratch/serve-$runtime.db" --no-auth
    run_tests "$runtime"
    stop_node
done
# `dev` takes a changed contract that `serve` refuses, so the live tests run against both.
for runtime in node bun; do
    start_node dev
    run_tests "$runtime" test/live.test.ts
    stop_node
done
# The referee fails for a rule that fails. One that nothing judged passes there, and not here.
for runtime in node bun; do
    report="$scratch/report-$runtime.json"
    cargo run --quiet -p cicada-conformance --bin cicada-conformance -- \
        --command "exec $runtime conformance/main.ts" --report "$report"
    node -e '
        const { rules } = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8"));
        const open = rules.filter(rule => rule.verdict !== "pass").map(rule => `${rule.id} ${rule.verdict}`);
        if (rules.length !== 12 || open.length > 0) {
            throw new Error(`${rules.length} rules, not passed: ${open.join(", ")}`);
        }
    ' "$report"
done
