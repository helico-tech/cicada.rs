Verdict: not yet

Blocking

1. The HTTP-status rule cannot be built (design Facts and Decision 8; ADR 0095 "Errors"). `RetryError` sits in `client::retry`, which is `pub(crate)` (`client/mod.rs:33`); the public `retry` at `lib.rs:730-731` does not export it. Outside object_store only `client::HttpError::kind()` can be read; the status appears only in Display text. Accepted ADRs are not rewritten, so fix it now: drop the cloud rule from ADR 0095 and let the S3 change decide (my pick), or write a rule that can be built.
2. Two error paths have no scenario: the restart limit (3 tries, then `Unavailable`) and a transient cause (`Generic` over `TimedOut` is `Unavailable`). Add both to the spec.

Notes

- Not decided: a `NotFound` on the GET after `AlreadyExists` (page or `C/gen`); I would restart. And `read_logs` meeting a gap in page numbers during a remove: return up to the gap.
- `files` doubling: a range that starts at the end fails (`StartTooLarge`, `util.rs:243-247`); stop at the object's size.
- The mapping's reason does not hold here: the archiver (`archive/mod.rs:288-291`) and the actor retry `Other` too. List the "connection kinds". A `NotImplemented` from a call other than `Create` should not say "create-only writes".
- ADR Consequences: because of `Arc<dyn ObjectStore>` and the re-export, the next object_store minor version breaks hosts.
- Size: one change is fine; put each method's tests in its own task. Say who adds `objects` to `examples/Cargo.toml`.

Round 1: all findings resolved. Step 4 and its retry hold: the same id means no switch and no cleanup of the live generation. The call id holds. Reads without a re-read are acceptable: writers check again, and `FolderOutputStore`'s readers in other processes also see a partial `remove`.

Questions

- None.

Not checked

- Ran nothing. Skipped: Azure and GCS line numbers, `cargo deny`, Windows.
