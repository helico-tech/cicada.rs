#!/usr/bin/env bash
# `cargo test --workspace` turns every feature of cicada and cicada-app on, so each feature is also built alone, with
# warnings denied: cicada with no feature, with its default one (the macros), and with that and only SQLite, only
# PostgreSQL or only the test support; cicada-app with no feature, each store alone and the terminal UI alone, which build
# cicada without the macros; cicada-actors without and with the routes of flow runs; cicada-containers with no feature,
# with its fake, with its Docker backend, with its object store, and with its S3 and its Azure Blob backend each alone;
# cicada-sandbox with no feature, with its command line alone and with its door alone; cicada-server alone, as its image
# builds it, which finds a feature that only the rest of the workspace turns on. The script's target directory
# keeps RUSTFLAGS from rebuilding the workspace's cache. Run from the repository root (scripts/gate.py, policy full).
set -euo pipefail
export RUSTFLAGS="-D warnings"
export CARGO_TARGET_DIR=target/features
# Who turns the macros off builds without cicada-macros, also below cicada-app. (syn stays: serde_derive, async-trait
# and the macros of tokio need it.)
for package in cicada cicada-app; do
    tree=$(cargo tree -p "$package" -e normal --no-default-features --prefix none)
    if grep -q '^cicada-macros v' <<< "$tree"; then echo "$package without default features builds cicada-macros"; exit 1; fi
done
cargo check -p cicada --no-default-features
cargo check -p cicada
cargo check -p cicada --features sqlite
cargo check -p cicada --features postgres
cargo check -p cicada --features testing
cargo check -p cicada-app
cargo check -p cicada-app --features sqlite
cargo check -p cicada-app --features postgres
cargo check -p cicada-app --features tui
cargo check -p cicada-actors
cargo check -p cicada-actors --features http
cargo check -p cicada-containers
cargo check -p cicada-containers --features testing
cargo check -p cicada-containers --features docker
cargo check -p cicada-containers --features objects
cargo check -p cicada-containers --features objects-aws
cargo check -p cicada-containers --features objects-azure
cargo check -p cicada-sandbox --no-default-features
cargo check -p cicada-sandbox --no-default-features --features cli
cargo check -p cicada-sandbox --no-default-features --features door
cargo check -p cicada-server
