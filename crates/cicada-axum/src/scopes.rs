//! The scope each route needs when a host checks tokens (ADR 0087). A route states it next to its description, and the
//! OpenAPI document carries it as the operation's `security`; [`RouteScopes`] is the table of it that `serve` checks.

use axum::http::Method;
use serde_json::{Value, json};

use crate::document::operations;

/// The security scheme of the document, whose scopes are those of [`Scope`].
pub(crate) const BEARER: &str = "bearer";

/// What a token may reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The routes that a worker or a program that starts work needs: those whose security names `worker`.
    Worker,
    /// Every route.
    Operator,
}

impl Scope {
    /// Its name in the document and in a line of tokens.
    pub fn name(self) -> &'static str {
        match self {
            Self::Worker => "worker",
            Self::Operator => "operator",
        }
    }
}

/// The `security` of an operation that needs `scope`; `None` is an open one.
pub(crate) fn security(scope: Option<Scope>) -> Value {
    scope.map_or_else(|| json!([]), |scope| json!([{BEARER: [scope.name()]}]))
}

/// The scope that `operation` states in its `security`: none for an empty list, and [`Scope::Operator`] when it has no
/// `security` or one that is not of this table.
pub(crate) fn scope_of(operation: &Value) -> Option<Scope> {
    match operation["security"].as_array() {
        Some(any) if any.is_empty() => None,
        Some(any) if any.contains(&json!({BEARER: [Scope::Worker.name()]})) => Some(Scope::Worker),
        _ => Some(Scope::Operator),
    }
}

/// The scopes of the routes of one [`ApiRoutes`](crate::ApiRoutes), read from its document. A host with a token check of
/// its own can split its tokens as `serve` does:
///
/// ```
/// # fn example(system: cicada::ActorSystem) {
/// use axum::http::Method;
/// use cicada_axum::{ApiConfig, Scope, actor_api_documenting};
///
/// let scopes = actor_api_documenting(system, ApiConfig::default(), &[]).unwrap().scopes();
/// assert_eq!(scopes.needed(&Method::GET, Some("/health")), None);
/// assert_eq!(scopes.needed(&Method::POST, Some("/leases")), Some(Scope::Worker));
/// assert_eq!(scopes.needed(&Method::GET, Some("/actors")), Some(Scope::Operator));
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct RouteScopes(Vec<(Method, String, Option<Scope>)>);

impl RouteScopes {
    pub(crate) fn of(document: &Value) -> Self {
        let scope = |(method, path, operation): (Method, &str, &Value)| (method, path.to_owned(), scope_of(operation));
        Self(operations(document).map(scope).collect())
    }

    /// The scope a request needs: `None` for an open route, and [`Scope::Operator`] for one that the document does not
    /// have. `matched` is the route template axum matched (`MatchedPath`), with any prefix a host nests the routes
    /// under; `None` is a request without a route. A `HEAD` is open where its `GET` is, and else needs
    /// [`Scope::Operator`].
    ///
    /// A template is found by its end, because of that prefix. A prefix and a short template can read as a longer one;
    /// the strictest scope of all that fit then counts, so a route never needs less than it states.
    pub fn needed(&self, method: &Method, matched: Option<&str>) -> Option<Scope> {
        let Some(matched) = matched else { return Some(Scope::Operator) };
        if *method == Method::HEAD {
            return self.needed(&Method::GET, Some(matched)).and(Some(Scope::Operator));
        }
        let fits = self.0.iter().filter(|(m, template, _)| m == method && matched.ends_with(template.as_str()));
        let strictest = |a: Option<Scope>, b: Option<Scope>| match (a, b) {
            (None, None) => None,
            (Some(Scope::Operator), _) | (_, Some(Scope::Operator)) => Some(Scope::Operator),
            _ => Some(Scope::Worker),
        };
        fits.map(|(.., scope)| *scope).reduce(strictest).unwrap_or(Some(Scope::Operator))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> RouteScopes {
        RouteScopes::of(&crate::openapi_document())
    }

    #[test]
    fn a_route_is_found_by_its_method_and_template_also_under_a_prefix() {
        let table = table();
        let needed = |method: Method, template: &str| table.needed(&method, Some(template));
        assert_eq!(needed(Method::GET, "/health"), None);
        assert_eq!(needed(Method::HEAD, "/health"), None);
        assert_eq!(needed(Method::HEAD, "/types"), Some(Scope::Operator), "only the open route takes a HEAD of less");
        assert_eq!(needed(Method::POST, "/leases"), Some(Scope::Worker));
        assert_eq!(needed(Method::POST, "/api/leases"), Some(Scope::Worker));
        assert_eq!(needed(Method::GET, "/leases"), Some(Scope::Operator), "the method must match");
        assert_eq!(needed(Method::DELETE, "/actors/{type}/{key}"), Some(Scope::Operator));
        assert_eq!(needed(Method::PUT, "/flows/{type}/{key}"), Some(Scope::Operator), "not a route of this crate");
        assert_eq!(table.needed(&Method::GET, None), Some(Scope::Operator));
    }

    /// The end of a template finds no other route: each has the scope it states, with and without a prefix.
    #[test]
    fn no_other_route_changes_the_scope_that_a_route_states() {
        let document = crate::openapi_document();
        let table = table();
        for (method, template, operation) in operations(&document) {
            let stated = scope_of(operation);
            assert_eq!(table.needed(&method, Some(template)), stated, "{method} {template}");
            assert_eq!(table.needed(&method, Some(&format!("/api{template}"))), stated, "{method} /api{template}");
        }
    }

    #[test]
    fn of_two_templates_that_fit_the_strictest_scope_counts() {
        let table = RouteScopes(vec![
            (Method::GET, "/b".to_owned(), Some(Scope::Operator)),
            (Method::GET, "/a/b".to_owned(), None),
            (Method::GET, "/c".to_owned(), None),
            (Method::GET, "/a/c".to_owned(), Some(Scope::Worker)),
        ]);
        assert_eq!(table.needed(&Method::GET, Some("/a/b")), Some(Scope::Operator));
        assert_eq!(table.needed(&Method::GET, Some("/a/c")), Some(Scope::Worker));
        assert_eq!(table.needed(&Method::GET, Some("/c")), None);
    }

    #[test]
    fn a_route_without_a_scope_of_this_table_needs_operator() {
        assert_eq!(scope_of(&json!({})), Some(Scope::Operator));
        assert_eq!(scope_of(&json!({"security": [{}]})), Some(Scope::Operator));
        assert_eq!(scope_of(&json!({"security": [{"bearer": ["admin"]}]})), Some(Scope::Operator));
        assert_eq!(scope_of(&json!({"security": [{"bearer": ["worker"], "key": []}]})), Some(Scope::Operator));
        assert_eq!(scope_of(&json!({"security": []})), None);
    }
}
