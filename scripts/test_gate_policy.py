"""The check policy of scripts/gate.py: its schema, the controlled environment, parity with the former CI workflow
and the manual workflow's triggers. No real publication tool is invoked."""

from fnmatch import fnmatch
import json
import os
import re
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import tomllib
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gate  # noqa: E402
from gate_testing import REAL_POLICY, SCRIPTS, Sandbox, policy  # noqa: E402

ROOT = SCRIPTS.parent

# Every command of .github/workflows/ci.yml before ADR 0046, in order; each must stay in the full policy.
FORMER_CI = [
    "cargo fmt --all --check",
    "cargo clippy --workspace --all-targets -- -D warnings",
    "cargo test --workspace",
    "cargo check -p cicada",
    "cargo check -p cicada --features sqlite",
    "cargo check -p cicada --features postgres",
    "cargo check -p cicada --features testing",
    "cargo check -p cicada-app",
    "cargo check -p cicada-app --features sqlite",
    "cargo check -p cicada-app --features postgres",
    "cargo check -p cicada-app --features tui",
    "cargo test -p cicada-app",
    'cargo tree -p cicada-app -e normal > "$trees/app.txt"',
    'cargo tree -p cicada-app -e normal --features tui > "$trees/app-tui.txt"',
    "grep -q 'ratatui v' \"$trees/app-tui.txt\"",
    "if grep -qE 'ratatui|crossterm' \"$trees/app.txt\"",
    'cargo tree -p cicada -e normal > "$trees/none.txt"',
    'cargo tree -p cicada -e normal --features sqlite > "$trees/sqlite.txt"',
    'cargo tree -p cicada -e normal --features postgres > "$trees/postgres.txt"',
    "cargo tree --workspace --target all -f '{p} [{f}]' --prefix none > \"$trees/workspace.txt\"",
    'grep -q sqlx-sqlite "$trees/sqlite.txt"',
    'grep -q sqlx-postgres "$trees/postgres.txt"',
    'if grep -q sqlx "$trees/none.txt"',
    'if grep -q sqlx-postgres "$trees/sqlite.txt"',
    "if grep -qE 'sqlx-sqlite|libsqlite3-sys' \"$trees/postgres.txt\"",
    "if grep -qE 'rustls|native-tls' \"$trees/sqlite.txt\"",
    "awk '/^rustls v/ && /[[,]ring[],]/ && /[[,]aws_lc_rs[],]/ { two = 1 } END { exit !two }' \"$trees/workspace.txt\"",
]


def full_text() -> str:
    """The full policy's commands, with the scripts it runs inlined."""
    lines = []
    for command in REAL_POLICY["kinds"]["full"]:
        lines.append(" ".join(command["argv"]))
        if command["argv"][0] == "bash":
            lines.append((ROOT / command["argv"][1]).read_text())
    return "\n".join(lines)


