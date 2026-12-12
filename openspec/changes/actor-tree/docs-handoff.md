# Docs handoff for actor-tree

Version: 0.36.1, the batch `sqlite-open-race` opened (nothing breaks). Refresh the dependency pins of
`docs/how-to/install.md` once it is published.

## What changed

- Command line: `cicada get tree <type/key> [--max N] [--root]` prints an actor and every actor under it. The table
  form (the default and `-o wide`) has one line per actor with box-drawing branches, children in address order, and
  after each address the labels whose value differs from its parent's, in name order; the first line shows all its
  labels. Children inherit their parent's labels (ADR 0098), so each line shows what that actor adds.
- `--max` (default 500, at least 1) counts the actors read in all, the first one included; it is not a page like the
  `--limit` of the other `get` commands. When the walk stops there with actors left, the last line is
  `… stopped at 500 actors; raise --max` and the command still exits 0. A tree that fits exactly prints no such line.
  Each children page asks only for what is left, so an actor with 100,000 children costs one page.
- `--root` first follows `parent` up from the actor (at most 64 steps; more fail with exit 1), starts the tree at the
  top, reads the actor's own branch before its siblings, so `--max` does not hide it while the path is shorter than
  the limit, and marks it with `◀` (`given: true` in JSON). A parent gone on the way up starts the tree at the highest
  actor read. Without `--root` the tree starts at the actor, as `get children` does.
- A child deleted between its parent's listing and its own read shows as `address (gone)` with no children.
- `-o json` and `-o yaml` give one nested object `{address, labels, children: [...]}` with every label of each actor,
  `gone: true` on a gone one, `given: true` on the given one under `--root`, and `stopped: true` at the top when the
  walk stopped. `jq '.. | .address?'` flattens it.
- An absent actor fails with exit 1 and `actor <address> not found`, as `get actor` does.
- The server does not change: the command uses `GET /actors/{type}/{key}/children` and one
  `GET /actors/{type}/{key}` per child, at most 8 at once, so it works against any server that has the children route.
- Fixed: the usage error of the `--label` check (a name given twice, more than 16 labels) of `create actor` and
  `get actors` named `cicada` in its usage line; it now names the binary as it was called and the subcommand
  (`Usage: myapp get actors [OPTIONS]`).
- `docs/reference/cli.md` is regenerated.

Proof (`crates/cicada-app/tests/cli.rs`): `get_tree_prints_an_actor_and_everything_under_it` (three levels, wide, from
a child down, JSON and YAML), `get_tree_stops_at_its_limit_and_says_so` (one page of `limit=4` for `--max 5`, the stop
line, exact fit, `--max 0` a usage error), `get_tree_from_the_root_holds_the_path_to_the_given_actor_and_marks_it`,
`get_tree_of_an_absent_actor_fails`, `get_tree_prints_a_gone_child_and_root_stops_below_a_gone_parent`,
`get_tree_from_the_root_fails_past_64_parents`; the usage line in
`the_hints_the_help_and_the_usage_errors_name_the_binary_as_it_was_called`.

## 1. Print an actor's tree

**Where.** `docs/guide/app.md`, `Command line and terminal UI`: add `get tree ADDR` to the `Inspect` row of the task
table, and a paragraph with the example after the labels paragraph.

**Text.** From 0.36.1, `get tree` prints an actor and everything under it, with the labels each actor adds to its
parent's:

```text
$ cicada get tree account/t
account/t            repo=r team=x
├─ account/t:a       kind=a
│  └─ account/t:a:x  step=x
└─ account/t:b       kind=b
```

(The output of `get_tree_prints_an_actor_and_everything_under_it`; the proposal's Factory-shaped example,
`sigrid.repo/monorepo` down to `runs.fetch/…`, shows the same shape for a real workflow.) `--max` (500 by default)
bounds the actors read in all; a walk that stops there ends with `… stopped at 500 actors; raise --max` and still exits
0. `--root` starts at the top of the actor's parents and marks the actor with `◀`, its branch read first so the limit
does not hide it. `-o json` gives one nested object; `jq '.. | .address?'` lists every address.

**Caveats.** The tree is read one request per actor plus a children page per actor: it is a snapshot over many reads,
not one consistent read, so an actor created during the walk may be missing and one deleted shows `(gone)`. It is not
in the TUI.

## 2. On call: find what one piece of work is doing

**Where.** `docs/operations.md`, `On call`, the opening line (`Start with health, …`), or a row of the symptom table.

**Text.** To see one piece of work at once, `cicada get tree ADDR --root` prints the whole tree it belongs to, from the
top actor down, with the given actor marked; add `-o json` to feed it to a script.

**Caveats.** As in item 1.

## Blocking

None.

## Status

Ran on the branch rebased onto `main` with `sqlite-open-race`: `cargo test -p cicada-app --all-features` (all pass, 46
in `tests/cli.rs`), `cargo test -p cicada-examples --test docs` (11) and `--test skill` (18) pass. All text above is
proposed; no protected prose was written.
