//! The scope each route needs when a host checks tokens (ADR 0087): one table for `serve`'s token check and the
//! `security` of the OpenAPI document, so the two cannot drift.

use axum::http::Method;

/// What a token may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The routes of [`WORKER_ROUTES`] and [`FLOW_ROUTES`].
    Worker,
    /// Every route.
    Operator,
}

/// The routes that need no token, by method and route template: the health check, also as `HEAD`, which axum answers
/// on a `GET` route.
pub const OPEN_ROUTES: [(Method, &str); 2] = [(Method::GET, "/health"), (Method::HEAD, "/health")];

/// The routes a `worker` token reaches, by method and route template: type registration, the four lease routes,
/// create, send and watch. An `operator` token reaches these and every other route.
pub const WORKER_ROUTES: [(Method, &str); 10] = [
    (Method::GET, "/types"),
    (Method::GET, "/types/{name}"),
    (Method::PUT, "/types/{name}"),
    (Method::POST, "/leases"),
    (Method::POST, "/leases/renew"),
    (Method::POST, "/leases/release"),
    (Method::POST, "/leases/complete"),
    (Method::PUT, "/actors/{type}/{key}"),
    (Method::POST, "/actors/{type}/{key}/messages"),
    (Method::PUT, "/watches"),
];

/// The routes of flow runs (ADR 0122), by method and route template, which a `worker` token reaches too: a worker may
/// create and send to any actor and leases turns with their state, so they give it nothing new. They are not on
/// [`actor_api`](crate::actor_api): `cicada_actors::flow_routes` serves them, and a host merges that.
pub const FLOW_ROUTES: [(Method, &str); 5] = [
    (Method::PUT, "/flows/{type}/{key}"),
    (Method::GET, "/flows/{type}/{key}"),
    (Method::POST, "/flows/{type}/{key}/signals"),
    (Method::POST, "/flows/{type}/{key}/cancel"),
    (Method::POST, "/flows/{type}/{key}/retry"),
];

/// The scope the route `method` `template` needs: `None` for an open route, [`Scope::Worker`] for a worker route
/// or one of [`FLOW_ROUTES`], and [`Scope::Operator`] for any other. `template` is the route template of the routers,
/// without a host's prefix.
pub fn route_scope(method: &Method, template: &str) -> Option<Scope> {
    let is = |routes: &[(Method, &str)]| routes.iter().any(|(m, t)| m == method && *t == template);
    if is(&OPEN_ROUTES) {
        None
    } else if is(&WORKER_ROUTES) || is(&FLOW_ROUTES) {
        Some(Scope::Worker)
    } else {
        Some(Scope::Operator)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_scope_matches_method_and_template_exactly() {
        assert_eq!(route_scope(&Method::GET, "/health"), None);
        assert_eq!(route_scope(&Method::HEAD, "/health"), None);
        assert_eq!(route_scope(&Method::POST, "/leases"), Some(Scope::Worker));
        assert_eq!(route_scope(&Method::GET, "/flows/{type}/{key}"), Some(Scope::Worker));
        assert_eq!(route_scope(&Method::DELETE, "/flows/{type}/{key}"), Some(Scope::Operator));
        assert_eq!(route_scope(&Method::GET, "/leases"), Some(Scope::Operator), "the method must match");
        assert_eq!(route_scope(&Method::POST, "/api/leases"), Some(Scope::Operator), "no prefix");
        assert_eq!(route_scope(&Method::DELETE, "/actors/{type}/{key}"), Some(Scope::Operator));
    }
}
