//! Routes that carry their OpenAPI document, and the one document a node serves of all of them (ADR 0125). The crates
//! with routes do not know each other, so the documents are merged as JSON.

use std::collections::BTreeSet;
use std::fmt;

use axum::Router;
use axum::http::Method;
use serde_json::{Map, Value, json};

use crate::scopes::{RouteScopes, Scope, security};

/// The methods of an OpenAPI path item; its other keys are not operations.
const METHODS: [&str; 8] = ["get", "put", "post", "delete", "options", "head", "patch", "trace"];

/// Where the schemas of a document are, as a reference names them.
const SCHEMAS: &str = "#/components/schemas/";

/// A router with the OpenAPI document of its routes, which a node merges into the one it serves at `GET /openapi.json`.
/// `App::routes` takes it, and [`actor_api_documenting`](crate::actor_api_documenting) for a host without `App`.
///
/// A plain [`Router`] turns into one without a document: its routes work, are in no document and need an `operator`
/// token. The other way, it turns into a [`Router`] for [`Router::merge`], and then loses its document, and with it the
/// scopes of its routes. So give it a call of `App::routes` of its own, and use [`nest`](Self::nest) for a prefix.
#[derive(Debug, Clone)]
pub struct ApiRoutes {
    router: Router,
    document: Value,
}

impl ApiRoutes {
    /// `router` with the OpenAPI 3.1 `document` of its routes, of which the `paths` and `components` count.
    ///
    /// The `security` of an operation is the token it needs: `[{"bearer": ["read"]}]` for one that reads,
    /// `[{"bearer": ["worker"]}]`, `[{"bearer": ["operator"]}]`, or `[]` for none at all. Two in the list, such as
    /// `[{"bearer": ["read"]}, {"bearer": ["worker"]}]`, take either; `operator` is always enough. One without
    /// `security` needs an `operator` token, as does a route that is not in the document, also a `GET`. A route is
    /// found by its method and the end of its path, so leave none out whose path ends as that of a described one. A
    /// schema that nothing refers to is dropped.
    pub fn new(router: Router, document: Value) -> Self {
        Self { router, document: settled(document) }
    }

    /// These routes under `prefix`, such as `/v1`, as [`Router::nest`] does it, with their document and scopes. The
    /// document knows no parameter of the prefix.
    ///
    /// # Panics
    ///
    /// As [`Router::nest`], for a prefix that is empty, is `/` or does not start with one.
    pub fn nest(self, prefix: &str) -> Self {
        let Self { router, mut document } = self;
        let router = Router::new().nest(prefix, router);
        if let Some(paths) = document.get_mut("paths").and_then(Value::as_object_mut) {
            let nested = |path: String| match path.as_str() {
                "/" => prefix.to_owned(),
                path => format!("{}{path}", prefix.trim_end_matches('/')),
            };
            *paths = std::mem::take(paths).into_iter().map(|(path, item)| (nested(path), item)).collect();
        }
        Self { router, document }
    }

    /// The document of these routes alone; an empty object for a plain router.
    pub fn document(&self) -> &Value {
        &self.document
    }

    /// The scopes that reach each of these routes.
    pub fn scopes(&self) -> RouteScopes {
        RouteScopes::of(&self.document)
    }
}

impl From<Router> for ApiRoutes {
    fn from(router: Router) -> Self {
        Self { router, document: json!({}) }
    }
}

impl From<ApiRoutes> for Router {
    fn from(routes: ApiRoutes) -> Self {
        routes.router
    }
}

/// Two parts of an API whose documents do not fit in one: both describe one route, or give one name, such as that of a
/// schema, to different things.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentClash(String);

impl fmt::Display for DocumentClash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DocumentClash {}

/// The operations of `document`, each with its method and path.
pub(crate) fn operations(document: &Value) -> impl Iterator<Item = (Method, &str, &Value)> {
    document["paths"].as_object().into_iter().flatten().flat_map(|(path, item)| {
        let operations = item.as_object().into_iter().flatten().filter(|(key, _)| METHODS.contains(&key.as_str()));
        operations.map(move |(key, operation)| (method(key), path.as_str(), operation))
    })
}

/// Calls `f` with each operation of `document`.
pub(crate) fn each_operation(document: &mut Value, mut f: impl FnMut(&mut Value)) {
    let items = document.get_mut("paths").and_then(Value::as_object_mut).into_iter().flat_map(Map::values_mut);
    for (_, operation) in items.filter_map(Value::as_object_mut).flatten().filter(|(key, _)| is_method(key)) {
        f(operation);
    }
}

