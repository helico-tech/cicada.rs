---
id: sandbox-door-budget.code.2
kind: code
change: sandbox-door-budget
round: 2
base: fb8fa4e596248bc0903bd827b3db5250152e8048
head: 19ebb2819f6266553e36480f7c7ede2d63a711f5
built-by: claude-opus-5-5
previous: dfaa1f828dbc176bfa1df785c2211c9b85f91d88
requested: 2026-12-12T20:55:30+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door-budget.code.2 <file>`.

## Note from the requester

Version: 0.36.3

Round 2 after round 1's pass with notes; builder claude-opus-5-5, head 19ebb2819f6266553e36480f7c7ede2d63a711f5,
rebased onto main fb8fa4e5 with no conflict. Review only the change since round 1's head dfaa1f82.

Notes taken:
1. SIGTERM wording: the rustdoc of `serve`, the CHANGELOG entry and the handoff now say the door stops accepting and
   closes idle connections; a new request finds the door closed (connection error); only a request waiting for a
   place answers 503.
2. The handoff gives the cost of a cut with its rates: $10 per million 1-hour cache-write tokens and $25 per million
   output tokens, so $10 + $3.20 = $13.20, worst overshoot 8 x that = $105.60.
3. Fixed sleeps replaced by waits for the event: a new public `Door::waiting()` (requests waiting for a place; a
   counter that drops with the handler), named in the CHANGELOG and handoff. Three in-process tests wait for
   waiting() == 1; the hang-up test also for 0. The binary test sigterm_answers_503_... split in two:
   at_the_stop_a_waiting_request_answers_503_and_what_does_not_end_in_5_seconds_is_cut (in process: 503, 8 cuts,
   >= 4.5 s) and sigterm_with_an_answer_that_does_not_end_counts_it_cut_and_exits_0 (binary: waits until the upstream
   sees the request; exit 0, one cut, the "cut at the stop" log line). The later-write test reads stderr as it comes;
   the SIGTERM test polls until /ready stops answering. One 100 ms sleep left in
   a_client_that_goes_away_mid_stream_is_counted_to_the_end, which passes in any order.
4. Every usage.json write goes through spawn_blocking; the writer is told to stop with a oneshot, checked between
   writes, and serve awaits it before the final write (a blocking write cannot be aborted).
Round 1's note 3 (a request still connecting at the stop counts as sent) left as designed.

Checks on the new head: fmt; clippy -p cicada-sandbox --all-targets --all-features; cargo test -p cicada-sandbox
--all-features (unit 66, door 54, runner 41, others 16); door tests three times, 54/54 each, ~5.1 s; cicada-examples
--test docs 11; openspec validate --strict.
