//! A `worker` token that is limited to actor types (ADR 0146): the words `hosts=` and `calls=` of its line, the rule of
//! each route, and the checks of what a request and the report of a turn name.
//!
//! The token check of `App` asks [`TypeLimit::check`] before a handler runs and puts the limit into the extensions of
//! the request. A route whose body names the types is checked by its handler, which finds the limit there. A route
//! without a rule in [`RULES`] is closed.

use std::fmt::Display;
use std::sync::Arc;

use axum::extract::Request;
use axum::http::{Method, StatusCode, Uri};
use cicada::address::TypeName;
use cicada::api::flows::FlowRunInclude;
use cicada::api::problem_types;
use cicada::runtime::TurnEffects;
use cicada::{ActorAddress, ActorSystem, OpError, WatchTarget};
use serde_json::Value;

use crate::problem::ApiProblem;
use crate::request::{self, Params};
use crate::scopes::RouteScopes;

/// What a limited token needs on a route. Each text is the path before `{type}/{key}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// Nothing more: the answer holds no data of an actor.
    Open,
    /// It calls the type in the path.
    Calls(&'static str),
    /// It calls the flow in the path, and hosts it to read what each step gave.
    FlowRun(&'static str),
    /// It calls the type in the path, and does not host it. The second text says what the route does with an actor of
    /// the type.
    OfOthers(&'static str, &'static str),
    /// The handler checks the types that the path or the body names.
    Handler,
    /// No limited token gets here.
    Closed,
}

const READ_CONTAINER: Rule = Rule::OfOthers("/containers/", "read a container");
const READ_RUN: Rule = Rule::OfOthers("/agent-runs/", "read an agent run");

/// The rule of each route, by its method and its whole template. A route that is not here is [`Rule::Closed`].
const RULES: [(Method, &str, Rule); 25] = [
    (Method::GET, "/openapi.json", Rule::Open),
    (Method::GET, "/node", Rule::Open),
    (Method::GET, "/types", Rule::Open),
    (Method::GET, "/types/{name}", Rule::Open),
    (Method::GET, "/flows/types", Rule::Open),
    (Method::PUT, "/types/{name}", Rule::Handler),
    (Method::POST, "/leases", Rule::Handler),
    (Method::POST, "/leases/renew", Rule::Handler),
    (Method::POST, "/leases/release", Rule::Handler),
    (Method::POST, "/leases/complete", Rule::Handler),
    (Method::PUT, "/watches", Rule::Handler),
    (Method::PUT, "/actors/{type}/{key}", Rule::Handler),
    (Method::POST, "/actors/{type}/{key}/messages", Rule::Calls("/actors/")),
    (Method::GET, "/flows/{type}/{key}", Rule::FlowRun("/flows/")),
    (Method::PUT, "/flows/{type}/{key}", Rule::Calls("/flows/")),
    (Method::POST, "/flows/{type}/{key}/signals", Rule::Calls("/flows/")),
    (Method::POST, "/flows/{type}/{key}/cancel", Rule::Calls("/flows/")),
    (Method::POST, "/flows/{type}/{key}/retry", Rule::Calls("/flows/")),
    (Method::GET, "/containers/{type}/{key}", READ_CONTAINER),
    (Method::GET, "/containers/{type}/{key}/log", READ_CONTAINER),
    (Method::GET, "/containers/{type}/{key}/log/stream", READ_CONTAINER),
    (Method::GET, "/agent-runs/{type}/{key}/transcript", READ_RUN),
    (Method::GET, "/agent-runs/{type}/{key}/files", READ_RUN),
    (Method::GET, "/agent-runs/{type}/{key}/files/content", READ_RUN),
    (Method::POST, "/agent-runs/{type}/{key}/stop", Rule::OfOthers("/agent-runs/", "stop an agent run")),
];

impl Rule {
    /// The rule of the route `method template`.
    pub(crate) fn of(method: &Method, template: &str) -> Self {
        let known = RULES.iter().find(|(m, route, _)| m == method && *route == template);
        known.map_or(Self::Closed, |(.., rule)| *rule)
    }
}

/// Why the words of a line are no limit. It quotes nothing, as a word can be a token in the wrong place.
const NO_WORD: &str = "after the name come only `hosts=TYPE` or `hosts=PREFIX.*`, and `calls=TYPE`";

/// The types that a token hosts by one word.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Hosted {
    /// This type.
    Type(TypeName),
    /// Every type below this one, which is not one of them: `shop.*` is `shop.order`, and not `shop`.
    Below(TypeName),
}

impl Hosted {
    fn parse(text: &str) -> Option<Self> {
        let (name, kind): (_, fn(TypeName) -> Self) = match text.strip_suffix(".*") {
            Some(name) => (name, Self::Below),
            None => (text, Self::Type),
        };
        TypeName::parse(name).ok().map(kind)
    }

