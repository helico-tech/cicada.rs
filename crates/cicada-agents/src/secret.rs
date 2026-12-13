//! Secrets by name: [`SecretStore`], with [`FolderSecrets`] for Docker's and Kubernetes' secret folders. The real
//! key of a run's door comes from one; never from the spec, the catalog or the agent (ADR 0097).

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Where the host keeps its secrets, by name, such as the real key of the LLM that the catalog's
/// [`keySecret`](crate::LlmConfig::key_secret) names.
///
/// `get` is synchronous, as the container job reads the key when it writes a container's inputs, in a synchronous
/// function. So it must not block for long: a file read, or a value that a store over the network keeps fresh by
/// itself and answers from memory.
pub trait SecretStore: Send + Sync {
    /// The secret `name`; `None` when the store has none of that name, `Err` when it cannot tell or the name is not
    /// one it takes.
    fn get(&self, name: &str) -> Result<Option<Secret>, SecretError>;
}

/// A secret's bytes. It prints as `Secret(..)`, never its bytes.
///
/// ```
/// use cicada_agents::Secret;
///
/// let secret = Secret::new("sk-ant-api03-example");
/// assert_eq!(format!("{secret:?}"), "Secret(..)");
/// assert_eq!(secret.expose(), b"sk-ant-api03-example");
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    /// The secret of `bytes`.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Secret(bytes.into())
    }

    /// Its bytes, as stored: the caller trims what it must not send.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Why a [`SecretStore`] gives no answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SecretError {
    /// The name is not one the store takes; [`FolderSecrets`] takes one or more of `A-Za-z0-9._-`, not `.` or `..`.
    #[error("secret {name:?}: {message}")]
    Name {
        /// The name, as asked.
        name: String,
        /// Why.
        message: String,
    },
    /// The store cannot read the secret.
    #[error("cannot read the secret {name:?}: {source}")]
    Read {
        /// The secret's name.
        name: String,
        /// Why.
        source: io::Error,
    },
}

/// The secrets of a folder, one file each, named after the secret: the folder Docker mounts its secrets in
/// (`/run/secrets`), or a Kubernetes secret's volume. A secret's name is one or more of `A-Za-z0-9._-`, not `.` or
/// `..`, so it names a file in the folder and nothing outside it.
///
/// ```
/// use cicada_agents::{FolderSecrets, SecretStore};
///
/// let folder = tempfile::tempdir()?;
/// std::fs::write(folder.path().join("anthropic-key"), "sk-ant-api03-example\n")?;
/// let secrets = FolderSecrets::new(folder.path());
/// assert_eq!(secrets.get("anthropic-key")?.unwrap().expose(), b"sk-ant-api03-example\n");
/// assert!(secrets.get("other-key")?.is_none());
/// assert!(secrets.get("../anthropic-key").is_err());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct FolderSecrets {
    folder: PathBuf,
}

impl FolderSecrets {
    /// The secrets of the folder `folder`.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        FolderSecrets { folder: folder.into() }
    }
}

impl SecretStore for FolderSecrets {
    fn get(&self, name: &str) -> Result<Option<Secret>, SecretError> {
        check_secret_name(name).map_err(|message| SecretError::Name { name: name.to_owned(), message })?;
        match std::fs::read(self.folder.join(name)) {
            Ok(bytes) => Ok(Some(Secret(bytes))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(SecretError::Read { name: name.to_owned(), source }),
        }
    }
}

/// The secret `name` of `store`, or why there is none, naming the secret: no store, no such secret, or the store's
/// error.
pub(crate) fn read_secret(store: Option<&dyn SecretStore>, name: &str) -> Result<Secret, String> {
    let Some(store) = store else {
        return Err(format!("the secret {name:?} cannot be read: this node has no secret store"));
    };
    match store.get(name) {
        Ok(Some(secret)) => Ok(secret),
        Ok(None) => Err(format!("the secret store has no secret {name:?}")),
        Err(error) => Err(error.to_string()),
    }
}

/// The rule of a secret's name: one or more of `A-Za-z0-9._-`, not `.` or `..`; `Err` with why.
pub(crate) fn check_secret_name(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name != "."
        && name != ".."
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if valid { Ok(()) } else { Err("not a secret's name, one or more of A-Za-z0-9._-, not . or ..".to_owned()) }
}
