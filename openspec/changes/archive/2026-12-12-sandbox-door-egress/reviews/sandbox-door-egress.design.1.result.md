Verdict: not yet

## Blocking

B1. `refusedHosts` does not limit a name's length (design 5). A `CONNECT` target can be about 64 KB, so 32 junk names make `usage.json` about 2 MiB, over `sandbox-door-usage`'s 1 MiB read. The run's end then loses all its usage, and a run past its budget ends `failed`, not `budgetExceeded`. Fix: list only names that pass the entry grammar, and IP literals; count the rest by rule.

B2. The listed-host test (Tests) cannot pass. Loopback is never allowed, but the echo server is on loopback and only the resolver is faked. Fix: the seam also connects (resolve to `10.0.0.5`, connect that to the echo server). Make it `#[doc(hidden)]` (ADR 0097: no trait with one implementation).

B3. spec.md has no scenario for: `egressResolve`, 504, `egressBusy`, a bad `egress` entry (exit 2), a file without `egress`, and the usage (`tunnels`, the 32-name cap). The spec counts every unlisted name, but design 5 writes `egress` only when hosts are listed. `DoorUsage` accepts unknown fields, so write it once a `CONNECT` comes.

## Notes

1. When several entries match one name and port, say which `private` wins (I'd: any). Compare names ignoring case.
2. Git's default `http.proxyAuthMethod=anyauth` first sends no credentials, so every git connection counts an `egressToken`. Count only a wrong token. Send `Basic realm="door"`.
3. Also never allow 0.0.0.0/8, 198.18/15, 240/4, NAT64 and 6to4; or allow only global addresses.
4. `sandbox-door-usage` copies `refusals` into `RunEnd.llm`, so the egress rules land there.
5. Expose the entry check outside `door`, as `upstream_base` is, for `sandbox-egress-catalog`. Handoff: the `cicada-sandbox` architecture row.

## Questions

Q1. Allow `private` on a `*.` entry? I'd refuse it: names under it that others control could reach the host's network.

## Not checked

Nothing run; axum's `CONNECT` upgrades read in source only.
