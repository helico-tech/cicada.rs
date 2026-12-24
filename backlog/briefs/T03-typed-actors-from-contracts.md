# T03 — Typed actors from contracts: `cicada-ts gen`

Source: ADR 0108. It comes after T02.

## Problem

With T02 a payload is whatever the caller passes: `cicada.send(counter, "Add", { amout: 5 })` compiles. Every
type's contract is available as JSON Schema: `{ type, state, messages }` (draft 2020-12), from `GET /types` and
`GET /types/{name}` and as files (`docs/reference/contracts/*.json` are examples).

## Change

1. **A converter from JSON Schema to TypeScript types**, written here, for what `schemars` emits: objects with
   required and optional properties and `additionalProperties`; `enum` and `const`; `oneOf` and `anyOf`, tagged
   unions included; arrays, `items` and `prefixItems`; `$ref` into `$defs`; `null` in a type list; strings, booleans,
   numbers; integers by their `format` (those that fit a `number`, and the 64-bit ones as T02 reads them). What it
   does not know becomes `unknown`, with a comment that names the keyword. No dependency.
2. **`cicada-ts gen`**, the package's command (`bin` in `package.json`):

   ```sh
   npx cicada-ts gen --server http://127.0.0.1:8080 --out src/cicada.gen.ts
   npx cicada-ts gen --contracts ./contracts --out src/cicada.gen.ts
   ```

   It writes one file: for each type its state type, the payload type of each message, and a function that makes a
   typed reference.
3. **The client takes typed references**:

   ```ts
   import { counter } from "./cicada.gen.ts";
   await cicada.send(counter("a"), "Add", { amount: 5 });   // "Add" and its payload are checked
   const state = await cicada.state(counter("a"));          // typed as the state
   ```

   An untyped `{ type, key }` still works.

## Done when

- [ ] A test generates from every file in `docs/reference/contracts/` and from the contracts of the sample service,
      and the output type-checks.
- [ ] A test: the output for one small contract equals a file kept in the tests.
- [ ] A type-level test: a wrong message name and a wrong payload do not compile (`@ts-expect-error`).
- [ ] A test of the command against a fake server and against a folder.
- [ ] The output is the same on every run: sorted, with no time in it.
- [ ] `docs/guide/typescript.md` has the section.

## Check

```sh
bash scripts/ci/typescript.sh
```

## Out of scope

Types for flows: T08.