class PolicyTests(unittest.TestCase):
    def test_the_real_policy_parses(self):
        gate.parse_policy((SCRIPTS / "gate-policy.json").read_bytes())

    def test_any_file_under_backlog_and_only_markdown_elsewhere_may_reuse_a_full_pass(self):
        allow = gate.parse_policy((SCRIPTS / "gate-policy.json").read_bytes())["docs_allowlist"]
        self.assertEqual(allow["any_under"], ["backlog/"])
        self.assertNotIn("backlog/", allow["markdown_under"])

    def test_unsupported_or_malformed_policies_are_refused(self):
        cases = {
            "schema": dict(policy(), schema=2),
            "kind": {**policy(), "kinds": {"full": policy()["kinds"]["full"]}},
            "argv": policy(full=[{"name": "x", "argv": "cargo test"}]),
            "names": policy(full=[{"name": "x", "argv": ["a"]}, {"name": "x", "argv": ["b"]}]),
            "allowlist": {**policy(), "docs_allowlist": {"files": []}},
            "any_under": {**policy(), "docs_allowlist": {
                k: v for k, v in policy()["docs_allowlist"].items() if k != "any_under"}},
            "any_under paths": {**policy(), "docs_allowlist": {**policy()["docs_allowlist"], "any_under": "backlog/"}},
            "pg": {k: v for k, v in policy().items() if k != "pg_url_variable"},
        }
        for name, value in cases.items():
            with self.subTest(name), self.assertRaises(gate.GateError):
                gate.parse_policy(json.dumps(value).encode())
        with self.assertRaises(gate.GateError):
            gate.parse_policy(b"not json")

    def test_every_former_ci_check_stays_in_the_full_policy(self):
        text = full_text()
        for line in FORMER_CI:
            with self.subTest(line):
                self.assertIn(line, text)
        python = REAL_POLICY["kinds"]["full"][0]["argv"]
        self.assertEqual(python[:6], ["python3", "-B", "-m", "unittest", "discover", "-s"])
        self.assertTrue(fnmatch("test_docs_maintenance.py", python[-1]), "the former Python test is discovered")
        features = (ROOT / "scripts/ci/feature-builds.sh").read_text()
        self.assertIn('export RUSTFLAGS="-D warnings"', features)
        self.assertEqual(REAL_POLICY["env"]["CARGO_PROFILE_DEV_DEBUG"], "line-tables-only")
        self.assertEqual(REAL_POLICY["pg_url_variable"], "CICADA_PG_URL")

    def test_docs_and_e2e_policies(self):
        docs = [" ".join(c["argv"]) for c in REAL_POLICY["kinds"]["docs"]]
        self.assertIn("cargo test -p cicada-examples --doc", docs)
        self.assertIn("cargo test -p cicada-examples --test docs", docs)
        self.assertIn("cargo test -p cicada-examples --test skill", docs)
        self.assertTrue(docs[0].startswith("python3 -B -m unittest discover -s scripts"))
        memory, e2e = REAL_POLICY["kinds"]["e2e"]
        self.assertEqual(memory["argv"], ["python3", "-B", "scripts/docker_memory.py"], "before the Docker tests")
        self.assertEqual(e2e["argv"], ["cargo", "test", "-p", "cicada-e2e", "--", "--nocapture"])
        self.assertEqual(e2e["env"], {"CICADA_E2E": "1"}, "no filter")

    def test_every_shell_script_parses(self):
        scripts = sorted((ROOT / "scripts").rglob("*.sh"))
        self.assertIn(ROOT / "scripts/ci/feature-builds.sh", scripts)
        for script in scripts:
            with self.subTest(script.name):
                done = subprocess.run(["bash", "-n", str(script)], capture_output=True, text=True)
                self.assertEqual(done.returncode, 0, done.stderr)

    def test_ci_scripts_keep_shell_error_propagation(self):
        with tempfile.TemporaryDirectory() as temp:
            fake = Path(temp) / "cargo"
            fake.write_text("#!/bin/sh\necho fake cargo fails >&2\nexit 3\n")
            fake.chmod(0o755)
            env = {"PATH": f"{temp}{os.pathsep}{os.environ['PATH']}", "TMPDIR": temp}
            for script in ("feature-builds.sh", "dependency-trees.sh"):
                with self.subTest(script):
                    text = (ROOT / "scripts/ci" / script).read_text()
                    self.assertIn("set -euo pipefail", text)
                    done = subprocess.run(["bash", str(ROOT / "scripts/ci" / script)], cwd=temp, env=env,
                                          capture_output=True, text=True)
                    self.assertNotEqual(done.returncode, 0)

    def test_the_node_checks_need_node_26_and_never_skip(self):
        full = [c["argv"] for c in REAL_POLICY["kinds"]["full"]]
        checks = {
            "client-tests": ["node --test examples/tests/websocket_session_client.test.mjs"],
            "typescript": ["npm ci", "npm run check", "npm test", "bun test", "cargo run --quiet -p cicada-conformance"],
        }
        for name, commands in checks.items():
            with self.subTest(name), tempfile.TemporaryDirectory() as temp:
                self.assertIn(["bash", f"scripts/ci/{name}.sh"], full)
                script = ROOT / f"scripts/ci/{name}.sh"
                for line in ["set -euo pipefail", *commands]:
                    self.assertIn(line, script.read_text())
                bash = subprocess.run(["sh", "-c", "command -v bash"], capture_output=True, text=True).stdout.strip()
                bin_dir = Path(temp) / "bin"
                bin_dir.mkdir()
                for tool in ("bash", "env"):
                    found = subprocess.run(["sh", "-c", f"command -v {tool}"], capture_output=True, text=True)
                    (bin_dir / tool).symlink_to(found.stdout.strip())
                env = {"PATH": str(bin_dir), "TMPDIR": temp}
                missing = subprocess.run([bash, str(script)], cwd=ROOT, env=env, capture_output=True, text=True)
                self.assertNotEqual(missing.returncode, 0)
                self.assertIn(f"{name}: node not found on PATH; install Node 26 or later", missing.stderr)
                node = bin_dir / "node"
                node.write_text('#!/bin/sh\ncase "$1" in -p) echo 24;; --version) echo v24.22.1;; *) exit 0;; esac\n')
                node.chmod(0o755)
                old = subprocess.run([bash, str(script)], cwd=ROOT, env=env, capture_output=True, text=True)
                self.assertNotEqual(old.returncode, 0, "an old node fails, it does not pass by running nothing")
                self.assertIn(f"{name}: node v24.22.1 is older than 26", old.stderr)

    def test_the_typescript_check_needs_the_bun_of_its_package(self):
        script = ROOT / "scripts/ci/typescript.sh"
        engines = json.loads((ROOT / "typescript/package.json").read_text())["engines"]
        self.assertRegex(engines["bun"], r"^>=\d+\.\d+\.\d+$", "the one place of the oldest Bun")
        oldest = engines["bun"][2:]
        with tempfile.TemporaryDirectory() as temp:
            bin_dir = Path(temp) / "bin"
            bin_dir.mkdir()
            for tool in ("bash", "env", "sed", "sort", "head", "printf"):
                found = subprocess.run(["sh", "-c", f"command -v {tool}"], capture_output=True, text=True)
                (bin_dir / tool).symlink_to(found.stdout.strip())
            node = bin_dir / "node"
            node.write_text("#!/bin/sh\necho 26\n")
            node.chmod(0o755)
            env = {"PATH": str(bin_dir), "TMPDIR": temp}
            run = lambda: subprocess.run([str(bin_dir / "bash"), str(script)], cwd=ROOT, env=env,
                                         capture_output=True, text=True)
            missing = run()
            self.assertNotEqual(missing.returncode, 0)
            self.assertIn(f"typescript: bun not found on PATH; install Bun {oldest} or later", missing.stderr)
            bun = bin_dir / "bun"
            bun.write_text("#!/bin/sh\necho 1.0.0\n")
            bun.chmod(0o755)
            old = run()
            self.assertNotEqual(old.returncode, 0)
            self.assertIn(f"typescript: bun 1.0.0 is older than {oldest}", old.stderr)

    def typescript_check(self, temp: str):
        """scripts/ci/typescript.sh in an empty repository before fake tools. FAIL names what fails: the npm
        command, `bun test` as `bun test`, `cargo`, or the node (`serve` or `dev`); SKIPPED the test that `npm test` skips
        and BUN_SKIPPED the one that `bun test` skips; BUN_VERSION the version of bun; HANG the npm command
        that does not end: its file `hangs` is written by the shell itself, as a process that ends after the signal
        lets the shell go on to its next command. `nodes` in the folder gets the process id of each node that started,
        `env` the environment of the last."""
        root, bin_dir, scratch = (Path(temp) / name for name in ("repo", "bin", "tmp"))
        for folder in (root / "typescript", bin_dir, scratch):
            folder.mkdir(parents=True)
        (root / "typescript/package.json").write_text('{\n  "engines": {\n    "bun": ">=1.5.0",\n    "node": ">=26"\n  }\n}\n')
        tools = {
            "node": "echo 26",
            "npm": """mkdir -p node_modules dist
                [ "$1" != "$HANG" ] || { : > "$ROOT/hangs"; exec sleep 60; }
                for option; do case "$option" in --test-reporter-destination=/*)
                    if [ -n "$SKIPPED" ]; then echo "ok 1 - $SKIPPED # SKIP a reason"; echo "# skipped 1"
                    else echo "# skipped 0"; fi > "${option#*=}";;
                esac; done
                [ "$1" != "$FAIL" ]""",
            "cargo": """[ cargo != "$FAIL" ] || exit 1
                case "$*" in *cicada-sample-service*" -- "*) ;; *) exit 0;; esac
                case "$*" in *" -- $FAIL "*) echo "the store is broken"; exit 1;; esac
                echo $$ >> "$ROOT/nodes"
                env > "$ROOT/env"
                echo "Listening on http://127.0.0.1:1"
                exec sleep 60""",
            "bun": """[ "$1" != --version ] || { echo "$BUN_VERSION"; exit 0; }
                [ -z "$BUN_SKIPPED" ] || { echo "(skip) $BUN_SKIPPED"; echo " 1 skip"; }
                [ "bun $1" != "$FAIL" ]""",
            "curl": "exit 0",
        }
        for tool, body in tools.items():
            (bin_dir / tool).write_text(f"#!/bin/sh\n{body}\n")
            (bin_dir / tool).chmod(0o755)

        def start(**settings) -> subprocess.Popen:
            env = {"PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}", "TMPDIR": str(scratch), "ROOT": temp,
                   "FAIL": "", "SKIPPED": "", "HANG": "", "BUN_VERSION": "1.5.0", "BUN_SKIPPED": "", **settings}
            return subprocess.Popen(["bash", str(ROOT / "scripts/ci/typescript.sh")], cwd=root, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)

        def nodes_left() -> tuple[int, list[Path]]:
            """How many nodes started since the last call; none of them may run, and no folder of theirs be left."""
            nodes = Path(temp) / "nodes"
            pids = nodes.read_text().split() if nodes.exists() else []
            nodes.unlink(missing_ok=True)
            for pid in pids:
                with self.assertRaises(ProcessLookupError):
                    os.kill(int(pid), 0)
            return len(pids), list(scratch.iterdir())

        return root / "typescript", start, nodes_left

    def test_the_typescript_check_leaves_nothing_behind_but_a_developers_own(self):
        with tempfile.TemporaryDirectory() as temp:
            package, start, nodes_left = self.typescript_check(temp)

            def run(fail=""):
                process = start(FAIL=fail)
                process.communicate(timeout=30)
                return process.returncode

            own = [package / "package.json"]
            self.assertEqual((run(), list(package.iterdir()), nodes_left()), (0, own, (4, [])))
            for command, nodes in (("ci", 0), ("run", 0), ("cargo", 0), ("serve", 0), ("test", 1), ("bun test", 2),
                                   ("dev", 2)):
                self.assertNotEqual(run(fail=command), 0, command)
                self.assertEqual((list(package.iterdir()), nodes_left()), (own, (nodes, [])), command)
            (package / "node_modules").mkdir()
            self.assertEqual((run(), sorted(package.iterdir())), (0, [package / "node_modules", *own]))

    def test_an_interrupted_typescript_check_stops_its_node(self):
        for stop, sent in ((os.killpg, signal.SIGINT), (os.killpg, signal.SIGTERM), (os.kill, signal.SIGTERM)):
            with self.subTest(f"{stop.__name__} {sent.name}"), tempfile.TemporaryDirectory() as temp:
                package, start, nodes_left = self.typescript_check(temp)
                process = start(HANG="test")
                deadline = time.monotonic() + 30
                while not (Path(temp) / "hangs").exists() and time.monotonic() < deadline:
                    time.sleep(0.05)
                stop(process.pid, sent)
                process.communicate(timeout=30)
                self.assertNotEqual(process.returncode, 0)
                self.assertEqual((list(package.iterdir()), nodes_left()), ([package / "package.json"], (1, [])))

    def test_the_typescript_check_fails_for_a_skipped_test_and_for_a_node_that_does_not_start(self):
        cases = (({"SKIPPED": "create and send"}, ["were skipped", "create and send # SKIP a reason"]),
                 ({"BUN_SKIPPED": "create and send"}, ["skipped on bun", "(skip) create and send"]),
                 ({"BUN_VERSION": "1.4.9"}, ["bun 1.4.9 is older than 1.5.0"]),
                 ({"FAIL": "serve"}, ["the sample node did not start", "the store is broken"]))
        for settings, texts in cases:
            with self.subTest(settings), tempfile.TemporaryDirectory() as temp:
                _, start, _ = self.typescript_check(temp)
                process = start(**settings)
                _, errors = process.communicate(timeout=30)
                self.assertNotEqual(process.returncode, 0)
                for text in texts:
                    self.assertIn(text, errors)

    def test_the_settings_of_the_caller_do_not_reach_the_node_of_the_typescript_check(self):
        config = (ROOT / "sample-service/src/config.rs").read_text()
        old = re.findall(r'\("([A-Z_]+)", "CICADA_', config.split("const OLD_VARIABLES", 1)[1].split("];", 1)[0])
        self.assertIn("DATABASE_URL", old, "the variables that the sample node refuses")
        settings = [*old, "CICADA_STORE", "API_TOKEN", "SAMPLE_TOKENS", "OTEL_EXPORTER_OTLP_ENDPOINT"]
        with tempfile.TemporaryDirectory() as temp:
            _, start, _ = self.typescript_check(temp)
            process = start(**dict.fromkeys(settings, "of the caller"))
            _, errors = process.communicate(timeout=30)
            self.assertEqual(process.returncode, 0, errors)
            seen = [line.partition("=")[0] for line in (Path(temp) / "env").read_text().splitlines()]
        self.assertIn("RUST_LOG", seen)
        self.assertEqual([name for name in settings if name in seen], [])

    def test_advisories_are_checked_and_each_accepted_one_has_a_reason(self):
        full = [c["argv"] for c in REAL_POLICY["kinds"]["full"]]
        self.assertIn(["cargo", "deny", "check", "advisories"], full)
        self.assertNotIn("--disable-fetch", full_text(), "a stale database must not pass")
        deny = tomllib.loads((ROOT / "deny.toml").read_text())
        self.assertEqual(list(deny), ["advisories"])
        ignored = deny["advisories"]["ignore"]
        self.assertEqual([entry["id"] for entry in ignored], ["RUSTSEC-2026-0543", "RUSTSEC-2026-0542"])
        self.assertTrue(all(entry["reason"].strip() for entry in ignored))


