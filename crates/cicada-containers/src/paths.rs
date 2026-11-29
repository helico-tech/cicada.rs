//! The path rule of `copy_in`, `copy_out` and `make_dirs`, shared by every runtime so they cannot drift: which paths
//! are files, and which mount of a container a file lies on.

use crate::{ContainerError, ErrorKind};

/// The parts of an absolute `path` without empty and `.` parts; `InvalidSpec` for a relative path, a `..` part or no
/// part at all, with a message that starts with `action` and `name`, such as `copy into job-1`.
pub(crate) fn path_parts<'a>(action: &str, name: &str, path: &'a str) -> Result<Vec<&'a str>, ContainerError> {
    let invalid = |why: &str| ContainerError::new(ErrorKind::InvalidSpec, format!("{action} {name}: {why} {path}"));
    if !path.starts_with('/') {
        return Err(invalid("relative path"));
    }
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    if parts.contains(&"..") {
        return Err(invalid("a `..` part in"));
    }
    if parts.is_empty() {
        return Err(invalid("no file name in"));
    }
    Ok(parts)
}

/// What is mounted at a [`MountTarget`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mounted {
    /// A volume or bind mount, writable or not.
    Mount {
        /// Whether it is writable.
        writable: bool,
    },
    /// A tmpfs, which the runtime mounts only at start, over whatever was written below it.
    Tmpfs,
}

/// A mount of a created container: a volume, a bind mount or a tmpfs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MountTarget {
    /// The parts of its target, without empty and `.` parts.
    pub parts: Vec<String>,
    /// What is mounted there.
    pub mounted: Mounted,
}

impl MountTarget {
    /// The mount at the absolute `target`.
    pub(crate) fn new(target: &str, mounted: Mounted) -> Self {
        let parts = target.split('/').filter(|p| !p.is_empty() && *p != ".").map(str::to_owned).collect();
        Self { parts, mounted }
    }
}

/// Where `path` lands in the created container `name`: its parts (see [`path_parts`]) and the deepest mount strictly
/// above it, `None` for the root. Refuses with `InvalidSpec` a bad path, a path equal to a mount target (a file cannot
/// replace a mount point), a path whose deepest mount is a tmpfs (hidden at start) or a read-only mount, and with
/// `read_only_root` a path on no mount.
pub(crate) fn place<'p, 'm>(
    name: &str,
    path: &'p str,
    read_only_root: bool,
    mounts: &'m [MountTarget],
) -> Result<(Vec<&'p str>, Option<&'m MountTarget>), ContainerError> {
    place_as("copy into", name, path, read_only_root, mounts)
}

/// [`place`] for `action` on the container `name`, such as `make folders in`, which starts each message.
pub(crate) fn place_as<'p, 'm>(
    action: &str,
    name: &str,
    path: &'p str,
    read_only_root: bool,
    mounts: &'m [MountTarget],
) -> Result<(Vec<&'p str>, Option<&'m MountTarget>), ContainerError> {
    let invalid = |why: &str| ContainerError::new(ErrorKind::InvalidSpec, format!("{action} {name}: {path} {why}"));
    let parts = path_parts(action, name, path)?;
    if mounts.iter().any(|m| m.parts == parts) {
        return Err(invalid("is the target of a mount"));
    }
    let mount = deepest_mount(&parts, mounts);
    match mount.map(|m| m.mounted) {
        Some(Mounted::Tmpfs) => return Err(invalid("is on a tmpfs, mounted only at start")),
        Some(Mounted::Mount { writable: false }) => return Err(invalid("is on a read-only mount")),
        None if read_only_root => return Err(invalid("is on the read-only root, on no volume or bind mount")),
        _ => {}
    }
    Ok((parts, mount))
}

/// The most secret files of one start.
pub(crate) const SECRET_FILES_MAX: usize = 16;
/// The most bytes of one secret file.
pub(crate) const SECRET_FILE_MAX_BYTES: usize = 64 * 1024;

