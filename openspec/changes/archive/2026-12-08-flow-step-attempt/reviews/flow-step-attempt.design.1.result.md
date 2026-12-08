Verdict: not yet

## Blocking

1. **Needs an ADR** (design.md, Decision 8; AGENTS.md Rules). The header is wire format: stored with the message,
   carried in HTTP lease and commit bodies, copied by `retry_message`, and a protocol between hosts and workers of one
   flow type that no contract hash checks. A reserved name is hard to undo; ADR 0032 recorded `cicada-link-` so. Fix:
   a short ADR (name, value, set/pass/clear, upgrade rule), its README row, one task.
2. **Silent false negative in a mixed fleet, no scenario** (spec "A step can tell...": "SHALL NOT be false" has no
   exception; Decision 7 has one). An old host handling the re-arm drops the mark unnoticed. Either (A) put the
   exception and an upgrade scenario in the spec, or (B) keep the mark in `FlowState`, set by the re-arm turn, cleared
   by progress: same rules, but the contract hash refuses mixed executors, and no reserved header. Its cost, a
   contract break of every flow, `flow-journal-time` (#3) causes anyway.

## Notes

- Case analysis checked against flow.rs, the stores and the executor: `attempt` rises at every claim, survives
  release and reschedule, reaches HTTP workers; retry and redrive use new ids; claim limit, rejected commit, admin
  cancel, purge and timeout leave `armed` set, so the re-arm marks. Unmarked arms follow only progress, a closed
  wait, `Cancel`, a start or a park. No false negative within one life on upgraded hosts.
- Recipe: a cut-off attempt's create can land later; wait the request timeout plus the list delay.
- Decision 7: name a supervisor restart (delete, create) as a new life.
- Decision 3: say which id a passed-on mark carries.

## Questions

- Q1: A or B? My pick: B if both changes ship in one release, else A.

## Not checked

No build or tests run; ADRs 0031, 0044, 0080 not read in full.
