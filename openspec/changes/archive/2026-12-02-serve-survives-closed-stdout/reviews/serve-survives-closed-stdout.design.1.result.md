Verdict: ready for tasks

## Blocking findings

None. The change is one behaviour, small, and validates (`openspec validate --strict`). Its claims about the code hold:
`node.rs` `serve` has one write to `out` (line 342), `worker` and `http_worker` get no `out`, the spec delta copies the
requirement and drops only the write clause from "The server fails after the tasks started", and help and version
still fail (consistent with "A host can run the command on its own runtime").

## Notes

1. Binary test, design.md Tests: "read end dropped before the first line" races with the child. If the child writes
   `Listening on` into the pipe buffer before the drop, the test passes without taking the new path, and the warning
   goes to the closed stdout, so the test cannot tell. Use `std::io::pipe()` (stable since 1.87; MSRV 1.94), drop the
   reader before `spawn`, and pass the writer as stdout. The first write then always gets EPIPE.
2. Same test: with `RUST_LOG=info` and stdout closed, each log event makes tracing-subscriber write an error line to
   stderr. If stderr is piped and only read at the end, a full pipe can block the child. Decision 4 would then call
   that a design question when the test itself caused it. Send stderr to a temp file, or read it on a thread.
3. The spec says "SHALL log a warning", but no test checks the warning. A tracing capture in the `tasks.rs` test would
   cover it. Otherwise, soften the spec line.
4. Docs handoff: `docs/guide/app.md` never mentions `Listening on`; the nearest text is line 156 ("Logs use `tracing`
   on stdout"). Name that place so the docs session does not have to search for it.
5. The `tasks.rs` test depends on `App::http_with` from `serve-listen-context` (built, not landed). That order is
   already set; just land that change first.

## Questions for the owner

None.

## Not checked

I did not run any code or tests. I did not check tracing-subscriber 0.3.23's error path in its source; I relied on
its documented `log_internal_errors` default. I did not check how Factory sets up its own logging.
