# syntax=docker/dockerfile:1
# The stock server, `cicada-server`: docs/guide/server.md says how to run it. Build from the repository root:
#   docker build -f images/server/Dockerfile -t cicada-server .
# Multi-arch: both stages use multi-platform base images, so amd64 and arm64 build natively. No image is published.

# ---- build ----
FROM rust:1.94-slim-bookworm AS build
WORKDIR /src

COPY . .
# The build caches of sample-service/Dockerfile, with the same base image and folder, so that the end-to-end suite,
# which builds both, compiles the dependencies from the registry once; the crates of the workspace are compiled in each
# build whose context changed. Two jobs for the same reason as there: a small Docker machine.
# The cached target folder outlives this checkout: it holds what other checkouts built, and cargo compares the times of
# files, so a crate that another checkout built later than this one wrote its files would count as fresh and the image
# would hold that code. `touch` gives every file of the context the time of this build, so the workspace is always built
# from its own sources; the dependencies of the registry stay cached, as cargo does not look at times for them.
# The target folder is `sharing=locked`, so a build that runs at the same time waits for the folder before its `touch`,
# not only before cargo, and does not take the other build's newer files as its own.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,sharing=locked,target=/src/target \
    find . -path ./target -prune -o -type f -exec touch {} + \
 && cargo build --release --locked --jobs 2 -p cicada-server \
 && cp target/release/cicada-server /usr/local/bin/

# ---- runtime: Debian slim ----
FROM debian:bookworm-slim
# CA certificates for `worker --server https://…`.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 10001 --user-group --no-create-home cicada \
 && mkdir -p /data && chown cicada:cicada /data

COPY --from=build /usr/local/bin/cicada-server /usr/local/bin/
USER cicada
WORKDIR /data

# CICADA_LISTEN opens the API to every network of the container; `serve` starts only with a token
# (CICADA_OPERATOR_TOKEN, CICADA_WORKER_TOKEN, CICADA_READ_TOKEN) or with CICADA_NO_AUTH=true.
# CICADA_IMAGE_OUTPUTS is where the logs and files of containers go unless CICADA_OUTPUTS says otherwise; a user sets
# only the second one, so that a worker over HTTP can tell the two apart.
# CICADA_SHUTDOWN_GRACE_PERIOD fits in the 10 s that `docker stop` waits before it kills the process: for longer turns
# raise both.
ENV CICADA_LISTEN=0.0.0.0:8080 \
    CICADA_STORE=/data/cicada.db \
    CICADA_IMAGE_OUTPUTS=/data/outputs \
    CICADA_SHUTDOWN_GRACE_PERIOD=3s \
    RUST_LOG=info,sqlx=warn
EXPOSE 8080
VOLUME /data

# GET /health needs no token. It asks the port of CICADA_LISTEN; a container that runs `worker` serves nothing and is
# started with --no-healthcheck.
HEALTHCHECK --interval=5s --timeout=3s --start-period=30s --retries=5 \
  CMD cicada-server health --server "http://127.0.0.1:${CICADA_LISTEN##*:}" > /dev/null || exit 1

# The binary is PID 1 and handles SIGTERM.
STOPSIGNAL SIGTERM
ENTRYPOINT ["cicada-server"]
CMD ["serve"]
