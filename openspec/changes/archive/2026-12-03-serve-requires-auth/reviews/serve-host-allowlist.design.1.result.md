Verdict: not yet

## Blocking

1. **The port rule breaks common local setups and buys nothing.** Where: ADR 0090 Decision ("each with the bound port, or without a port when the bound port is 80"), design 3, spec "The node's own names". A rebinding page always sends its own name in `Host`, so the port never helps refuse it. But `ssh -L 9000:localhost:8080` sends `localhost:9000`, and a Vite or webpack proxy without `changeOrigin` sends `localhost:5173`. Both would get `421`. What I would do: let `127.0.0.1`, `localhost`, `[::1]` and the bound IP match on any port. Drop the port-80 case. Then think about whether `--allowed-host name:port` is still needed.
2. **Contradicts the current spec.** Where: `openspec/specs/app/spec.md`, "Without a tokens file `serve` stays open…", Scenario "No file": "every route answers as without this change". The delta only ADDs. What I would do: MODIFY that requirement so it says the Host check applies on loopback.
3. **Error paths without a scenario.** Where: spec delta. The ADR says a missing host gets `421`, and design 3 says a host that does not parse is refused. Neither has a scenario, and neither does "beyond loopback: no check". What I would do: add a scenario for a missing or bad `Host` and one for `0.0.0.0` without a tokens file, and say what the detail says when the host did not parse.

## Notes

- `MISDIRECTED` joins `problem_types::ALL`, so `docs/openapi.json` changes (the examples of `Problem.type`). Impact and "Docs this breaks" should name `CICADA_UPDATE_OPENAPI`. They should also say that operations list no `421` response. `api/tests.rs` expects `UNHEALTHY` to stay last.
- Design 6: `tokens::log_start` runs before the bind, while the log needs the real port (`--listen …:0`). Log after the bind.
- The rustdoc of `App::http_with` and `HttpContext` (merge open routes "only when serve listens on loopback") should mention the Host check.
- The docs handoff should name the `ssh -L` / dev-proxy case if the port rule stays.

## Questions for the owner

- Q1: Is it fine to refuse HTTP/1.0 clients that send no `Host`? My pick: yes.

## Not checked

Hyper's HTTP/2 `:authority` handling in practice; the conformance referee; the TUI's client; Factory's code.
