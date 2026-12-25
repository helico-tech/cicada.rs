//! Contract snapshots and state samples: catch contract and state changes in a test run instead of at deploy time.

use std::fs;
use std::path::Path;

use cicada::contract::{Contract, canonical_json};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// The environment variable that makes [`assert_contracts_match`] rewrite the snapshots instead of comparing.
pub const UPDATE_CONTRACTS_ENV: &str = "CICADA_UPDATE_CONTRACTS";

/// Asserts that `contracts` equal the snapshots in `directory`, so that a contract change shows up in a test run instead
/// of failing node start against the registry during a deploy (a node refuses a contract that differs from the one
/// registered for its type name at the same version). With `CICADA_UPDATE_CONTRACTS=true` it records a changed
/// contract whose version was raised, and a changed description.
///
/// Each type has one file, `<directory>/<type name>.json`, holding its contract as `GET /types` serves it
/// (pretty printed, keys sorted), with its version and base version when they are not 1 and 0. A missing file is
/// written and the type passes, so the first run records the snapshots; commit them. A file that differs fails the
/// assertion with what changed: the state schema, the first state, and which message types were added, removed or
/// changed. A changed contract also follows the rule of [`version_problem`]: one whose versions were raised fails with
/// a request to record it, which update mode does; any other change fails also in update mode and writes nothing, so
/// raise `VERSION` first. A snapshot of an earlier version with a `key` entry, or without version fields, reads as the
/// same contract at version 1 and base version 0. Formatting and descriptions (the doc comments of the types) do not
/// matter: contracts are compared by their hash, which leaves them out. Update mode writes every file whose text
/// differs, so it also brings a changed description into its snapshot. Get a type's contract with
/// [`cicada::actor::contract_of`].
///
/// ```no_run
/// # use cicada::actor::contract_of;
/// # fn types() -> Vec<cicada::contract::Contract> { vec![] }
/// cicada_test::assert_contracts_match("tests/contracts", &types());
/// ```
///
/// # Panics
///
/// Listing every type whose contract differs and is not recorded, or when two contracts map to the same file.
pub fn assert_contracts_match(directory: impl AsRef<Path>, contracts: &[Contract]) {
    let update = std::env::var(UPDATE_CONTRACTS_ENV).is_ok_and(|v| v == "true");
    if let Err(e) = check_contracts(directory.as_ref(), contracts, update) {
        panic!("{e}");
    }
}

