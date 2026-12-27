#!/usr/bin/env bash
# The dependency trees each feature must and must not build. Run from the repository root (scripts/gate.py, policy
# full). The trees go to files first, so a `cargo tree` that fails fails the script; the positive greps check that the
# trees hold what each feature must build.
#
# - cicada-app without tui builds no terminal library; with tui it builds ratatui.
# - Each store feature builds only its own driver, and SQLite builds no TLS library.
# - cicada without features builds no Cicada crate but the core and the macros, and the core none but the macros: the
#   other parts are paid for by who turns them on (ADR 0123). No other library crate has cicada itself in its tree.
# - The whole workspace, on every target and with its dev-dependencies, builds rustls with one crypto provider: with
#   both ring and aws-lc-rs, every caller that leaves the choice to rustls panics.
# - No other library crate has cicada-containers in its tree, with every feature and its dev-dependencies (ADR 0056),
#   but cicada-agents, whose run is a container job (ADR 0097), and cicada, behind its feature.
# - cicada-sandbox has no other Cicada crate in its tree: its binary runs inside the agent's container (ADR 0097).
#   Its door builds reqwest; without features it builds no HTTP library. cicada-agents, which turns its default
#   features off, builds no reqwest, and no axum or hyper through cicada-sandbox (it has axum itself, for the
#   transcript's router).
# - cicada-containers without features builds no Docker client; with docker it builds bollard and no TLS library.
# - cicada-containers builds object_store only with objects, and then no HTTP client or TLS library; objects-aws and
#   objects-azure each build object_store and rustls, and neither native-tls nor openssl (openssl-probe, which only
#   finds the system's certificates, is allowed).
# - cicada-server, the stock server, is a binary and no library, so it may build cicada-containers: alone, without the
#   features that the rest of the workspace turns on, it builds both store drivers, the Docker client and the terminal
#   library, and no crate of tests and examples. It builds cicada-agents for its agent runs (ADR 0148), and with it
#   cicada-sandbox without the runner's command line and the door.
set -euo pipefail
trees=$(mktemp -d)
trap 'rm -rf "$trees"' EXIT

cargo tree -p cicada-app -e normal > "$trees/app.txt"
cargo tree -p cicada-app -e normal --features tui > "$trees/app-tui.txt"
grep -q 'ratatui v' "$trees/app-tui.txt" || { echo "tui does not build ratatui"; exit 1; }
if grep -qE 'ratatui|crossterm' "$trees/app.txt"; then echo "cicada-app without tui builds ratatui or crossterm"; exit 1; fi

cargo tree -p cicada -e normal > "$trees/none.txt"
cargo tree -p cicada -e normal --features sqlite > "$trees/sqlite.txt"
cargo tree -p cicada -e normal --features postgres > "$trees/postgres.txt"
cargo tree --workspace --target all -f '{p} [{f}]' --prefix none > "$trees/workspace.txt"
grep -q sqlx-sqlite "$trees/sqlite.txt" || { echo "sqlite does not build the SQLite driver"; exit 1; }
grep -q sqlx-postgres "$trees/postgres.txt" || { echo "postgres does not build the PostgreSQL driver"; exit 1; }
if grep -q sqlx "$trees/none.txt"; then echo "no feature builds sqlx"; exit 1; fi
if grep -q sqlx-postgres "$trees/sqlite.txt"; then echo "sqlite builds the PostgreSQL driver"; exit 1; fi
if grep -qE 'sqlx-sqlite|libsqlite3-sys' "$trees/postgres.txt"; then echo "postgres builds the SQLite driver"; exit 1; fi
if grep -qE 'rustls|native-tls' "$trees/sqlite.txt"; then echo "sqlite builds a TLS library"; exit 1; fi
if awk '/^rustls v/ && /[[,]ring[],]/ && /[[,]aws_lc_rs[],]/ { two = 1 } END { exit !two }' "$trees/workspace.txt"; then
    echo "the workspace builds rustls with two crypto providers, ring and aws-lc-rs"; exit 1
fi

if grep -oE 'cicada(-[a-z]+)* v' "$trees/none.txt" | sort -u | grep -vE '^cicada(-core|-macros)? v'; then
    echo "cicada without features builds a part that nobody turned on"; exit 1
fi

