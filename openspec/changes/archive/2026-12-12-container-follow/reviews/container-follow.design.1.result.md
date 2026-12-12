Verdict: not yet

## Blocking

1. **The removed case does not match Docker.** Decision 3 and the container-docker scenario "A removed container" want a `Conflict` item. Docker kills a container before it removes it (`rm -f`). That closes the log driver, so the follow ends cleanly after the last line. A `Conflict` would need an inspect after the end, and that races with a normal removal, so it is flaky. My fix: a removed container's stream just ends; `Conflict` only when the read starts after the removal. Also say where `Unsupported` (log driver `none`) shows up: as the first item (the 501 comes on the first poll), or from the call (`LogConfig` check). Add both to the runtime spec, so the fake matches.
2. **Proposal Impact says "a new required method"**, but decision 5 picks a default. Fix it.

## Notes

1. Nothing in the order needs `partial`: ADR 0097 §8 caps stdout lines below Docker's split. If kept, keep only a last part's `next`.
2. bollard 0.21.1 times out only the wait for headers (`execute_request`), not the body. Check Docker 25. The 5-minute scenario passes either way and roughly doubles E2E. Test a silent container against a short timeout instead.
3. `None` looks the same for a created container and an ended one, so the follower must inspect after every end. Document this.
4. Fake: `Method`/`Call::FollowLogs`, `fail_next`, `set_logs` during a follow, and a way to end with an error item.
5. Docs: the guide already has "Follow a log" (`#follow-a-log`). Add `follow_logs` to the defaults and to "A wrapper must forward every method".

## Questions

- Q1: drop `partial`? Pick: drop.

## Not checked

I built and ran nothing. I did not test Docker 25's headers or moby's end of a follow on a live daemon. Only json-file and local drivers checked.
