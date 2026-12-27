# N07 — A stop before the container starts

Source: the review of N04, on real Docker, 7 of 7 times.

## Problem

The container actor pulls the image, creates the container and starts it in one turn. A `Stop` or a `Remove` that arrives
in that turn, which with a pull can be minutes, is handled after it: the command starts, and a short one does all its
work before the signal. The job ends `stopped` although the command ran. The same holds for the cancel and the stop of an
agent run.

## Change

- The container actor looks for a stop between the pull and the start, such as by a turn of its own for the start: the
  mailbox then has the `Stop` before it. A stop that was accepted before that turn begins never runs the command.
- The container that was made is removed, and the job ends as one that was stopped before its start.
- Another process that takes the job over in between goes on with the created container, as today.
- The guides, ADR 0149 and the description of the route say it as it then is.

## Done when

- [x] With a pull that takes long, on `FakeRuntime` and on Docker: a stop, a remove and a cancel in the pull start no
      command and leave no container.
- [x] A kill between the create and the start gives one start; the secret files of N02 and a start that was cut off (N03)
      behave as before.
- [x] A container job without a stop whose container is made in less than a second, as with an image that is there,
      starts in the same turn as before. After a longer create step the start takes one turn more, and a second one when
      it waited longer than a second for its turn; on a full node it waits for a free turn each time. (Decided in the
      review: an extra turn for every job made starts wait behind the pulls of others on a full node.)
- [x] A job that a node of 0.42 left in any phase goes on.

## Check

```sh
cargo test -p cicada-containers
cargo test -p cicada-agents
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

Breaking off the pull itself.
