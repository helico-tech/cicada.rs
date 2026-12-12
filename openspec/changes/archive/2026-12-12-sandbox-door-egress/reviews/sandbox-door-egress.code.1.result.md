Verdict: fix needed

## Blocking

1. `openspec/changes/sandbox-door-egress/docs-handoff.md`, item 3: "`403` with the rule in the JSON error's message
   for a host the profile lacks" is untrue. `proxy.rs` answers `"message": "the door refuses:
   other.example.com:443 is not a host the run may reach"`, which never names `egressHost`; rules are only counted in
   `usage.json`'s `refusals`. Fixed: the handoff says what the message holds and that the rule is in `usage.json`.

## Notes

1. `crates/cicada-sandbox/src/main.rs:47`: a doc line of 163 columns; rewrap at 120 (`lib.rs:20` also leaves a
   short line).
2. "A bad entry": `DoorFile::parse` fails, and `a_bad_config_exits_2_before_it_listens` covers that path. One
   egress case in that list (`private` on `*.example.com`, needle `wildcard`) would prove exit 2 on the binary.
3. `Seam::system` resolves the name without a trailing dot, so search domains (Kubernetes' `ndots:5`) may try
   `<name>.<ns>.svc.cluster.local` first. The address check limits that to private addresses; resolving `name.`
   avoids it.
4. All connection attempts share one 10-second limit, so a first address that drops SYNs starves the rest.
5. Every absolute-form request is refused before routing, `/ready` and `/v1/messages` included.
   `sandbox-egress-run` must set only `HTTPS_PROXY`, or `NO_PROXY=door`. Worth a caveat in item 3.

Checked: the tasks are done and ticked, and every scenario has a test (note 2). The address ranges match IANA. The
token, target, wildcard, refusedHosts, the seam, the stop and the cut, the usage defaults, CHANGELOG and version
0.37.0 are all right. No protected doc was edited. Scope: only `DoorFile::egress` goes past the design, and the node
will need it.

## Not checked

I ran no tests, clippy, fmt or builds. Also not checked: Docker, curl by hand, real DNS, and HTTP/2 (axum's `http2`
feature is off here).

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
