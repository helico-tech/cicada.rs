# Rules for a worker over HTTP

A worker over HTTP, in any language, conforms when it keeps these rules W1–W12; `cicada worker --server` is the
reference. [ADR 0089](adr/0089-rules-for-a-worker-over-http.md) has the full text of each rule, and the referee
[`cicada-conformance`](how-to/test-a-worker.md) checks a worker against them (from 0.29.1).

The *deadline* of a lease is the worker's monotonic time when it sent the request that granted or renewed it, plus the
granted TTL, less `min(TTL / 10, 1 s)`; a renewal keeps the later of the old deadline and the new one. The sources are
ADRs, as [fixtures/worker.json](../fixtures/worker.json) lists them for ports.

| # | Rule | Source | Referee case |
| --- | --- | --- | --- |
| W1 | **Deadline.** When the deadline passes, the worker cancels the handler and starts no completion after it | [0037](adr/0037-leasing-turns-outside-the-node.md), [0040](adr/0040-remote-turns-over-http.md) | `renew`, `deadline`, `renew-silent` |
| W2 | **Renewal.** While a turn runs, it renews every `max(TTL / 3, 1 ns)`, retries a failed renewal after `min(heartbeat / 4, 1 s)` until the deadline, and completes `Cancelled` on a cancel request | [0037](adr/0037-leasing-turns-outside-the-node.md), [0040](adr/0040-remote-turns-over-http.md) | `renew`, `renew-retry`, `renew-silent`, `cancel` |
| W3 | **Release.** It releases only a turn whose handler never started or never returned, and a bad batch; never one whose handler returned or failed | [0037](adr/0037-leasing-turns-outside-the-node.md), [0038](adr/0038-completing-leased-turns.md) | `stop-during-sleep` |
| W4 | **One report.** A turn has one report, fixed when the handler ends; an `Unavailable` completion is retried with the same report within its budget, and the handler never runs again for the lease | [0038](adr/0038-completing-leased-turns.md), [0040](adr/0040-remote-turns-over-http.md) | `ping`, `send`, `fail`, `complete-retry`, `complete-silent` |
| W5 | **Rejected.** `Rejected` replaces the report with its failure for good; a rejection of a non-retryable failure, or one carrying a retryable or invalid failure, is a protocol error | [0038](adr/0038-completing-leased-turns.md), [0040](adr/0040-remote-turns-over-http.md) | `rejected`, `rejected-retryable` |
| W6 | **Abandon.** On `LeaseLost`, `Invalid`, `Fatal`, a malformed success, a protocol error or a spent budget, the worker stops the turn without release; a bad lease answer stops the worker | [0038](adr/0038-completing-leased-turns.md), [0040](adr/0040-remote-turns-over-http.md) | `lease-lost`, `rejected-retryable`, `malformed-lease`, `unknown-variant` |
| W7 | **Transport.** Answers are classified by their real HTTP status; no redirects, no retries by the HTTP client, a time limit on each call | [0040](adr/0040-remote-turns-over-http.md), [0047](adr/0047-canonical-json-and-conformance-fixtures.md) | `renew-silent`, `complete-silent`, `redirect` |
| W8 | **Decoding.** Answers decode as `fixtures/leases.json` says | [0040](adr/0040-remote-turns-over-http.md), [0047](adr/0047-canonical-json-and-conformance-fixtures.md) | `malformed-lease`, `unknown-variant` (partly) |
| W9 | **Identity.** A stable owner id; each type registered and leased with the contract hash of the fixtures; `ContractMismatch` stops the worker | [0037](adr/0037-leasing-turns-outside-the-node.md), [0047](adr/0047-canonical-json-and-conformance-fixtures.md) | `register`, `contract-mismatch` |
| W10 | **Batch check.** A lease answer with too many leases, an unrequested type, two leases for one actor, a message to another actor or a TTL under 2 ns is released and stops the worker | [0037](adr/0037-leasing-turns-outside-the-node.md), [0040](adr/0040-remote-turns-over-http.md) | `bad-batch-type`, `bad-batch-twice`, `bad-batch-count`, `bad-batch-ttl` |
| W11 | **Token.** With a token, every call sends `Authorization: Bearer <token>`; a `401` or `403` is `Fatal` | [0087](adr/0087-scoped-bearer-tokens-for-serve.md) | Every call of every scenario, and `unauthorized` |
| W12 | **Actor API.** Start-up code's actor API over HTTP classifies its answers as `actorApi` in `fixtures/status.json` says | [0088](adr/0088-start-hooks-in-workers-over-http.md) | `start-up` (partly) |

The referee judges in the worker's favour and cannot see its clock, so W8 and W12 are partly judged: the rest of
them stays with `fixtures/leases.json` and `fixtures/status.json`.