class EnvironmentTests(unittest.TestCase):
    AMBIENT = {
        "CICADA_UPDATE_CONTRACTS": "true", "CICADA_UPDATE_CLI": "true", "CICADA_UPDATE_OPENAPI": "true",
        "CICADA_E2E_ONLY": "NodeFaultTest", "PROPTEST_CASES": "1", "RUSTFLAGS": "-A warnings",
        "CARGO_ENCODED_RUSTFLAGS": "x", "RUSTDOCFLAGS": "x", "RUSTC_WRAPPER": "sccache", "CARGO_TARGET_DIR": "/elsewhere",
        "CICADA_PG_URL": "postgres://ambient", "CICADA_E2E": "1", "GIT_DIR": "/x", "PATH": "/bin", "HOME": "/home/me",
        "LC_ALL": "C", "SSH_AUTH_SOCK": "/agent", "DOCKER_HOST": "unix:///docker.sock", "RUSTUP_TOOLCHAIN": "stable",
    }

    def test_command_environment_drops_overrides_and_sets_its_own(self):
        with mock.patch.dict(os.environ, self.AMBIENT, clear=True):
            env = gate.command_env(REAL_POLICY, "postgres://gate:secret@db:5432/cicada")
        for name in ("CICADA_UPDATE_CONTRACTS", "CICADA_UPDATE_CLI", "CICADA_UPDATE_OPENAPI", "CICADA_E2E_ONLY",
                     "PROPTEST_CASES", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUSTDOCFLAGS", "RUSTC_WRAPPER",
                     "CARGO_TARGET_DIR", "CICADA_E2E", "GIT_DIR"):
            self.assertNotIn(name, env)
        for name in ("PATH", "HOME", "LC_ALL", "SSH_AUTH_SOCK", "DOCKER_HOST", "RUSTUP_TOOLCHAIN"):
            self.assertEqual(env[name], self.AMBIENT[name])
        self.assertEqual(env["CICADA_PG_URL"], "postgres://gate:secret@db:5432/cicada")
        self.assertEqual(env["CARGO_PROFILE_DEV_DEBUG"], "line-tables-only")
        self.assertEqual(env["PYTHONDONTWRITEBYTECODE"], "1")

    def test_pg_url_must_be_set_and_its_metadata_has_no_credentials(self):
        with mock.patch.dict(os.environ, {"CICADA_GATE_PG_URL": " "}):
            with self.assertRaises(gate.GateError):
                gate.pg_url()
        with mock.patch.dict(os.environ, {}, clear=True):
            self.assertEqual(gate.pg_url(), gate.DEFAULT_PG_URL)
        meta = gate.pg_metadata("postgres://user:hunter2@db.local:6543/cicada?sslpassword=hunter3")
        self.assertEqual(meta, {"host": "db.local", "port": 6543, "database": "cicada"})
        self.assertNotIn("hunter", json.dumps(meta))

    def test_checks_runs_the_policy_here_and_stops_at_a_failure(self):
        sandbox = Sandbox(self)
        out = sandbox.dir / "seen.json"
        dump = f"import json, os; json.dump(dict(os.environ), open({str(out)!r}, 'w'))"
        sandbox.write("scripts/gate-policy.json", json.dumps(policy(
            full=[{"name": "dump", "argv": ["python3", "-c", dump]},
                  {"name": "fails", "argv": ["python3", "-c", "import sys; sys.exit(4)"]},
                  {"name": "never", "argv": ["python3", "-c", f"open({str(sandbox.dir / 'never')!r}, 'w')"]}])))
        ambient = {"CICADA_GATE_PG_URL": "postgres://bad:pw@localhost:1/none", "CICADA_E2E_ONLY": "X",
                   "RUSTFLAGS": "-A warnings"}
        done = sandbox.gate("checks", "--scope", "full", env=ambient)
        self.assertEqual(done.returncode, 4, done.stderr)
        seen = json.loads(out.read_text())
        self.assertEqual(seen["CICADA_PG_URL"], "postgres://bad:pw@localhost:1/none", "a bad URL reaches the tests")
        self.assertNotIn("CICADA_E2E_ONLY", seen)
        self.assertNotIn("RUSTFLAGS", seen)
        self.assertFalse((sandbox.dir / "never").exists())
        self.assertFalse(sandbox.state.exists(), "checks records nothing")
        self.assertEqual(sandbox.gate("checks", "--scope", "full", env={"CICADA_GATE_PG_URL": ""}).returncode, 1)


class WorkflowTests(unittest.TestCase):
    def test_only_a_manual_ci_workflow_remains(self):
        workflows = sorted(p.name for p in (ROOT / ".github/workflows").iterdir())
        self.assertEqual(workflows, ["ci.yml"])
        text = (ROOT / ".github/workflows/ci.yml").read_text()
        on = text.split("\non:\n", 1)[1].split("\n\n", 1)[0]
        self.assertEqual([line.strip() for line in on.splitlines() if line.strip()], ["workflow_dispatch:"])
        for trigger in ("push:", "pull_request:", "workflow_call:", "tags:"):
            self.assertNotIn(trigger, text)
        self.assertIn("python3 scripts/gate.py checks --scope full", text)
        install = "cargo install cargo-deny --locked --version 0.20.2"
        self.assertLess(text.index(install), text.index("python3 scripts/gate.py checks --scope full"))
        self.assertIn("CICADA_GATE_PG_URL: postgres://cicada:cicada@localhost:55432/cicada", text)
        self.assertNotIn("contents: write", text)


if __name__ == "__main__":
    unittest.main()
