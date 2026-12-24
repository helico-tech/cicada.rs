//! The config file and which server a command talks to.
//!
//! The file holds named contexts (`[contexts.<name>]`: `server`, optional `token` and `headers`) and the
//! `current-context`. A command's target comes from its flags, else the environment, else the file; [`resolve`] is a
//! pure function of the three, so it is tested without touching the real environment. An operator command that none of
//! them gives a server uses [`LOCAL_NODE`].

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, anyhow, bail};
use cicada_client::ActorClient;
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};

use crate::Env;

/// The server of an operator command when no flag, variable or context gives one: where `serve` listens by default.
pub(crate) const LOCAL_NODE: &str = "http://127.0.0.1:8080";

/// The config file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Config {
    /// The context used when neither `--context` nor `CICADA_CONTEXT` names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_context: Option<String>,
    /// The contexts, by name.
    #[serde(default)]
    pub contexts: BTreeMap<String, Context>,
}

/// A named server with its credentials.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    /// Base URL of the API, e.g. `http://localhost:8080`.
    pub server: String,
    /// Sent as `Authorization: Bearer <token>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Sent with every request.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

impl Config {
    /// Reads the file at `path`; a missing file is an empty config.
    ///
    /// A file that does not parse gives the line and column of the problem, never the file's text: `toml`'s own error
    /// quotes the line and can quote a value, a token among them.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| match e.span() {
                Some(span) => {
                    let (line, column) = line_and_column(&text, span.start);
                    anyhow!("cannot read {}: not a valid config at line {line}, column {column}", path.display())
                }
                None => anyhow!("cannot read {}: not a valid config", path.display()),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Writes the whole file to `path`, creating its directory. Comments in an existing file are not kept.
    ///
    /// The text goes to a new file in the same directory, which is then renamed over `path`: the old file stays whole
    /// until the new one is complete, and a reader that has the old one open never sees the new text. The new file is
    /// created with mode 0600 on Unix (`tempfile`'s default), because it holds tokens, and is removed when the save
    /// fails. When `path` is a symlink, all of this happens to the file it points to, which is created when it is not
    /// there yet, and the link stays a link.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let target = link_target(path).with_context(|| format!("cannot follow {}", path.display()))?;
        let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        let text = toml::to_string_pretty(self)?;
        let write = || -> std::io::Result<()> {
            let mut file = tempfile::Builder::new().prefix(".cicada-config").tempfile_in(dir)?;
            file.write_all(text.as_bytes())?;
            file.as_file().sync_all()?;
            file.persist(&target)?;
            Ok(())
        };
        write().with_context(|| format!("cannot write {}", target.display()))
    }
}

/// The file that `path` names after following its symlinks, each relative one from the folder of its link; `path`
/// itself when it is no link. The last target need not exist.
fn link_target(path: &Path) -> std::io::Result<PathBuf> {
    let mut path = path.to_path_buf();
    // As many links as Linux follows before it gives up (ELOOP).
    for _ in 0..40 {
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let link = std::fs::read_link(&path)?;
                path = match path.parent() {
                    Some(dir) if link.is_relative() => dir.join(link),
                    _ => link,
                };
            }
            _ => return Ok(path),
        }
    }
    Err(std::io::Error::other("too many levels of symbolic links"))
}

/// The line and column of byte `offset` in `text`, both counted from 1; the column counts characters.
fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let before = text.get(..offset).unwrap_or(text);
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    (before.matches('\n').count() + 1, before[line_start..].chars().count() + 1)
}

/// The config file's path: `$CICADA_CONFIG`, else `$XDG_CONFIG_HOME/cicada/config.toml`, else
/// `$HOME/.config/cicada/config.toml`.
pub fn path(env: &Env) -> anyhow::Result<PathBuf> {
    let set = |name: &str| env.get(name).filter(|v| !v.is_empty());
    if let Some(file) = set("CICADA_CONFIG") {
        return Ok(PathBuf::from(file));
    }
    let base = match (set("XDG_CONFIG_HOME"), set("HOME")) {
        (Some(xdg), _) => PathBuf::from(xdg),
        (None, Some(home)) => Path::new(home).join(".config"),
        (None, None) => bail!("cannot find the config file: set CICADA_CONFIG or HOME"),
    };
    Ok(base.join("cicada").join("config.toml"))
}

