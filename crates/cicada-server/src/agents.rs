//! The agent runs of the server (ADR 0148): the flow `cicada.agent-run`, its container and its door, under the catalog
//! that `CICADA_AGENTS` names.

use std::collections::BTreeSet;
use std::sync::Arc;

use cicada_agents::{AgentRunRoutes, AgentRuns, Catalog, CatalogConfig, FolderSecrets, Runs, SecretStore as _};
use cicada_app::{App, Env};
use cicada_containers::{ArchiveSettings, ContainerRoutes, ContainerRuntime, ContainerSettings, LogArchiver};

use crate::outputs::Kept;
use crate::settings::value;

const AGENTS: &str = "CICADA_AGENTS";
const SECRETS: &str = "CICADA_AGENTS_SECRETS";

/// The names of the three types; that of the door is `cicada.agent-run.door`.
pub(crate) struct StockRuns;

impl Runs for StockRuns {
    const TYPE: &'static str = "cicada.agent-run";
    const CONTAINER_TYPE: &'static str = "cicada.agent-container";
}

/// Every type that a server hosts only with a catalog.
pub(crate) const AGENT_TYPES: [&str; 3] = [StockRuns::TYPE, StockRuns::CONTAINER_TYPE, "cicada.agent-run.door"];

/// An error when `types`, as `--types` or `CICADA_TYPES` gives them, names a type that needs the catalog, which is not
/// there.
pub(crate) fn need_catalog(types: &str) -> Result<(), String> {
    match types.split(',').map(str::trim).find(|name| AGENT_TYPES.contains(name)) {
        None => Ok(()),
        Some(name) => Err(format!("{AGENTS}: not set, and the type {name} needs it: the catalog of the agent runs")),
    }
}

/// The start of the names of the runs' containers, for a server whose own containers start with `prefix`.
pub(crate) fn prefix(prefix: &str) -> String {
    format!("{prefix}agent-")
}

/// The settings of the runs' containers, for a server whose own containers start with `own`.
fn containers(own: &str) -> Result<ContainerSettings, String> {
    ContainerSettings::new(prefix(own)).map_err(|e| format!("CICADA_CONTAINER_PREFIX: {e}"))
}

/// The routes of an agent run: of `agents`, the runs of this server, and without a catalog of those that a runner hosts
/// with the same prefix and the same place for its outputs as `own` and `kept`.
pub(crate) fn routes(agents: Option<&StockAgents>, own: &str, kept: Option<&Kept>) -> Result<AgentRunRoutes, String> {
    let routes = AgentRunRoutes::new();
    Ok(match agents {
        Some(agents) => routes.runs(&agents.runs),
        None => routes.runs_elsewhere::<StockRuns>(&containers(own)?, kept.map(Kept::store)),
    })
}

/// What `CICADA_AGENTS` and `CICADA_AGENTS_SECRETS` come to.
#[derive(Debug)]
pub(crate) struct Agents {
    file: String,
    catalog: Catalog,
    secrets: Option<FolderSecrets>,
    /// The names of the secrets that the catalog needs.
    named: Vec<String>,
}

impl Agents {
    /// Reads the catalog; `None` when no variable names one. An error names a variable.
    pub(crate) fn from_env(env: &Env) -> Result<Option<Self>, String> {
        let Some(file) = value(env, AGENTS) else { return Ok(None) };
        let wrong = |why: String| format!("{AGENTS}: {file}: {}", why.trim_end());
        let text = std::fs::read_to_string(file).map_err(|e| wrong(e.to_string()))?;
        let config: CatalogConfig = toml::from_str(&text).map_err(|e| wrong(e.to_string()))?;
        let named = secrets_of(&config);
        let catalog = Catalog::new(config).map_err(|e| wrong(e.to_string()))?;
        let secrets = value(env, SECRETS);
        match (secrets, named.first()) {
            (None, Some(name)) => {
                return Err(format!("{SECRETS}: not set, and {file} names the secret {name}: a file in that folder"));
            }
            (Some(folder), _) if !std::path::Path::new(folder).is_dir() => {
                return Err(format!("{SECRETS}: {folder} is not a folder"));
            }
            _ => {}
        }
        Ok(Some(Self { file: file.to_owned(), catalog, secrets: secrets.map(FolderSecrets::new), named }))
    }

    /// The runs on `docker`, their containers' names after `own`, the prefix of the server's own containers, with their
    /// logs and files in `kept`.
    pub(crate) fn runs(
        self,
        docker: Arc<dyn ContainerRuntime>,
        own: &str,
        kept: Option<&Kept>,
    ) -> Result<StockAgents, String> {
        let Some(kept) = kept else {
            return Err(format!(
                "{AGENTS}: an agent run needs a place for its log and files: set CICADA_OUTPUTS to a folder or an \
                 s3:// address"
            ));
        };
        let prefix = prefix(own);
        let settings = containers(own)?;
        let mut runs = AgentRuns::new(Arc::new(self.catalog), docker, settings, kept.store());
        let mut unread = Vec::new();
        if let Some(secrets) = self.secrets {
            unread = self.named.iter().filter_map(|name| why_unread(&secrets, name)).collect();
            runs = runs.with_secrets(Arc::new(secrets));
        }
        let archiver = runs.archiver(ArchiveSettings::new()).map_err(|e| format!("CICADA_CONTAINER_PREFIX: {e}"))?;
        Ok(StockAgents { runs, archiver, prefix, file: self.file, unread })
    }
}

