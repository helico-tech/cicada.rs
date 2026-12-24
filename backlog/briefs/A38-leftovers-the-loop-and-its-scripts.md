# A38 — Small leftovers: the work loop and its scripts

Source: the notes of the reviewers of A34 and A36, 2026-12-24.

## Change

1. `.claude/agents/builder.md` and `reviewer.md`: stop only processes that you started, by the process id you kept or by
   your own process group; never by a pattern over names or arguments. On 2026-12-24 a reviewer's test harness killed
   two compilers of another agent with `SIGKILL`, because "conformance" stood in their arguments; that agent saw a
   dependency fail to compile and could not explain it. One or two lines each.
2. `.claude/skills/work/SKILL.md`, Gate: a gate that failed with `docker-memory:` may also mean that Docker is down or
   that `alpine:3` cannot be pulled; waiting does not help then. Or give `scripts/docker_memory.py` two different
   prefixes.
3. `e2e/README.md`: a direct run of the suite (`CICADA_E2E=1 cargo test -p cicada-e2e`) skips the check of the memory;
   `python3 scripts/docker_memory.py` runs it by hand.
4. `scripts/ci/typescript.sh`: the comment "The caller's own settings of a node do not reach it" is not true for
   `DATABASE_URL`, `PORT` and the other old variables, which the node refuses. Unset them too, or say so. Two lines are
   over 120 columns.
5. `backlog/briefs/T09-testing-kit.md`, point 3, plans the live tests in the gate, which A36 did: say that it builds on
   that script.

## Done when

- [x] Each point is done, or the report says why not.

## Check

```sh
python3 -m unittest discover -s scripts -p 'test_*.py'
bash scripts/ci/typescript.sh
cargo test -p cicada-examples --test docs
```

## Out of scope

Other rules for the agents.
