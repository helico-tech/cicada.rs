//! Stopping the referee kills the workers it started: they run in process groups of their own, which a signal to the
//! referee does not reach.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn group_alive(pgid: &str) -> bool {
    let status = Command::new("kill").args(["-0", "--", &format!("-{pgid}")]).stderr(Stdio::null()).status();
    status.unwrap().success()
}

#[test]
fn sigterm_to_the_referee_kills_each_workers_group() {
    let dir = std::env::temp_dir().join(format!("cicada-conformance-interrupt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pid_file = dir.join("pgid");
    // The `wait` keeps the shell the parent and the group leader: some shells run the last command in place of
    // themselves. Its child ignores SIGTERM.
    let command = format!("echo $$ > '{}'; sh -c 'trap \"\" TERM; sleep 300' & wait", pid_file.display());
    let mut referee = Command::new(env!("CARGO_BIN_EXE_cicada-conformance"))
        .args(["--command", &command, "--only", "renew"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let pgid = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file)
            && !text.trim().is_empty()
        {
            break text.trim().to_owned();
        }
        assert!(started.elapsed() < Duration::from_secs(20), "the worker never started");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(group_alive(&pgid));
    let killed = Command::new("kill").args(["-s", "TERM", &referee.id().to_string()]).status().unwrap();
    assert!(killed.success());
    let status = loop {
        if let Some(status) = referee.try_wait().unwrap() {
            break status;
        }
        assert!(started.elapsed() < Duration::from_secs(25), "the referee did not exit");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(143));
    // A killed child can linger as a zombie for a moment: up to a second.
    let exited = Instant::now();
    while group_alive(&pgid) && exited.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!group_alive(&pgid), "the worker's group is gone");
    std::fs::remove_dir_all(&dir).unwrap();
}
