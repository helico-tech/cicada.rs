//! The variables of the stock server besides those of `cicada-app`. A blank one counts as unset.

use anyhow::{anyhow, ensure};
use cicada_app::Env;
use cicada_axum::support::TypeLimit;
use cicada_containers::ContainerSettings;
use sha2::{Digest, Sha256};

/// The variable of the tokens of each scope.
const TOKENS: [(&str, &str); 3] =
    [("operator", "CICADA_OPERATOR_TOKEN"), ("read", "CICADA_READ_TOKEN"), ("worker", "CICADA_WORKER_TOKEN")];

/// The shortest token that `serve` lets in: `cicada-app` refuses a shorter one at every request.
const MIN_TOKEN_CHARS: usize = 32;

/// The longest name of a token that a line of `App::tokens` takes.
const MAX_NAME_CHARS: usize = 64;

/// The names that a line of `App::tokens` refuses, as the log uses them itself.
const NO_NAMES: [&str; 4] = ["unknown", "unnamed", "none", "host"];

/// The start of the containers' names unless `CICADA_CONTAINER_PREFIX` says otherwise.
const PREFIX: &str = "cicada-";

/// What `serve` says when it has no auth.
pub(crate) const AUTH_HELP: &str = "set CICADA_OPERATOR_TOKEN, CICADA_WORKER_TOKEN for workers and CICADA_READ_TOKEN \
                                    for who only looks, each to a secret text of at least 32 characters, such as \
                                    `openssl rand -hex 32` prints";

