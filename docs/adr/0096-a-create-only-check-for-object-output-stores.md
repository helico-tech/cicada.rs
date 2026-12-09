# 0096. A create-only check for object output stores

Date: 2026-12-09

## Status

Accepted for `object-output-store-s3` (with its sibling `object-output-store-azure`). Adds to
[ADR 0095](0095-an-object-store-layout-for-container-outputs.md); its layout and container keys stay as they are.

## Context

ADR 0095 keeps the guard of `append_logs` with `PutMode::Create`: one writer wins, the others get `AlreadyExists`. A
backend that refuses `Create` fails loudly with `Other`. On S3, object_store sends `If-None-Match: *`; an
S3-compatible store that ignores that header answers `Ok` to every writer, so two nodes after one cursor both store a
page under one key, the later one replaces the earlier, and lines are lost without an error. Nothing in the store's
normal calls can see that, and a `dyn ObjectStore` does not say how it is configured. Factory asked that conditional
writes behave the same on every backend.

## Decision

- `ObjectOutputStore::check_create_only(&self) -> Result<(), OutputError>`, under the feature `objects`, for every
  backend. It creates `<prefix>/probes/<32 hex digits of a random uuid>` with `Create`, creates it again, and deletes
  it: 3 requests. It succeeds only when the second create gives `AlreadyExists`; a second `Ok` and a refused `Create`
  are `Other`, naming create-only writes; other errors map as in ADR 0095 and its S3 and Azure mapping. After a first
  create that succeeded it deletes the probe whatever the second gave, and returns the first error.
- The host calls it, once at start; the store never calls it on its own, and `new` still touches nothing.
- `<prefix>/probes/` joins `<prefix>/containers/` in the layout. Nothing reads it; later versions keep it free for
  this check.

## Consequences

- A host learns at start that a store loses the guard, before any log is written. The check proves only that the
  condition is honoured once; atomic races and read-after-write still rest on the backend's documents.
- A host that does not call it keeps the risk; the guide tells hosts to call it.
- A crash between create and delete, or a first create that timed out but landed (the call fails with `Unavailable`
  and deletes nothing), leaves one small object under `probes/`; `remove` does not touch it, and a host may delete it
  or let a lifecycle rule do so.
- The check needs the put and delete rights that `append_logs` and `remove` need anyway.
- Removing the method later is a breaking change of the public API.
