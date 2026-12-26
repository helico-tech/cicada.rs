#!/usr/bin/env bash
# `cargo test --workspace` turns every feature of cicada and cicada-app on, so each feature is also built alone, with
# warnings denied: the core (cicada-core) and cicada, which passes its features on, with no feature, with the default one
# (the macros), and with that and only SQLite, only PostgreSQL or only the test support; cicada with each of its parts
# alone; the two test projects, one on the one line of cicada and one with a line per crate, as their users build them
# (ADR 0123); cicada-app with no feature, each store alone and the terminal UI alone, which build
# cicada without the macros; cicada-actors without and with the routes of flow runs; cicada-containers with no feature,
# with the routes of container jobs, with its fake, with its Docker backend, with its object store, and with its S3 and
# its Azure Blob backend each alone; cicada-sandbox with no feature, with its command line alone and with its door
# alone; cicada-server alone, as its image builds it, which finds a feature that only the rest of the workspace turns
# on. The script's target directory keeps RUSTFLAGS from rebuilding the workspace's cache. Run from the repository root
# (scripts/gate.py, policy full).
set -euo pipefail
export RUSTFLAGS="-D warnings"
export CARGO_TARGET_DIR=target/features
# Who turns the macros off builds without cicada-macros, also below cicada-app. (syn stays: serde_derive, async-trait
# and the macros of tokio need it.)
for package in cicada cicada-core cicada-app; do
    tree=$(cargo tree -p "$package" -e normal --no-default-features --prefix none)
    if grep -q '^cicada-macros v' <<< "$tree"; then echo "$package without default features builds cicada-macros"; exit 1; fi
done
for package in cicada-core cicada; do
    cargo check -p "$package" --no-default-features
done
cargo check -p cicada-core
cargo check -p cicada-core --features sqlite
cargo check -p cicada-core --features postgres
cargo check -p cicada-core --features testing
cargo check -p cicada
cargo check -p cicada --features sqlite
cargo check -p cicada --features postgres
cargo check -p cicada --features testing
for part in app tui actors containers docker objects objects-aws objects-azure agents client axum otel test; do
    cargo check -p cicada --features "$part"
done
cargo check -p cicada-one-line
cargo check -p cicada-crate-per-line
cargo check -p cicada-app
cargo check -p cicada-app --features sqlite
cargo check -p cicada-app --features postgres
cargo check -p cicada-app --features tui
cargo check -p cicada-actors
cargo check -p cicada-actors --features http
cargo check -p cicada-containers
cargo check -p cicada-containers --features http
cargo check -p cicada-containers --features testing
cargo check -p cicada-containers --features docker
cargo check -p cicada-containers --features objects
cargo check -p cicada-containers --features objects-aws
cargo check -p cicada-containers --features objects-azure
cargo check -p cicada-sandbox --no-default-features
cargo check -p cicada-sandbox --no-default-features --features cli
cargo check -p cicada-sandbox --no-default-features --features door
cargo check -p cicada-server
