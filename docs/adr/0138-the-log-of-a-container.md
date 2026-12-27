# 0138. The log of a container over HTTP

Date: 2026-12-26

## Status

Accepted (2026-12-26, task M20). Builds on [ADR 0110](0110-a-stored-container-log-is-capped.md) and
[ADR 0132](0132-container-jobs-over-http.md). Amends [ADR 0103](0103-transcripts-are-the-archived-container-log.md): the
runtime says where a run's container is, and not its pin, and a viewer past the 32 follows asks the container. No
guarantee changes.

## Context

The log of a container was only on its machine. Over HTTP there was the tail in the job's end, at most 200 lines, after
the end. The transcript of an agent run already read a store and then followed a container, with a loop of its own.

The parts of a log lie in two places, which count differently. The runtime's cursor is a second and a count of the lines
in it. The output store has a number per line, and one cursor, after its last line. A store may drop lines that the
cursor counts, as the one of agent runs drops the `delta` events. And a store keeps the first lines up to its cap, so
its end is not the end of a long log.

## Decision

- **Two routes**, `GET /containers/{type}/{key}/log` for a page and `…/log/stream` for Server-Sent Events. Each answer
  names its source: the container, the store, the tail in the job's end, or none.
- **The runtime says where a container is**, by the label of its prefix, asked before each page and again when a stream
  goes on. A node that does not have it reads the store, and so does one whose runtime does not answer: a node without
  Docker is an ordinary one, and nothing tells the two apart. The transcript of a run differs, as before: on the node
  that the run is pinned to, and on every node for a run without a pin, a failing runtime is a failure of the read, and
  the sixth in a row ends the stream.
- **On the container's node the store comes first, and then the container from the store's cursor** (`read_from`), so a
  log that started long ago is read once from the store, and a log past the store's cap goes on in the container.
- **A position holds in both places.** It has the number of the next stored line and the runtime's cursor: `5.100:2`. On
  the container's node a reader goes on from the cursor, elsewhere at the number. It drops no stored line by the cursor:
  a count of lines in one second does not tell which of them came before that number. A line in the middle of the store
  has no cursor (`5.`). A live tail does not know the number (`.100:2`), so the store then looks for the line by its
  second and count. The text is opaque to a client.
- **The cursor in a position starts one second of the log earlier** than the runtime's own. Docker keeps stdout and
  stderr apart, so a line can come after one with a later time. A cursor at the later second drops it; one that starts
  at the second before counts it. So `a@100, b@101, late@100, c@101` gives `4.100:4` after `c`, where the runtime has
  `101:2` or `101:1`, as it began to read before or after `b`. Until the log has two seconds, the cursor starts at its
  first line. There are two exceptions: a position from a live `tail` starts at the earliest second of that tail, and
  the first position after the stored lines at the store's cursor. A line that is stamped earlier than where the cursor
  starts is lost, as for every reader of a runtime's cursor. With one second to spare that takes a new connection or a
  new page. In the two exceptions it does not, as the reader goes on in the container from that cursor at once, and a
  few milliseconds are enough: with `a@100.500, b@101.000` and `tail=1`, a later `late@100.990, c@101.200` gives `b, c`.
- **In a busy second one more read finds the place.** When more than 500 lines are skipped, only the last of them is
  read again. Once the log has a later second, a read up to the last line of the second before it gives the count there.
- **One request reads a part.** A page does at most 10 reads of up to 1000 lines, those that are read again included,
  and in a busy second as many to find the place. The exception is a position without a number, from a live tail: a node
  without the container searches the stored log for it from the first line, in each request until a page has given it a
  number. That is 30 reads for 30,000 lines. A node whose store does not have the lines before a position reads them
  again from the container and drops them. When that takes more, the page is empty and its `next` says how many are
  left: `5-95.100:2` is line 5, and 95 lines to drop.
- **A `tail` waits only for a log.** Before the container is made there is nothing to be the last lines of, so the
  stream then gives the log from its first line. The event `source` has the position from which the log goes on when no
  line follows at once, and is its `id`: a client that is cut off before its first line goes on from there, and does not
  ask for the last lines a second time.
- **A store that drops lines says which**, with `OutputStore::keeps`. A live reader raises the number only for a line
  that the store keeps. Without a number, the position then also has the count of the kept lines (`~100:1.100:2`). It
  gives a closure, so that a store that wraps another asks both rules, as the store of agent runs does.
- **`logs_tail` on the runtime** gives the last lines with their cursors. The stored log cannot, when it reached its
  cap. Its default pages the log from the start, so a runtime of a host goes on working.
- **32 streams follow at once**, for each host of the routes; the ones after them ask the container for new lines every
  2 seconds, as a node without the container asks the store.
- **`end` is the only end of the log.** A stream that stops without it was cut, or its node stopped. A client connects
  again after the last `id`, also at another node. The streams of a node end once it has stopped.
- **A job whose actor is gone** still shows its stored log, when the host named its type: the prefix and the key give
  the name. It is a `404` only when nothing is stored.
- **What is missing is said.** `cut` is true when the store stopped at its cap, when the job has ended and this node has
  nothing of the lines after the reader's position, and when the end of the job says that its log was not stored whole:
  the container went missing, the outputs were not collected, or the actor has no store and only an archiver filled this
  one. A `tail` then comes from the end of the job. A job whose actor is gone has no end to say anything, so its log is
  always `cut` on the last page and at the end of a stream; a page with a `next` is never `cut`.
- **One reader for both.** The loop of the transcript moved to `cicada-containers`, in a module that is public for
  `cicada-agents` alone. The transcript's route and its `seq` stay as they are.
- **Scopes** are `read` and `worker`, as for one job. A log holds what the program printed.

Not taken: a cursor of the runtime alone, as a store cannot find a line by it when it drops lines; the pin as the place,
as two nodes can share a Docker and an unpinned job can run elsewhere; a proxy from node to node, as nodes do not know
each other's addresses.

## Consequences

- An unpinned container that runs on another machine now gives its transcript from the store, where a reader followed a
  container that was not there. A pinned one is followed by every node that reaches its Docker.
- A store of a host that drops lines must implement `keeps`, or a reader that goes from the container to the store loses
  lines. One that keeps every line has nothing to do.
- A node that does not reach the container is behind by the archiver's interval and the reader's, about 4 seconds.
- Where nothing archives the log and the container runs elsewhere, there is nothing to show until the end.
- A late line can be off by one in two rare cases. An archiver that stops between a line and its late one loses the late
  one, as it goes on from the runtime's cursor. A live reader counts it, so its number is one ahead of the store, and a
  reader that then changes nodes misses one stored line. And with a store that drops lines, a position from a live tail
  can repeat one line on another node.
- The size of a position is not fixed, and its form may change: a client keeps it and does not take it apart.
