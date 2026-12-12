#!/usr/bin/env bash
# `cargo test --workspace` turns every feature of cicada and cicada-app on, so each feature is also built alone, with
# warnings denied: cicada with no feature, only SQLite, only PostgreSQL, only the test support; cicada-app with no
# feature, each store alone and the terminal UI alone; cicada-containers with no feature, with its fake, with its
# Docker backend, with its object store, and with its S3 and its Azure Blob backend each alone; cicada-sandbox with no
# feature, with its command line alone and with its door alone. The script's target
# directory keeps RUSTFLAGS from rebuilding the workspace's cache. Run from the repository root (scripts/gate.py,
# policy full).
set -euo pipefail
export RUSTFLAGS="-D warnings"
export CARGO_TARGET_DIR=target/features
cargo check -p cicada
cargo check -p cicada --features sqlite
cargo check -p cicada --features postgres
cargo check -p cicada --features testing
cargo check -p cicada-app
cargo check -p cicada-app --features sqlite
cargo check -p cicada-app --features postgres
cargo check -p cicada-app --features tui
cargo check -p cicada-containers
cargo check -p cicada-containers --features testing
cargo check -p cicada-containers --features docker
cargo check -p cicada-containers --features objects
cargo check -p cicada-containers --features objects-aws
cargo check -p cicada-containers --features objects-azure
cargo check -p cicada-sandbox --no-default-features
cargo check -p cicada-sandbox --no-default-features --features cli
cargo check -p cicada-sandbox --no-default-features --features door