/// Why a run cannot use the secret `name` now; `None` when it can.
fn why_unread(secrets: &FolderSecrets, name: &str) -> Option<String> {
    let why = match secrets.get(name) {
        Ok(Some(secret)) if !secret.expose().trim_ascii().is_empty() => return None,
        Ok(Some(_)) => "its file is empty".to_owned(),
        Ok(None) => "there is no such file".to_owned(),
        Err(e) => e.to_string(),
    };
    Some(format!("The secret {name} of the catalog cannot be read in {SECRETS}, and the runs that need it fail: {why}"))
}

/// The names of the secrets that `config` needs, each once.
fn secrets_of(config: &CatalogConfig) -> Vec<String> {
    let llm = config.llm.iter().map(|llm| llm.key_secret.as_str());
    let app = config.app.iter().map(|app| app.secret.as_str());
    let servers = config.mcp.values().filter_map(|server| server.secret.as_deref());
    let names: BTreeSet<&str> = llm.chain(app).chain(servers).collect();
    names.into_iter().map(str::to_owned).collect()
}

/// The agent runs, ready to host.
pub(crate) struct StockAgents {
    runs: AgentRuns<StockRuns>,
    archiver: LogArchiver,
    prefix: String,
    file: String,
    /// What to say of each secret that cannot be read.
    unread: Vec<String>,
}

impl StockAgents {
    /// `routes` with the two container types of the runs.
    pub(crate) fn add_containers(&self, routes: ContainerRoutes) -> ContainerRoutes {
        self.runs.add_containers(routes)
    }

