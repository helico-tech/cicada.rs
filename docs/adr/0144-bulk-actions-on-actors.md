# 0144. Pause, resume and delete many actors in one call

Date: 2026-12-27

## Status

Accepted (2026-12-27, task M17). Builds on [ADR 0015](0015-operator-actions.md), whose actions on one actor stay as they
are, and goes beside the pause of a type ([ADR 0140](0140-pause-a-type.md)). No guarantee, stored format or schema
changes.

## Context

To hold one tenant, or to clean up after a test, an operator listed the actors and acted on each in a call of its own. A
type cannot be removed while it has actors, and nothing emptied it.

## Decision

- **`POST /actors/bulk-pause`, `/bulk-resume` and `/bulk-delete`** act on at most 1000 actors per call and answer
  `{"affected": …, "more": …}`, as the bulk calls on messages do. They need the scope `operator`.
- **A body has `addresses`, or a filter of `prefix`, `labels` or both.** The filter means what it means in
  `GET /actors`, so that list shows what a call takes.
- **Nothing that is empty selects.** Both forms together, neither, an empty `prefix`, empty `labels` and an empty list of
  addresses are a `400`, and so is an unknown field. An empty prefix is refused beside labels too: a script that lost a
  value meant fewer actors than it now asks for. A `null` is refused in the same way: `{"prefix": "order/", "labels":
  null}` is a script that lost its labels, and would take every order.
- **A pause or a resume is one transaction.** It takes the first 1000 actors, in the order of their addresses, that do
  not have the flag yet, and locks them in that order. So each repeat goes on where the last one ended, and 1000 actors
  that are paused already never hide the rest.
- **A delete is one transaction per actor, with its descendants**, as `DELETE /actors/{type}/{key}` does it. A
  descendant goes with its ancestor, also when it does not match the filter. One that went that way is not counted. One
  transaction for the whole page would hold the locks of 1000 trees.
- **A delete stops after 5 seconds**, once it has deleted one actor, with `more: true`: a client waits 10 seconds by
  default. This holds for `addresses` too, as a repeat skips those that are gone.
- **A delete reads its filter once**, at the start of the call. An actor that somebody deletes and creates again under its
  address before the call comes to it goes too.
- **A delete that fails names the actor at which it stopped**, and how many went before it: `Actors deleted: 312. The
  delete of order/7 then failed: …`. Status and problem type are those of the failure of the store. In Rust it is
  `OpError::DeleteStopped`.
- **A resume wakes the nodes at once**, as the resume of one actor does.
- **`cicada delete actors` asks first**, with the filter, the number of actors and the server. A yes deletes the actors
  that it counted, by their addresses. An actor that was created since stays, unless it is a descendant of a counted one
  or was created again under a counted address. `--yes` skips the question and sends the filter. Without a terminal and
  without `--yes` it deletes nothing and fails.

## Consequences

- A call that changes more than 100 actors sends one `resync` in place of a hint per actor. Every projection then checks
  all its actors, and every change stream asks its reader to read again. To hold a whole type, its own pause costs one
  write.
- A bulk pause holds the actors that exist now. One that is created later runs.
- A delete that fails half way keeps what it did. A repeat with the same selection goes on, and stops at the same actor
  again as long as that one fails: a tree that is too large for one transaction holds up all that come after it. Remove
  its leaves first.
- A resume by filter also resumes actors that somebody paused by themselves: the flag does not say who set it.
- An older node answers `404` to the routes. It obeys the flags, which are those of a pause of one actor.

## Not chosen

- A flag such as `"all": true` for every actor: no task needs it, and it is one slip away from the loss of everything.
- A dry run in the API: `GET /actors` with the same filter is one.
- One transaction for a page of deletes: see above.
- The filter `paused` in the body: a pause and a resume skip by it anyway.
- A bulk purge of mailboxes: `POST /messages/bulk-cancel` with a prefix ends the waiting messages of many actors.
