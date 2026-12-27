//! The stored files of a container job over HTTP (ADR 0141): their list, and one of them as a download. The contents
//! and the names come from a container, so no answer lets a browser run them on the node's address.

use std::sync::Arc;

use aide::generate::GenContext;
use aide::openapi::{Header, MediaType, Operation, ReferenceOr, SchemaObject};
use aide::operation::OperationOutput;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use cicada::address::percent;
use cicada::api::containers::{ContainerFileListView, ContainerFileView};
use cicada::api::problem_types;
use cicada_axum::support::{self, ApiError, ApiProblem, Params, json, no_such_instance, run};
use futures::TryStreamExt;
use schemars::JsonSchema;

use super::{LogOf, Served, container_job, failed};
use crate::log_reader::{JobLog, LogError, in_time, late_store};
use crate::{OpenFile, OutputError, OutputStore, OutputsReport, clean_output_path};

/// What a browser gets for a file that it must not take for a page, a picture or a script.
const BYTES: &str = "application/octet-stream";
const TEXT: &str = "text/plain; charset=utf-8";

#[allow(dead_code)]
#[derive(JsonSchema)]
pub(super) struct FileQuery {
    /// The absolute path of the file in the container, e.g. `/out/changes/changes.patch`. A path with `..` or a control
    /// character is refused.
    path: String,
}

/// The contents of a file, as the body of a response.
pub struct FileBody;

impl OperationOutput for FileBody {
    type Inner = Self;

    fn operation_response(_: &mut GenContext, _: &mut Operation) -> Option<aide::openapi::Response> {
        let schema = |json_schema| SchemaObject { json_schema, external_docs: None, example: None };
        let binary = MediaType {
            schema: Some(schema(schemars::json_schema!({"type": "string", "format": "binary"}))),
            ..MediaType::default()
        };
        let header = |description: &str, json_schema| {
            ReferenceOr::Item(Header {
                description: Some(description.to_owned()),
                style: Default::default(),
                required: true,
                deprecated: None,
                format: aide::openapi::ParameterSchemaOrContent::Schema(schema(json_schema)),
                example: None,
                examples: Default::default(),
                extensions: Default::default(),
            })
        };
        let text = || schemars::json_schema!({"type": "string"});
        let length = schemars::json_schema!({"type": "integer", "format": "uint64", "minimum": 0});
        Some(aide::openapi::Response {
            description: "The contents. `Content-Type` is `text/plain; charset=utf-8` for `.txt`, `.log`, `.md`, \
                          `.json`, `.jsonl`, `.csv`, `.patch` and `.diff`, `image/png`, `image/jpeg`, `image/gif` or \
                          `image/webp` for those images, and `application/octet-stream` for all else, HTML, SVG and \
                          scripts included."
                .to_owned(),
            headers: [
                ("Content-Length", header("The size in bytes; a body that ends before it is not whole.", length)),
                (
                    "Content-Disposition",
                    header(
                        "`attachment` with the name of the file, so that a browser saves it and does not open it: \
                         `filename` in ASCII, with `_` for quotes, backslashes and other characters, and `filename*` \
                         with the whole name, percent-encoded as UTF-8 (RFC 6266).",
                        text(),
                    ),
                ),
                ("X-Content-Type-Options", header("`nosniff`.", text())),
            ]
            .map(|(name, header)| (name.to_owned(), header))
            .into_iter()
            .collect(),
            content: [BYTES, "text/plain", "image/*"]
                .map(|kind| (kind.to_owned(), binary.clone()))
                .into_iter()
                .collect(),
            ..Default::default()
        })
    }
}

/// The store that can have the files of the job of `at`, and the name of its container.
fn place<'a>(job: &'a LogOf, at: &'a JobLog) -> Option<(&'a Arc<dyn OutputStore>, &'a str)> {
    let (_, store) = job.served.routes.places(job.address.type_name().as_str());
    let (name, _) = at.name.as_ref().filter(|_| at.in_store)?;
    Some((store?, name))
}

/// The answer of the output store, whose failure is a `503`.
async fn answered<T>(read: impl Future<Output = Result<T, OutputError>>) -> Result<T, ApiError> {
    in_time(read, late_store).await.map_err(|e| failed(LogError::Outputs(e)))
}

/// The stored files of the job of `at`. A `404` when the job is gone and nothing is stored of it.
async fn files(job: &LogOf, at: &JobLog) -> Result<Vec<ContainerFileView>, ApiError> {
    let Some((store, name)) = place(job, at) else {
        return if job.status.is_none() { Err(no_such_instance(&job.address).into()) } else { Ok(Vec::new()) };
    };
    let files = answered(store.files(name)).await?;
    if job.status.is_none() && files.is_empty() && answered(store.log_end(name)).await?.lines == 0 {
        return Err(no_such_instance(&job.address).into());
    }
    Ok(files.into_iter().map(|file| ContainerFileView { path: file.path, size: file.size, mode: file.mode }).collect())
}

