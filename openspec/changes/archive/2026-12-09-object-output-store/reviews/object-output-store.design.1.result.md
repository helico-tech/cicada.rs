Verdict: not yet

Blocking

1. Append during a remove (design.md, Crash and race cases; spec "An append during removal"). The append reads `C/gen` once, then lists the old generation while the cleanup deletes it. A partial listing gives an earlier end or none, so a stale `after` (or `None`) passes the guard: `Ok` and a wrong count for a dead page, not `Conflict`. Fix: after the `Create`, GET `C/gen` again; restart if it changed (+1 GET). Add the scenario.
2. Decision 7 contradicts the trait (`outputs/mod.rs:53-55`) and spec `container-outputs` ("fail with Conflict and store nothing"). Either weaken that promise in a spec delta, or put a random call id in each page and, on `AlreadyExists`, GET the page: own id is `Ok`. I prefer the id: a GET only on collision; identical racers still get one `Conflict`.

Notes

- `files` reads 4 KiB headers; a path near 4 KiB, or with escaped `"` and `\`, lacks the newline and fails `files` for the container. Read on.
- `LocalFileSystem` without hard links, and HTTP 400, give `Generic`: `Unavailable` forever. ADR Context's "every backend does Create" is wrong (`HttpStore`, S3 `Disabled`).
- `append_logs` with `Some(after)` and no `C/gen` creates one, then fails; after a remove it stays forever. Fail without writing.
- The cleanup trusts a fresh `C/gen` read; a stale one deletes a live generation. Name that consistency in the ADR.
- No `expire`: outputs of deleted actors stay forever; the guide must say so.

Questions

- Open question 1: one LIST per second per running container, 86,400 a day each. Fine for Factory?

Not checked

- Ran nothing. Case-insensitivity holds by reading: keys under the prefix are lowercase and `LocalFileSystem` lists from the given root; the test should assert the temp folder is case-insensitive. Azure/GCS spot-checked; Windows not considered.
