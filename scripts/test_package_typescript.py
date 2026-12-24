"""Tests of scripts/package-typescript.py (ADR 0108). Each test packages a tag of a temporary Git repository; none
packages a real Cicada tag or publishes anything. One builds the package of this checkout, so it needs Node 26 or later
and, until npm has cached the locked packages, the network. The others build a small package without dependencies."""

from __future__ import annotations

import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
from types import SimpleNamespace
import unittest

SCRIPTS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS))
import gate  # noqa: E402

REPO = SCRIPTS.parent
SCRIPT = SCRIPTS / "package-typescript.py"
GIT = ["git", "-c", "user.name=test", "-c", "user.email=test@example.test", "-c", "commit.gpgsign=false",
       "-c", "tag.gpgsign=false"]
LICENCES = ["LICENSE-APACHE", "LICENSE-MIT"]
BUILD = "mkdir -p dist && cp src/index.js dist/index.js && cp src/cli.js dist/cli.js"
SMALL = {"name": "@acme/cicada", "version": "0.41.0", "type": "module", "bin": {"acme": "dist/cli.js"},
         "files": ["dist"], "scripts": {"prepack": BUILD}}


class Packaging(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.dir, True)
        self.repo = self.dir / "repo"
        self.repo.mkdir()
        self.git("init", "-q")
        for name in LICENCES:
            shutil.copy(REPO / name, self.repo / name)

    def git(self, *args: str) -> str:
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        return subprocess.run([*GIT, *args], cwd=self.repo, env=env, check=True, capture_output=True,
                              text=True).stdout.strip()

    def write(self, path: str, text: str):
        (self.repo / path).parent.mkdir(parents=True, exist_ok=True)
        (self.repo / path).write_text(text)

    def small(self, **changes):
        """The small package, with changes to its package.json."""
        manifest = {**SMALL, **changes}
        lock = {"name": manifest["name"], "version": manifest["version"], "lockfileVersion": 3, "requires": True,
                "packages": {"": {"name": manifest["name"], "version": manifest["version"]}}}
        self.write("typescript/package.json", json.dumps(manifest, indent=2) + "\n")
        self.write("typescript/package-lock.json", json.dumps(lock, indent=2) + "\n")
        self.write("typescript/src/index.js", "export const made = true;\n")
        self.write("typescript/src/cli.js", "#!/usr/bin/env node\n")

    def tag(self, version: str) -> str:
        self.write("Cargo.toml", f'[workspace]\nmembers = []\n\n[workspace.package]\nversion = "{version}"\n'
                                 'repository = "https://example.test/cicada.rs"\n')
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", f"version {version}")
        self.git("tag", "-f", f"v{version}")
        return f"v{version}"

    def package(self, tag: str, output: str = "dist", **env: str) -> subprocess.CompletedProcess:
        return subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), tag, str(self.dir / output)], cwd=self.repo,
                              env={**os.environ, **env}, capture_output=True, text=True, timeout=300)

    def archive(self, tag: str, output: str = "dist", **env: str) -> bytes:
        done = self.package(tag, output, **env)
        self.assertEqual(done.returncode, 0, done.stderr)
        path = self.dir / output / f"cicada-typescript-{tag}.tgz"
        self.assertEqual(done.stdout.strip(), str(path))
        return path.read_bytes()

    def assert_refused(self, tag: str, words: str, **env: str):
        done = self.package(tag, **env)
        self.assertEqual(done.returncode, 1, done.stdout)
        self.assertIn(words, done.stderr)
        self.assertFalse((self.dir / "dist").exists() and any((self.dir / "dist").iterdir()), "nothing is written")

    def test_a_tag_packages_the_package_of_this_checkout_the_same_each_time(self):
        source = REPO / "typescript"
        shutil.copytree(source, self.repo / "typescript", ignore=shutil.ignore_patterns("node_modules", "dist"))
        version = json.loads((source / "package.json").read_text())["version"]
        tag = self.tag(version)
        data = self.archive(tag, "one")
        # The release refuses an archive with other members than gate.py names, but only after `main` was pushed.
        repo = gate.Repo(self.repo)
        expected = gate.Release.typescript_members(SimpleNamespace(repo=repo), repo.commit(tag))
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
            members = tar.getmembers()
            self.assertEqual([m.name for m in members], sorted(expected),
                             "a file in typescript/src/ that does not build to a .js and a .d.ts stops the release")
            for member in members:
                self.assertEqual((member.mode, member.mtime, member.uid, member.gid, member.uname, member.gname),
                                 (0o644, 0, 0, 0, "", ""))
            read = lambda name: tar.extractfile(f"package/{name}").read()
            self.assertEqual(json.loads(read("package.json"))["version"], version)
            self.assertIn(f'"{version}"'.encode(), read("dist/version.js"))
            self.assertIn(b"export declare class Cicada", read("dist/client.d.ts"))
            for name in LICENCES:
                self.assertEqual(read(name), (REPO / name).read_bytes())
        self.assertEqual(self.archive(tag, "two"), data)

    def test_the_bytes_depend_only_on_the_tag(self):
        self.small()
        tag = self.tag("0.41.0")
        first = self.archive(tag, "one")
        self.write("typescript/src/index.js", "export const made = false;\n")
        self.write("typescript/package.json", "not json")
        self.write("LICENSE-MIT", "changed\n")
        # npm's own settings can switch off the script that builds dist/, and leave out what builds it.
        again = self.archive(tag, "two", npm_config_ignore_scripts="true", NODE_ENV="production")
        self.assertEqual(again, first)

    def test_npm_can_install_the_archive(self):
        self.small()
        self.archive(self.tag("0.41.0"))
        project = self.dir / "project"
        project.mkdir()
        (project / "package.json").write_text('{"type": "module"}')
        archive = "../dist/cicada-typescript-v0.41.0.tgz"
        subprocess.run(["npm", "install", "--offline", "--no-audit", "--no-fund", archive], cwd=project,
                       check=True, capture_output=True, timeout=60)
        installed = project / "node_modules/@acme/cicada"
        self.assertEqual((installed / "dist/index.js").read_text(), "export const made = true;\n")
        self.assertEqual((installed / "LICENSE-MIT").read_bytes(), (REPO / "LICENSE-MIT").read_bytes())
        self.assertTrue(os.access(project / "node_modules/.bin/acme", os.X_OK), "the command runs")

    def test_a_tag_or_version_that_does_not_match_is_refused(self):
        self.small(version="0.40.9")
        self.assert_refused(self.tag("0.41.0"), "the tag is v0.41.0, but typescript/package.json says version 0.40.9")
        self.git("tag", "v0.42.0")
        self.assert_refused("v0.42.0", "the workspace version is 0.41.0")
        self.assert_refused("v0.43.0", "there is no tag v0.43.0")
        self.assert_refused("main", "is not a version tag")

    def test_a_package_json_that_is_no_object_is_refused(self):
        for text in ("not json", "[1]"):
            with self.subTest(text):
                self.small()
                self.write("typescript/package.json", text)
                self.assert_refused(self.tag("0.41.0"), "typescript/package.json at v0.41.0 is not a JSON object")

    def test_a_missing_package_or_licence_is_refused(self):
        self.assert_refused(self.tag("0.41.0"), "typescript/package.json is missing at v0.41.0")
        self.small()
        (self.repo / "LICENSE-MIT").unlink()
        self.assert_refused(self.tag("0.41.0"), "LICENSE-MIT is missing at v0.41.0")

    def test_a_link_is_refused(self):
        self.small()
        os.symlink("index.js", self.repo / "typescript/src/link.js")
        self.assert_refused(self.tag("0.41.0"), "typescript/src/link.js at v0.41.0 is not a regular file (mode 120000)")

    def test_a_build_that_fails_is_refused_with_its_output(self):
        self.small(scripts={"prepack": "echo src/index.ts: a type error && exit 2"})
        self.assert_refused(self.tag("0.41.0"), "src/index.ts: a type error")

    def test_a_missing_npm_is_named(self):
        self.small()
        tag = self.tag("0.41.0")
        bin_dir = self.dir / "bin"
        bin_dir.mkdir()
        os.symlink(shutil.which("git"), bin_dir / "git")
        self.assert_refused(tag, "npm is not on PATH", PATH=str(bin_dir))


if __name__ == "__main__":
    unittest.main()
