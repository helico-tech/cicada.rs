# Design

`FolderOutputStore`: an `OutputStore` on a folder, written fresh in `cicada-containers` (owner, J1 and J1b A,
2026-12-08). It keeps the layout on disk of Factory's store, so Factory's existing folders read back.

## Decisions

1. **API**, in `outputs/folder.rs`, exported from the crate root:

   ```rust
   impl FolderOutputStore {
       pub fn new(root: impl Into<PathBuf>) -> Self;
       pub fn with_retention_days(self, days: NonZeroU32) -> Self;
       pub fn folder(&self, container: &str) -> Result<PathBuf, OutputError>;
       pub async fn expire(&self) -> Result<u64, OutputError>;
   }
   impl OutputStore for FolderOutputStore { /* the seven methods */ }
   ```

   `Clone` and `Debug`. `new` touches no disk and cannot fail. `folder` checks the name
   (`Invalid`) and gives `<root>/containers/<safe name>`, whether it exists or not. Not taken: `u32` days (zero would
   remove every container's outputs at each `expire`, also those of running containers).
2. **Layout on disk**, Factory's:

   ```text
   <root>/containers/<safe name>/
     logs.ndjson      one line per append: {"next":"<cursor>","lines":[<LogLine>, ...]}
     files.json       {"<cleaned path>":{"size":<u64>,"mode":<u32>,"sha256":"<64 hex>"}, ...}
     blobs/<sha256>   the contents of the files, once per distinct contents
     tmp/             temp files before their rename
   ```

   The safe name is the container name's first 64 characters in ASCII lower case, then `-` and the first 16 hex digits
   of the SHA-256 of the whole name. The name rule leaves only `A-Za-z0-9_.-`, a letter or digit first, so nothing else
   needs replacing; for every valid name this equals Factory's name. Vectors: `Job` → `job-ad617a0fdd57e3f4`, `job` →
   `job-5e8c9902207afaeb`, `factory-run-a-1` → `factory-run-a-1-e5c22f7387526946`. The hash keeps `Job` and `job` apart
   on a case-insensitive file system; file paths are keys in `files.json`, not names on disk, so they never meet. `<cursor>` and
   `<LogLine>` are their serde forms; hex is lower case; `files.json` keys are cleaned paths in byte order. Reads ignore
   unknown fields. A blob gets the process's default mode; the stored mode lives only in `files.json`. The store keeps
   no other records: the cursor and line count come from `logs.ndjson`, the age from file times. The rustdoc calls the
   layout stable: a format that later versions keep reading. Not taken: a new layout (Factory's folders would not
   read); one file per container (a replaced file rewrites all of it).
3. **Whole writes, on disk when a call returns.**
   - Append: read the log up to the first line that is not a whole JSON record (a crash cut it off), check the guard,
     cut the file to the end of the last whole record, write the record and `\n`, `sync_data`; sync the folder when
     the file is new.
   - `put_file`: an equal entry (path, size, mode, hash) writes nothing. Else write `blobs/<sha256>` when it is missing,
     then `files.json`, each to a temp file in `tmp/` (named after the target, the process id and a counter), synced,
     renamed into place, its folder synced. A replaced file's old blob stays until the container goes.
   - A missing folder is made with its missing parents, and the parent of each one made is synced. Folder syncs run on
     Unix; other systems skip them.
   - `remove`: `remove_dir_all` of the container's folder; missing is `Ok`. A crash in it can leave a part; a repeat
     finishes it, as the actor's retention repeats until `Ok`.

   Not taken: deleting an unused blob at once, as Factory does (a reader in another process can then miss it).
4. **One process writes a root.** That is one node, or every writer of the root pinned to the node that has it: the
   container actors of the job types that use it, and the log archiver. A root on a mount shared by several nodes is
   not supported. This is the exception to the `OutputStore` promise that the append guard holds also on other nodes;
   the rustdoc of `FolderOutputStore`, the spec and the handoff say so. Other processes may read a root, as every write
   is whole when seen. Not taken: OS file locks (`File::lock`): a lock file per container cannot be deleted safely,
   and one per root makes every write wait for every other.
5. **Locks: process-wide and bounded.** Each call runs in `spawn_blocking` holding one of 64 static mutexes, picked by
   a hash of the container folder's path (made absolute with `std::path::absolute` at `new`, as given when that
   fails; no disk access). So two `FolderOutputStore::new(root)` values on one root in one process are safe, and the
   set never grows. Two folders on one mutex only wait for each other; no call holds two, so none deadlocks. Not
   taken: a map of locks per store value (unsafe across two values, and it never shrinks).