/// What the global flags say about the target.
#[derive(Debug, Clone, Default)]
pub struct Overrides {
    /// `--context`.
    pub context: Option<String>,
    /// `--server`.
    pub server: Option<String>,
    /// `--token`.
    pub token: Option<String>,
}

/// The server a command talks to, and how. Its `Debug` leaves out the token and the values of the headers, and hides the
/// password of the URL.
#[derive(Clone, PartialEq)]
pub struct Target {
    /// The context it came from, if any.
    pub context: Option<String>,
    /// Base URL of the API.
    pub server: String,
    /// Bearer token.
    pub token: Option<String>,
    /// Extra headers.
    pub headers: BTreeMap<String, String>,
}

/// Resolves the target: each of server, context and token from the flag, else the environment, else the file. `bin` is
/// the binary as it was called, for the hint. A blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset; the flags
/// `--server` and `--context` are used as given. Each token is trimmed, and a blank one counts as none, so that the
/// next source applies.
pub fn resolve(flags: &Overrides, env: &Env, config: &Config, bin: &str) -> anyhow::Result<Target> {
    resolve_or(flags, env, config, bin, None)
}

/// [`resolve`], with `default` as the server when neither the flag, the environment nor a context gives one.
pub fn resolve_or(
    flags: &Overrides,
    env: &Env,
    config: &Config,
    bin: &str,
    default: Option<&str>,
) -> anyhow::Result<Target> {
    let from_env = |name: &str| env.get(name).filter(|v| !v.trim().is_empty()).cloned();
    let name = flags.context.clone().or_else(|| from_env("CICADA_CONTEXT")).or_else(|| config.current_context.clone());
    let context = match &name {
        Some(name) => Some(config.contexts.get(name).ok_or_else(|| anyhow!("no context '{name}' in the config file"))?),
        None => None,
    };
    let server = flags
        .server
        .clone()
        .or_else(|| from_env("CICADA_SERVER"))
        .or_else(|| context.map(|c| c.server.clone()))
        .or_else(|| default.map(str::to_owned));
    let Some(server) = server else {
        bail!("no server: pass --server, set CICADA_SERVER, or add a context with `{bin} config set-context`");
    };
    Ok(Target {
        context: name,
        server,
        token: trimmed(flags.token.as_deref())
            .or_else(|| trimmed(env.get("CICADA_TOKEN").map(String::as_str)))
            .or_else(|| trimmed(context.and_then(|c| c.token.as_deref()))),
        headers: context.map(|c| c.headers.clone()).unwrap_or_default(),
    })
}

/// `token` without whitespace at its ends, or `None` when nothing is left: a bearer token never holds whitespace.
pub(crate) fn trimmed(token: Option<&str>) -> Option<String> {
    token.map(str::trim).filter(|token| !token.is_empty()).map(str::to_owned)
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target")
            .field("context", &self.context)
            .field("server", &redacted_url(&self.server))
            .field("token", &self.token.as_ref().map(|_| "***"))
            .field("headers", &self.headers.keys().map(|name| (name, "***")).collect::<BTreeMap<_, _>>())
            .finish()
    }
}

/// `url` with its password, if any, as `***`, read as a URL rather than scanned as text, so that no character of a
/// password ends it early. A value that is not a URL with a host (`user:pw@host` reads as the scheme `user`) keeps
/// only its scheme: `scheme://***`, else `***`.
fn redacted_url(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(mut parsed) if parsed.has_host() => {
            if parsed.password().is_some() {
                // A URL that has a password has an authority, which takes a password.
                let _ = parsed.set_password(Some("***"));
            }
            parsed.to_string()
        }
        _ => match url.split_once("://") {
            Some((scheme, _)) if !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric()) => {
                format!("{scheme}://***")
            }
            _ => "***".to_owned(),
        },
    }
}