    fn has(&self, name: &TypeName) -> bool {
        match self {
            Self::Type(hosted) => hosted == name,
            Self::Below(above) => is_below(name, above),
        }
    }
}

/// Whether `name` is `above`, a dot and more.
fn is_below(name: &TypeName, above: &TypeName) -> bool {
    name.as_str().strip_prefix(above.as_str()).is_some_and(|rest| rest.starts_with('.'))
}

/// The types that a `worker` token is limited to. Hosting a type includes calling it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeLimit {
    /// The token as a refusal names it.
    token: String,
    /// The words of its line, as a refusal quotes them.
    words: String,
    hosts: Vec<Hosted>,
    calls: Vec<TypeName>,
}

/// Why an actor may not be created with a state.
pub(crate) enum NotNew {
    /// Its type is not registered, so nothing tells what a new state of it is.
    NoSuchType,
    /// The state holds more than a caller gives.
    Refused(String),
}

impl TypeLimit {
    /// The limit in the `words` that follow the name on the line of a token, here `name`; `None` without words. The
    /// error quotes nothing.
    pub fn parse(name: Option<&str>, words: &[&str]) -> Result<Option<Self>, &'static str> {
        let (mut hosts, mut calls) = (Vec::new(), Vec::new());
        for word in words {
            match word.split_once('=') {
                Some(("hosts", hosted)) => {
                    hosts.push(
                        Hosted::parse(hosted).ok_or("`hosts=` takes one type, or `PREFIX.*` for those below it")?,
                    );
                }
                Some(("calls", called)) => {
                    let whole = "`calls=` takes one type by its whole name, without `*`";
                    calls.push(TypeName::parse(called).map_err(|_| whole)?);
                }
                _ => return Err(NO_WORD),
            }
        }
        let token = name.map_or_else(|| "this token".to_owned(), |name| format!("the token {name}"));
        Ok((!words.is_empty()).then(|| Self { token, words: words.join(" "), hosts, calls }))
    }

    /// The limit of the token that sent `request`, when it has one.
    pub(crate) fn of(request: &Request) -> Option<Arc<Self>> {
        request.extensions().get().cloned()
    }

    fn hosts(&self, name: &TypeName) -> bool {
        self.hosts.iter().any(|hosted| hosted.has(name))
    }

    fn calls(&self, name: &TypeName) -> bool {
        self.calls.contains(name) || self.hosts(name)
    }

    /// Whether the failures under `target` are all of types that the token may watch.
    fn watches(&self, target: &WatchTarget) -> bool {
        match target {
            WatchTarget::Actor(actor) => self.calls(actor.type_name()),
            // The prefix `shop.a` is the type `shop.a` and every one below it.
            WatchTarget::Types(prefix) => self.hosts.iter().any(|hosted| match hosted {
                Hosted::Type(_) => false,
                Hosted::Below(above) => is_below(prefix, above) || (above == prefix && self.hosts(prefix)),
            }),
            WatchTarget::Every => false,
        }
    }

    /// The text of a refusal. `what` holds only names that were parsed: it can be saved as the reason of a failure.
    fn refusal(&self, what: impl Display) -> String {
        format!("{} may not {what}; its line has {}", self.token, self.words)
    }

    /// Whether the token gets to the route that `matched` is the template of, as far as `uri` tells it. `scopes` are
    /// those of the routes that the check wraps. A `HEAD` takes what its `GET` takes.
    pub fn check(
        &self,
        scopes: &RouteScopes,
        method: &Method,
        matched: Option<&str>,
        uri: &Uri,
    ) -> Result<(), ApiProblem> {
        match scopes.rule(method, matched) {
            Rule::Open | Rule::Handler => Ok(()),
            Rule::Calls(root) => self.may_call(request::address(uri, root)?.type_name()),
            Rule::FlowRun(root) => {
                let run = request::address(uri, root)?;
                self.may_call(run.type_name())?;
                let params = Params::of(uri)?;
                if params.all("include").any(|part| part == FlowRunInclude::Results.name()) {
                    self.need(self.hosts(run.type_name()), || {
                        format!("read the results of the steps of {}, which it does not host", run.type_name())
                    })?;
                }
                Ok(())
            }
            Rule::OfOthers(root, what) => {
                let actor = request::address(uri, root)?;
                self.may_call(actor.type_name())?;
                self.need(!self.hosts(actor.type_name()), || format!("{what} of {}, which it hosts", actor.type_name()))
            }
            Rule::Closed => Err(forbidden(self.refusal("use this route"))),
        }
    }

    fn need<T: Display>(&self, allowed: bool, what: impl FnOnce() -> T) -> Result<(), ApiProblem> {
        if allowed { Ok(()) } else { Err(forbidden(self.refusal(what()))) }
    }

    fn may_call(&self, name: &TypeName) -> Result<(), ApiProblem> {
        self.need(self.calls(name), || format!("call {name}"))
    }

    /// A refusal unless the token hosts the type `name`.
    pub(crate) fn may_host(&self, name: &TypeName) -> Result<(), ApiProblem> {
        self.need(self.hosts(name), || format!("host {name}"))
    }

    /// A refusal unless the token may set a watch of `watcher` on `target`.
    pub(crate) fn may_watch(&self, target: &WatchTarget, watcher: &ActorAddress) -> Result<(), ApiProblem> {
        self.may_host(watcher.type_name())?;
        self.need(self.watches(target), || format!("watch {target}"))
    }

    /// Whether the token may create `address` with `state`: a flow run and a container job that it does not host start
    /// new, with what the caller asks and nothing that a turn would save.
    pub(crate) async fn may_create(
        &self,
        system: &ActorSystem,
        address: &ActorAddress,
        state: &Value,
    ) -> Result<Result<(), NotNew>, OpError> {
        let name = address.type_name();
        if !self.calls(name) {
            return Ok(Err(NotNew::Refused(self.refusal(format_args!("call {name}")))));
        }
        if self.hosts(name) {
            return Ok(Ok(()));
        }
        let types = system.types().await?;
        let Some(registered) = types.iter().find(|registered| registered.name() == name) else {
            return Ok(Err(NotNew::NoSuchType));
        };
        let flow = registered.contract.is_flow();
        if flow && !is_new(state, "input", &[("status", "running")]) {
            let what = format_args!("start {name}, which it does not host, with more than its input");
            return Ok(Err(NotNew::Refused(self.refusal(what))));
        }
        // `Containers::run_as` creates its job with the goal to run.
        let job = registered.contract.is_container_job();
        if job && !is_new(state, "request", &[("phase", "new"), ("goal", "run")]) {
            let what = format_args!("start {name}, which it does not host, with more than its request");
            return Ok(Err(NotNew::Refused(self.refusal(what))));
        }
        Ok(Ok(()))
    }

    /// Why a turn may not have `effects`, when it may not. Its cancels are free, as a store finds only messages to the
    /// leased actor for them, and so is the end of a watch, whose watcher is that actor.
    pub(crate) async fn refuses(&self, system: &ActorSystem, effects: &TurnEffects) -> Result<Option<String>, OpError> {
        let TurnEffects { watches, creates, sends, cancels: _, controls } = effects;
        if let Some(send) = sends.iter().find(|send| !self.calls(send.to.type_name())) {
            return Ok(Some(self.refusal(format_args!("call {}", send.to.type_name()))));
        }
        if let Some(watch) = watches.iter().find(|watch| watch.set && !self.watches(&watch.target)) {
            return Ok(Some(self.refusal(format_args!("watch {}", watch.target))));
        }
        if let Some(control) = controls.iter().find(|control| !self.hosts(control.actor.type_name())) {
            return Ok(Some(
                self.refusal(format_args!("pause, resume, purge or delete {}, which it does not host", control.actor)),
            ));
        }
        for create in creates {
            match self.may_create(system, &create.address, &create.state).await? {
                Ok(()) => {}
                Err(NotNew::Refused(why)) => return Ok(Some(why)),
                Err(NotNew::NoSuchType) => {
                    return Ok(Some(format!("Create of {}: its type is not registered", create.address)));
                }
            }
        }
        Ok(None)
    }
}

