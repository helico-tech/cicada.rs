# syntax=docker/dockerfile:1
# The sample node. Build from the repository root:
#   docker build -f sample-service/Dockerfile -t cicada-rs-sample .
# Multi-arch: both stages use multi-platform base images, so this builds natively on arm64 (OrbStack, Apple silicon)
# and amd64.

# ---- build ----
FROM rust:1.94-slim-bookworm AS build
WORKDIR /src

COPY . .
# The registry and the target folder are build caches: they spare the dependencies from the registry, while the crates
# of the workspace are compiled in each build whose context changed.
# The binaries are copied out of the cached target folder, which is not part of the image.
# Two jobs, because Docker is often one small virtual machine that several projects share: the build then needs about
# 1.6 GB at its peak in place of 2.4 GB with four.
# The cached target folder outlives this checkout: it holds what other checkouts built, and cargo compares the times of
# files, so a crate that another checkout built later than this one wrote its files would count as fresh and the image
# would hold that code. `touch` gives every file of the context the time of this build, so the workspace is always built
# from its own sources; the dependencies of the registry stay cached, as cargo does not look at times for them.
# The target folder is `sharing=locked`, so a build that runs at the same time waits for the folder before its `touch`,
# not only before cargo, and does not take the other build's newer files as its own.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,sharing=locked,target=/src/target \
    find . -path ./target -prune -o -type f -exec touch {} + \
 && cargo build --release --locked --jobs 2 -p cicada-sample-service --bins \
 && cp target/release/cicada-sample-service target/release/cicada-sample-executor /usr/local/bin/

# ---- runtime: Debian slim ----
FROM debian:bookworm-slim
# CA certificates: the system's list, which the node itself does not read. Its OTLP exporter speaks plain HTTP only
# (its reqwest has no TLS feature), and the PostgreSQL driver has its own list of public CAs and takes a private one
# from `sslrootcert`. curl only for the container health check.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --no-create-home cicada \
 && mkdir -p /data && chown cicada:cicada /data

# cicada-sample-executor is the sample without bootstrap (no singletons, no dead-letter watch), which also runs as an
# HTTP worker. Override the entry point and turn the HTTP health check off, as the worker serves nothing:
#   docker run --entrypoint /usr/local/bin/cicada-sample-executor --no-healthcheck -e CICADA_TOKEN=<token> \
#     cicada-rs-sample worker --server http://<server>:8080 --types e2e.counter
# An explicit --server wins over the CICADA_STORE below; CICADA_TOKEN is the token the worker sends.
# `serve` needs auth (ADR 0090), so the image does not start without one of: API_TOKEN, one bearer token that the API
# requires; SAMPLE_TOKENS, scoped tokens as lines `<scopes> sha256:<hex> [name]` (scopes read, worker and operator); or
# CICADA_NO_AUTH=true, no auth at all, for a trusted network only. API_TOKEN with SAMPLE_TOKENS is refused.
COPY --from=build /usr/local/bin/cicada-sample-service /usr/local/bin/cicada-sample-executor /usr/local/bin/
USER cicada
WORKDIR /data

# CICADA_SHUTDOWN_GRACE_PERIOD: on `docker stop` the node stops claiming and lets running turns finish for this long
# while the API still answers, then cancels the rest (up to 5 s more) and releases their leases; then the HTTP server
# stops. The library default (30 s) does not fit in the 10 s `docker stop` waits by default before it kills the
# process (and its leases then expire instead of being released), so the image defaults to 3 s. For longer turns raise
# both: e.g. CICADA_SHUTDOWN_GRACE_PERIOD=30s with `docker stop -t 45` / `docker run --stop-timeout 45` / compose
# `stop_grace_period: 45s`. CICADA_LISTEN opens the API to every network of the container: `serve` listens on the
# loopback address unless told otherwise. It is set here and not in a compose file, because the end-to-end suite also
# starts nodes with `docker run`. CICADA_STORE is the SQLite file on the volume; set it to a postgres:// address for
# PostgreSQL.
ENV CICADA_LISTEN=0.0.0.0:8080 \
    CICADA_STORE=/data/actors.db \
    CICADA_SHUTDOWN_GRACE_PERIOD=3s \
    RUST_LOG=info,sqlx=warn
EXPOSE 8080
VOLUME /data

# GET /ready is public (App answers it outside the host's router), so the check needs no token. It asks the port of
# CICADA_LISTEN.
HEALTHCHECK --interval=5s --timeout=3s --start-period=30s --retries=5 \
  CMD curl -fsS "http://localhost:${CICADA_LISTEN##*:}/ready" > /dev/null || exit 1

# The binary is PID 1 and handles SIGTERM: the node stops in good order (no new claims, running turns finish within
# CICADA_SHUTDOWN_GRACE_PERIOD, leases released), then the HTTP server.
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/local/bin/cicada-sample-service", "serve"]
