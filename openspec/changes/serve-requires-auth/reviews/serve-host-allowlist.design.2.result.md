Verdict: not yet

## Blocking

1. **A browser gets in without rebinding; the ADR says otherwise.** Where: ADR 0090 Status ("closes the browser's way in"), proposal Out of scope ("an `Origin` check"). `request::body` (cicada-axum) checks no `Content-Type`. Several POSTs take no body (`mailbox/pause|resume|purge`, `turn/cancel`, `messages/{id}/cancel|retry|deliver-now`). `POST /actors/{type}/{key}` creates; `.../messages` sends. A page on `evil.example` can `fetch("http://127.0.0.1:8080/…", {method: "POST", mode: "no-cors", body})`. That is a simple request: no preflight, and `Host: 127.0.0.1:8080` passes. Only some browsers prompt first. What I would do: the same layer also refuses a request whose `Origin` is present and names a host not on the list. Browsers send it on every cross-origin POST; other clients send none. If the owner keeps it out, correct the ADR and open a proposal.
2. **The port rule is still in the proposal.** Proposal What Changes says "on the bound port"; ADR, design 3 and spec say any port. Design 6's log "… [::1] on port <port>" repeats it. Remove both.

## Notes

- Design 4: is `[fd00::1]` accepted by `--allowed-host`, and is bare `fd00::1` a "port" error? Decide and test.
- Design 3 reads `Host` before an absolute-form URI; RFC 9112 does the opposite. Harmless for browsers; say it is on purpose.
- The `docs/adr/README.md` row lacks the final full stop the other rows have.
- 421 is `default: fatal` in `fixtures/status.json`, so `worker --server http://othername:8080` fails at once. Good; the handoff should say so.

## Questions for the owner

- Q1: Refuse a foreign `Origin` too (finding 1)? My pick: yes, in this change.

## Not checked

Hyper's `:authority` handling in practice; which browsers prompt before localhost; Factory's code; the conformance referee. No build run.
