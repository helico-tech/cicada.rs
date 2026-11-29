# Docs handoff for container-network-inspect

Version: 0.27.1. Refresh the dependency pins of `docs/how-to/install.md` once it is published.

## What changed

- `ContainerRuntime::inspect_network(name) -> Result<Option<NetworkInfo>, ContainerError>` reads the network named
  exactly `name` without creating or changing anything; `None` when there is none, not an error. Errors:
  `DaemonUnavailable` when the runtime cannot be reached, otherwise the kind the backend maps the failure to (on Docker
  `InvalidSpec` for a name that matches several networks); every failure is an error, never `None`, so a check fails
  closed.
- `NetworkInfo` (`#[non_exhaustive]`, `Clone, Debug, PartialEq, Eq`) with public fields `name`, `internal`,
  `isolated` and `labels: BTreeMap<String, String>`; `NetworkInfo::new(name)` has both flags false and no labels, for
  a host's own runtime or test double.
- Docker: Docker's network inspect also matches an id or an id prefix; a network whose name is not exactly `name` is
  `None`. `internal` and `isolated` are read as `ensure_network` reads them; below API 1.48 (Docker 28) `isolated` is
  always `false`, as such a daemon keeps the isolated gateway modes in its options without implementing them.
- The trait's default fails with `Unsupported`, so a host's own runtime compiles unchanged.
- `FakeRuntime` answers from the `NetworkSpec`s it stored at `ensure_network` (`None` for any other name), logs
  `Call::InspectNetwork(name)` and scripts failures with `Method::InspectNetwork`.

Proof: the fake's unit tests in `crates/cicada-containers/src/fake.rs`
(`inspect_network_of_a_missing_name_is_none_and_creates_nothing`,
`inspect_network_reports_the_flags_and_labels_of_the_ensured_network`, `inspect_network_fails_as_scripted_without_effect`,
`a_runtime_without_logs_since_copy_out_make_dirs_info_or_inspect_network_compiles_and_fails_with_unsupported`); the
Docker mapping in `src/docker/map.rs` (`an_inspected_network_whose_name_differs_is_missing`,
`an_inspected_network_reports_its_flags_and_labels`, `an_old_daemon_reports_no_isolated_network`,
`a_network_without_options_or_labels_reports_both_flags_false`); and E2E in `e2e/tests/suite/container_docker.rs`
(`inspect_network_reads_flags_and_labels_and_creates_nothing`).

## 1. The runtime calls table

**Where.** `docs/guide/containers.md`, `Runtime calls`, the table: a row after `ensure_network(&spec), ensure_volume(&spec)`.

**Text.** | `inspect_network(name)` | Reads a network's `internal` and `isolated` flags and labels as a `NetworkInfo`, or `None` when there is none; creates nothing |

## 2. Check a caller's network before trusting it

**Where.** `docs/guide/containers.md`, `Runtime calls`, after the paragraph `Isolate a network from the host.`

**Text.** **Check a network name before trusting it.** When a caller names a network that its containers must join,
read it with `inspect_network(name)` (from 0.27.1) and refuse it unless it is `Some` with the flags and labels you
need, such as `internal`, `isolated` and your own work's label. Do not use `ensure_network` for the check: it creates a
missing network, so a stale or mistyped name leaves a network behind. `inspect_network` matches the exact name only;
on Docker a network whose id starts with the name counts as missing.

**Caveats.** On Docker older than 28 (API 1.48) `isolated` is always `false`, so a check that requires it refuses
every network there. A network can change or vanish between the check and its use; the check is not a lock.

## 3. Write or wrap a runtime

**Where.** `docs/guide/containers.md`, `Write or wrap a runtime`.

**Text.** Add `inspect_network` to both lists: the methods with a default that fails with `Unsupported`
(`logs_since`, `copy_out`, `make_dirs`, `info` and `inspect_network`), and the methods a wrapper must forward
(`info`, `logs_since`, `copy_out`, `make_dirs` and `inspect_network`).

## 4. Test with the fake

**Where.** `docs/guide/containers.md`, `Test with the fake`, optional sentence under the table.

**Text.** `inspect_network` answers from the networks given to `ensure_network`; script its failures with
`Method::InspectNetwork`.

## Blocking

None.

## Status

`cargo test -p cicada-containers --all-features` and the E2E class `ContainerDockerTest` pass; the finishing checks
are in the report. All text above is proposed; no protected prose was written.
