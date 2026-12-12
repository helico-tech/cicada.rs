---
id: sandbox-door.code.2
kind: code
change: sandbox-door
round: 2
base: e14c5bb8e7965570802db34fb08ed9931eb0b84c
head: dcaa4c2b1b4647e49a9aa6a130a801c90db2bca6
built-by: claude-opus-5-5
previous: 7435e4ad11eb7c6f7346c144c112e715fd2df461
requested: 2026-12-12T20:04:33+01:00
---

Follow `.claude/skills/review-loop/code.md`, and hand in the report with `python3 scripts/review.py done sandbox-door.code.2 <file>`.

## Note from the requester

Version: 0.36.3

Round 2 (builder claude-opus-5-5), head dcaa4c2b1b4647e49a9aa6a130a801c90db2bca6, rebased on main e14c5bb8 without
conflict. Round 1 passed; this round checks round 1's five notes, taken in commit dcaa4c2b.

1 the client built with .no_proxy(); binary test a_proxy_in_the_environment_is_ignored (HTTP_PROXY, HTTPS_PROXY,
ALL_PROXY upper and lower case at a recording fake, NO_PROXY removed; fails without .no_proxy()). 2 a priced model
logged as sent, any other escaped ({:?}) and cut to 64 characters; test a_model_without_a_price_is_logged_escaped_and_cut
(100,000 characters with a newline and a fake log line). 3 content-type always application/json, the client's not
passed; checked in the_key_is_swapped_and_the_token_never_sent_on. 4 the 401, anthropic-version and redirect tests on
both endpoints; a request without anthropic-version gets 403. 5 handoff item 3 and the changelog list the refusals,
the fixed content type, no proxy, the escaped log line.

Checks: fmt; clippy -p cicada-sandbox --all-targets --all-features; cargo test -p cicada-sandbox --all-features 146 (33
door); cicada-examples --test docs 11.
