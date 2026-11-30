---
id: openapi-token-security.code.1
kind: code
change: openapi-token-security
round: 1
base: 7845a16c4f048f060ec5f22f0b25af90c6b25c94
head: cec728b703f2b3473edc799dae68e017b521a208
built-by: claude-opus-5-5
requested: 2026-11-30T15:06:15+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done openapi-token-security.code.1 <file>`.

## Note from the requester

Version: 0.29.1

Builder's report (claude-opus-5-5), head cec728b7 on feat/openapi-token-security:
- Tasks 1-4 done. Task 5: all checks pass except the SampleExecutorTest E2E class, which could not start because
  another project's container holds port 25432; the batch gate runs E2E.
- Checks: fmt clean; clippy -p cicada -p cicada-axum -p cicada-app clean; cicada 1934 passed; cicada-axum 199;
  cicada-app 233; cicada-client 90; examples docs 11, skill 18; cargo doc with missing docs denied clean.
- Two existing tests (`the_success_statuses_of_the_fixtures_are_the_documented_ones` in cicada-axum/tests/openapi.rs,
  `the_success_statuses_of_the_actor_api_fixture_are_the_documented_ones` in cicada-client/tests/actor_api.rs) now
  leave out exactly 401 and 403 from the documented responses; successes are checked as strictly as before.
- Departure: task 1 asked for a test that ALL's length equals the number of constants; not possible without reading
  the source. The macro guarantees membership; the test checks no duplicates, the urn prefix, first and last entries.