    /// `app` with the three types, and the task that copies the logs of the runs that go on.
    pub(crate) fn host(self, app: App, docker: Arc<dyn ContainerRuntime>) -> App {
        let Self { runs, archiver, prefix, file, unread } = self;
        app.host(runs.flow())
            .host(runs.containers())
            .host(runs.door())
            .on_start(move |api| async move {
                if crate::hosts(&*api, StockRuns::TYPE) {
                    tracing::info!("Agent runs may use what is in the catalog {file}");
                    // No refusal: a secret can come later, and a run reads it when it needs it.
                    for unread in unread {
                        tracing::warn!("{unread}");
                    }
                }
                Ok(())
            })
            .task("archive-agent-logs", move |api, stopping| async move {
                if !crate::hosts(&*api, StockRuns::CONTAINER_TYPE) {
                    stopping.wait().await;
                    return Ok(());
                }
                crate::outputs::archive(docker, archiver, &prefix, stopping.wait()).await
            })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use cicada::actor::contract_of;
    use cicada::contract::Contract;
    use cicada::prelude::Actor;
    use cicada_actors::FlowActor;
    use cicada_agents::{AGENTS_VERSION, AgentContainer, AgentRun, DoorContainer};
    use cicada_containers::ContainerActor;
    use cicada_test::{UPDATE_CONTRACTS_ENV, describe_changes, version_problem};
    use serde_json::{Map, Value};

    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    /// Keys in order, as the other references have them.
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(object) => {
                let mut keys: Vec<&String> = object.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|key| (key.clone(), sorted(&object[key]))).collect::<Map<_, _>>())
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }

    /// The contract of `A` against `docs/reference/contracts/<type>.json`, as text with its descriptions; rewritten by
    /// `CICADA_UPDATE_CONTRACTS=true` unless the contract changed and its version did not.
    fn matches_its_reference<A: Actor>(name: &str) {
        let contract = contract_of::<A>().unwrap();
        assert_eq!((contract.type_name().as_str(), contract.version()), (name, 1 + AGENTS_VERSION));
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../docs/reference/contracts/{name}.json"));
        let current = serde_json::to_string_pretty(&sorted(&contract.to_json())).unwrap() + "\n";
        let recorded = std::fs::read_to_string(&file).ok();
        if recorded.as_deref() == Some(current.as_str()) {
            return;
        }
        let old = recorded
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .and_then(|json| Contract::from_json(&json).ok());
        if let Some(problem) = old.as_ref().and_then(|old| version_problem(old, &contract)) {
            panic!("{problem} ({})", file.display());
        }
        if std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|value| value == "true") {
            std::fs::write(&file, current).unwrap();
            return;
        }
        let changes = match old {
            None => vec!["the reference is missing or is not a contract".to_owned()],
            Some(old) if old.hash() == contract.hash() => vec!["a description (doc comment) changed".to_owned()],
            Some(old) => describe_changes(&old, &contract),
        };
        panic!(
            "{name} differs from {}:\n  - {}\nIf the change is meant, rewrite it with {UPDATE_CONTRACTS_ENV}=true and \
             commit it.",
            file.display(),
            changes.join("\n  - ")
        );
    }

    #[test]
    fn the_contracts_of_the_agent_runs_match_their_references() {
        matches_its_reference::<FlowActor<AgentRun<StockRuns>>>("cicada.agent-run");
        matches_its_reference::<ContainerActor<AgentContainer<StockRuns>>>("cicada.agent-container");
        matches_its_reference::<ContainerActor<DoorContainer<StockRuns>>>("cicada.agent-run.door");
    }

    const LIMITS: &str = r#"
        [limits]
        default = { time = "PT5M", cpuMillis = 1000, memoryBytes = 1073741824, outputBytes = 104857600 }
        max = { time = "PT1H", cpuMillis = 2000, memoryBytes = 4294967296, outputBytes = 1073741824 }
    "#;

    /// The catalog of the guide's example needs nothing else. Each mistake stops the start and names its variable.
    #[test]
    fn a_catalog_that_cannot_be_used_is_an_error_that_names_the_variable() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("agents.toml");
        let at = file.to_str().unwrap();
        let read = |catalog: &str, more: &[(&str, &str)]| {
            std::fs::write(&file, catalog).unwrap();
            Agents::from_env(&env(&[&[(AGENTS, at)], more].concat()))
        };
        assert!(Agents::from_env(&env(&[(AGENTS, " ")])).unwrap().is_none(), "blank is unset");
        assert!(read(LIMITS, &[]).unwrap().unwrap().secrets.is_none());
        for (catalog, why) in [
            ("", "missing field `limits`"),
            (&*format!("{LIMITS}\n[imagse.scanner]"), "unknown field `imagse`"),
            (&*LIMITS.replace("PT5M", "PT2H"), "limits"),
        ] {
            let error = read(catalog, &[]).unwrap_err();
            assert!(error.starts_with(&format!("CICADA_AGENTS: {at}: ")) && error.contains(why), "{error}");
        }
        let error = Agents::from_env(&env(&[(AGENTS, "no-such.toml")])).unwrap_err();
        assert!(error.starts_with("CICADA_AGENTS: no-such.toml: "), "{error}");

        let tools = format!(
            "{LIMITS}\n[mcp.github]\nurl = \"https://mcp.example.com/\"\nsecret = \"github-token\"\n\
             [mcp.github.tools]\nget_issue = {{ marks = [] }}"
        );
        let error = read(&tools, &[]).unwrap_err();
        assert!(error.starts_with("CICADA_AGENTS_SECRETS: not set") && error.contains("github-token"), "{error}");
        let error = read(&tools, &[(SECRETS, "no-such-folder")]).unwrap_err();
        assert_eq!(error, "CICADA_AGENTS_SECRETS: no-such-folder is not a folder");
        let secrets = folder.path().to_str().unwrap();
        assert!(read(&tools, &[(SECRETS, secrets)]).unwrap().unwrap().secrets.is_some());
    }

    #[test]
    fn a_type_of_the_agent_runs_without_a_catalog_is_an_error_that_names_the_variable() {
        let args = |line: &str| line.split(' ').map(Into::into).collect::<Vec<_>>();
        for (line, types) in [
            ("cicada-server serve --store a.db --types cicada.event,cicada.agent-run", ""),
            ("cicada-server worker --server http://127.0.0.1:1", "cicada.agent-container, cicada.agent-run.door"),
        ] {
            let error = crate::app(&args(line), &env(&[("CICADA_TYPES", types)])).unwrap_err();
            assert!(error.starts_with("CICADA_AGENTS: not set, and the type cicada.agent-"), "{error}");
        }
        assert!(crate::app(&args("cicada-server serve --store a.db --types cicada.event"), &env(&[])).is_ok());
    }

    #[test]
    fn agent_runs_need_a_place_for_their_outputs() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("agents.toml");
        std::fs::write(&file, LIMITS).unwrap();
        let args = |line: &str| line.split(' ').map(Into::into).collect::<Vec<_>>();
        let worker = args("cicada-server worker --server http://127.0.0.1:1");
        let catalog = (AGENTS, file.to_str().unwrap());
        // The folder of the image is not used by a worker over HTTP.
        let image = ("CICADA_IMAGE_OUTPUTS", folder.path().to_str().unwrap());
        for (args, set) in [(args("cicada-server dev"), vec![catalog]), (worker.clone(), vec![catalog, image])] {
            let error = crate::app(&args, &env(&set)).unwrap_err();
            assert!(error.starts_with("CICADA_AGENTS: ") && error.contains("set CICADA_OUTPUTS"), "{error}");
        }
        let outputs = ("CICADA_OUTPUTS", folder.path().to_str().unwrap());
        assert!(crate::app(&worker, &env(&[catalog, outputs])).is_ok());
        let get = args("cicada-server get actors");
        assert!(crate::app(&get, &env(&[(AGENTS, "no-such.toml")])).is_ok(), "an operator command reads none");
    }
}
