# M23 — The management API as a whole: a guide and one test through it

Source: the design of the management API, `backlog/design/management-api/`, which the owner agreed to on 2026-12-26.
Read first: README.md of the design; actors.md, Decision 11; flows.md, GET /flows (Live).

## Problem

The routes were built one by one. Nobody has used them together, as a UI does.

## Change

- `docs/guide/http.md` gets one section for who builds a UI or a script: which token, `GET /node` first, lists and
  counts, live hints and what to poll, failures, logs. It links to the parts. It says how to poll open failures
  without missing one: the newest page, or an overlap of some seconds, never the oldest-first cursor alone.
- One TypeScript example, `typescript/examples/dashboard/`: a script that prints runs with counts, open failures,
  workers and the log of a running container, with a `read` token.
- `skills/cicada/SKILL.md` routes to the section.
- `backlog/design/management-api/` keeps only what is held: agent runs, drain, allowed origins, orphans, and attempts
  per step. What was built is in the generated document and the ADRs.

## Done when

- [ ] E2E: the example runs against the stock image with a `read` token, while a TypeScript worker runs flows with a
      container.
- [ ] Each operation of the design's `openapi.json` that is not held is in `docs/openapi.json` with the same
      `operationId` and the same `security`, or the report says why not.
- [ ] The checks of the docs and the skill pass.

## Check

```sh
bash scripts/ci/typescript.sh
cargo test -p cicada-examples --test docs --test skill
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

A web console.
