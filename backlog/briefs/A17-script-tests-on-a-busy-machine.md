# A17 — The gate's script tests hold on a busy machine

Source: the gate run on `f35875ed`, 2026-12-24.

## Problem

`test_gate_evidence.EarlyFailureTests.test_term_while_reading_tool_versions_leaves_the_record_unusable` failed in the
gate for the kind `docs` at `self.assertTrue(group_gone(child["pgid"]))` (`scripts/test_gate_evidence.py:384`). The
gate stops there, so nothing after the script tests ran.

The gate had ended with 130, as it should; what did not happen in time is that the process group of its killed child
was gone. `group_gone` (`scripts/gate_testing.py:161`) waits 10 seconds. On macOS it also has to wait until the
system has reaped the zombie (its `PermissionError` branch). The script tests took 439 seconds in that run and 214 in
the one before, with three builders and two reviewers at work beside them. Alone, on the same commit, the test passes
6 times out of 6, each in about 6 seconds.

It failed at the same line again in the gate on `8e3f5730`, this time for the kind `full`; that run of the script tests
took 385 seconds. It passed in the gate on `84c3bbbb` in between, also beside other work. So it now stops about every
second gate.

So load is the likely cause, but it is not proven. The other cause would be a real one: a window in which
`supervised` (`scripts/gate.py:577`) has started the child but a SIGTERM does not reach its group.

## Change

1. Find out which it is. Read `supervised` and the signal handler for such a window, and try to provoke it: many runs
   of the test beside a load, with the state of the group (`ps` on the pgid) printed when `group_gone` gives up.
2. If the gate can miss the child, fix `scripts/gate.py` and test that.
3. If it cannot, give `group_gone` and the other waits of the script tests that only bound a failure (`wait(timeout=30)`,
   `wait_for_child`) a limit that a busy machine keeps, 60 seconds or more. A passing test takes no longer for it.
   When `group_gone` gives up, the failure says what was still in the group.

## Done when

- [ ] The report says which of the two it is, with the evidence.
- [ ] The test passes 20 times in a row beside a load that makes the suite take twice its time or more.
- [ ] The script tests pass, and alone they take no longer than before.

## Check

```sh
python3 -B -m unittest discover -s scripts -p 'test_*.py'
```

## Out of scope

The time the script tests take. Tests of the crates.