/// The cleaned paths of the secret `files` for a start of the container `name` with `mounts`, in order; `InvalidSpec`
/// for any file that breaks a rule of
/// [`start_with_files`](crate::ContainerRuntime::start_with_files): the shared path rule, a control character or a
/// trailing space in its path, a folder that is not the target of a tmpfs or has a volume or bind mount at or below
/// it, a mode above `0o777`, more than [`SECRET_FILES_MAX`] files, one over [`SECRET_FILE_MAX_BYTES`], or a path
/// given twice. Messages name paths and sizes, never contents.
pub(crate) fn secret_paths(
    name: &str,
    files: &[crate::CopyFile],
    mounts: &[MountTarget],
) -> Result<Vec<String>, ContainerError> {
    const ACTION: &str = "start";
    let invalid = |why: String| ContainerError::new(ErrorKind::InvalidSpec, format!("{ACTION} {name}: {why}"));
    if files.len() > SECRET_FILES_MAX {
        return Err(invalid(format!("{} secret files, more than {SECRET_FILES_MAX}", files.len())));
    }
    let mut paths: Vec<String> = Vec::with_capacity(files.len());
    for file in files {
        let path = &file.path;
        if path.chars().any(char::is_control) || path.ends_with(' ') {
            return Err(invalid(format!("the secret file {path:?} has a control character or a trailing space")));
        }
        let parts = path_parts(ACTION, name, path)?;
        let folder = &parts[..parts.len() - 1];
        let tmpfs = mounts.iter().any(|m| m.mounted == Mounted::Tmpfs && m.parts == folder);
        let mount_at_or_below = mounts.iter().any(|m| {
            matches!(m.mounted, Mounted::Mount { .. })
                && m.parts.len() >= folder.len()
                && folder.iter().zip(&m.parts).all(|(a, b)| a == b)
        });
        if !tmpfs || mount_at_or_below {
            return Err(invalid(format!(
                "the secret file {path} is not in the folder of a tmpfs without a volume or bind mount at or below it"
            )));
        }
        if file.mode > 0o777 {
            return Err(invalid(format!("the secret file {path} has the mode {:#o}, above 0o777", file.mode)));
        }
        if file.contents.len() > SECRET_FILE_MAX_BYTES {
            return Err(invalid(format!(
                "the secret file {path} has {} bytes, more than {SECRET_FILE_MAX_BYTES}",
                file.contents.len()
            )));
        }
        let cleaned = format!("/{}", parts.join("/"));
        if paths.contains(&cleaned) {
            return Err(invalid(format!("the secret file {cleaned} is given twice")));
        }
        paths.push(cleaned);
    }
    Ok(paths)
}

