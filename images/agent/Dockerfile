# syntax=docker/dockerfile:1
# The agent image (ADR 0097): `cicada-sandbox` as a static Linux binary, and two images that run it as process 1.
# Build from the repository root, whose .dockerignore keeps target/, .git/ and .claude/ out of the context:
#   docker build --target sandbox -f images/agent/Dockerfile -t cicada-sandbox .       # the binary alone, FROM scratch
#   docker build --target command -f images/agent/Dockerfile -t agent-command .        # Debian, git, any program
#   docker build --target claude-code -f images/agent/Dockerfile -t agent-claude .     # Node and Claude Code
#   docker build --target door -f images/agent/Dockerfile -t cicada-door .             # the run's door, on Alpine
# No image is published: build the one you need from a release tag, such as
#   docker build --target sandbox -t cicada-sandbox:0.36.0 -f images/agent/Dockerfile \
#     https://github.com/helico-tech/cicada.rs.git#v0.36.0
# and take the binary into an image of your own, with the user, folders and entry point of the `command` target:
#   COPY --from=cicada-sandbox:0.36.0 /usr/local/bin/cicada-sandbox /usr/local/bin/
# musl links the binary statically, so it runs in any Linux image of its machine type, also without a musl loader.
# Every stage has multi-platform base images, so amd64 and arm64 build natively.

# ---- build: a static binary on musl ----
FROM rust:1.94-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src

COPY . .
# The registry and the target folder are build caches, as in sample-service/Dockerfile but with ids of their own, so
# this musl build never shares a target folder with that one; the binary is copied out of the cached target folder,
# which is not part of the image.
# Two jobs, as in sample-service/Dockerfile: Docker is often one small virtual machine that several projects share, and
# fewer jobs need less memory at the peak.
# The cached target folder outlives this checkout: it holds what other checkouts built, and cargo compares the times of
# files, so a crate that another checkout built later than this one wrote its files would count as fresh and the image
# would hold that code. `touch` gives every file of the context the time of this build, so the workspace is always built
# from its own sources; the dependencies of the registry stay cached, as cargo does not look at times for them.
# The target folder is `sharing=locked`, so a build that runs at the same time waits for the folder before its `touch`,
# not only before cargo, and does not take the other build's newer files as its own.
RUN --mount=type=cache,id=cicada-agent-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=cicada-agent-target,sharing=locked,target=/src/target \
    find . -path ./target -prune -o -type f -exec touch {} + \
 && cargo build --release --locked --jobs 2 -p cicada-sandbox --bin cicada-sandbox \
 && cp target/release/cicada-sandbox /usr/local/bin/

# ---- sandbox: the binary alone, to copy into another image ----
FROM scratch AS sandbox
COPY --from=build /usr/local/bin/cicada-sandbox /usr/local/bin/cicada-sandbox

# ---- command: a program of the run's argv, on Debian with git ----
FROM debian:trixie-slim AS command
# git checks out the run's commit; CA certificates for a program that reaches a network the run is given.
# The user `agent` (uid 10001) is not root and has a home folder, as git and Claude Code write under $HOME; it owns
# /work, where the program runs, and /out, where the runner writes the transcript, the result and end.json.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --create-home --home-dir /home/agent agent \
 && mkdir -p /work /out && chown agent:agent /work /out
COPY --from=sandbox /usr/local/bin/cicada-sandbox /usr/local/bin/cicada-sandbox
USER agent
WORKDIR /work
# The runner is process 1 (the agent container has no init process): it stops the program on SIGTERM and reaps what
# the program leaves.
ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "run"]

# ---- claude-code: Claude Code, pinned, on Node with git ----
FROM node:24-trixie-slim AS claude-code
# The version the Claude Code harness is tested on (crates/cicada-sandbox/tests/recordings); raising it is a change of
# its own, with new recordings.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git \
 && rm -rf /var/lib/apt/lists/* \
 && npm install -g @anthropic-ai/claude-code@2.1.346 \
 && npm cache clean --force \
 && useradd --uid 10001 --user-group --create-home --home-dir /home/agent agent \
 && mkdir -p /work /out && chown agent:agent /work /out
COPY --from=sandbox /usr/local/bin/cicada-sandbox /usr/local/bin/cicada-sandbox
USER agent
WORKDIR /work
ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "run"]

# ---- door: the run's door (ADR 0097, part 7), on Alpine pinned by digest ----
FROM alpine:3.25@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc AS door
# CA certificates to check the upstream; Alpine's /bin/sh, dd and chmod write the secret files. The user `door`
# (uid 10001) is not root and owns /out, where the door writes usage.json; /in is mounted.
RUN apk add --no-cache ca-certificates \
 && adduser -D -H -u 10001 door \
 && mkdir -p /out && chown door:door /out
COPY --from=build /usr/local/bin/cicada-sandbox /usr/local/bin/cicada-sandbox
USER door
# The door listens on the address the name `door` has, the alias of the door on the run's network, so the run token
# works on that network only, not on the egress network.
ENTRYPOINT ["/usr/local/bin/cicada-sandbox", "door", "--in", "/in", "--out", "/out", "--listen", "door:8080"]
