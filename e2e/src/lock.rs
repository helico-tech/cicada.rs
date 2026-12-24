//! The machine's one E2E run at a time: every run uses the same container names and ports, so a run waits until the
//! one before it has torn its stack down.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The longest wait for other runs. The gate sets no limit of its own on a check, but the work loop ends a whole gate
/// run after two hours; half an hour is about three full suites and leaves time for the checks.
pub const MAX_WAIT: Duration = Duration::from_secs(30 * 60);

/// How often a waiting run tries again.
const POLL: Duration = Duration::from_millis(250);

/// The lock of a run, held until it is dropped. It is an advisory lock on an open file, which the system lets go when
/// the process ends, however it ends; the file itself stays and is never deleted.
#[derive(Debug)]
pub struct RunLock(File);

impl RunLock {
    /// Takes the lock at [`path`], and waits for the run that holds it for at most [`MAX_WAIT`].
    ///
    /// # Panics
    ///
    /// When the wait is over, or when the lock's file cannot be used.
    pub fn take() -> Self {
        Self::take_at(&path(), MAX_WAIT).unwrap_or_else(|e| panic!("E2E: {e}"))
    }

    /// Takes the lock in the file `path`, and waits for its holder for at most `limit`. Says once for each holder
    /// which process that is.
    pub fn take_at(path: &Path, limit: Duration) -> Result<Self, String> {
        let failed = |e: std::io::Error| format!("cannot lock {}: {e}", path.display());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(failed)?;
        }
        let mut file =
            OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(failed)?;
        let started = Instant::now();
        let mut named = None;
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(TryLockError::Error(e)) => return Err(failed(e)),
                Err(TryLockError::WouldBlock) => {}
            }
            let holder = holder(&mut file);
            if started.elapsed() >= limit {
                return Err(format!("gave up after waiting {limit:?} for another E2E run to end: {holder}"));
            }
            if named.as_ref() != Some(&holder) {
                println!("E2E: waiting for another E2E run on this machine to end: {holder}");
                named = Some(holder);
            }
            std::thread::sleep(POLL);
        }
        let since = chrono::Local::now().format("%H:%M:%S");
        let text = format!("process {}, since {since}, in {}", std::process::id(), crate::docker::root().display());
        file.set_len(0).and_then(|()| file.rewind()).and_then(|()| file.write_all(text.as_bytes())).map_err(failed)?;
        Ok(Self(file))
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        // So that the next run is never named after this one. Closing the file lets go of the lock.
        let _ = self.0.set_len(0);
    }
}

/// The lock's file: `.cache/cicada-rs-e2e.lock` in the home folder, so that every worktree and every `TMPDIR` has the
/// same one.
///
/// # Panics
///
/// When the user has no home folder.
pub fn path() -> PathBuf {
    std::env::home_dir().expect("a home folder for the lock of the E2E runs").join(".cache/cicada-rs-e2e.lock")
}

/// What the holder wrote about itself.
fn holder(file: &mut File) -> String {
    let mut text = String::new();
    match file.rewind().and_then(|()| file.read_to_string(&mut text)) {
        Ok(_) if !text.is_empty() => text,
        _ => "a process that has not named itself yet".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;

    use super::*;

    /// The lock's file for the process that [`a_killed_holder_blocks_nobody`] starts and kills.
    const HOLD: &str = "CICADA_E2E_TEST_HOLD_LOCK";
    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn a_second_taker_waits_until_the_first_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/run.lock");
        let first = RunLock::take_at(&path, Duration::ZERO).unwrap();

        let (sender, taken) = mpsc::channel();
        let second = std::thread::spawn({
            let path = path.clone();
            move || sender.send(RunLock::take_at(&path, LONG).unwrap()).unwrap()
        });
        assert!(taken.recv_timeout(POLL * 4).is_err(), "the second run did not wait");
        drop(first);
        let second_lock = taken.recv_timeout(LONG).expect("the second run gets the lock");
        second.join().unwrap();

        assert!(RunLock::take_at(&path, Duration::ZERO).is_err(), "the second run holds it now");
        drop(second_lock);
        RunLock::take_at(&path, Duration::ZERO).unwrap();
    }

    #[test]
    fn a_wait_that_is_too_long_names_the_holder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.lock");
        let _first = RunLock::take_at(&path, Duration::ZERO).unwrap();
        let error = RunLock::take_at(&path, POLL).unwrap_err();
        assert!(error.contains(&format!("process {},", std::process::id())), "{error}");
        assert!(error.contains("gave up after waiting 250ms"), "{error}");
    }

    #[test]
    fn a_killed_holder_blocks_nobody() {
        if let Some(path) = std::env::var_os(HOLD) {
            let _lock = RunLock::take_at(Path::new(&path), Duration::ZERO).unwrap();
            println!("\nheld");
            // Until the kill, or until the test that started this process is gone.
            let _ = std::io::stdin().read_to_string(&mut String::new());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("run.lock");
        let mut holder = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "lock::tests::a_killed_holder_blocks_nobody", "--nocapture"])
            .env(HOLD, &path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(holder.stdout.take().unwrap()).lines();
        assert!(lines.any(|line| line.unwrap() == "held"), "the other process never took the lock");

        let error = RunLock::take_at(&path, Duration::ZERO).unwrap_err();
        assert!(error.contains(&format!("process {},", holder.id())), "{error}");
        holder.kill().unwrap();
        holder.wait().unwrap();
        RunLock::take_at(&path, Duration::ZERO).unwrap();
    }
}
