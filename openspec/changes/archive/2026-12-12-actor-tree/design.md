# Design

`cicada get tree <actor>` prints an actor and everything under it, walking the existing children route; the server
does not change (owner's N2, 2026-12-12). Version: the batch's unreleased version; a new command, nothing breaks.

## Decisions

1. **The command.** `cicada get tree <type/key> [--max 500] [--root]`, beside `get children`. `--max` counts actors
   in all, not a page (the other `get` commands' `--limit`). The table form (the default and `-o wide`) prints one line
   per actor with box-drawing branches, children in address order, and after each address the labels whose value
   differs from its parent's, in name order (the first line: all its labels). An absent actor fails as `get actor`
   does (exit 1).

2. **The walk.** The command reads the tree first and prints it after, so the order of reading is free and the output
   is bounded. Depth first: an actor's children come from `GET …/children`, each page asking for at most the actors
   still allowed, and reading stops once `--max` actors are read (500 by default, at least 1), so an actor with 100,000
   children costs one page; then each child's labels come from `GET /actors/{type}/{key}`, at most 8 requests at once,
   as the children route gives addresses only. A child gone by then is printed with `(gone)` and no children. When the
   walk stopped, the last line is `… stopped at 500 actors; raise --max`, and the command still exits 0: what it
   printed is true. Not taken: a route for a whole tree, out of scope until the walk proves too slow.

3. **`--root`** first follows `parent` up from the given actor. More than 64 steps fail with exit 1 (a tree that deep
   is a bug to look at, not a tree to print); a parent gone on the way starts the tree at the highest actor read. On
   the way down the walk reads the branch that leads to the given actor before its siblings (review Q1, decided in the
   loop), so `--max` never hides it while the path is shorter than the limit; printing stays in address order. The
   given actor is marked with `◀` in the table and `given: true` in JSON. Without `--root` the walk starts at the given
   actor, as `get children` does.

4. **`-o json` and `-o yaml`** give one nested object: `{address, labels, children: [...]}` with all labels of each
   actor, `gone: true` on a gone one, `given: true` on the given one under `--root`, and at the top `stopped: true`
   when the walk stopped. Nested, as the tree is the point; `jq '.. | .address?'` flattens it. Not taken: a flat list
   with `parent`, which `get children` already gives a level at a time.

5. **Finding of `actor-label-filter`:** `Cli::check` builds its usage error from `Cli::command()`, so its usage line
   can name `cicada` instead of the host's binary; it takes the host's command name as the parse does.

## Breakage

- Nothing breaks. `docs/reference/cli.md` is regenerated (`CICADA_UPDATE_CLI=true`).
- Handoff: the command where the other `get` commands are documented, with the example.

## Design review

Round 1 (`actor-tree.design.1`, not yet): B1 `--root`'s limits, the gone parent and the mark in JSON, scenarios for the
error paths; B2 pages ask for what is left and reading stops at the limit. Notes taken: `--max`, exit 0 on a stop,
the example in address and name order, two requests per actor accepted. Q1 decided in the loop: the path to the given
actor is read first.
