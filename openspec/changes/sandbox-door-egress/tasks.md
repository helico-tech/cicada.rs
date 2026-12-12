# Tasks

Normal lane. Version: the unreleased version `python3 scripts/status.py`'s `release:` line names (add to its
section). Follow `design.md`; the spec is `specs/sandbox-door`. Crate: `cicada-sandbox` only, the proxy behind its
feature `door`.

- [ ] 1. **The config.** Decision 1: `EgressHost` and `DoorFile.egress`, with `EgressHost::check` built without the
  feature `door`. Verify: "A bad entry" (a bad name, port, an IP literal, `private` on `*.`), a file without `egress`
  parses and writes as before, a wildcard matches names below it and not itself.
- [ ] 2. **The tunnel.** Decisions 2 and 6: `CONNECT` with the token in `Proxy-Authorization: Basic`, the `200` and
  the relay both ways, and the hidden seam that resolves and connects. Verify: "A listed host" through the seam to a
  local echo server; "A wrong token", and no header answered `407` uncounted.
- [ ] 3. **The checks.** Decisions 3 and 4: `egressHost`, `egressBusy`, `egressPrivate` with global addresses only
  and `private`'s ranges, `502` and `504`, and `egressPlainHttp`. Verify: "An unlisted host", "A private address"
  (`10.0.0.5` without `private`; `127.0.0.1` and `169.254.169.254` with it; IPv4 in IPv6), "Too many tunnels", "A
  name that does not resolve or answer" (`504` on virtual time), "Plain HTTP".
- [ ] 4. **The usage.** Decision 5: `DoorUsage.egress` with `tunnels` and `refusedHosts`. Verify: "The egress usage",
  the 33rd name not listed, a junk name counted by rule only, no `egress` in a usage without hosts or `CONNECT`.
- [ ] 5. **Changelog, handoff and finishing checks.** `Added` entries; `docs-handoff.md` with the `cicada-sandbox` row
  of `docs/architecture.md`. `cargo fmt --all --check`; `cargo clippy -p cicada-sandbox --all-targets --all-features
  -- -D warnings`; `cargo test -p cicada-sandbox --all-features`; `cargo check -p cicada-sandbox
  --no-default-features`; `bash scripts/ci/feature-builds.sh`; `openspec validate sandbox-door-egress --strict`.
  Commit.