/// The deepest mount strictly above the file of `parts`; `None` for the root.
pub(crate) fn deepest_mount<'m>(parts: &[&str], mounts: &'m [MountTarget]) -> Option<&'m MountTarget> {
    mounts
        .iter()
        .filter(|m| m.parts.len() < parts.len() && parts.iter().zip(&m.parts).all(|(a, b)| a == b))
        .max_by_key(|m| m.parts.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RW: Mounted = Mounted::Mount { writable: true };
    const RO: Mounted = Mounted::Mount { writable: false };

    fn kind(result: Result<(Vec<&str>, Option<&MountTarget>), ContainerError>) -> ErrorKind {
        result.unwrap_err().kind
    }

    #[test]
    fn paths_must_be_absolute_without_parent_parts() {
        assert_eq!(path_parts("copy into", "c", "/work//./a").unwrap(), ["work", "a"]);
        for bad in ["work/a", "/work/../etc/passwd", "/", "/./", "//", ""] {
            assert_eq!(path_parts("copy out of", "c", bad).unwrap_err().kind, ErrorKind::InvalidSpec, "{bad:?}");
        }
    }

    fn secret(path: &str, len: usize, mode: u32) -> crate::CopyFile {
        crate::CopyFile { mode, ..crate::CopyFile::new(path, vec![b's'; len]) }
    }

    fn secret_error(files: &[crate::CopyFile], mounts: &[MountTarget]) -> String {
        let error = secret_paths("c", files, mounts).unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidSpec, "{error}");
        assert!(error.message.starts_with("start c: "), "{error}");
        error.message
    }

    #[test]
    fn secret_files_go_into_the_folder_of_a_tmpfs() {
        let mounts = [MountTarget::new("/run/secrets/", Mounted::Tmpfs), MountTarget::new("/work", RW)];
        let files = [secret("/run/secrets/key", 3, 0o400), secret("/run//secrets/./token", 0, 0o777)];
        assert_eq!(secret_paths("c", &files, &mounts).unwrap(), ["/run/secrets/key", "/run/secrets/token"]);
        assert_eq!(secret_paths("c", &[], &[]).unwrap(), Vec::<String>::new());
        let full = vec![secret("/run/secrets/a", SECRET_FILE_MAX_BYTES, 0o400)];
        secret_paths("c", &full, &mounts).unwrap();
    }

    #[test]
    fn a_secret_file_off_the_folder_of_a_tmpfs_is_refused() {
        let mounts = [
            MountTarget::new("/run/secrets", Mounted::Tmpfs),
            MountTarget::new("/work", RW),
            MountTarget::new("/scratch", Mounted::Tmpfs),
            MountTarget::new("/scratch/cache", RW),
            MountTarget::new("/shared", Mounted::Tmpfs),
            MountTarget::new("/shared", RO),
        ];
        for path in [
            "/etc/key",
            "/run/key",
            "/run/secrets/deeper/key",
            "/work/key",
            "/scratch/key",
            "/shared/key",
            "/run/secrets",
            "relative/key",
            "/run/../run/secrets/key",
        ] {
            secret_error(&[secret(path, 1, 0o400)], &mounts);
        }
    }

    #[test]
    fn a_secret_file_breaking_a_limit_is_refused_naming_no_contents() {
        let mounts = [MountTarget::new("/run/secrets", Mounted::Tmpfs)];
        for path in ["/run/secrets/a\nb", "/run/secrets/a\tb", "/run/secrets/key "] {
            secret_error(&[secret(path, 1, 0o400)], &mounts);
        }
        let message = secret_error(&[secret("/run/secrets/key", 1, 0o1777)], &mounts);
        assert!(message.contains("0o1777"), "{message}");
        let big = secret("/run/secrets/key", SECRET_FILE_MAX_BYTES + 1, 0o400);
        let message = secret_error(&[big], &mounts);
        assert!(!message.contains("sss"), "{message}");
        let twice = [secret("/run/secrets/key", 1, 0o400), secret("/run/secrets/./key", 1, 0o400)];
        secret_error(&twice, &mounts);
        let many: Vec<_> = (0..=SECRET_FILES_MAX).map(|i| secret(&format!("/run/secrets/{i}"), 1, 0o400)).collect();
        secret_error(&many, &mounts);
        secret_paths("c", &many[..SECRET_FILES_MAX], &mounts).unwrap();
    }

    #[test]
    fn a_mount_target_is_parsed_like_a_path() {
        assert_eq!(MountTarget::new("/in/./out/", RW).parts, ["in", "out"]);
    }

    #[test]
    fn a_path_equal_to_a_mount_target_is_refused_on_any_root() {
        let mounts =
            [MountTarget::new("/work", RW), MountTarget::new("/in", RO), MountTarget::new("/scratch", Mounted::Tmpfs)];
        for read_only_root in [false, true] {
            for exact in ["/work", "/work/", "/./work/.", "/in", "/in/", "/scratch", "/scratch/"] {
                let error = place("c", exact, read_only_root, &mounts).unwrap_err();
                assert_eq!(error.kind, ErrorKind::InvalidSpec, "{exact} {read_only_root}");
            }
        }
    }

    #[test]
    fn a_path_whose_deepest_mount_is_a_tmpfs_is_refused_on_any_root() {
        let mounts = [MountTarget::new("/scratch", Mounted::Tmpfs), MountTarget::new("/scratch/vol", RW)];
        for read_only_root in [false, true] {
            assert_eq!(kind(place("c", "/scratch/c", read_only_root, &mounts)), ErrorKind::InvalidSpec);
            assert_eq!(kind(place("c", "/scratch/d/e", read_only_root, &mounts)), ErrorKind::InvalidSpec);
            let (parts, mount) = place("c", "/scratch/vol/a", read_only_root, &mounts).unwrap();
            assert_eq!(parts, ["scratch", "vol", "a"]);
            assert_eq!(mount, Some(&mounts[1]), "a volume below a tmpfs takes the file");
        }
        // A tmpfs below a volume hides what lies below it, not its siblings.
        let mounts = [MountTarget::new("/work", RW), MountTarget::new("/work/tmp", Mounted::Tmpfs)];
        assert_eq!(kind(place("c", "/work/tmp/a", false, &mounts)), ErrorKind::InvalidSpec);
        assert_eq!(place("c", "/work/a", true, &mounts).unwrap().1, Some(&mounts[0]));
    }

    #[test]
    fn the_deepest_mount_strictly_above_decides() {
        let mounts = [MountTarget::new("/work", RW), MountTarget::new("/work/cache", RW), MountTarget::new("/in", RO)];
        assert_eq!(place("c", "/work/cache/d", true, &mounts).unwrap().1, Some(&mounts[1]));
        assert_eq!(place("c", "/work/a", true, &mounts).unwrap().1, Some(&mounts[0]));
        assert_eq!(place("c", "/workspace/a", false, &mounts).unwrap().1, None, "a sibling is on the root");
        assert_eq!(kind(place("c", "/workspace/a", true, &mounts)), ErrorKind::InvalidSpec);
        assert_eq!(kind(place("c", "/in/a", false, &mounts)), ErrorKind::InvalidSpec, "a read-only mount");
        assert_eq!(kind(place("c", "/etc/b", true, &mounts)), ErrorKind::InvalidSpec, "the read-only root");
        assert_eq!(place("c", "/etc/b", false, &mounts).unwrap(), (vec!["etc", "b"], None));
        assert_eq!(kind(place("c", "relative", false, &[])), ErrorKind::InvalidSpec);
        assert_eq!(kind(place("c", "/", false, &[])), ErrorKind::InvalidSpec);
    }
}
