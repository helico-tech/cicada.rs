# T14 — The test of an interrupted TypeScript check has no race

Source: the gate on `a07f1479`, 2026-12-26: `test_an_interrupted_typescript_check_stops_its_node` failed once with a
timeout of 30 s, and passed 83 times after it.
Read first: `scripts/test_gate_policy.py`, `typescript_check` and the test; `scripts/ci/typescript.sh`.

## Problem

The fake `npm` of the test does `touch "$ROOT/hangs"; exec sleep 60`. The test sends the signal as soon as the file is
there, which can be before `touch` has ended. A shell that gets SIGINT while it waits for a command that then ends
normally goes on with its next command, so it starts the `sleep 60`, and nothing interrupts that one. This was reasoned
from the code, not seen.

## Change

- Show the cause first: make the window wide, for example with a slow `touch`, and see the test fail in the same way.
- Close it in the fake tool, for example by writing the file with a redirection of the shell itself, which starts no
  process. If the cause is another one, and in `scripts/ci/typescript.sh`, mend it there.
- Look through the other fake tools of `scripts/test_*.py` for the same pattern.

## Done when

- [x] The wide window fails before the change and passes after it; the report shows both.
- [x] The test passes 100 times in a row, eight at once.

## Check

```sh
python3 -m unittest discover -s scripts -p 'test_*.py'
```

## Out of scope

Longer timeouts: they would hide it.