/// Whether `state` is one that nothing ran on yet: besides its field `given` it has only fields that are empty, and
/// those of `first` with that value.
fn is_new(state: &Value, given: &str, first: &[(&str, &str)]) -> bool {
    let is_empty = |value: &Value| match value {
        Value::Null | Value::Bool(false) => true,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::Array(items) => items.is_empty(),
        _ => false,
    };
    let is_first = |name: &str, value: &Value| first.iter().any(|(field, text)| *field == name && value == text);
    state.as_object().is_some_and(|fields| {
        fields.iter().all(|(name, value)| name == given || is_empty(value) || is_first(name, value))
    })
}

/// The `403` of a refusal.
pub(crate) fn forbidden(why: String) -> ApiProblem {
    ApiProblem::new(StatusCode::FORBIDDEN, problem_types::FORBIDDEN, "Forbidden", why)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn limit(words: &str) -> TypeLimit {
        TypeLimit::parse(Some("shop"), &words.split(' ').collect::<Vec<_>>()).unwrap().unwrap()
    }

    fn name(name: &str) -> TypeName {
        TypeName::parse(name).unwrap()
    }

    #[test]
    fn a_word_names_one_type_or_those_below_a_prefix() {
        let limit = limit("hosts=shop.* hosts=crm calls=cicada.agent-run");
        for (named, hosts, calls) in [
            ("shop.order", true, true),
            ("shop.order.line", true, true),
            ("shop", false, false),
            ("shopping.cart", false, false),
            ("crm", true, true),
            ("crm.report", false, false),
            ("cicada.agent-run", false, true),
            ("cicada.agent-run.door", false, false),
        ] {
            assert_eq!((limit.hosts(&name(named)), limit.calls(&name(named))), (hosts, calls), "{named}");
        }
        assert_eq!(
            limit.may_host(&name("a")).unwrap_err().detail,
            "the token shop may not host a; its line has hosts=shop.* hosts=crm calls=cicada.agent-run"
        );
        let unnamed = TypeLimit::parse(None, &["calls=a"]).unwrap().unwrap();
        assert_eq!(unnamed.may_call(&name("b")).unwrap_err().detail, "this token may not call b; its line has calls=a");
        unnamed.may_host(&name("a")).unwrap_err();
    }

    #[test]
    fn no_words_are_no_limit_and_a_wrong_word_is_not_quoted() {
        assert_eq!(TypeLimit::parse(Some("shop"), &[]), Ok(None));
        for word in [
            "s3cret",
            "s3cret=a",
            "Hosts=s3cret",
            "hosts=",
            "calls=",
            "hosts=*",
            "hosts=.*",
            "hosts=s3cret*",
            "hosts=s3cret.*.*",
            "hosts=S3cret",
            "hosts=s3cret,b",
            "calls=*",
            "calls=s3cret.*",
            "calls=s3cret/a",
        ] {
            let why = TypeLimit::parse(Some("shop"), &["calls=a", word]).unwrap_err();
            assert!(why.contains('`') && !why.contains("s3cret"), "{word}: {why}");
        }
    }

    /// A prefix also matches the types below it, so it must lie in one that is hosted with `.*`.
    #[test]
    fn a_watch_is_on_an_actor_of_a_called_type_or_inside_a_hosted_prefix() {
        let watches = |words: &str, target: &str| limit(words).watches(&WatchTarget::parse(target).unwrap());
        for target in ["shop.order/a", "crm.report/a", "shop.order", "shop.order.line"] {
            assert!(watches("hosts=shop.* calls=crm.report", target), "{target}");
        }
        for target in ["*", "shop", "shop/a", "shopping", "crm.report", "crm.report.door/a", "crm"] {
            assert!(!watches("hosts=shop.* calls=crm.report", target), "{target}");
        }
        assert!(!watches("hosts=shop.order", "shop.order"), "it is the types below shop.order too");
        assert!(watches("hosts=shop hosts=shop.*", "shop"));
    }

    #[test]
    fn a_new_state_has_what_the_caller_gives_and_nothing_saved() {
        let is_new = |state: Value| is_new(&state, "input", &[("status", "running")]);
        assert!(is_new(json!({"input": {"a": [1]}})));
        assert!(is_new(
            json!({"input": 1, "status": "running", "journal": [], "armed": null, "rerun": false, "tries": 0})
        ));
        for state in [
            json!({"input": 1, "status": "done"}),
            json!({"input": 1, "journal": [1]}),
            json!({"input": 1, "tries": 1}),
            json!({"input": 1, "rerun": true}),
            json!({"input": 1, "failure": ""}),
            json!({"input": 1, "output": {}}),
            json!([]),
            json!("running"),
        ] {
            assert!(!is_new(state.clone()), "{state}");
        }
    }

    /// A route of a host that only ends like one of Cicada's has no rule, and neither has one under a prefix of its
    /// own.
    #[test]
    fn a_route_has_the_rule_of_its_whole_template() {
        let api = RouteScopes::of(&crate::openapi_document());
        assert_eq!(api.rule(&Method::GET, Some("/node")), Rule::Open);
        assert_eq!(api.rule(&Method::HEAD, Some("/api/types")), Rule::Open, "the API under a prefix");
        assert_eq!(api.rule(&Method::POST, Some("/actors/{type}/{key}/messages")), Rule::Calls("/actors/"));
        assert_eq!(api.rule(&Method::GET, Some("/actors/{type}/{key}")), Rule::Closed);
        assert_eq!(api.rule(&Method::GET, None), Rule::Closed);
        let of = |paths: &[&str]| {
            let paths: serde_json::Map<_, _> =
                paths.iter().map(|path| ((*path).to_owned(), json!({"get": {}}))).collect();
            RouteScopes::of(&json!({"paths": paths}))
        };
        assert_eq!(of(&["/x/node"]).rule(&Method::GET, Some("/x/node")), Rule::Closed);
        assert_eq!(of(&["/x/node", "/node"]).rule(&Method::GET, Some("/x/node")), Rule::Closed);
        assert_eq!(of(&["/node"]).rule(&Method::GET, Some("/x/node")), Rule::Open, "nested by the host's own layer");
    }
}
