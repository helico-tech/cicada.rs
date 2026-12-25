//! Cicada: durable actors on a shared transactional SQL store. This is the one crate a project depends on (ADR 0123).
//!
//! The root is the core: how to define an actor type ([`Actor`]), the node that runs it ([`ActorSystem`]) and the
//! stores. The other parts are modules, each behind a feature:
//!
//! | Feature | Module | What |
//! | --- | --- | --- |
//! | `macros`, on by default | the root | The attributes `actor_ref`, `message` and `state` |
//! | `sqlite`, `postgres` | [`store`] | The stores, also for `app` |
//! | `app`, `tui` | `app` | `App`: a set of actors as a binary; its terminal UI |
//! | `actors` | `actors` | The ready-made actors and durable flows |
//! | `containers`, `docker`, `objects`, `objects-aws`, `objects-azure` | `containers` | Containers, on Docker; an object store for their outputs |
//! | `agents` | `agents` | Agents that run in containers |
//! | `client` | `client` | The typed HTTP client |
//! | `axum` | `axum` | The HTTP API as routers: the crate `cicada-axum`, not `axum` itself |
//! | `otel` | `otel` | The OpenTelemetry observer |
//! | `test` | `test` | `TestActors`, a fake actor and contract snapshots; `FakeRuntime` in `containers` |
//!
//! A feature turns on what it needs: `docker` alone gives containers and flows. [`serde`] and [`schemars`] are the
//! versions Cicada uses, so a type made with the macros needs no line of its own for them.

#[doc(inline)]
pub use cicada_core::*;

// Modules, not `pub use cicada_actors as actors`: the compiler would then name `cicada::cicada_actors::Flow`.

/// Ready-made actors and durable [flows](cicada_actors::Flow): the crate [`cicada_actors`].
#[cfg(feature = "actors")]
pub mod actors {
    pub use cicada_actors::*;
}

/// Agents that run in containers: the crate [`cicada_agents`].
#[cfg(feature = "agents")]
pub mod agents {
    pub use cicada_agents::*;
}

/// A set of actors as a binary, with [`App`](cicada_app::App): the crate [`cicada_app`].
#[cfg(feature = "app")]
pub mod app {
    pub use cicada_app::*;
}

/// The HTTP API as axum routers: the crate [`cicada_axum`], not `axum` itself.
#[cfg(feature = "axum")]
pub mod axum {
    pub use cicada_axum::*;
}

/// The typed HTTP client: the crate [`cicada_client`].
#[cfg(feature = "client")]
pub mod client {
    pub use cicada_client::*;
}

/// Containers, their runtimes and the container actor: the crate [`cicada_containers`].
#[cfg(feature = "containers")]
pub mod containers {
    pub use cicada_containers::*;
}

/// The OpenTelemetry observer: the crate [`cicada_otel`].
#[cfg(feature = "otel")]
pub mod otel {
    pub use cicada_otel::*;
}

/// Tests on virtual time, with [`TestActors`](cicada_test::TestActors): the crate [`cicada_test`].
#[cfg(feature = "test")]
pub mod test {
    pub use cicada_test::*;
}