fn is_method(key: &str) -> bool {
    METHODS.contains(&key)
}

fn method(key: &str) -> Method {
    Method::from_bytes(key.to_uppercase().as_bytes()).expect("a key of METHODS is an HTTP method")
}

/// `document` as a part of a merged one: every operation says its scopes, every schema is used, and none says what only
/// a schema on its own needs, as `schemars::schema_for!` writes it: its dialect, and its name as the title.
pub(crate) fn settled(mut document: Value) -> Value {
    each_operation(&mut document, |operation| {
        if let Some(operation) = operation.as_object_mut() {
            operation.entry("security").or_insert_with(|| security(&[Scope::Operator]));
        }
    });
    drop_unused_schemas(&mut document);
    let schemas = document.pointer_mut("/components/schemas").and_then(Value::as_object_mut);
    for (name, schema) in schemas.into_iter().flatten() {
        if let Some(schema) = schema.as_object_mut() {
            schema.shift_remove("$schema");
            if schema.get("title").is_some_and(|title| title == name) {
                schema.shift_remove("title");
            }
        }
    }
    document
}

/// Removes the schemas that nothing outside the schemas leads to. `aide` writes one for each type of a path and a query,
/// and refers to none of these; two crates would soon give one such name to different ones.
fn drop_unused_schemas(document: &mut Value) {
    let Some(Value::Object(mut schemas)) = document.pointer_mut("/components/schemas").map(Value::take) else { return };
    let mut used = BTreeSet::new();
    let mut open = Vec::new();
    schemas_named_in(document, &mut open);
    while let Some(name) = open.pop() {
        if let Some(schema) = schemas.get(&name).filter(|_| !used.contains(&name)) {
            schemas_named_in(schema, &mut open);
            used.insert(name);
        }
    }
    schemas.retain(|name, _| used.contains(name));
    document["components"]["schemas"] = Value::Object(schemas);
}

/// Adds the names of the schemas that `value` refers to, in a `$ref` or in the mapping of a discriminator.
fn schemas_named_in(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            names.extend(text.strip_prefix(SCHEMAS).and_then(|rest| rest.split('/').next()).map(str::to_owned));
        }
        Value::Array(items) => items.iter().for_each(|item| schemas_named_in(item, names)),
        Value::Object(fields) => fields.values().for_each(|field| schemas_named_in(field, names)),
        _ => {}
    }
}