/// What a host command of [`crate::App::command`] gets besides its arguments: the server, the token and the headers as
/// the operator commands resolve them. Each of `--server`, `--context` and `--token` (given before or after the command;
/// the one after it wins), else `CICADA_SERVER`, `CICADA_CONTEXT` or `CICADA_TOKEN`, else the config file, with the
/// headers of the context; the host's [`Self::default_server`] comes last, only when none of them gives a server, and
/// its [`Self::default_token`] only when none of them gives a token. Every token is trimmed, and a blank one counts as
/// none, so that the next source applies; a blank `CICADA_SERVER` or `CICADA_CONTEXT` counts as unset. Unlike the
/// operator commands, it does not use `http://127.0.0.1:8080` when nothing gives a server.
///
/// [`Self::server`] and [`Self::client`] resolve on each call, so a command that never calls them never fails for want
/// of a server. Its `Debug` shows neither the token nor the variables.
pub struct CommandContext {
    bin: String,
    env: Env,
    flags: Overrides,
    default_server: Option<String>,
    default_token: Option<String>,
}

impl CommandContext {
    /// The context of the binary called `bin`, with the environment `run_with` got and the global flags.
    pub(crate) fn new(bin: String, env: Env, flags: Overrides) -> Self {
        Self { bin, env, flags, default_server: None, default_token: None }
    }

    /// The server when no flag, variable or context gives one, such as `http://127.0.0.1:8080` for a local node. A
    /// current context of the config file wins over it, as the operator's own pick.
    pub fn default_server(mut self, url: impl Into<String>) -> Self {
        self.default_server = Some(url.into());
        self
    }

    /// The token when no `--token`, `CICADA_TOKEN` or context gives one, such as the token of a local node. A context
    /// that gives a server but no token takes it; one whose headers hold `Authorization` keeps that header. It does not
    /// change the server: [`Self::server`] resolves as without it. It is trimmed, as a token of a flag, a variable or a
    /// context is, so `default_token(fs::read_to_string(file)?)` works; a blank one counts as none, so the requests carry
    /// no `Authorization`. A context's blank token counts as none too, so the context takes this one. `Debug` shows it
    /// as `***`.
    ///
    /// The token goes to whatever server resolves, and a flag, a variable or a context can name another host than the
    /// one it belongs to: a host whose token belongs to one server checks [`Self::server`] first, for instance that it
    /// is on loopback. A request to a loopback address goes through a proxy named by `HTTP_PROXY` or `ALL_PROXY` unless
    /// `NO_PROXY` covers the host, as for the operator commands.
    pub fn default_token(mut self, token: impl Into<String>) -> Self {
        self.default_token = Some(token.into());
        self
    }

    /// The base URL of the server.
    ///
    /// # Errors
    ///
    /// No server from a flag, a variable, a context or the default, with a hint on how to name one; a context that the
    /// config file does not have; a config file that cannot be read.
    pub fn server(&self) -> anyhow::Result<String> {
        Ok(self.target()?.server)
    }

    /// A client of the server whose requests carry the token as `Authorization: Bearer <token>` and the headers of the
    /// context, and give up after `timeout` each.
    ///
    /// # Errors
    ///
    /// Those of [`Self::server`], and a header or token that is no valid header value.
    pub fn client(&self, timeout: Duration) -> anyhow::Result<ActorClient> {
        self.target()?.client(timeout)
    }

    fn target(&self) -> anyhow::Result<Target> {
        let config = Config::load(&path(&self.env)?)?;
        let mut target = resolve_or(&self.flags, &self.env, &config, &self.bin, self.default_server.as_deref())?;
        let own_header = target.headers.keys().any(|name| name.eq_ignore_ascii_case(AUTHORIZATION.as_str()));
        if target.token.is_none() && !own_header {
            target.token = trimmed(self.default_token.as_deref());
        }
        Ok(target)
    }
}

impl std::fmt::Debug for CommandContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandContext")
            .field("bin", &self.bin)
            .field("context", &self.flags.context)
            .field("server", &self.flags.server.as_deref().map(redacted_url))
            .field("token", &self.flags.token.as_ref().map(|_| "***"))
            .field("default_server", &self.default_server.as_deref().map(redacted_url))
            .field("default_token", &self.default_token.as_ref().map(|_| "***"))
            .finish_non_exhaustive()
    }
}