/// What the help of `dev`, `serve` and `worker` says after their flags.
pub(crate) const NODE_HELP: &str = "\
Variables of this server, which have no flag:
  CICADA_CONTAINER_IMAGES  The images that may run, with commas: alpine:3, any tag of one (rust:*), everything below a
                           path (ghcr.io/acme/*), or none [default: every image]
  CICADA_CONTAINER_PREFIX  The start of the containers' names; another one for each server on one Docker
                           [default: cicada-]
  CICADA_OUTPUTS           Where the logs and files of containers are kept: a folder, s3://bucket/prefix, or none
                           [default: none; in the image /data/outputs]
  CICADA_OUTPUTS_KEEP_DAYS How many days they are kept after their last change [default: 30]
  CICADA_AGENTS            The catalog of what agent runs may use, a TOML file; with it this server hosts them
                           [default: none, and no agent runs]
  CICADA_AGENTS_SECRETS    The folder with the secrets that the catalog names, one file for each
  CICADA_OPERATOR_TOKEN    The bearer tokens for every route
  CICADA_WORKER_TOKEN      The bearer tokens for what a worker, or a program that starts work, needs
  CICADA_READ_TOKEN        The bearer tokens for every route that reads, with all states and messages

A token has at least 32 characters, without a space, a comma or a colon. One variable takes several with commas, and
each may have a name for the log: vm1:TOKEN,vm2:TOKEN. A token for reading and for a worker is in both. Only serve reads
these.

A token for a worker may be limited to types of actors, with words after it: hosts=TYPE for a type that it runs, or
hosts=shop.* for those below shop, and calls=TYPE for one that it only starts and sends to. Repeat a word for more:
shop:TOKEN hosts=shop.* calls=crm.report. Without a word it reaches every type. Such a token is in no other variable.

An s3:// address takes its settings from AWS_REGION, AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY and AWS_SESSION_TOKEN; a
role of the machine or the container works too. For another store than that of AWS set AWS_ENDPOINT_URL, and
AWS_ALLOW_HTTP=true when it has no TLS.

A folder is for one node, and for each worker --server on the same machine that names the same folder: the node shows
what the worker keeps there. For several nodes on one store, or a worker on another machine, give them all one s3://
address. Only a node removes what is old, so name the place on the node too. Never give that place to another server, as
the two would remove each other's logs and files: give it a prefix of its own.

Docker is found as the docker command finds it. dev reads the first six and none of the other CICADA_ variables.";

/// What a node of this server runs with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The start of the containers' names, when it was given.
    pub prefix: Option<String>,
    /// The images that may run; `None`: every one.
    pub images: Option<Vec<String>>,
}

impl Settings {
    /// Reads the variables.
    pub(crate) fn from_env(env: &Env) -> Self {
        let images = match list(env, "CICADA_CONTAINER_IMAGES") {
            images if images.is_empty() => None,
            images if images == ["none"] => Some(Vec::new()),
            images => Some(images),
        };
        Self { prefix: value(env, "CICADA_CONTAINER_PREFIX").map(str::to_owned), images }
    }

    /// The start of the containers' names.
    pub(crate) fn prefix(&self) -> String {
        self.prefix.as_deref().unwrap_or(PREFIX).to_owned()
    }

    /// The settings of the container job.
    pub(crate) fn containers(&self) -> Result<ContainerSettings, String> {
        ContainerSettings::new(self.prefix()).map_err(|e| format!("CICADA_CONTAINER_PREFIX: {e}"))
    }
}

/// Whether a variable of [`TOKENS`] is set.
pub(crate) fn has_tokens(env: &Env) -> bool {
    TOKENS.iter().any(|(_, variable)| value(env, variable).is_some())
}

/// One token of the variables, with every scope it has.
struct Token<'a> {
    text: &'a str,
    name: Option<&'a str>,
    /// The words that limit it to types, as its line has them.
    words: Vec<&'a str>,
    scopes: Vec<&'static str>,
    /// The variable that gave it first.
    variable: &'static str,
}

/// The lines of `App::tokens_with` for the tokens that are set. An error names a variable, never its text.
pub(crate) fn tokens(env: &Env) -> anyhow::Result<String> {
    let mut tokens: Vec<Token> = Vec::new();
    for (scope, variable) in TOKENS {
        for entry in value(env, variable).into_iter().flat_map(|entries| entries.split(',')) {
            let (name, text, words) = entry_of(entry).map_err(|why| anyhow!("{variable}: {why}"))?;
            let limited = "hosts= and calls= limit a token of CICADA_WORKER_TOKEN alone";
            ensure!(words.is_empty() || scope == "worker", "{variable}: {limited}");
            let Some(known) = tokens.iter_mut().find(|token| token.text == text) else {
                tokens.push(Token { text, name, words, scopes: vec![scope], variable });
                continue;
            };
            ensure!(!known.scopes.contains(&scope), "{variable}: it has the same token twice");
            ensure!(known.scopes != ["operator"], "{} and {variable} must differ", known.variable);
            ensure!(words.is_empty(), "{limited}, and {} has one of them too", known.variable);
            let one_name = known.name.is_none() || name.is_none() || known.name == name;
            ensure!(one_name, "{} and {variable} give one token two names", known.variable);
            known.name = known.name.or(name);
            known.scopes.push(scope);
        }
    }
    let line = |token: &Token| {
        let digest = Sha256::digest(token.text.as_bytes());
        let hash: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let words: String = token.words.iter().map(|word| format!(" {word}")).collect();
        format!("{} sha256:{hash} {}{words}\n", token.scopes.join(","), token.name.unwrap_or_default())
    };
    Ok(tokens.iter().map(line).collect())
}

/// How a word starts that limits a token to types.
const LIMITS: [&str; 2] = ["hosts=", "calls="];

/// The name, the token and the words of one entry, `token` or `name:token` with the words that limit it after a space,
/// or why it is none.
fn entry_of(entry: &str) -> Result<(Option<&str>, &str, Vec<&str>), String> {
    let (name, rest) = match entry.split_once(':') {
        Some((name, rest)) => (Some(name.trim()), rest),
        None => (None, entry),
    };
    let mut parts = rest.split_whitespace();
    let (token, words) = (parts.next().unwrap_or_default(), parts.collect::<Vec<_>>());
    if LIMITS.iter().any(|limit| token.starts_with(limit)) {
        return Err("`hosts=` and `calls=` come after a token, and here is none before them".to_owned());
    }
    if token.contains(':') || !name.is_none_or(is_name) {
        return Err(format!(
            "an entry is a token or name:token, the name 1 to {MAX_NAME_CHARS} letters, digits, `.`, `_`, `-` and `@`; \
             a token cannot have a colon"
        ));
    }
    if name.is_some_and(|name| NO_NAMES.iter().any(|taken| taken.eq_ignore_ascii_case(name))) {
        return Err(format!("the log uses the names {} itself; take another one", NO_NAMES.join(", ")));
    }
    if name.is_some() && token.chars().count() < MIN_TOKEN_CHARS {
        return Err(format!(
            "what follows the name and its colon is a token of at least {MIN_TOKEN_CHARS} characters; a token cannot \
             have a colon or a comma"
        ));
    }
    if token.chars().count() < MIN_TOKEN_CHARS {
        return Err(format!(
            "a token has at least {MIN_TOKEN_CHARS} characters, and a comma starts another one, so a token cannot have \
             a comma"
        ));
    }
    if !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err("a token is ASCII text, as no request can send another in its header".to_owned());
    }
    if !words.iter().all(|word| LIMITS.iter().any(|limit| word.starts_with(limit))) {
        return Err(
            "after a token and a space come only `hosts=TYPE` or `hosts=PREFIX.*`, and `calls=TYPE`; a token has \
                    no space in it"
                .to_owned(),
        );
    }
    TypeLimit::parse(name, &words)?;
    Ok((name, token, words))
}

/// Whether a line of `App::tokens` takes `text` as a name.
fn is_name(text: &str) -> bool {
    let known = |c: char| c.is_ascii_alphanumeric() || "._-@".contains(c);
    (1..=MAX_NAME_CHARS).contains(&text.len()) && text.chars().all(known)
}

/// The value of variable `name`, trimmed; `None` when it is unset or blank.
pub(crate) fn value<'a>(env: &'a Env, name: &str) -> Option<&'a str> {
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
        let blank = env(&[("CICADA_CONTAINER_IMAGES", " , "), ("CICADA_CONTAINER_PREFIX", " ")]);
        assert_eq!(Settings::from_env(&blank), Settings::default());
        assert_eq!(Settings::default().containers().unwrap().prefix, "cicada-");
        assert!(!has_tokens(&env(&[("CICADA_OPERATOR_TOKEN", " ")])));
    }

    #[test]
    fn lists_take_commas_and_none_allows_no_image() {
        let set = env(&[("CICADA_CONTAINER_IMAGES", "alpine:3, ghcr.io/acme/*,"), ("CICADA_CONTAINER_PREFIX", "ci-")]);
        let settings = Settings::from_env(&set);
        assert_eq!(settings.images.as_ref().unwrap(), &["alpine:3", "ghcr.io/acme/*"]);
        assert_eq!(settings.containers().unwrap().prefix, "ci-");
        let none = Settings::from_env(&env(&[("CICADA_CONTAINER_IMAGES", "none")]));
        assert_eq!(none.images, Some(Vec::new()));
    }

    #[test]
    fn a_variable_that_cannot_be_used_is_named() {
        let settings = Settings::from_env(&env(&[("CICADA_CONTAINER_PREFIX", "-ci")]));
        let error = settings.containers().unwrap_err();
        assert!(error.starts_with("CICADA_CONTAINER_PREFIX: "), "{error}");
        let args = ["cicada-server", "dev"].map(Into::into);
        let error = crate::app(&args, &env(&[("CICADA_CONTAINER_IMAGES", "al*ne")])).unwrap_err();
        assert!(error.starts_with("CICADA_CONTAINER_IMAGES: "), "{error}");
        let args = ["cicada-server", "get", "actors"].map(Into::into);
        assert!(
            crate::app(&args, &env(&[("CICADA_CONTAINER_IMAGES", "al*ne")])).is_ok(),
            "an operator command reads none"
        );
    }

    /// The hash as a line of `App::tokens` has it.
    fn hash(token: &str) -> String {
        let digest = Sha256::digest(token.as_bytes());
        format!("sha256:{}", digest.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    /// To replace a token, both have an entry, with one name; a token for reading and for a worker is in both
    /// variables.
    #[test]
    fn a_variable_takes_several_tokens_with_names() {
        let [new, old, shop, looks] = ["n", "o", "s", "l"].map(|c| c.repeat(32));
        let set = env(&[
            ("CICADA_WORKER_TOKEN", &format!("vm1:{new}, vm1:{old},{shop}")),
            ("CICADA_READ_TOKEN", &format!("{looks},shop-backend:{shop}")),
        ]);
        let expected = [
            format!("read {} \n", hash(&looks)),
            format!("read,worker {} shop-backend\n", hash(&shop)),
            format!("worker {} vm1\n", hash(&new)),
            format!("worker {} vm1\n", hash(&old)),
        ];
        assert_eq!(tokens(&set).unwrap(), expected.concat());
        assert!(has_tokens(&env(&[("CICADA_READ_TOKEN", &looks)])));
    }

    /// A comma starts another token and a colon ends a name, so a token with one is an error where it can be told.
    #[test]
    fn a_token_that_a_comma_or_a_colon_breaks_is_an_error_without_its_text() {
        let long = "t".repeat(32);
        let error = |variable: &str, text: &str| {
            let error = tokens(&env(&[(variable, text)])).unwrap_err().to_string();
            assert!(error.starts_with(&format!("{variable}: ")) && !error.contains("tttt"), "{error}");
            error
        };
        for broken in [format!("tttt,{long}"), format!("{long},tttt"), format!("{long},"), format!("{long},,{long}")] {
            assert!(error("CICADA_OPERATOR_TOKEN", &broken).contains("cannot have a comma"), "{broken}");
        }
        for broken in [
            format!("vm1:{long}:{long}"),
            format!("tttt+/=:{long}"),
            format!(":{long}"),
            format!("{long}{long}t:{long}"),
        ] {
            assert!(error("CICADA_READ_TOKEN", &broken).contains("cannot have a colon"), "{broken}");
        }
        for broken in [format!("{long}:"), format!("k3y:{}", &long[1..]), format!("vm1:tttt,{long}")] {
            let error = error("CICADA_WORKER_TOKEN", &broken);
            assert!(error.contains("at least 32 characters") && error.contains("cannot have a colon"), "{error}");
        }
        for name in ["unknown", "Unknown", "unnamed", "none", "host"] {
            let error = error("CICADA_WORKER_TOKEN", &format!("{name}:{long}"));
            assert!(error.contains("the log uses the names"), "{error}");
        }
        assert!(error("CICADA_WORKER_TOKEN", &format!("a:{long},b:{long}")).contains("the same token twice"));
        let two = [("CICADA_READ_TOKEN", format!("a:{long}")), ("CICADA_WORKER_TOKEN", format!("b:{long}"))];
        let two = tokens(&env(&two.each_ref().map(|(name, text)| (*name, text.as_str())))).unwrap_err().to_string();
        assert_eq!(two, "CICADA_READ_TOKEN and CICADA_WORKER_TOKEN give one token two names");
    }

    #[test]
    fn tokens_become_lines_of_hashes_and_weak_ones_are_refused() {
        let (operator, worker) = ("o".repeat(32), "w".repeat(32));
        let both = env(&[("CICADA_OPERATOR_TOKEN", &operator), ("CICADA_WORKER_TOKEN", &worker)]);
        let lines = tokens(&both).unwrap();
        assert_eq!(lines, format!("operator {} \nworker {} \n", hash(&operator), hash(&worker)));
        assert!(!lines.contains(&operator) && !lines.contains(&worker), "{lines}");

        let same = env(&[("CICADA_OPERATOR_TOKEN", &operator), ("CICADA_WORKER_TOKEN", &operator)]);
        let error = tokens(&same).unwrap_err().to_string();
        assert_eq!(error, "CICADA_OPERATOR_TOKEN and CICADA_WORKER_TOKEN must differ");
        let error = tokens(&env(&[("CICADA_WORKER_TOKEN", "hunter2")])).unwrap_err().to_string();
        assert!(error.starts_with("CICADA_WORKER_TOKEN: ") && !error.contains("hunter2"), "{error}");
        // No request could carry these: the node would start and answer each with a 401.
        for other in ["é", "\n"] {
            let unusable = format!("{operator}{other}{operator}");
            let error = tokens(&env(&[("CICADA_OPERATOR_TOKEN", &unusable)])).unwrap_err().to_string();
            assert!(error.starts_with("CICADA_OPERATOR_TOKEN: ") && !error.contains(&operator), "{error}");
        }
    }

    #[test]
    fn a_token_for_a_worker_takes_the_words_that_limit_it_to_types() {
        let [runner, shop] = ["r", "s"].map(|c| c.repeat(32));
        let entries = format!("runner:{runner}, shop:{shop} hosts=shop.*  calls=cicada.agent-run,{runner}x calls=a");
        let expected = [
            format!("worker {} runner\n", hash(&runner)),
            format!("worker {} shop hosts=shop.* calls=cicada.agent-run\n", hash(&shop)),
            format!("worker {}  calls=a\n", hash(&format!("{runner}x"))),
        ];
        assert_eq!(tokens(&env(&[("CICADA_WORKER_TOKEN", &entries)])).unwrap(), expected.concat());

        let error = |pairs: &[(&str, &str)]| {
            let error = tokens(&env(pairs)).unwrap_err().to_string();
            assert!(!error.contains("ssss") && !error.contains("s3cret"), "{error}");
            error
        };
        for (words, reason) in [
            ("s3cret", "after a token and a space come only `hosts="),
            (&shop, "after a token and a space come only `hosts="),
            ("read=s3cret", "after a token and a space come only `hosts="),
            ("calls=s3cret.*", "`calls=` takes one type by its whole name"),
            ("hosts=*", "`hosts=` takes one type, or"),
            ("hosts=S3cret", "`hosts=` takes one type, or"),
        ] {
            let why = error(&[("CICADA_WORKER_TOKEN", &format!("shop:{shop} hosts=a {words}"))]);
            assert!(why.starts_with(&format!("CICADA_WORKER_TOKEN: {reason}")), "{why}");
        }
        for variable in ["CICADA_OPERATOR_TOKEN", "CICADA_READ_TOKEN"] {
            let why = error(&[(variable, &format!("{shop} hosts=a"))]);
            assert_eq!(why, format!("{variable}: hosts= and calls= limit a token of CICADA_WORKER_TOKEN alone"));
        }
        let why = error(&[("CICADA_READ_TOKEN", &shop), ("CICADA_WORKER_TOKEN", &format!("{shop} hosts=a"))]);
        assert!(why.ends_with("CICADA_WORKER_TOKEN alone, and CICADA_READ_TOKEN has one of them too"), "{why}");
        // A variable that is unset where the shell fills it in leaves words alone, which are long enough for a token.
        for entry in ["shop: hosts=s3cret.payments.production.eu.*", "calls=s3cret.payments.production.eu"] {
            let why = error(&[("CICADA_WORKER_TOKEN", entry)]);
            assert!(why.contains("here is none before them"), "{why}");
        }
    }
}
