# Proposal

## Why

The second of the three changes for Factory's shared output store (see `object-output-store`). Factory may deploy on
AWS or elsewhere, and asked that the conditional writes behave the same on every backend, S3 in particular: S3 takes
a conditional write only when the client asks for it, and some S3-compatible stores do not support it.

## What Changes

- A feature `objects-aws` of `cicada-containers` that turns on `object_store`'s S3 backend.
- `ObjectOutputStore` refuses, or the docs warn about, an S3 store configured without conditional writes, so that the
  guard of `append_logs` cannot silently be lost.
- `check_output_store` against MinIO in Docker, in the form Cicada uses for tests that need Docker.

## To decide

- Whether the store checks the conditional writes when it is built (a probe write) or the docs only say how to
  configure them.
- Where the MinIO test runs: an E2E class, or a test behind a variable.

## Order

After `object-output-store`. Before `object-output-store-azure`.

## Impact

Crates: cicada-containers, cicada-e2e, cicada-examples.
