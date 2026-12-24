# A29 — Small leftovers: the documents and the scripts

Source: the notes of the reviewers, 2026-12-24, split from A19 so that they can be done beside other tasks; the numbers
are those of A19. Each is a sentence, a comment or a few lines. Line numbers are those of the day: search for the text.

## Change

1. `docs/operations.md:449`: after a store outage, a node can still be reported when its heartbeat misses the monitor's
   next sample. "that heartbeat again before the next sample".
2. `docs/operations.md:30` says to use `--no-auth` never beyond loopback; `docs/guide/app.md:332` allows it on a trusted
   network, and its example does. The rule: on a trusted network, never where others can reach it.
3. `docs/operations.md:487`: a 403 can now also mean a name that `--allowed-hosts` lacks.
4. `docs/operations.md:341`: after `docker image prune -a`, an image built only on the host cannot start with the pull
   policy `ifMissing` either.
9. `docs/how-to/upgrading.md`, 0.41.0: `SELECT count(*) FROM outcomes` needs the schema in front when
   `PostgresOptions::schema` is set.
11. The changelog entry of A11: a host that colours its own error text now sees the codes.
17. Lines over 120 columns: `docs/guide/http.md:251`, `scripts/release-check.sh`.
19. `docs/how-to/upgrading.md`, 0.41.0: what it costs when the nodes of the pools are upgraded last: a run in its cleanup
    ends `failed` at once, and its request or grant stays in the pool until the run is deleted.
28. `.claude/agents/builder.md` and `reviewer.md`: all agents of a session share one scratch folder. Each uses a folder
    of its own in it, named after its task, and for a node by hand a free port, checking that its own node has started.
32. `skills/cicada/SKILL.md:112`: route to the TypeScript guide's `#typed-actors`.
36. The changelog entry of A03: on SQLite a `failed` listing still goes by status across all actors.
37. `scripts/test_gate_evidence.py:509`: `time.sleep(0.3)` assumes that the orphan has closed the lock by then. Wait for
    it instead.
39. Two briefs name a check that cargo refuses, `--doc` together with `--test`: they must run apart. Correct it in the
    briefs that are still to do.
46. After T11. `scripts/gate.py`, `typescript_members`, expects a `.js` and a `.d.ts` for every file in
    `typescript/src/`, and the packager's test looks only at `*.ts`: a stray `.json` there would pass the gate and stop a
    release after `main` was pushed. A test compares the driver's list with the package that was really built.
    `scripts/test_package_typescript.py`, near `:105`: `assertNotIn(str(self.dir).encode(), data)` can never fail, as
    `data` is compressed and the build runs in another folder. Check the unpacked files, or remove it.

Add what `backlog/progress.md` names under Found since for this area, when it is of this size.

## Done when

- [ ] Each point is done, or the report says why not.
- [ ] 37 waits for the lock and does not sleep, and the test of 46 fails with a stray file in `typescript/src/`; the others change no behaviour.

## Check

```sh
cargo test -p cicada-examples --test docs --test skill
python3 -m unittest discover -s scripts -p 'test_*.py'
```

## Out of scope

Anything that needs a design or changes a contract hash.