/// [`assert_contracts_match`] as a result, with an explicit `update` flag.
pub fn check_contracts(directory: &Path, contracts: &[Contract], update: bool) -> Result<(), String> {
    let mut names: Vec<(String, &str)> =
        contracts.iter().map(|c| (snapshot_file_name(c), c.type_name().as_str())).collect();
    names.sort();
    for pair in names.windows(2) {
        if pair[0].0 == pair[1].0 {
            panic!("Types [{}, {}] share the snapshot file {}", pair[0].1, pair[1].1, pair[0].0);
        }
    }
    fs::create_dir_all(directory).map_err(|e| format!("Cannot create {}: {e}", directory.display()))?;
    let mut problems = Vec::new();
    for contract in contracts {
        let file = directory.join(snapshot_file_name(contract));
        let recorded = if file.exists() { Some(read_snapshot(&file)?) } else { None };
        let problem = match &recorded {
            // Descriptions are not in the hash: only an update writes a file that differs in them alone.
            Some(r) if r.hash() == contract.hash() && !update => continue,
            Some(r) if r.hash() == contract.hash() => None,
            Some(r) => match version_problem(r, contract) {
                Some(problem) => Some((problem, r)),
                None if update => None,
                None => Some((
                    format!(
                        "{}: the contract changed with {}; run with {UPDATE_CONTRACTS_ENV}=true to record it",
                        contract.type_name(),
                        versions(contract)
                    ),
                    r,
                )),
            }
            .map(|(problem, r)| {
                let hint = if same_versions(r, contract) { " (delete the snapshot to record a new type)" } else { "" };
                (format!("{problem}{hint}"), r)
            }),
            None => None,
        };
        match problem {
            Some((problem, r)) => problems.push(format!(
                "{problem}\n  in {}:\n{}",
                file.display(),
                describe_changes(r, contract).iter().map(|c| format!("  - {c}")).collect::<Vec<_>>().join("\n")
            )),
            None => {
                let text = serde_json::to_string_pretty(&sorted(&contract.to_json())).expect("JSON") + "\n";
                if recorded.is_some() && fs::read_to_string(&file).is_ok_and(|old| old == text) {
                    continue;
                }
                fs::write(&file, text).map_err(|e| format!("Cannot write {}: {e}", file.display()))?;
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("Contracts differ from their snapshots:\n{}", problems.join("\n")))
    }
}

/// What is wrong with the change from the recorded contract `old` to `new` of the same type, by the version rule of
/// ADR 0100, or `None` when there is nothing wrong: the hashes are equal, or the change raised the version or the base
/// version and lowered neither. A raise is still a change to record (a snapshot) or to register (a node).
///
/// - Both numbers equal and another hash: `billing.invoice: the contract changed and its version did not; raise
///   VERSION to 2, or give the type a new name`. [`check_contracts`] adds `(delete the snapshot to record a new type)`.
/// - Either number lower: a sentence that names both pairs, as neither may go down.
///
/// [`check_contracts`] refuses such a change also in update mode; the check of the ready-made actors' references and
/// of the container job fixtures go through it too.
pub fn version_problem(old: &Contract, new: &Contract) -> Option<String> {
    let name = new.type_name();
    let (old_v, old_b, new_v, new_b) = (old.version(), old.base_version(), new.version(), new.base_version());
    if old.hash() == new.hash() {
        None
    } else if (old_v, old_b) == (new_v, new_b) {
        Some(format!(
            "{name}: the contract changed and its version did not; raise VERSION to {}, or give the type a new name",
            u64::from(old_v) + 1
        ))
    } else if new_v < old_v || new_b < old_b {
        Some(format!(
            "{name}: the contract went from {} to {}; neither number may go down",
            versions_pair(old_v, old_b),
            versions_pair(new_v, new_b)
        ))
    } else {
        None
    }
}

/// Whether `old` and `new` have the same version and base version.
fn same_versions(old: &Contract, new: &Contract) -> bool {
    (old.version(), old.base_version()) == (new.version(), new.base_version())
}

/// `version 2`, or `version 2 and base version 1` when the base version is not 0.
fn versions(contract: &Contract) -> String {
    match contract.base_version() {
        0 => format!("version {}", contract.version()),
        base => versions_pair(contract.version(), base),
    }
}

fn versions_pair(version: u32, base_version: u32) -> String {
    format!("version {version} and base version {base_version}")
}

/// What changed from `old` to `new`, one line per change: the type name, the state schema, the first state
/// ([`Actor::create_on_send`](cicada::Actor::create_on_send)) added, removed or changed, each message type added,
/// removed or changed, and the version and the base version, such as `version 1 -> 2`; the hashes when nothing else
/// differs.
pub fn describe_changes(old: &Contract, new: &Contract) -> Vec<String> {
    let mut changes = Vec::new();
    if old.type_name() != new.type_name() {
        changes.push(format!("type name changed: {} -> {}", old.type_name(), new.type_name()));
    }
    if old.state_schema() != new.state_schema() {
        changes.push("state schema changed".to_owned());
    }
    match (old.create_on_send(), new.create_on_send()) {
        (None, Some(_)) => changes.push("first state (create_on_send) added".to_owned()),
        (Some(_), None) => changes.push("first state (create_on_send) removed".to_owned()),
        (Some(o), Some(n)) if canonical_json(o) != canonical_json(n) => {
            changes.push("first state (create_on_send) changed".to_owned());
        }
        _ => {}
    }
    let (old_m, new_m) = (old.message_schemas(), new.message_schemas());
    changes.extend(new_m.keys().filter(|k| !old_m.contains_key(*k)).map(|k| format!("message type added: {k}")));
    changes.extend(old_m.keys().filter(|k| !new_m.contains_key(*k)).map(|k| format!("message type removed: {k}")));
    changes.extend(
        old_m
            .iter()
            .filter(|(k, v)| new_m.get(*k).is_some_and(|n| n != *v))
            .map(|(k, _)| format!("message type changed: {k}")),
    );
    if old.version() != new.version() {
        changes.push(format!("version {} -> {}", old.version(), new.version()));
    }
    if old.base_version() != new.base_version() {
        changes.push(format!("base version {} -> {}", old.base_version(), new.base_version()));
    }
    if changes.is_empty() {
        changes.push(format!("contract hash changed: {} -> {}", old.hash(), new.hash()));
    }
    changes
}

/// `sync` → `sync.json`: the type name, which is safe as a file name.
pub fn snapshot_file_name(contract: &Contract) -> String {
    format!("{}.json", contract.type_name())
}

fn read_snapshot(file: &Path) -> Result<Contract, String> {
    let text = fs::read_to_string(file).map_err(|e| format!("Snapshot {} cannot be read: {e}", file.display()))?;
    let json: Value =
        serde_json::from_str(&text).map_err(|e| format!("Snapshot {} is not a contract: {e}", file.display()))?;
    Contract::from_json(&json).map_err(|e| format!("Snapshot {} is not a contract: {e}", file.display()))
}

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&o[k]))).collect::<Map<_, _>>())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// Writes `state` as a state sample to `<directory>/<name>.json`, unless that file exists: samples are a record of
/// states that instances in a store may hold, so an existing one is never overwritten. Use it with
/// [`assert_state_decodes`] to keep one sample per shape the state ever had. Returns true when the file was written.
///
/// # Panics
///
/// When `name` is not a plain file name or the file cannot be written.
pub fn record_state_sample<S: Serialize>(directory: impl AsRef<Path>, name: &str, state: &S) -> bool {
    let directory = directory.as_ref();
    assert!(
        !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "._-".contains(c)),
        "Sample name must be letters, digits, '.', '_' or '-', was '{name}'"
    );
    let file = directory.join(format!("{name}.json"));
    if file.exists() {
        return false;
    }
    fs::create_dir_all(directory).expect("create the samples directory");
    let json = serde_json::to_string_pretty(&serde_json::to_value(state).expect("state encodes")).expect("JSON") + "\n";
    fs::write(&file, json).expect("write the sample");
    true
}

