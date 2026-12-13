Verdict: pass

## Blocking findings

None. Tasks 1-4 are done. Every scenario and every test the design lists has a test in `tests/app_tools.rs`. Versions are 0.37.0. The changelog is under `0.37.0 — unreleased`. No protected doc, contract or generated reference changed. The handoff matches the code.

The change loop's question: "a key that names no run" (`tools.rs:252`) means `FlowRun::named(key).address()` failed. That is a key that does not decode to UTF-8, or that decodes to empty, `.` or `..`. It is a pure parse. The route has no `ActorSystem` and never reads the store, only the secret store.

## Notes

1. The route trims both ends (`tools.rs:284`). The door trims only the end (`feat/sandbox-door-mcp`, `door/tools.rs`, `credential`). With a leading space in the secret, the door gets `401`. Fix in `sandbox-app-tools-run`: write the trimmed secret to the door's credential file.
2. The rustdoc and handoff say "a key that names no run `404`". That reads like a lookup. "A key the run type refuses" is accurate.
3. An unusable secret logs one `ERROR` per request, even without a bearer (`tools.rs:231`). Anyone can flood the log. Consider logging it once.
4. `tools_router` does not check the secret's name when built. A bad name gives `503` on every request.
5. `400` for a wrong version, `404`, `-32700`, `-32600` and `202` are not in the design. They copy the door and are documented, so they are fine.

## Not checked

I ran no build, test, clippy or doc check; the builder ran them. The door's MCP side is not merged, so I compared it with the route by reading, not by running them together. I checked only by reading that the log tests stay separate when tests run in parallel.

Same-family review by claude-opus-5-5: owner: no GPT (2026-11-28)
