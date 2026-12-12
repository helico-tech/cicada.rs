//! The run's output schema: its validator, and the check of a value on a thread with a large stack, shared by the
//! runner's check of `/out/result.json` and the MCP server's `submit_result`.

use jsonschema::{Draft as SchemaDraft, Retrieve, Uri, Validator};
use serde_json::Value;

/// A retriever that refuses every address: the schema loads nothing from outside itself.
struct NoRetriever;

impl Retrieve for NoRetriever {
    fn retrieve(&self, uri: &Uri<String>) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        Err(format!("{uri} is outside the schema, and the runner loads nothing").into())
    }
}

/// The validator of the output schema: draft 2020-12, no format asserted, nothing loaded, as `cicada-axum` checks.
pub(crate) fn validator(schema: &Value) -> Result<Validator, String> {
    jsonschema::options()
        .with_draft(SchemaDraft::Draft202012)
        .should_validate_formats(false)
        .with_retriever(NoRetriever)
        .build(schema)
        .map_err(|error| error.to_string().split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The stack of the thread that checks a value: the validator recurses per level of the value.
const CHECK_STACK: usize = 64 << 20;

/// The first `most` places where `value` does not match `schema`, each as `at <place>: <why>`, on a thread with
/// [`CHECK_STACK`] of stack; empty when it matches. `Err` when the thread cannot start.
pub(crate) fn problems(schema: &Validator, value: &Value, most: usize) -> Result<Vec<String>, String> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().name("cicada-sandbox-check".into()).stack_size(CHECK_STACK);
        let check = thread.spawn_scoped(scope, || {
            schema
                .iter_errors(value)
                .take(most)
                .map(|error| {
                    let place = error.instance_path().to_string();
                    let at = if place.is_empty() { "the top level" } else { &place };
                    format!("at {at}: {error}")
                })
                .collect()
        });
        match check {
            Ok(handle) => Ok(handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))),
            Err(error) => Err(format!("cannot start the check: {error}")),
        }
    })
}