/// Asserts that every `*.json` file in `directory` decodes as state type `S`, the way a node decodes stored state. State
/// that does not decode fails every turn of its instance, so a change to a state type must keep old states readable:
/// add fields with `#[serde(default)]`, do not rename or remove required ones, do not change their types.
///
/// # Panics
///
/// Naming every sample that does not decode, or when `directory` holds no sample.
pub fn assert_state_decodes<S: DeserializeOwned>(directory: impl AsRef<Path>) {
    if let Err(e) = check_state_decodes::<S>(directory.as_ref()) {
        panic!("{e}");
    }
}

/// [`assert_state_decodes`] as a result.
pub fn check_state_decodes<S: DeserializeOwned>(directory: &Path) -> Result<(), String> {
    let type_name = std::any::type_name::<S>();
    let mut samples: Vec<_> = fs::read_dir(directory)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "json"))
                .collect()
        })
        .unwrap_or_default();
    samples.sort();
    if samples.is_empty() {
        return Err(format!("No state samples (*.json) in {} for {type_name}", directory.display()));
    }
    let problems: Vec<String> = samples
        .iter()
        .filter_map(|file| {
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let text = fs::read_to_string(file).ok()?;
            match serde_json::from_str::<S>(&text) {
                Ok(_) => None,
                Err(e) => Some(format!("{name}: {e}")),
            }
        })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "State samples of {type_name} no longer decode; instances holding such state would fail every turn:\n{}",
            problems.iter().map(|p| format!("  - {p}")).collect::<Vec<_>>().join("\n")
        ))
    }
}