6. **Retention: a call the host makes.** It is for folders that the actor's `output_retention` never removes: an
   actor deleted or gone, outputs left behind. `expire` lists `<root>/containers/` and removes each folder whose last
   write is at least `days` × 24 h before `SystemTime::now()`. The last write is the newest modification time of
   `logs.ndjson` and `files.json`, or the folder's own when it holds neither. Each removal takes the folder's lock and
   checks the age again. It gives the number removed; it tries every folder, then fails with the first error. Without
   a retention, or without `containers/`, it gives 0. The host calls it from an `App::task` in the process that writes
   the root, such as hourly. A running container whose log and files stay quiet for `days` loses its stored outputs,
   so `days` must be longer than the longest quiet run. Not taken: on each write (a scan inside actor turns); a task
   in the store (a timer and a stop for an hourly call that `App::task` already runs); a time record per container
   (Factory's folders have none).
7. **Unknown entries and a missing folder.** `expire` touches only real folders (no links) in `containers/` whose
   name the store could make: `[a-z0-9][a-z0-9_.-]{0,63}-[0-9a-f]{16}`. Anything else there, and anything in `<root>`
   beside `containers/`, stays. A container's folder is the store's: `remove` and `expire` delete it whole; reads use
   only the files above. Reads of a missing root or container folder give nothing stored; the first write makes it.
8. **Errors.** I/O errors are `Unavailable` (a disk or mount can come back). A `files.json` that is not JSON, or that
   names a hash other than 64 lower-case hex digits, and a blob it names that is missing are `Other` ("damaged").
   Messages name the container, never a host path.
9. **No feature.** `sha2`, `serde_json` and `tokio` are dependencies already; std has the rest. Not taken: a feature
   `folder` (it would guard no dependency).

Known limit, as in Factory's store: each call reads the container's whole log file. Fine up to tens of MB per log; a
cache of the log end is a later change if a host needs more.

## Tests

On temp folders (`tempfile`), with real file times:

- `check_output_store` passes twice on a store that holds another container, which stays.
- A folder the test writes in the layout under `factory-run-a-1-e5c22f7387526946` reads back through every read
  method; the vectors above; a 200-character name keeps 64 characters; `folder("../x")` is `Invalid`.
- `Job` and `job`, `/out/Report` and `/out/report`, stay apart; a cut-off append is not read and the next drops it.
- Two `new(root)` values on one root append with the same `after` from parallel tasks: one stores, one is `Conflict`.
- An equal `put_file` leaves `files.json` untouched; a replaced file reads its new contents; `tmp/` ends empty.
- A damaged `files.json`, and the hash `../x`, are `Other` without the root in the message. A missing root reads as
  empty, `expire` gives 0, and the first write makes the folders.
- `expire`, times set back by `File::set_modified`: 31 days with 30 removes, 29 keeps; a file, a link and a folder
  `notes` in `containers/` stay; no retention removes nothing; a folder with only `tmp/` counts by its own time (Unix).

## Docs

Additive: no doctest, link, guarantee row or skill route breaks. No ADR: no guarantee or wire format changes (owner,
Q2). No skill route. The handoff asks for:

- containers guide, "Keep outputs": use `FolderOutputStore` in production instead of writing your own; its layout,
  stable; `folder`; the supported setup (one writing process per root: one node, or every writer pinned to the node
  that has it; no root shared by several nodes); the log-size limit; "Retention": `expire` from an `App::task` for
  outputs whose actor is gone, next to the actor's `output_retention`, and that a container quiet for `days` loses its
  outputs; the comment `// your own store in production` in "Outputs at the end";
- the `cicada-containers` rows of `docs/architecture.md` and of the AGENTS.md map.
