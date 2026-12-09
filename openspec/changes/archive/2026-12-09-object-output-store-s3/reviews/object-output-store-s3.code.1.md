---
id: object-output-store-s3.code.1
kind: code
change: object-output-store-s3
round: 1
base: 40895868328e82bcff02ec776e10096b65e2d9a1
head: 6671e2b9aae1c82eaa8f95ea67d8a0101085e555
built-by: claude-opus-5-5
requested: 2026-12-09T19:25:54+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done object-output-store-s3.code.1 <file>`.

## Note from the requester

Version: 0.33.2

Builder report (claude-opus-5-5), head 6671e2b9aae1c82eaa8f95ea67d8a0101085e555, 5 commits on main 40895868. Builds
object-output-store-s3 with its grouped sibling object-output-store-azure (ADR 0083).

Tasks 1-6 done: features objects-aws and objects-azure, cloud error mapping through the public HttpError, both CI
scripts; check_create_only (ADR 0096) and the restart-cause sentence in the rustdoc; ObjectStoreDockerTest with MinIO
and Azurite (e2e/README.md entry); CHANGELOG entries under 0.33.2; docs-handoff.md.

Checks: fmt; clippy -D warnings on cicada-containers, cicada-e2e, cicada-examples; cargo test -p cicada-containers
--all-features 428 passed; cargo check -p cicada-containers -D warnings with none and each of the five features
alone; cicada-examples --doc 78, --test docs 11, --test skill 18; dependency-trees.sh; cargo deny check advisories;
script tests 133; openspec validate --strict; E2E class ObjectStoreDockerTest alone 12 passed, twice, no containers
left. Not run: gate, workspace tests.

Departures: dependency-trees.sh allows openssl-probe (reqwest's certificate verifier; finds system certificates, not
OpenSSL; openssl, openssl-sys and native-tls stay refused). The S3-without-conditional-writes test wraps the store so
reads answer NotFound, so the refused Create is reached before a closed-port GET. New workspace dependency hmac 0.13.0
(Azurite container create).

Docs: handed off, no blockers.
