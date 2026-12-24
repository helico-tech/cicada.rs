# P02 — Guides without "since 0.x" notes

Source: developer-experience review, 2026-12-24. The guides carry about 230 notes such as "(since 0.31)" and "from
0.35 on": 64 in `docs/guide/agents.md`, 46 in `containers.md`, 45 in `actors.md`, 26 in `app.md`, 17 in `core.md`,
15 in `http.md`, 9 in `docs/operations.md`.

## Problem

A reader who starts today gets nothing from them: every pinned release is newer than most of them. They break up
sentences and make each guide read as a history. The history is in `CHANGELOG.md` and the upgrade guide.

## Change

Remove the version notes from `README.md`, `docs/guide/*.md`, `docs/operations.md` and `docs/architecture.md`. Find
them with:

```sh
grep -rnoiE '\(?(since|from|as of|new in|added in) (v)?0\.[0-9]+(\.[0-9]+)?' README.md docs/guide docs/operations.md docs/architecture.md
```

and read each guide once for forms the pattern misses ("until 0.x", "before 0.x", "0.x changed"). For each note:

- A bare note ("since 0.31", in brackets or as a clause): delete it and mend the sentence.
- A sentence that only says how an older version behaved: delete the sentence.
- A note a reader still needs to act on, such as a stored format that old data may still have: keep the fact, drop
  the version, or move it to `docs/how-to/upgrading.md` when it is upgrade advice.

Do not touch `CHANGELOG.md`, `docs/adr/`, `docs/how-to/upgrading.md`, `docs/how-to/install.md` or
`docs/how-to/test-a-worker.md`: versions belong there. Do not change what a guide says about current behaviour.

## Done when

- [x] The grep above finds nothing in the README and the guides, or only lines you list in your report with the
      reason each one stays.
- [x] No Rust block changed: `git diff` shows prose only.
- [x] The doctests, links and skill routes still pass.

## Check

```sh
cargo test -p cicada-examples --doc
cargo test -p cicada-examples --test docs --test skill
```

## Out of scope

Rewriting or restructuring the guides. The tutorial is task X01.
