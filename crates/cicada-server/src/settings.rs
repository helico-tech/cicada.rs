//! The variables of the stock server besides those of `cicada-app`. A blank one counts as unset.

use anyhow::ensure;
use cicada::TypeName;
use cicada_app::Env;
use cicada_containers::ContainerSettings;
use sha2::{Digest, Sha256};

/// The variable of the token of each scope.
const TOKENS: [(&str, &str); 2] = [("operator", "CICADA_OPERATOR_TOKEN"), ("worker", "CICADA_WORKER_TOKEN")];

/// The shortest token that `serve` lets in: `cicada-app` refuses a shorter one at every request.
const MIN_TOKEN_CHARS: usize = 32;

/// The start of the containers' names unless `CICADA_CONTAINER_PREFIX` says otherwise.
const PREFIX: &str = "cicada-";

/// What `serve` says when it has no auth.
pub(crate) const AUTH_HELP: &str = "set CICADA_OPERATOR_TOKEN, and CICADA_WORKER_TOKEN for workers, each to a secret \
                                    text of at least 32 characters, such as `openssl rand -hex 32` prints";

/// What the help of `dev`, `serve` and `worker` says after their flags.
pub(crate) const NODE_HELP: &str = "\
Variables of this server, which have no flag:
  CICADA_FLOWS             The type names of flows, with commas, whose runs `get rows cicada.flow-runs` lists
                           [default: none, and no list]
  CICADA_CONTAINER_IMAGES  The images that may run, with commas: alpine:3, any tag of one (rust:*), everything below a
                           path (ghcr.io/acme/*), or none [default: every image]
  CICADA_CONTAINER_PREFIX  The start of the containers' names; another one for each server on one Docker
                           [default: cicada-]
  CICADA_OPERATOR_TOKEN    The bearer token for every route, at least 32 characters; only serve reads it
  CICADA_WORKER_TOKEN      The bearer token for what a worker needs, at least 32 characters; only serve reads it

Docker is found as the docker command finds it. dev reads the first three and none of the other CICADA_ variables.";

/// What a node of this server runs with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The flows whose runs the projection lists.
    pub flows: Vec<String>,
    /// The start of the containers' names, when it was given.
    pub prefix: Option<String>,
    /// The images that may run; `None`: every one.
    pub images: Option<Vec<String>>,
}

impl Settings {
    /// Reads the variables; an error names the one that cannot be used.
    pub(crate) fn from_env(env: &Env) -> Result<Self, String> {
        let flows = list(env, "CICADA_FLOWS");
        for flow in &flows {
            TypeName::parse(flow).map_err(|e| format!("CICADA_FLOWS: {e}"))?;
        }
        let images = match list(env, "CICADA_CONTAINER_IMAGES") {
            images if images.is_empty() => None,
            images if images == ["none"] => Some(Vec::new()),
            images => Some(images),
        };
        Ok(Self { flows, prefix: value(env, "CICADA_CONTAINER_PREFIX").map(str::to_owned), images })
    }

    /// The settings of the container job.
    pub(crate) fn containers(&self) -> Result<ContainerSettings, String> {
        let prefix = self.prefix.as_deref().unwrap_or(PREFIX);
        ContainerSettings::new(prefix).map_err(|e| format!("CICADA_CONTAINER_PREFIX: {e}"))
    }
}

/// Whether the token of a scope is set.
pub(crate) fn has_tokens(env: &Env) -> bool {
    TOKENS.iter().any(|(_, variable)| value(env, variable).is_some())
}

/// The lines of `App::tokens_with` for the tokens that are set. An error names a variable, never its text.
pub(crate) fn tokens(env: &Env) -> anyhow::Result<String> {
    let set: Vec<_> = TOKENS.iter().filter_map(|(scope, name)| Some((scope, name, value(env, name)?))).collect();
    for (_, name, token) in &set {
        ensure!(token.chars().count() >= MIN_TOKEN_CHARS, "{name}: a token has at least {MIN_TOKEN_CHARS} characters");
        let sendable = token.chars().all(|c| matches!(c, ' '..='~' | '\t'));
        ensure!(sendable, "{name}: a token is ASCII text, as no request can send another in its header");
    }
    if let [(.., operator), (.., worker)] = set[..] {
        ensure!(operator != worker, "CICADA_OPERATOR_TOKEN and CICADA_WORKER_TOKEN must differ");
    }
    let line = |(scope, _, token): &(&&str, &&str, &str)| {
        let digest = Sha256::digest(token.as_bytes());
        format!("{scope} sha256:{}\n", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
    };
    Ok(set.iter().map(line).collect())
}

/// The value of variable `name`, trimmed; `None` when it is unset or blank.
fn value<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
    env.get(name).map(|v| v.trim()).filter(|v| !v.is_empty())
}

/// The parts of variable `name` between commas, trimmed, without blank ones.
fn list(env: &Env, name: &str) -> Vec<String> {
    let parts = value(env, name).unwrap_or_default().split(',').map(str::trim);
    parts.filter(|part| !part.is_empty()).map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn a_blank_variable_is_an_unset_one() {
        let blank = env(&[("CICADA_FLOWS", " , "), ("CICADA_CONTAINER_IMAGES", ""), ("CICADA_CONTAINER_PREFIX", " ")]);
        assert_eq!(Settings::from_env(&blank), Ok(Settings::default()));
        assert_eq!(Settings::default().containers().unwrap().prefix, "cicada-");
        assert!(!has_tokens(&env(&[("CICADA_OPERATOR_TOKEN", " ")])));
    }

    #[test]
    fn lists_take_commas_and_none_allows_no_image() {
        let set = env(&[
            ("CICADA_FLOWS", "flows.onboarding, flows.offboarding,"),
            ("CICADA_CONTAINER_IMAGES", "alpine:3, ghcr.io/acme/*"),
            ("CICADA_CONTAINER_PREFIX", "ci-"),
        ]);
        let settings = Settings::from_env(&set).unwrap();
        assert_eq!(settings.flows, ["flows.onboarding", "flows.offboarding"]);
        assert_eq!(settings.images.as_ref().unwrap(), &["alpine:3", "ghcr.io/acme/*"]);
        assert_eq!(settings.containers().unwrap().prefix, "ci-");
        let none = Settings::from_env(&env(&[("CICADA_CONTAINER_IMAGES", "none")])).unwrap();
        assert_eq!(none.images, Some(Vec::new()));
    }

    #[test]
    fn a_variable_that_cannot_be_used_is_named() {
        let error = Settings::from_env(&env(&[("CICADA_FLOWS", "Not A Type")])).unwrap_err();
        assert!(error.starts_with("CICADA_FLOWS: "), "{error}");
        let settings = Settings::from_env(&env(&[("CICADA_CONTAINER_PREFIX", "-ci")])).unwrap();
        let error = settings.containers().unwrap_err();
        assert!(error.starts_with("CICADA_CONTAINER_PREFIX: "), "{error}");
        let args = ["cicada-server", "dev"].map(Into::into);
        let error = crate::app(&args, &env(&[("CICADA_CONTAINER_IMAGES", "al*ne")])).unwrap_err();
        assert!(error.starts_with("CICADA_CONTAINER_IMAGES: "), "{error}");
        let args = ["cicada-server", "get", "actors"].map(Into::into);
        assert!(crate::app(&args, &env(&[("CICADA_FLOWS", "Not A Type")])).is_ok(), "an operator command reads none");
    }

    #[test]
    fn tokens_become_lines_of_hashes_and_weak_ones_are_refused() {
        let (operator, worker) = ("o".repeat(32), "w".repeat(32));
        let both = env(&[("CICADA_OPERATOR_TOKEN", &operator), ("CICADA_WORKER_TOKEN", &worker)]);
        let lines = tokens(&both).unwrap();
        let scopes: Vec<_> = lines.lines().map(|line| line.split_once(" sha256:").unwrap()).collect();
        assert_eq!((scopes[0].0, scopes[1].0, scopes[0].1.len()), ("operator", "worker", 64));
        assert!(!lines.contains(&operator) && !lines.contains(&worker), "{lines}");

        let same = env(&[("CICADA_OPERATOR_TOKEN", &operator), ("CICADA_WORKER_TOKEN", &operator)]);
        assert!(tokens(&same).unwrap_err().to_string().contains("must differ"));
        let error = tokens(&env(&[("CICADA_WORKER_TOKEN", "hunter2")])).unwrap_err().to_string();
        assert!(error.starts_with("CICADA_WORKER_TOKEN: ") && !error.contains("hunter2"), "{error}");
        // No request could carry these: the node would start and answer each with a 401.
        for other in ["é", "\n"] {
            let unusable = format!("{operator}{other}{operator}");
            let error = tokens(&env(&[("CICADA_OPERATOR_TOKEN", &unusable)])).unwrap_err().to_string();
            assert!(error.starts_with("CICADA_OPERATOR_TOKEN: ") && !error.contains(&operator), "{error}");
        }
        let spaced = format!("{operator} {operator}");
        assert!(tokens(&env(&[("CICADA_OPERATOR_TOKEN", &spaced)])).is_ok(), "a header carries a space");
    }
}