/// `document` with the paths and components of `others`.
pub(crate) fn merged<'a>(
    document: &Value,
    others: impl IntoIterator<Item = &'a Value>,
) -> Result<Value, DocumentClash> {
    let mut merged = document.clone();
    for other in others {
        for (path, item) in entries(&other["paths"]) {
            for (key, value) in entries(item) {
                let known = &mut merged["paths"][path][key];
                if is_method(key) && !known.is_null() {
                    return Err(DocumentClash(format!("two parts of the API describe {} {path}", method(key))));
                }
                put(known, value.clone(), || format!("`{key}` of the path {path}"))?;
            }
        }
        for (section, components) in entries(&other["components"]) {
            for (name, component) in entries(components) {
                let known = &mut merged["components"][section][name];
                let mut component = component.clone();
                if section == "schemas" && name == "Problem" {
                    join_problem_types(known, &mut component);
                }
                put(known, component, || format!("`{name}` in components.{section}"))?;
            }
        }
    }
    Ok(merged)
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

/// Puts `value` where nothing is `known`; a clash when that is something else already.
fn put(known: &mut Value, value: Value, what: impl FnOnce() -> String) -> Result<(), DocumentClash> {
    if known.is_null() {
        *known = value;
    } else if *known != value {
        return Err(DocumentClash(format!("two parts of the API describe {} differently", what())));
    }
    Ok(())
}

/// Gives two schemas of `Problem` the problem types of both, which each part lists as examples of `type`, and the
/// description of `type` that is `known`. A host that answers with [`cicada::api::Problem`] has the schema as `schemars`
/// writes it, without the examples and the description that [`secure`](crate::routes::secure) adds.
fn join_problem_types(known: &mut Value, other: &mut Value) {
    let one = known.pointer_mut("/properties/type").and_then(Value::as_object_mut);
    let other = other.pointer_mut("/properties/type").and_then(Value::as_object_mut);
    let (Some(one), Some(other)) = (one, other) else { return };
    let types = |of: &Map<String, Value>| of.get("examples").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut all = types(one);
    all.extend(types(other).into_iter().filter(|new| !types(one).contains(new)));
    one.insert("examples".to_owned(), Value::Array(all));
    for key in ["examples", "description"] {
        match one.get(key) {
            Some(value) => other.insert(key.to_owned(), value.clone()),
            None => other.shift_remove(key),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(path: &str, components: Value) -> Value {
        json!({
            "paths": {path: {"get": {"security": [], "schema": {"$ref": "#/components/schemas/A"}}}},
            "components": components,
        })
    }

    #[test]
    fn paths_and_components_are_joined_and_an_equal_schema_is_one() {
        let one = part("/a", json!({"schemas": {"A": {"type": "string", "title": "a"}}}));
        let two =
            part("/b", json!({"schemas": {"A": {"title": "a", "type": "string"}, "B": {}}, "headers": {"H": {}}}));
        let both = merged(&one, [&two, &json!({})]).unwrap();
        assert_eq!(both["paths"].as_object().unwrap().keys().collect::<Vec<_>>(), ["/a", "/b"]);
        assert_eq!(
            both["components"],
            json!({"schemas": {"A": {"type": "string", "title": "a"}, "B": {}}, "headers": {"H": {}}})
        );
    }

    #[test]
    fn two_methods_of_one_path_are_joined_and_one_method_twice_is_a_clash() {
        let one = json!({"paths": {"/a": {"get": {"security": []}}}});
        let two = json!({"paths": {"/a": {"put": {"security": []}}}});
        let both = merged(&one, [&two]).unwrap();
        assert_eq!(both["paths"]["/a"], json!({"get": {"security": []}, "put": {"security": []}}));
        assert_eq!(merged(&one, [&one]).unwrap_err().to_string(), "two parts of the API describe GET /a");
    }

    #[test]
    fn one_name_with_two_contents_is_a_clash_that_names_it() {
        let one = part("/a", json!({"schemas": {"A": {"type": "string"}}}));
        let two = part("/b", json!({"schemas": {"A": {"type": "integer"}}}));
        let clash = merged(&one, [&two]).unwrap_err().to_string();
        assert_eq!(clash, "two parts of the API describe `A` in components.schemas differently");
    }

    #[test]
    fn the_problem_types_of_all_parts_are_listed_once() {
        let problem = |description: &str, types: Value| {
            let schema = json!({"description": description, "properties": {"type": {"examples": types}}});
            json!({"components": {"schemas": {"Problem": schema}}})
        };
        let both = merged(&problem("p", json!(["x", "y"])), [&problem("p", json!(["y", "z"]))]).unwrap();
        assert_eq!(both, problem("p", json!(["x", "y", "z"])));
        merged(&problem("p", json!(["x"])), [&problem("q", json!(["x"]))]).unwrap_err();
    }

    #[test]
    fn nested_routes_are_described_under_the_prefix_where_axum_serves_them() {
        let document = json!({"paths": {"/": {"get": {"security": []}}, "/a/{b}": {"get": {"security": []}}}});
        let routes = ApiRoutes::new(Router::new(), document);
        for (prefix, paths) in [("/v1", ["/v1", "/v1/a/{b}"]), ("/v1/", ["/v1/", "/v1/a/{b}"])] {
            let nested = routes.clone().nest(prefix);
            assert_eq!(operations(nested.document()).map(|(_, path, _)| path).collect::<Vec<_>>(), paths);
            assert_eq!(nested.scopes().needed(&Method::GET, Some(paths[1])), None);
        }
        assert_eq!(ApiRoutes::from(Router::new()).nest("/v1").document(), &json!({}));
    }

    #[test]
    fn a_part_loses_its_unused_schemas_and_gets_operator_where_it_states_no_scope() {
        let refer = |name: &str| json!({"$ref": format!("{SCHEMAS}{name}")});
        let routes = ApiRoutes::new(
            Router::new(),
            json!({
                "paths": {"/a": {"summary": "s", "get": {"schema": refer("Used")}, "put": {"security": []}}},
                "components": {"schemas": {
                    "Used": {"items": refer("Below")}, "Below": {"items": refer("Used")},
                    "Unused": {"items": refer("UnusedToo")}, "UnusedToo": {"items": refer("Used")},
                }},
            }),
        );
        let document = routes.document();
        let schemas = document["components"]["schemas"].as_object().unwrap();
        assert_eq!(schemas.keys().collect::<Vec<_>>(), ["Used", "Below"]);
        assert_eq!(document["paths"]["/a"]["get"]["security"], json!([{"bearer": ["operator"]}]));
        assert_eq!(document["paths"]["/a"]["put"]["security"], json!([]));
    }
}
