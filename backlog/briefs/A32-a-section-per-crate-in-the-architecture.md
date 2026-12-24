# A32 — A section per crate in the architecture

Source: the work loop, 2026-12-24.

## Problem

The section Crates of `docs/architecture.md` is a table with one row per crate, and a row is one line. The row of
`cicada-actors` has 13,556 characters, that of `cicada-sandbox` or `cicada-agents` up to 6,000. Nobody can read that, and
a diff of it says nothing.

It also slows the work down: two tasks that change rows next to each other always conflict. On 2026-12-24 that happened
three times in one hour (C01 with F01, F04 with C01, C03 with F04), each time with a rebase and another round of checks.

## Change

- The table keeps one short row per crate: its name and what it is, in one sentence, with a link to its section.
- What the row said beyond that goes into a section per crate (`### cicada-actors`), as paragraphs and lists wrapped at
  120 columns, with a sub-list or a sub-section per ready-made actor. A change to one actor then touches its own lines.
- Move, do not rewrite: nothing that the rows say may be lost, and no new claim is added. Split sentences where a list
  needs it. What a guide says already, word for word, may become a link to it.
- The same for other lines of this file over 600 characters, where the text is a table row that grew.

## Done when

- [x] No line of the section Crates is over 120 columns, except a table row or a link that cannot be broken, and no row
      over 300.
- [x] Each fact of the old rows is in the new text or behind a link. The builder checks this row by row and says in the
      report what became a link.
- [x] The links into `docs/architecture.md` from other files still resolve.
- [x] `docs/maintaining/writing.md` has one line on it: text that grows goes into a section, not into a table row.

## Check

```sh
cargo test -p cicada-examples --test docs --test skill
python3 scripts/backlog.py check
```

## Out of scope

The map in `AGENTS.md`. Changes to what the text says.
