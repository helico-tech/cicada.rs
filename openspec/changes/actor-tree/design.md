# Design

`cicada get tree <actor>` prints an actor and everything under it, walking the existing children route; the server
does not change (owner's N2, 2026-12-12). Version: the batch's unreleased version; a new command, nothing breaks.

## Decisions

1. **The command.** `cicada get tree <type/key> [--limit 500] [--root]`, beside `get children`. The table form (the
   default and `-o wide`) prints one line per actor with box-drawing branches, children in address order, and after
   each address the labels whose value differs from its parent's (the first line: all its labels), as the proposal
   shows. An absent actor fails as `get actor` does.

2. **The walk.** Depth first: the children of an actor come from `GET …/children`, every page, then each child's
   labels from `GET /actors/{type}/{key}`, at most 8 requests at once, as the route gives addresses only. A child that
   is gone by then is printed with `(gone)` and no children. The walk counts every actor it prints; at `--limit` (500
   by default, at least 1) it stops and prints `… stopped at 500 actors; raise --limit`, so a large tree never runs
   unbounded. Not taken: a route for a whole tree, out of scope until the walk proves too slow.

3. **`--root`** first follows `parent` up to the top actor (at most 64 steps, the depth a tree can have in practice),
   prints the tree from there and marks the given actor with `◀`, so a run's address shows the work it belongs to.
   Without it the walk starts at the given actor, as `get children` does.

4. **`-o json` and `-o yaml`** give one nested object: `{address, labels, children: [...]}` with all labels of each
   actor, `gone: true` on a gone one, and at the top `stopped: true` when the limit was reached. Nested, as the tree
   is the point; `jq '.. | .address?'` flattens it. Not taken: a flat list with `parent`, which `get children`
   already gives a level at a time.

5. **Finding of `actor-label-filter`:** `Cli::check` builds its usage error from `Cli::command()`, so its usage line
   can name `cicada` instead of the host's binary; it takes the host's command name as the parse does.

## Breakage

- Nothing breaks. `docs/reference/cli.md` is regenerated (`CICADA_UPDATE_CLI=true`).
- Handoff: the command in the operator section of the app guide, with the example.
