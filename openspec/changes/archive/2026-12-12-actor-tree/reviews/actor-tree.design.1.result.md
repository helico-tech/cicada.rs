Verdict: not yet

## Blocking

1. **`--root` has open ends, and the error paths have no scenarios.** design.md §3 does not say what happens when 64
   steps do not reach the top, or when an ancestor is gone during the walk up. §4 does not say how JSON/YAML mark the
   given actor (the table has `◀`). specs/cli/spec.md has no scenario for an absent actor (exit 1, as `get actor`), a
   gone child (`(gone)`, `gone: true`), or the JSON `stopped: true`. My pick: fail with exit 1 at 64 steps; start at
   the highest actor read when an ancestor is gone; `"given": true` on that node in JSON. Add a scenario for each.
2. **"every page" contradicts "never runs unbounded"** (design.md §2). The walk lists all children of an actor before
   the limit applies. One actor with 100,000 children means 100 pages read and held, then 500 printed. Fix: ask each
   page for at most the remaining count, and stop listing and reading views once the limit is reached.

## Notes

- The proposal's example breaks the design: `runs.fetch` comes before `runs.agent`, but address order puts `agent`
  first. `workflow=sigrid repo=monorepo` is not in name order, and labels are a `BTreeMap`. This example goes into the
  guide: fix it, and say that labels print in name order.
- On every other `get`, `--limit` means items per page, 1 to 1000 (`Page` in cli.rs). Here it means total actors. Say so
  in the help, or name it `--max`.
- Each actor costs two requests: the full view, state included, for its labels, and a children listing, even for a
  leaf. Only the view reads run 8 at a time. Put the listings in the same pool. The exit code after a stop (0?) is not
  stated.
- The docs target differs: proposal Impact says "operations guide", design Breakage says "the app guide". Pick one.

## Questions for the owner

- Q1: In a tree of more than 500 actors, the depth-first walk in address order can stop before it reaches the given
  actor, so `--root` loses its `◀`, which is why the flag exists. Should the stop line say the actor was not reached
  (my pick, simplest), or should its branch be walked first?

## Not checked

No build or tests run. I did not check the TUI or the state of `actor-child-key`. `openspec validate actor-tree`:
valid. §5 (`Cli::check` builds its error from `Cli::command()`) matches the code in command.rs:268.
