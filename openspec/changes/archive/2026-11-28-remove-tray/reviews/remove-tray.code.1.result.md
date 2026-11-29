Verdict: fix needed

Blocking findings (the owner's rule for this review: anything made for the tray that survives is a finding)

1. crates/cicada-app/src/config.rs:24-251, 434 and operator.rs:269-294. The config-file code from tray-settings is still there: `ContextFile` with the writer lock (`lock_next_to`, still `pub(crate)`, :220), symlink pinning with retries, the `.lock` and `/`/`/.` refusals, `pub type Context = ContextEntry` (:251), and `check_server_url` split out for the Settings window (:434). `cicada config` was moved onto it only for the tray (4a27c82a). CHANGELOG.md:38-44 still ships these as 0.26.0 changes, and :54 itself says they were "made for the tray". To see it: `git diff 200493f2^ 89e7864c -- crates/cicada-app/src/config.rs crates/cicada-app/src/operator.rs`. Fixed: config.rs and `config_command` are back to their 0.25.0 form, the Changed lines are gone, and docs/guide/app.md:255-259 is handed off. This departs from design decision 2 ("Private now"), so it needs the owner's yes and a design edit.

2. crates/cicada-app/src/lib.rs:159. `App::type_names` was added for the tray in e35c4497, as the tray spec requirement "An App lists its registered types". specs/tray removes that requirement, but the code and its test stay (crates/cicada-app/tests/app.rs:34). After archive, a public item has no spec, and the design ("Stays") contradicts the delta. Fixed: either remove it (inline the two internal uses as before, add a BREAKING line, hand off app.md:190 and upgrading.md:288), or add the requirement to the `app` spec.

Notes

- docs/adr/README.md:85: row 0078 still says "the tray ... stay". Design decision 6 says the rows follow.
- crates/cicada-app/src/operator.rs:34: `TIMEOUT` was made `pub(crate)` for the inspector's `context_client` (bb41f5ab). Only operator.rs uses it now.

Checked and fine: worker.rs and remote_worker.rs match their state before ac7b9c27 exactly. The protected docs equal aa337f81. Versions are 0.26.0. No GUI rules are left. The remaining objc2 lock entries come from whoami.

Not checked: tests were not run; gate evidence; every removed Cargo.lock entry.

Same-family review by claude-opus-5-5: owner: no GPT reviewers since 2026-11-28
