//! The scopes that reach each route when a host checks tokens (ADR 0087, ADR 0126). A route states them next to its
//! description, and the OpenAPI document carries them as the operation's `security`; [`RouteScopes`] is the table of
//! them that `serve` checks.

use axum::http::Method;
use serde_json::{Value, json};

use crate::document::operations;
use crate::limits::Rule;

/// The security scheme of the document, whose scopes are those of [`Scope`].
pub(crate) const BEARER: &str = "bearer";

pub use cicada::api::TokenScope as Scope;

/// The `security` of an operation that each of `scopes` is enough for; none is an open one.
pub(crate) fn security(scopes: &[Scope]) -> Value {
    scopes.iter().map(|scope| json!({BEARER: [scope.name()]})).collect()
}

/// The scopes that `operation` takes by its `security`: `None`, no token at all, for an empty list, else those it names
/// and [`Scope::Operator`], which is always enough. A `security` that is missing or not of this table names none.
pub(crate) fn scopes_of(operation: &Value) -> Option<Vec<Scope>> {
    let named = operation["security"].as_array();
    if named.is_some_and(Vec::is_empty) {
        return None;
    }
    let names = |scope: Scope| named.is_some_and(|any| any.contains(&json!({BEARER: [scope.name()]})));
    Some(Scope::ALL.into_iter().filter(|scope| *scope == Scope::Operator || names(*scope)).collect())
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
/// // Whether a token with the scopes `has` reaches a route.
/// let reaches = |has: &[Scope], method: Method, route: &str| {
///     scopes.needed(&method, Some(route)).is_none_or(|needed| needed.iter().any(|scope| has.contains(scope)))
/// };
/// assert!(reaches(&[], Method::GET, "/health"));
/// assert!(reaches(&[Scope::Read], Method::GET, "/actors"));
/// assert!(reaches(&[Scope::Read, Scope::Worker], Method::POST, "/leases"));
/// assert!(!reaches(&[Scope::Read, Scope::Worker], Method::DELETE, "/actors/{type}/{key}"));
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct RouteScopes(Vec<(Method, String, Option<Vec<Scope>>)>);

impl RouteScopes {
    pub(crate) fn of(document: &Value) -> Self {
        let scopes =
            |(method, path, operation): (Method, &str, &Value)| (method, path.to_owned(), scopes_of(operation));
        Self(operations(document).map(scopes).collect())
    }

    /// The scopes a request takes, of which a token needs one: `None` for an open route, and [`Scope::Operator`] alone
    /// for one that the document does not have. `matched` is the route template axum matched (`MatchedPath`), with any
    /// prefix a host nests the routes under; `None` is a request without a route. A `HEAD` takes what its `GET` takes.
    ///
    /// A template is found by its end, because of that prefix. A prefix and a short template can read as a longer one;
    /// only the scopes that all of them take then count, so a route never needs less than it states.
    pub fn needed(&self, method: &Method, matched: Option<&str>) -> Option<Vec<Scope>> {
        let method = if *method == Method::HEAD { &Method::GET } else { method };
        let fits = |(m, template, _): &&(Method, String, _)| {
            m == method && matched.is_some_and(|matched| matched.ends_with(template.as_str()))
        };
        let of_both = |a: Option<Vec<Scope>>, b: Option<Vec<Scope>>| match (a, b) {
            (None, one) | (one, None) => one,
            (Some(a), Some(b)) => Some(a.into_iter().filter(|scope| b.contains(scope)).collect()),
        };
        let stated = self.0.iter().filter(fits).map(|(.., scopes)| scopes.clone());
        stated.reduce(of_both).unwrap_or_else(|| Some(vec![Scope::Operator]))
    }

    /// The rule for a token that is limited to types, found as [`needed`](Self::needed) finds the scopes. A route of
    /// the document has the rule of its whole template, so one that only ends like a known route is closed, and so are
    /// two templates with other rules.
    pub(crate) fn rule(&self, method: &Method, matched: Option<&str>) -> Rule {
        let method = if *method == Method::HEAD { &Method::GET } else { method };
        let fits = self.0.iter().filter(|(m, template, _)| {
            m == method && matched.is_some_and(|matched| matched.ends_with(template.as_str()))
        });
        let rules = fits.map(|(_, template, _)| Rule::of(method, template));
        rules.reduce(|a, b| if a == b { a } else { Rule::Closed }).unwrap_or(Rule::Closed)
    }
}

#[cfg(test)]
mod tests {
    use Scope::{Operator, Read, Worker};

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
        for method in [Method::GET, Method::HEAD] {
            assert_eq!(
                needed(method.clone(), "/actors"),
                Some(vec![Read, Operator]),
                "a HEAD takes what its GET takes"
            );
            assert_eq!(needed(method, "/api/types"), Some(vec![Read, Worker, Operator]));
        }
        assert_eq!(needed(Method::POST, "/leases"), Some(vec![Worker, Operator]));
        assert_eq!(needed(Method::POST, "/api/leases"), Some(vec![Worker, Operator]));
        assert_eq!(needed(Method::GET, "/leases"), Some(vec![Operator]), "the method must match");
        assert_eq!(needed(Method::DELETE, "/actors/{type}/{key}"), Some(vec![Operator]));
        assert_eq!(needed(Method::PUT, "/flows/{type}/{key}"), Some(vec![Operator]), "not a route of this crate");
        assert_eq!(table.needed(&Method::GET, None), Some(vec![Operator]));
    }

    /// The end of a template finds no other route: each has the scopes it states, with and without a prefix.
    #[test]
    fn no_other_route_changes_the_scopes_that_a_route_states() {
        let document = crate::openapi_document();
        let table = table();
        for (method, template, operation) in operations(&document) {
            let stated = scopes_of(operation);
            assert_eq!(table.needed(&method, Some(template)), stated, "{method} {template}");
            assert_eq!(table.needed(&method, Some(&format!("/api{template}"))), stated, "{method} /api{template}");
        }
    }

    #[test]
    fn of_two_templates_that_fit_only_the_scopes_of_both_count() {
        let row =
            |template: &str, scopes: Option<&[Scope]>| (Method::GET, template.to_owned(), scopes.map(<[_]>::to_vec));
        let table = RouteScopes(vec![
            row("/b", Some(&[Operator])),
            row("/a/b", None),
            row("/c", None),
            row("/a/c", Some(&[Worker, Operator])),
            row("/d", Some(&[Read, Operator])),
            row("/a/d", Some(&[Worker, Operator])),
        ]);
        let needed = |template: &str| table.needed(&Method::GET, Some(template));
        assert_eq!(needed("/a/b"), Some(vec![Operator]));
        assert_eq!(needed("/a/c"), Some(vec![Worker, Operator]));
        assert_eq!(needed("/c"), None);
        assert_eq!(needed("/a/d"), Some(vec![Operator]));
    }

    #[test]
    fn a_route_without_a_scope_of_this_table_needs_operator() {
        for operation in [
            json!({}),
            json!({"security": [{}]}),
            json!({"security": [{"bearer": ["admin"]}]}),
            json!({"security": [{"bearer": ["worker"], "key": []}]}),
            json!({"security": [{"bearer": ["read", "worker"]}]}),
        ] {
            assert_eq!(scopes_of(&operation), Some(vec![Operator]), "{operation}");
        }
        assert_eq!(scopes_of(&json!({"security": []})), None);
        assert_eq!(scopes_of(&json!({"security": security(&[Read, Worker])})), Some(vec![Read, Worker, Operator]));
    }
}
