//! The App worker passes the referee: `cicada-conformance-app worker --server`, the real worker command of an `App`
//! over HTTP, runs through every scenario at once by its command, and every rule passes, W12 included.
//!
//! The environment is cleared but for the three variables of the referee and a config file that does not exist (read as
//! empty): `worker` also reads `CICADA_STORE`, which wins over the server, `CICADA_CONTEXT`, the user's config file,
//! `CICADA_TYPES` and the tuning variables, and a developer's environment must not change the run. `RUST_LOG=warn`
//! keeps the workers' start-up lines out of the test output.

use cicada_conformance::{CommandLauncher, Verdict, run};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_app_worker_passes_every_rule() {
    let bin = env!("CARGO_BIN_EXE_cicada-conformance-app");
    let config = std::env::temp_dir().join(format!("cicada-conformance-no-config-{}/config.toml", std::process::id()));
    assert!(!config.exists());
    let command = format!(
        "exec env -i CICADA_SERVER=\"$CICADA_SERVER\" CICADA_TOKEN=\"$CICADA_TOKEN\" CICADA_NODE_ID=\"$CICADA_NODE_ID\" \
         CICADA_CONFIG='{}' RUST_LOG=warn '{bin}' worker --server \"$CICADA_SERVER\"",
        config.display()
    );
    let report = run(CommandLauncher::new(command), None).await.unwrap();
    let json = serde_json::to_string_pretty(&report).unwrap();
    assert!(report.calls > 0);
    for rule in &report.rules {
        assert_eq!(rule.verdict, Verdict::Pass, "{}: {}\n{json}", rule.id, report.summary());
    }
    assert_eq!(report.exit_status(), 0);
}