pub(super) async fn list(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let address = container_job(&served.system, req.uri()).await?;
        let (job, at) = LogOf::look_up(served, address).await?;
        let items = files(&job, &at).await?;
        // A collection that failed says how many files it stored before that.
        let any = |report: &OutputsReport| report.error.is_none() || report.stored > 0;
        let kept = if at.ended { job.outputs.as_ref().is_some_and(any) } else { place(&job, &at).is_some() };
        let view = ContainerFileListView { stored: kept || !items.is_empty(), items, complete: at.ended };
        Ok(json(StatusCode::OK, &view))
    })
    .await
}

pub(super) async fn download(State(served): State<Arc<Served>>, req: Request) -> Response {
    run(support::instance(&req), async move {
        let params = Params::of(req.uri())?;
        let path = params.get("path").ok_or_else(|| ApiProblem::bad_request("path is required: that of a file"))?;
        let path = clean_output_path(path).map_err(|e| ApiProblem::bad_request(format!("path: {}", e.message)))?;
        let address = container_job(&served.system, req.uri()).await?;
        let (job, at) = LogOf::look_up(served, address).await?;
        let file = match place(&job, &at) {
            Some((store, name)) => answered(store.open_file(name, &path)).await?,
            None => None,
        };
        let Some(file) = file else {
            files(&job, &at).await?; // the 404 of a job that is not there
            let why = format!("No file {path} of {} is stored here", job.address);
            return Err(ApiProblem::new(StatusCode::NOT_FOUND, problem_types::NO_SUCH_FILE, "No such file", why).into());
        };
        Ok(attachment(file, job.address.to_string()))
    })
    .await
}

/// The response that a browser saves under the file's own name. A read that fails on the way cuts the body short of its
/// `Content-Length`; the cause goes into the node's log alone, with `job`, whose file it is.
pub fn attachment(file: OpenFile, job: String) -> Response {
    let name = file.path.rsplit('/').next().unwrap_or_default();
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type(name)));
    headers.insert(header::CONTENT_LENGTH, file.size.into());
    headers.insert(header::CONTENT_DISPOSITION, disposition(name));
    headers.insert(HeaderName::from_static("x-content-type-options"), HeaderValue::from_static("nosniff"));
    let path = file.path;
    let contents = file.contents.map_ok(Bytes::from).inspect_err(move |error| {
        tracing::warn!("The download of {path} of {job} was cut off: {error}");
    });
    (headers, Body::from_stream(contents)).into_response()
}

/// The type of the file `name` by its extension: text and pictures that cannot hold a script, and bytes for all else.
fn content_type(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref().unwrap_or_default() {
        "txt" | "log" | "md" | "json" | "jsonl" | "csv" | "patch" | "diff" => TEXT,
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => BYTES,
    }
}

/// `attachment` with `name` twice (RFC 6266): in plain ASCII for an old client, and whole, percent-encoded as UTF-8.
fn disposition(name: &str) -> HeaderValue {
    let plain = |c: char| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' };
    let ascii: String = name.chars().map(plain).collect();
    // `:` may stand in an address, and not in an `ext-value` (RFC 8187).
    let encoded = percent::encode(name).replace(':', "%3A");
    let value = format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}");
    HeaderValue::try_from(value).expect("both names are ASCII without a control character")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_leave_its_place_in_the_header() {
        let cases = [
            ("report.txt", "report.txt", "report.txt"),
            ("a\";x=.txt", "a__x_.txt", "a%22%3Bx%3D.txt"),
            ("a\\b.txt", "a_b.txt", "a%5Cb.txt"),
            ("résumé.pdf", "r_sum_.pdf", "r%C3%A9sum%C3%A9.pdf"),
            ("50% 'a': b", "50_ _a__ b", "50%25%20%27a%27%3A%20b"),
            ("报告", "__", "%E6%8A%A5%E5%91%8A"),
        ];
        for (name, ascii, whole) in cases {
            let expected = format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{whole}");
            assert_eq!(disposition(name), expected.as_str(), "{name}");
        }
    }

    #[test]
    fn only_text_and_pictures_without_scripts_have_a_type() {
        for name in ["a.txt", "a.LOG", "a.b.md", "a.json", "a.jsonl", "a.csv", "a.patch", "a.diff", ".txt"] {
            assert_eq!(content_type(name), TEXT, "{name}");
        }
        for (name, kind) in
            [("a.png", "png"), ("a.jpg", "jpeg"), ("a.JPEG", "jpeg"), ("a.gif", "gif"), ("a.webp", "webp")]
        {
            assert_eq!(content_type(name), format!("image/{kind}"), "{name}");
        }
        for name in
            ["a.html", "a.htm", "a.xhtml", "a.svg", "a.xml", "a.js", "a.mjs", "a.css", "a.pdf", "a", "txt", "a."]
        {
            assert_eq!(content_type(name), BYTES, "{name}");
        }
    }
}
