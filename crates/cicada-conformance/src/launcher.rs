//! How the referee starts and stops the worker under test, once per scenario.

use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

use async_trait::async_trait;

/// What a worker gets for one scenario: the variables `cicada worker --server` reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerEnv {
    /// `CICADA_SERVER`: the referee's base URL for this scenario, such as `http://127.0.0.1:50123`.
    pub server: String,
    /// `CICADA_TOKEN`: a fresh token of 64 random hex characters, to send as `Authorization: Bearer <token>`.
    pub token: String,
    /// `CICADA_NODE_ID`: a fresh worker id.
    pub node_id: String,
}

/// Starts and stops the worker under test. The referee starts one worker per scenario, calls [`Launcher::stop`] when
/// the scenario ends (or when a scenario stops the worker on purpose), waits for [`Launcher::ended`] for a while, and
/// then drops the worker, which must end it for good.
#[async_trait]
pub trait Launcher: Send + Sync + 'static {
    /// A running worker. Dropping it ends the worker for good.
    type Worker: Send;

    /// Starts a worker with `env`.
    async fn start(&self, env: &WorkerEnv) -> Result<Self::Worker, String>;

    /// Asks the worker to stop, as `SIGTERM` does; returns at once.
    fn stop(&self, worker: &mut Self::Worker);

    /// True once the worker ended.
    fn ended(&self, worker: &mut Self::Worker) -> bool;
}

/// Runs a shell command as the worker: `sh -c <command>` in a process group of its own, with the variables of
/// [`WorkerEnv`] set and its output on the referee's stderr. [`Launcher::stop`] sends `SIGTERM` to the group, and a
/// dropped worker gets `SIGKILL`.
#[derive(Debug, Clone)]
pub struct CommandLauncher {
    command: String,
}

impl CommandLauncher {
    /// The launcher of `command`.
    pub fn new(command: impl Into<String>) -> Self {
        Self { command: command.into() }
    }
}

/// A worker process started by [`CommandLauncher`].
#[derive(Debug)]
pub struct CommandWorker {
    child: Child,
    ended: bool,
}

impl CommandWorker {
    fn signal(&self, signal: &str) {
        // The whole group: the shell and what it started. A group that is gone already is no error.
        let _ = Command::new("kill")
            .args(["-s", signal, "--", &format!("-{}", self.child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

impl CommandWorker {
    /// True while a process of the group lives.
    fn group_alive(&self) -> bool {
        Command::new("kill")
            .args(["-0", "--", &format!("-{}", self.child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

impl Drop for CommandWorker {
    fn drop(&mut self) {
        self.signal("KILL");
        let _ = self.child.wait();
    }
}

/// The referee's stderr for a worker's output, so that the report on stdout stays clean.
fn stderr() -> Stdio {
    std::io::stderr().as_fd().try_clone_to_owned().map(Stdio::from).unwrap_or_else(|_| Stdio::null())
}

#[async_trait]
impl Launcher for CommandLauncher {
    type Worker = CommandWorker;

    async fn start(&self, env: &WorkerEnv) -> Result<CommandWorker, String> {
        let child = Command::new("sh")
            .arg("-c")
            .arg(&self.command)
            .env("CICADA_SERVER", &env.server)
            .env("CICADA_TOKEN", &env.token)
            .env("CICADA_NODE_ID", &env.node_id)
            .stdin(Stdio::null())
            .stdout(stderr())
            .stderr(stderr())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("cannot run sh -c {:?}: {e}", self.command))?;
        Ok(CommandWorker { child, ended: false })
    }

    fn stop(&self, worker: &mut CommandWorker) {
        if !self.ended(worker) {
            worker.signal("TERM");
        }
    }

    /// True once the shell has exited and its process group is empty: a command the shell does not `exec` (`cd x &&
    /// ./w`, `npm start`) leaves the worker running after the shell is gone.
    fn ended(&self, worker: &mut CommandWorker) -> bool {
        if !worker.ended {
            // The shell first: a group member is alive while it is, and once reaped it is no zombie of the group.
            worker.ended = !matches!(worker.child.try_wait(), Ok(None)) && !worker.group_alive();
        }
        worker.ended
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn env() -> WorkerEnv {
        WorkerEnv { server: "http://127.0.0.1:1".into(), token: "t".repeat(64), node_id: "w-1".into() }
    }

    async fn wait_ended(launcher: &CommandLauncher, worker: &mut CommandWorker, within: Duration) -> bool {
        let until = tokio::time::Instant::now() + within;
        while tokio::time::Instant::now() < until {
            if launcher.ended(worker) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[tokio::test]
    async fn a_command_gets_the_three_variables_and_ends_by_itself() {
        let dir = std::env::temp_dir().join(format!("cicada-conformance-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("env");
        let launcher = CommandLauncher::new(format!(
            "printf '%s %s %s' \"$CICADA_SERVER\" \"$CICADA_TOKEN\" \"$CICADA_NODE_ID\" > '{}'",
            out.display()
        ));
        let mut worker = launcher.start(&env()).await.unwrap();
        assert!(wait_ended(&launcher, &mut worker, Duration::from_secs(5)).await);
        let written = std::fs::read_to_string(&out).unwrap();
        assert_eq!(written, format!("http://127.0.0.1:1 {} w-1", "t".repeat(64)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn stop_sends_sigterm_to_the_whole_group() {
        // The shell traps nothing: SIGTERM ends it and the sleep it started.
        let launcher = CommandLauncher::new("sleep 30 & wait");
        let mut worker = launcher.start(&env()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!launcher.ended(&mut worker));
        launcher.stop(&mut worker);
        assert!(wait_ended(&launcher, &mut worker, Duration::from_secs(5)).await);
    }

    #[tokio::test]
    async fn a_worker_the_shell_does_not_exec_has_ended_only_when_its_group_is_empty() {
        // The shell runs a child of its own, which ignores SIGTERM and lingers: SIGTERM ends only the shell. The `wait`
        // keeps the shell as the parent: a recent bash replaces itself with the last command of a list.
        let launcher = CommandLauncher::new("sh -c 'trap \"\" TERM; sleep 30' & wait");
        let mut worker = launcher.start(&env()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        launcher.stop(&mut worker);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(matches!(worker.child.try_wait(), Ok(Some(_))), "the shell is gone");
        assert!(!launcher.ended(&mut worker), "its child still runs");
        let pid = worker.child.id();
        drop(worker);
        // A killed child can linger as a zombie for a moment: up to a second.
        let gone = || {
            !Command::new("kill")
                .args(["-0", "--", &format!("-{pid}")])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        let until = std::time::Instant::now() + Duration::from_secs(1);
        while !gone() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(), "the drop killed the group");
    }

    #[tokio::test]
    async fn a_dropped_worker_that_ignores_sigterm_is_killed() {
        let launcher = CommandLauncher::new("trap '' TERM; sleep 30");
        let mut worker = launcher.start(&env()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        launcher.stop(&mut worker);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!launcher.ended(&mut worker), "the trap ignores SIGTERM");
        let pid = worker.child.id();
        drop(worker);
        let alive = Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().unwrap();
        assert!(!alive.success(), "the process is gone after the drop");
    }
}