for crate in cicada-core cicada-macros cicada-test cicada-axum cicada-client cicada-otel cicada-actors cicada-app cicada-containers cicada-sandbox cicada-agents; do
    cargo tree -p "$crate" --all-features --target all --prefix none > "$trees/lib-$crate.txt"
    cargo tree -p "$crate" -e normal --all-features --target all --prefix none > "$trees/normal-$crate.txt"
    if grep -q "^cicada v" "$trees/normal-$crate.txt"; then echo "$crate builds cicada, which holds it"; exit 1; fi
    grep -q "^$crate v" "$trees/lib-$crate.txt" || { echo "the tree of $crate does not hold $crate"; exit 1; }
    if [[ $crate != cicada-containers && $crate != cicada-agents ]] && grep -q "^cicada-containers v" "$trees/lib-$crate.txt"; then
        echo "$crate builds cicada-containers"
        exit 1
    fi
done
if grep -E '^cicada(-[a-z]+)* v' "$trees/lib-cicada-sandbox.txt" | grep -qv '^cicada-sandbox v'; then
    echo "cicada-sandbox depends on a Cicada crate"; exit 1
fi

cargo tree -p cicada-server -e normal --prefix none > "$trees/server.txt"
for part in sqlx-sqlite sqlx-postgres bollard ratatui; do
    grep -q "^$part v" "$trees/server.txt" || { echo "cicada-server does not build $part"; exit 1; }
done
if grep -E '^cicada-(test|conformance|examples|sample-service) v' "$trees/server.txt"; then
    echo "cicada-server builds a crate that is not for it"; exit 1
fi
grep -q '^cicada-agents v' "$trees/server.txt" || { echo "cicada-server does not build cicada-agents"; exit 1; }
cargo tree -p cicada-server -e normal --prefix none -f '{p} [{f}]' > "$trees/server-features.txt"
if grep '^cicada-sandbox v' "$trees/server-features.txt" | grep -vE '\[\]( \(\*\))?$'; then
    echo "cicada-server builds cicada-sandbox with a feature"; exit 1
fi

cargo tree -p cicada-sandbox -e normal --target all > "$trees/sandbox.txt"
cargo tree -p cicada-sandbox -e normal --target all --no-default-features > "$trees/sandbox-none.txt"
grep -q 'reqwest v' "$trees/sandbox.txt" || { echo "cicada-sandbox's door does not build reqwest"; exit 1; }
if grep -qE '(axum|hyper|reqwest) v' "$trees/sandbox-none.txt"; then
    echo "cicada-sandbox without features builds an HTTP library"; exit 1
fi
cargo tree -p cicada-agents -e normal --target all > "$trees/agents.txt"
if grep -q 'reqwest v' "$trees/agents.txt"; then echo "cicada-agents builds reqwest"; exit 1; fi
for http in axum hyper; do
    cargo tree -p cicada-agents -e normal --target all -i "$http" --prefix none > "$trees/agents-$http.txt"
    if grep -q '^cicada-sandbox v' "$trees/agents-$http.txt"; then
        echo "cicada-agents builds $http through cicada-sandbox"; exit 1
    fi
done

cargo tree -p cicada-containers -e normal --target all > "$trees/containers.txt"
cargo tree -p cicada-containers -e normal --target all --features docker > "$trees/containers-docker.txt"
grep -q 'bollard v' "$trees/containers-docker.txt" || { echo "docker does not build bollard"; exit 1; }
if grep -q bollard "$trees/containers.txt"; then echo "cicada-containers without docker builds bollard"; exit 1; fi
if grep -qE 'rustls|native-tls' "$trees/containers-docker.txt"; then echo "cicada-containers with docker builds a TLS library"; exit 1; fi
cargo tree -p cicada-containers -e normal --target all --features objects > "$trees/containers-objects.txt"
grep -q 'object_store v' "$trees/containers-objects.txt" || { echo "objects does not build object_store"; exit 1; }
if grep -q object_store "$trees/containers.txt" "$trees/containers-docker.txt"; then
    echo "cicada-containers without objects builds object_store"; exit 1
fi
if grep -qE 'reqwest|rustls|native-tls' "$trees/containers-objects.txt"; then
    echo "cicada-containers with objects builds an HTTP client or a TLS library"; exit 1
fi
for cloud in objects-aws objects-azure; do
    cargo tree -p cicada-containers -e normal --target all --features "$cloud" > "$trees/containers-$cloud.txt"
    grep -q 'object_store v' "$trees/containers-$cloud.txt" || { echo "$cloud does not build object_store"; exit 1; }
    grep -q 'rustls v' "$trees/containers-$cloud.txt" || { echo "$cloud does not build rustls"; exit 1; }
    if grep -qE 'native-tls|openssl(-sys)? v' "$trees/containers-$cloud.txt"; then
        echo "cicada-containers with $cloud builds native-tls or openssl"; exit 1
    fi
done
