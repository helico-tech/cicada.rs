//! The secret store (`specs/agent-run`, "Secrets come from a secret store").

use cicada_agents::{FolderSecrets, Secret, SecretError, SecretStore};

#[test]
fn a_secret_file_is_read_as_it_is() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("anthropic-key"), b"sk-ant-api03-example\n").unwrap();
    std::fs::write(folder.path().join("..data"), b"kubernetes' own").unwrap();
    let secrets = FolderSecrets::new(folder.path());
    assert_eq!(secrets.get("anthropic-key").unwrap(), Some(Secret::new("sk-ant-api03-example\n")));
    assert_eq!(secrets.get("..data").unwrap().unwrap().expose(), b"kubernetes' own");
}

/// Scenario: A missing secret file.
#[test]
fn a_missing_secret_file_is_none() {
    let folder = tempfile::tempdir().unwrap();
    assert_eq!(FolderSecrets::new(folder.path()).get("anthropic-key").unwrap(), None);
}

/// Scenario: A bad name. The store reads no file: one beside the folder stays unread.
#[test]
fn a_bad_name_is_an_error_and_reads_nothing() {
    let outer = tempfile::tempdir().unwrap();
    let folder = outer.path().join("secrets");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(outer.path().join("key"), b"outside").unwrap();
    let secrets = FolderSecrets::new(&folder);
    for name in ["../key", "", ".", "..", "a/b", "/etc/passwd", "key name"] {
        match secrets.get(name) {
            Err(SecretError::Name { name: bare, message }) => {
                assert_eq!(bare, name, "the bare name");
                assert!(message.contains("not a secret's name"), "{message}");
            }
            other => panic!("{name:?}: {other:?}"),
        }
    }
    let error = secrets.get("../key").unwrap_err().to_string();
    assert_eq!(error, r#"secret "../key": not a secret's name, one or more of A-Za-z0-9._-, not . or .."#);
}

/// A folder in place of the file is an error the store cannot read past.
#[test]
fn an_unreadable_secret_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("anthropic-key")).unwrap();
    let error = FolderSecrets::new(folder.path()).get("anthropic-key").unwrap_err();
    assert!(matches!(error, SecretError::Read { ref name, .. } if name == "anthropic-key"), "{error:?}");
}

/// Scenario: A secret in a log.
#[test]
fn a_secret_prints_no_bytes() {
    let secret = Secret::new("sk-ant-api03-example");
    assert_eq!(format!("{secret:?}"), "Secret(..)");
    assert_eq!(format!("{:?}", Some(&secret)), "Some(Secret(..))");
}
