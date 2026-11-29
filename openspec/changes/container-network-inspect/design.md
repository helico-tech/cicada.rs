# Design

Factory must check that a network name from a caller is an existing, internal, isolated network of its own work,
without creating anything. In 0.26.0 only `ensure_network` reveals the flags, and it creates a missing network
without labels, which no sweep removes. The owner's standing autonomy for Factory's line (A1) covers these picks.

## Decisions

1. **`ContainerRuntime::inspect_network(name) -> Result<Option<NetworkInfo>, ContainerError>`.** A missing network is
   `Ok(None)`, as a missing container is `ContainerStatus::Missing` and not an error. It creates and changes nothing.
   Not taken: a list of networks by label (out of scope; Factory knows the name).
2. **`NetworkInfo`, `#[non_exhaustive]`**, with public fields `name`, `internal`, `isolated` and
   `labels: BTreeMap<String, String>`, and derives `Clone, Debug, PartialEq, Eq`. `NetworkInfo::new(name)` makes one
   with both flags false and no labels, so a host's own runtime or test double can return one (design review 1). A field can be added later without
   breaking callers. Not taken: returning a `NetworkSpec`. That type is a request; a later field may exist only on one
   side.
3. **The default implementation fails with `Unsupported`**, so a host's own runtime written before this call still
   compiles, like `logs_since`, `copy_out` and `make_dirs`.
4. **Docker** inspects the network named exactly `name`. Docker's inspect also matches an id or a prefix of one, so a
   network whose name differs counts as missing, as `ensure_network` already does. A 404 is `None`. `internal` and
   `isolated` are read by `map::network_flags`, the same function `ensure_network` uses. **Fail closed on an old
   daemon**: below API 1.48 (Docker 28), `isolated` is reported as `false`. Such a daemon keeps the gateway mode
   options it does not implement and shows them on inspect (design review 1 of `container-network-isolation`). Labels
   are the network's labels, none for `None`. The pure part (inspect result and agreed version to `NetworkInfo`) goes
   in `docker/map.rs`, with unit tests, the exact-name match included (the id-prefix case). `ensure_network` does not
   change: it may share the exact-name lookup and `map::network_flags`, but the version rule applies only in
   `inspect_network` (design review 1).
   The trait doc names the errors: `DaemonUnavailable` when the daemon cannot be reached, `Other` for any other
   failure, so a check like Factory's fails closed.
5. **The fake** answers from the `NetworkSpec` it stored at `ensure_network`, and `None` for any other name. The call
   is recorded in its call log, and a `Method::InspectNetwork` lets a test script its failure.
6. **No ADR, no wire change.** No contract holds a network. ADR 0056 already allows new runtime calls. CHANGELOG: an
   Added line.

## E2E

`e2e/tests/suite/container_docker.rs`: `inspect_network` of a missing name is `None`, and the network still does not
exist afterwards. After `ensure_network` of an internal, isolated network with a label, `inspect_network` reports
`internal`, `isolated` and that label. A plain network reports both flags `false`.

## Docs this breaks

None. The docs handoff asks for a row next to `ensure_network` in `docs/guide/containers.md`: read a network before
trusting a caller's name, and `isolated` is `false` on Docker older than 28; and `inspect_network` in both lists of
"Write or wrap a runtime" (the calls with a default, and the calls a wrapper must forward).
