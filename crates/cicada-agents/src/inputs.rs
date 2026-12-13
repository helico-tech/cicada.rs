//! A run's stored inputs (ADR 0104): the record a run writes under its outputs key, `/cicada/run.json`, and the check
//! of a spec's stored inputs against the records and listings of the runs that made them.

use std::collections::BTreeMap;

use cicada_containers::{CopyFile, OutputStore, StoredCopy, StoredFile};
use serde::{Deserialize, Serialize};

use crate::egress::{Mark, Marks};
use crate::end::{Stored, read_capped};
use crate::policy::{Refusal, Resolved};
use crate::spec::{RunSpec, one_line, quoted};

/// The path of a run's record in its outputs.
pub(crate) const RECORD_FILE: &str = "/cicada/run.json";
/// The most bytes of a record the check reads.
pub(crate) const MAX_RECORD_BYTES: usize = 64 * 1024;
/// The format of a record.
const RECORD_FORMAT: u32 = 1;

/// A run's record: its format and its marks, with those its own stored inputs brought.
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    format: u32,
    #[serde(default)]
    marks: Marks,
}

/// Why the stored inputs were not checked.
#[derive(Debug)]
pub(crate) enum Unchecked {
    /// A stored input breaks a rule.
    Refused(Refusal),
    /// The output store could not answer.
    Unavailable(String),
}

/// A stored input as the check found it: the file in the store, its size in the listing, and the marks of the run that
/// made it.
#[derive(Debug)]
pub(crate) struct Found {
    name: String,
    outputs: String,
    path: String,
    bytes: u64,
    marks: Marks,
}

/// The stored inputs of `spec`, in the order of their names, each checked before the policy: its key has the runs'
/// `prefix` and a record that parses with format 1 (`input.outputs`), and its listing has the file (`input.missing`).
/// Each key is listed and its record read once.
pub(crate) async fn find(store: &dyn OutputStore, prefix: &str, spec: &RunSpec) -> Result<Vec<Found>, Unchecked> {
    let mut producers: BTreeMap<&str, (Vec<StoredFile>, Marks)> = BTreeMap::new();
    let mut found = Vec::with_capacity(spec.stored_inputs.len());
    for (name, input) in &spec.stored_inputs {
        let outputs = input.outputs.as_str();
        let refuse = |rule: &str, why: String| {
            let message = format!("stored input {}: outputs {}: {why}", quoted(name), quoted(outputs));
            Unchecked::Refused(Refusal::new(rule, message))
        };
        if !outputs.starts_with(prefix) {
            return Err(refuse("input.outputs", format!("not an agent run's: no runs' prefix {}", quoted(prefix))));
        }
        if !producers.contains_key(outputs) {
            let unavailable = |e: cicada_containers::OutputError| {
                Unchecked::Unavailable(format!("the output store failed on {}: {e}", quoted(outputs)))
            };
            let listed = store.files(outputs).await.map_err(unavailable)?;
            let record =
                read_capped(store, outputs, &listed, RECORD_FILE, MAX_RECORD_BYTES).await.map_err(unavailable)?;
            let marks = record_marks(record).map_err(|why| refuse("input.outputs", why))?;
            producers.insert(outputs, (listed, marks));
        }
        let (listed, marks) = &producers[outputs];
        let path = format!("/out/{}", input.path);
        let Some(file) = listed.iter().find(|file| file.path == path) else {
            return Err(refuse("input.missing", format!("no file {}", quoted(&path))));
        };
        found.push(Found {
            name: name.clone(),
            outputs: outputs.to_owned(),
            path,
            bytes: file.size,
            marks: marks.clone(),
        });
    }
    Ok(found)
}

/// The marks of a producer's record, or why it is not an agent run's.
fn record_marks(record: Stored) -> Result<Marks, String> {
    let why = |what: String| format!("{what}: not the outputs of an agent run of 0.37.0 or later");
    let bytes = match record {
        Stored::Missing => return Err(why(format!("no {RECORD_FILE}"))),
        Stored::TooLarge(size) => return Err(why(format!("{RECORD_FILE} is {size} bytes, over {MAX_RECORD_BYTES}"))),
        Stored::Read(bytes) => bytes,
    };
    let record: Record = serde_json::from_slice(&bytes)
        .map_err(|e| why(format!("{RECORD_FILE} does not parse: {}", one_line(&e.to_string()))))?;
    if record.format != RECORD_FORMAT {
        return Err(why(format!("{RECORD_FILE} has format {}, not {RECORD_FORMAT}", record.format)));
    }
    Ok(record.marks)
}

/// The rules of the stored inputs `found` after the policy, and their copies: their sizes add up to at most the run's
/// `inputBytes` (`input.size`); each brings the part `input <name>` to the `private` and `untrusted` marks its
/// producer's record holds, never to `exit`, into `resolved`'s marks, which then pass the trifecta rule (`trifecta`).
pub(crate) fn apply(found: &[Found], resolved: &mut Resolved) -> Result<Vec<StoredCopy>, Refusal> {
    let bytes = found.iter().fold(0u64, |sum, input| sum.saturating_add(input.bytes));
    let max = resolved.limits.input_bytes;
    if bytes > max {
        let message = format!("the stored inputs are {bytes} bytes, over the run's inputBytes, {max}");
        return Err(Refusal::new("input.size", message));
    }
    for input in found {
        let part = format!("input {}", input.name);
        if !input.marks.private.is_empty() {
            resolved.marks.add(Mark::Private, &part);
        }
        if !input.marks.untrusted.is_empty() {
            resolved.marks.add(Mark::Untrusted, &part);
        }
    }
    resolved.marks.check()?;
    let copies = found
        .iter()
        .map(|input| StoredCopy::new(&input.outputs, &input.path, format!("/in/{}", input.name), input.bytes))
        .collect();
    Ok(copies)
}

/// Writes the record of the run whose outputs key is `outputs`, with its `marks`; the store's error as text.
pub(crate) async fn write_record(store: &dyn OutputStore, outputs: &str, marks: &Marks) -> Result<(), String> {
    let record = Record { format: RECORD_FORMAT, marks: marks.clone() };
    let json = serde_json::to_vec(&record).expect("a record has string keys");
    store
        .put_file(outputs, &CopyFile::new(RECORD_FILE, json))
        .await
        .map_err(|e| format!("the output store failed to keep the run's record {RECORD_FILE}: {e}"))
}