/// How long a request of a worker over HTTP may take in all; a lease, a renewal, a release and a completion are bounded
/// by the turn timeout of [`ActorClient`] (10 s) as well.
pub(crate) const WORKER_TIMEOUT: Duration = Duration::from_secs(30);

impl Target {
    /// A client for this target whose requests carry the token and headers and give up after `timeout`.
    pub fn client(&self, timeout: Duration) -> anyhow::Result<ActorClient> {
        let http = reqwest::Client::builder().default_headers(self.headers()?).timeout(timeout).build()?;
        Ok(ActorClient::with_client(&self.server, http))
    }

    /// The client of a worker over HTTP: the token and headers of [`Self::client`], [`WORKER_TIMEOUT`], and no
    /// redirects, as a `307` or `308` would send a POST of a lease call again. Checks the URL and adds no retry of its
    /// own.
    pub(crate) fn worker_client(&self) -> anyhow::Result<ActorClient> {
        let server = reqwest::Url::parse(&self.server).context("invalid server URL")?;
        if !matches!(server.scheme(), "http" | "https") {
            bail!("the server URL must use http or https");
        }
        let http = reqwest::Client::builder()
            .default_headers(self.headers()?)
            .timeout(WORKER_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(ActorClient::with_client(&self.server, http))
    }

    /// The headers of every request: those of the context, and the token as a sensitive `Authorization`.
    fn headers(&self) -> anyhow::Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        for (name, value) in &self.headers {
            let name = HeaderName::try_from(name.as_str()).with_context(|| format!("invalid header name '{name}'"))?;
            let value = HeaderValue::try_from(value).with_context(|| format!("invalid value for header '{name}'"))?;
            headers.insert(name, value);
        }
        if let Some(token) = &self.token {
            let mut value = HeaderValue::try_from(format!("Bearer {token}")).context("invalid token")?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        Ok(headers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn config() -> Config {
        toml::from_str(
            r#"
            current-context = "a"
            [contexts.a]
            server = "http://a"
            token = "ta"
            headers = { "X-Tenant" = "ops" }
            [contexts.b]
            server = "http://b"
            "#,
        )
        .unwrap()
    }

    #[test]
    fn the_file_alone_gives_the_current_context() {
        let target = resolve(&Overrides::default(), &Env::new(), &config(), "cicada").unwrap();
        assert_eq!(target.context.as_deref(), Some("a"));
        assert_eq!(target.server, "http://a");
        assert_eq!(target.token.as_deref(), Some("ta"));
        assert_eq!(target.headers["X-Tenant"], "ops");
    }

    #[test]
    fn a_flag_wins_over_the_environment_and_the_environment_over_the_file() {
        let e = env(&[("CICADA_SERVER", "http://env"), ("CICADA_TOKEN", "te")]);
        let target = resolve(&Overrides::default(), &e, &config(), "cicada").unwrap();
        assert_eq!((target.server.as_str(), target.token.as_deref()), ("http://env", Some("te")));

        let flags = Overrides { server: Some("http://flag".into()), token: Some("tf".into()), ..Overrides::default() };
        let target = resolve(&flags, &e, &config(), "cicada").unwrap();
        assert_eq!((target.server.as_str(), target.token.as_deref()), ("http://flag", Some("tf")));
    }

    /// cli, Scenarios: A blank token variable. A blank token flag. A blank token and no other. A token with whitespace
    /// at its ends.
    #[test]
    fn a_token_is_trimmed_and_a_blank_one_counts_as_none() {
        let token = |flags: &Overrides, pairs: &[(&str, &str)], context: &str| {
            let mut config = config();
            config.current_context = Some(context.into());
            resolve(flags, &env(pairs), &config, "cicada").unwrap().token
        };
        let none = Overrides::default();
        for blank in ["", "  ", "\n\t"] {
            assert_eq!(token(&none, &[("CICADA_TOKEN", blank)], "a").as_deref(), Some("ta"), "a blank variable");
            let flag = Overrides { token: Some(blank.into()), ..Overrides::default() };
            assert_eq!(token(&flag, &[("CICADA_TOKEN", "t2")], "a").as_deref(), Some("t2"), "a blank flag");
            assert_eq!(token(&flag, &[], "a").as_deref(), Some("ta"), "a blank flag and no variable");
            assert_eq!(token(&flag, &[("CICADA_TOKEN", blank)], "b"), None, "a blank token and no other");
        }
        assert_eq!(token(&none, &[("CICADA_TOKEN", " ab\n")], "b").as_deref(), Some("ab"), "the variable, trimmed");
        let flag = Overrides { token: Some("\tab ".into()), ..Overrides::default() };
        assert_eq!(token(&flag, &[], "b").as_deref(), Some("ab"), "the flag, trimmed");

        let mut blank_context = config();
        blank_context.contexts.get_mut("a").unwrap().token = Some(" ta\n".into());
        let target = resolve(&none, &Env::new(), &blank_context, "cicada").unwrap();
        assert_eq!(target.token.as_deref(), Some("ta"), "the context's token, trimmed");
        assert_eq!(target.headers().unwrap()[AUTHORIZATION], "Bearer ta");
        blank_context.contexts.get_mut("a").unwrap().token = Some("  ".into());
        let target = resolve(&none, &Env::new(), &blank_context, "cicada").unwrap();
        assert_eq!(target.token, None, "a blank context token is none");
        assert!(target.headers().unwrap().get(AUTHORIZATION).is_none());
    }

    /// cli, Scenarios: A blank server variable. A blank context variable.
    #[test]
    fn a_blank_server_or_context_variable_counts_as_unset_but_a_flag_is_used_as_given() {
        let none = Overrides::default();
        for blank in ["", "  ", "\n"] {
            let e = env(&[("CICADA_SERVER", blank), ("CICADA_CONTEXT", blank)]);
            let target = resolve(&none, &e, &config(), "cicada").unwrap();
            assert_eq!((target.context.as_deref(), target.server.as_str()), (Some("a"), "http://a"));
        }
        let e = env(&[("CICADA_SERVER", " http://env ")]);
        assert_eq!(resolve(&none, &e, &config(), "cicada").unwrap().server, " http://env ", "non-blank: as given");
        let flags = Overrides { context: Some(" ".into()), ..Overrides::default() };
        let error = resolve(&flags, &Env::new(), &config(), "cicada").unwrap_err().to_string();
        assert!(error.contains("no context ' '"), "{error}");
        let flags = Overrides { server: Some(" ".into()), ..Overrides::default() };
        assert_eq!(resolve(&flags, &Env::new(), &config(), "cicada").unwrap().server, " ", "the flag as given");
    }

    #[test]
    fn the_context_comes_from_the_flag_else_the_environment() {
        let e = env(&[("CICADA_CONTEXT", "b")]);
        assert_eq!(resolve(&Overrides::default(), &e, &config(), "cicada").unwrap().server, "http://b");
        let flags = Overrides { context: Some("a".into()), ..Overrides::default() };
        assert_eq!(resolve(&flags, &e, &config(), "cicada").unwrap().server, "http://a");
    }

    #[test]
    fn an_unknown_context_is_an_error() {
        let flags = Overrides { context: Some("nope".into()), ..Overrides::default() };
        let error = resolve(&flags, &Env::new(), &config(), "cicada").unwrap_err().to_string();
        assert!(error.contains("'nope'"), "{error}");
    }

    #[test]
    fn the_local_node_is_where_serve_listens_by_default() {
        assert_eq!(LOCAL_NODE, format!("http://{}", crate::settings::DEFAULT_LISTEN));
    }

    #[test]
    fn no_server_anywhere_says_how_to_set_one() {
        let error = resolve(&Overrides::default(), &Env::new(), &Config::default(), "cicada").unwrap_err().to_string();
        assert!(error.contains("--server") && error.contains("CICADA_SERVER"), "{error}");
    }

    /// app, Scenarios: The host's default server. The operator's server wins over the default. No server.
    #[test]
    fn the_host_s_default_server_comes_after_the_flag_the_variable_and_the_context() {
        let default = Some("http://default");
        let server = |flags: &Overrides, env: &Env, config: &Config| {
            resolve_or(flags, env, config, "myapp", default).unwrap().server
        };
        let flag = Overrides { server: Some("http://flag".into()), ..Overrides::default() };
        let variable = env(&[("CICADA_SERVER", "http://env")]);
        assert_eq!(server(&flag, &variable, &config()), "http://flag");
        assert_eq!(server(&Overrides::default(), &variable, &config()), "http://env");
        assert_eq!(server(&Overrides::default(), &Env::new(), &config()), "http://a", "the current context");
        assert_eq!(server(&Overrides::default(), &Env::new(), &Config::default()), "http://default");
        let token = env(&[("CICADA_TOKEN", "t1")]);
        let target = resolve_or(&Overrides::default(), &token, &Config::default(), "myapp", default).unwrap();
        assert_eq!(target.token.as_deref(), Some("t1"), "the token still comes from its sources");

        let error = resolve_or(&Overrides::default(), &Env::new(), &Config::default(), "myapp", None).unwrap_err();
        assert!(error.to_string().starts_with("no server: pass --server"), "{error}");
        assert!(error.to_string().contains("`myapp config set-context`"), "{error}");
    }

    /// The context of a host command resolves on each call, from the config file of its environment.
    #[test]
    fn a_command_context_resolves_on_each_call_and_hides_its_token() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let env = env(&[("CICADA_CONFIG", file.to_str().unwrap()), ("CICADA_TOKEN", "s3cret")]);
        let flags = Overrides { token: Some("fl4g".into()), ..Overrides::default() };
        let context = CommandContext::new("myapp".into(), env, flags);
        let error = context.server().unwrap_err().to_string();
        assert!(error.starts_with("no server: ") && error.contains("myapp config set-context"), "{error}");
        assert!(context.client(Duration::from_secs(1)).is_err());
        config().save(&file).unwrap();
        assert_eq!(context.server().unwrap(), "http://a", "read again on the next call");
        let context = context.default_server("http://127.0.0.1:8080");
        assert_eq!(context.server().unwrap(), "http://a", "the current context wins over the default");
        let text = format!("{context:?}");
        assert!(!text.contains("s3cret") && !text.contains("fl4g") && !text.contains("CICADA"), "{text}");
        assert!(text.contains("http://127.0.0.1:8080"), "{text}");
    }

    /// app, Scenarios: The host's default token. The operator's token wins over the default. A context with a server
    /// and no token. A context's own Authorization header. A blank default token. A default token with whitespace at
    /// its ends. A blank context token and the host's default token. The default token stays hidden.
    #[test]
    fn the_host_s_default_token_comes_after_the_flag_the_variable_and_the_context() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let mut file_config = config();
        file_config.contexts.insert(
            "basic".into(),
            Context {
                server: "http://basic".into(),
                headers: BTreeMap::from([("authorization".to_owned(), "Basic abc".to_owned())]),
                ..Context::default()
            },
        );
        file_config.contexts.insert(
            "blank".into(),
            Context { server: "http://blank".into(), token: Some("  ".into()), ..Context::default() },
        );
        file_config.save(&file).unwrap();
        let at = |pairs: &[(&str, &str)], flags: Overrides, token: &str| {
            let mut all = vec![("CICADA_CONFIG", file.to_str().unwrap())];
            all.extend_from_slice(pairs);
            CommandContext::new("myapp".into(), env(&all), flags).default_token(token)
        };
        let token = |context: &CommandContext| context.target().unwrap().token;
        let flag = Overrides { token: Some("tf".into()), ..Overrides::default() };
        let b = [("CICADA_CONTEXT", "b")];

        assert_eq!(token(&at(&b, flag, "local")).as_deref(), Some("tf"), "the flag");
        let variable = [("CICADA_CONTEXT", "b"), ("CICADA_TOKEN", "te")];
        assert_eq!(token(&at(&variable, Overrides::default(), "local")).as_deref(), Some("te"), "the variable");
        assert_eq!(token(&at(&[], Overrides::default(), "local")).as_deref(), Some("ta"), "the context's token");
        let context = at(&b, Overrides::default(), "local");
        assert_eq!(token(&context).as_deref(), Some("local"), "a context with a server and no token");
        assert_eq!(context.server().unwrap(), "http://b", "the server is unchanged");
        let server = Overrides { server: Some("http://127.0.0.1:9".into()), ..Overrides::default() };
        let missing = dir.path().join("missing.toml");
        let context = CommandContext::new("myapp".into(), env(&[("CICADA_CONFIG", missing.to_str().unwrap())]), server);
        let context = context.default_token("local");
        assert_eq!(context.server().unwrap(), "http://127.0.0.1:9");
        assert_eq!(token(&context).as_deref(), Some("local"), "with --server and no context");

        let target = at(&[("CICADA_CONTEXT", "basic")], Overrides::default(), "local").target().unwrap();
        assert_eq!(target.token, None, "the context's own Authorization header gives the token");
        assert_eq!(target.headers().unwrap()[AUTHORIZATION], "Basic abc");

        for blank in ["", "  "] {
            let target = at(&b, Overrides::default(), blank).target().unwrap();
            assert_eq!(target.token, None, "a blank default token is none");
            assert!(target.headers().unwrap().get(AUTHORIZATION).is_none());
        }
        let target = at(&b, Overrides::default(), "local\n").target().unwrap();
        assert_eq!(target.headers().unwrap()[AUTHORIZATION], "Bearer local", "the default token, trimmed");
        let blank_token = [("CICADA_CONTEXT", "blank")];
        let target = at(&blank_token, Overrides::default(), "local").target().unwrap();
        assert_eq!(target.headers().unwrap()[AUTHORIZATION], "Bearer local", "a blank context token takes the default");

        let text = format!("{:?}", at(&b, Overrides::default(), "s3cret"));
        assert!(!text.contains("s3cret") && text.contains("default_token: Some(\"***\")"), "{text}");
    }

    #[test]
    fn a_server_flag_needs_no_config() {
        let flags = Overrides { server: Some("http://x".into()), ..Overrides::default() };
        let target = resolve(&flags, &Env::new(), &Config::default(), "cicada").unwrap();
        assert_eq!(target, Target { context: None, server: "http://x".into(), token: None, headers: BTreeMap::new() });
    }

    #[test]
    fn the_debug_of_a_target_hides_its_credentials() {
        let target = Target {
            context: Some("prod".into()),
            server: "https://user:hunter2@actors.internal/api".into(),
            token: Some("s3cret".into()),
            headers: BTreeMap::from([("X-Api-Key".to_owned(), "k3y".to_owned())]),
        };
        let text = format!("{target:?}");
        for secret in ["hunter2", "s3cret", "k3y"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert!(text.contains("prod") && text.contains("user:***@actors.internal") && text.contains("X-Api-Key"));
    }

    /// A password with a character that ends an address in a text (`'`, `"`, a backtick, `#`, `/`) is hidden whole;
    /// a value that is not a URL keeps only its scheme.
    #[test]
    fn the_debug_of_a_target_hides_any_password_and_an_unparsable_server() {
        let debug = |server: &str| {
            let target = Target { context: None, server: server.to_owned(), token: None, headers: BTreeMap::new() };
            format!("{target:?}")
        };
        for (server, secret) in [
            ("https://user:can'ary@actors.internal/api", "can'ary"),
            ("https://user:a%22b%60c@actors.internal", "a%22b%60c"),
            ("https://user:p%2Fq%23r@actors.internal", "p%2Fq%23r"),
        ] {
            let text = debug(server);
            assert!(!text.contains(secret) && !text.contains("ary"), "{text}");
            assert!(text.contains("https://user:***@actors.internal"), "{text}");
        }
        assert!(debug("http://actors.internal:8080").contains("http://actors.internal:8080"), "no password, as it is");
        for (server, shown) in [("https://user:can'ary@[bad", "https://***"), ("user:can'ary@host", "***")] {
            let text = debug(server);
            assert!(!text.contains("can'ary") && !text.contains("host") && text.contains(shown), "{text}");
        }
    }

    #[test]
    fn the_path_follows_cicada_config_then_xdg_then_home() {
        let all = env(&[("CICADA_CONFIG", "/c.toml"), ("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]);
        assert_eq!(path(&all).unwrap(), PathBuf::from("/c.toml"));
        assert_eq!(
            path(&env(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")])).unwrap(),
            Path::new("/x/cicada/config.toml")
        );
        assert_eq!(path(&env(&[("HOME", "/h")])).unwrap(), Path::new("/h/.config/cicada/config.toml"));
        assert!(path(&Env::new()).is_err());
    }

    #[test]
    fn the_file_round_trips_and_a_missing_one_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sub/config.toml");
        assert_eq!(Config::load(&file).unwrap(), Config::default());
        config().save(&file).unwrap();
        assert_eq!(Config::load(&file).unwrap(), config());
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_readable_only_by_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let mode = |file: &Path| std::fs::metadata(file).unwrap().permissions().mode() & 0o777;
        config().save(&file).unwrap();
        assert_eq!(mode(&file), 0o600, "a new file");

        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        config().save(&file).unwrap();
        assert_eq!(mode(&file), 0o600, "an existing file with a wider mode");
        assert_eq!(Config::load(&file).unwrap(), config());
    }

    #[cfg(unix)]
    #[test]
    fn a_reader_of_the_old_file_never_reads_the_new_text() {
        use std::io::Read as _;
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let old = "[contexts.old]\nserver = \"http://old\"\n";
        std::fs::write(&file, old).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut reader = std::fs::File::open(&file).unwrap();

        config().save(&file).unwrap();
        let mut seen = String::new();
        reader.read_to_string(&mut seen).unwrap();
        assert_eq!(seen, old, "the old descriptor still reads the old file");
        assert_eq!(Config::load(&file).unwrap(), config());
    }

    /// The names in `dir`.
    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_save_over_a_file_keeps_its_other_contexts_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        config().save(&file).unwrap();
        let mut changed = Config::load(&file).unwrap();
        changed.contexts.insert("c".into(), Context { server: "http://c".into(), ..Context::default() });
        changed.save(&file).unwrap();

        let saved = Config::load(&file).unwrap();
        assert_eq!(saved.contexts.keys().collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(saved.contexts["a"], config().contexts["a"], "with its token and headers");
        assert_eq!(names(dir.path()), ["config.toml"]);
    }

    #[test]
    fn a_file_that_does_not_parse_gives_where_but_never_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let cases = [
            ("[contexts.a]\nserver = \"http://a\"\ntoken = s3cret\n", "line 3, column 9"),
            ("[contexts.a]\nserver = \"http://a\"\nheaders = \"s3cret\"\n", "line 3, column 11"),
        ];
        for (text, place) in cases {
            std::fs::write(&file, text).unwrap();
            let error = Config::load(&file).unwrap_err();
            for printed in [format!("{error}"), format!("{error:#}"), format!("{error:?}")] {
                assert!(printed.contains(&file.display().to_string()), "{printed}");
                assert!(printed.contains(place), "{printed}");
                assert!(!printed.contains("s3cret"), "{printed}");
            }
        }
    }

    #[test]
    fn line_and_column_count_from_one() {
        assert_eq!(line_and_column("ab\ncdé\nf", 0), (1, 1));
        assert_eq!(line_and_column("ab\ncdé\nf", 3), (2, 1));
        assert_eq!(line_and_column("ab\ncdé\nf", 8), (3, 1));
        assert_eq!(line_and_column("ab\ncdé\nf", 7), (2, 4));
    }

    #[test]
    fn a_failed_save_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        std::fs::create_dir(&file).unwrap(); // a directory cannot be replaced by a file
        std::fs::write(file.join("keep"), "").unwrap();
        let error = config().save(&file).unwrap_err().to_string();
        assert!(error.contains("cannot write"), "{error}");
        assert_eq!(names(dir.path()), ["config.toml"]);
    }
}
