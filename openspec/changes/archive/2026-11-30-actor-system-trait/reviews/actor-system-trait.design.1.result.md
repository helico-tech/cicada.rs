Verdict: not yet

Blocking
1. The error kinds are defined only by the store's mapping (design.md decision 4, ADR 0086). `Fatal` has no meaning of its own, and the client's precedent clashes: `cicada-client/src/turns.rs` maps 500, 401, 403 and other 404s to `Fatal`, while the store maps `Corrupt` (HTTP 500) to `Unavailable`. `http-actor-system` must produce the same classes. Define each kind independent of the implementation now (it goes into rustdoc). For example: `Fatal` = this implementation cannot serve the caller at all. Also say where corrupt data goes.
2. The spec has no scenario for `NoSuchType`, `Unavailable` or `Fatal` (specs/app/spec.md, "Start-up code reaches the actors through one API"). Add at least an unregistered type -> `NoSuchType` and an unreachable store -> `Unavailable`. Retries over HTTP depend on that kind.

Notes
1. The store side calls the unchecked `create_actor_with`/`send_message`. The HTTP door also checks schemas (ADR 0026), so for types the node does not host, the HTTP side is stricter. Say so in the trait docs.
2. There will be two `SendReceipt` types (cicada, cicada_client) with the same fields. Derive the client's traits (`Debug, Clone, PartialEq, Eq`) so that `http-actor-system` can make the client's a re-export.
3. `ActorApi` sits next to `cicada_axum::actor_api()`, the HTTP router. Decision 1 does not weigh this.
4. HTTP fit checked: create -> `PUT /actors` (`created`), send -> `POST .../messages` (same receipt fields), watch -> `PUT /watches` (bool). `node_id`/`hosted_types` come from the worker (`WorkerConfig::worker_id`), and `store_node` is `None`. All six calls work with today's routes. The impl needs a wrapper (client + worker id + types), not a bare `impl for ActorClient`.
5. The builder also fixes `App::task`'s rustdoc example (`system.now()`, cicada-app lib.rs:236) and the HTTP refusal text (lib.rs:340).

Questions for the owner: none.

Not checked: no prototype of generic async inherent methods on `dyn ActorApi`; no tests or build run; `server-token-scopes` only from its proposal.
