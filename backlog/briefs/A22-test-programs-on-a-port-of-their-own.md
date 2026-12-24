# A22 — A test's program gets its port, or the test says why not

Source: the gate on `9162c329`, 2026-12-24.

## Problem

`a_door_that_is_killed_leaves_the_start_value_of_a_request_under_way` (`crates/cicada-sandbox/tests/door.rs:1335`)
failed in the gate with "the door never became ready" (`wait_ready`, `:1903`) after 10 seconds. The other 73 tests of
that file passed, all in under 10 seconds; the load average was about 45 on 18 cores.

Read in the code, not proven: `free_address` (`:1752`) binds port 0, lets the port go and gives its number to a door that
binds it later. The tests of the file run side by side and bind many ports of 0 themselves (each `Upstream`, each door
in the process), so another test can take the port in between. The door then says "cannot listen" and exits with 2.
`wait_ready` does not look at the child, so it waits out its 10 seconds and says nothing about the cause.

`crates/cicada-app/tests/common/mod.rs:190` and `crates/cicada-client/tests/actor_api.rs:44` have the same helper,
`free_port`.

## Change

1. Find out whether that is the cause: provoke it (many runs of the file beside a load, with the door's stderr and exit
   code printed when `wait_ready` gives up). If the door hangs or starts slowly instead, that is another fault: fix it
   where it is.
2. A program that a test starts gets a port that nobody can take from it. Look for the smallest way: it listens on port 0
   and the test reads the address it got from its output, or the test tries again with another port when the program
   says that it cannot listen.
3. A wait for a program to be ready ends at once when the program has ended, with its exit code and stderr in the
   message.
4. The same for the uses of `free_port` in `cicada-app` and `cicada-client` that start something on the port. A use that
   wants a port where nothing listens may stay.

## Done when

- [ ] The report says what the cause is, with the evidence.
- [ ] The door's tests pass 50 times in a row beside a load that at least doubles their time.
- [ ] A test's failure to start its program shows the program's exit code and stderr.

## Check

```sh
cargo test -p cicada-sandbox --all-features
cargo test -p cicada-client
cargo test -p cicada-app --all-features
```

## Out of scope

The E2E suite's fixed ports.
