#!/usr/bin/env python3
"""Packages the TypeScript package of a release tag (ADR 0108).

    python3 scripts/package-typescript.py vX.Y.Z OUTPUT_DIR

Run it in the repository. It reads the tag's commit from Git, never the working tree, runs `npm ci` and `npm pack` on
its typescript/ in a temporary folder, and writes OUTPUT_DIR/cicada-typescript-vX.Y.Z.tgz: what npm packed (package.json
and dist/ with its declarations) and the repository's two licences, as `npm install` reads it. It fails, naming the
problem, and writes nothing when the tag is malformed or missing, the workspace version or the version in
typescript/package.json differs from the tag, a file is missing or not a regular file, or npm fails. The archive is
written anew with fixed times, owners and modes, because the bytes npm writes can differ between its versions and
platforms; so packaging one commit again gives the same bytes. Python 3.11 or newer, standard library only, and npm of
Node 26 or later, which needs the network for packages it has not cached; it shares scripts/release_archive.py with the
other packagers.
"""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

_helpers = Path(__file__).resolve().with_name("release_archive.py")  # by path: `python3 -I` keeps this folder off sys.path
_spec = importlib.util.spec_from_file_location("release_archive", _helpers)
release_archive = importlib.util.module_from_spec(_spec)
sys.dont_write_bytecode = True  # never write into the checkout, whatever the interpreter flags
_spec.loader.exec_module(release_archive)
PackageError = release_archive.PackageError

FOLDER = "typescript"
LICENCES = ("LICENSE-APACHE", "LICENSE-MIT")  # in the repository's root, where npm does not look
ROOT = "package"  # the folder npm expects in a package's archive


def check_version(found) -> None:
    path = f"{FOLDER}/package.json"
    try:
        manifest = json.loads(found.regular(path))
    except ValueError:
        manifest = None
    if not isinstance(manifest, dict):
        raise PackageError(f"{path} at {found.tag} is not a JSON object")
    if manifest.get("version") != found.version:
        raise PackageError(f"the tag is {found.tag}, but {path} says version {manifest.get('version')}")


def npm(folder: Path, *args: str) -> None:
    try:
        done = subprocess.run(["npm", *args], cwd=folder, capture_output=True, text=True, errors="replace")
    except FileNotFoundError:
        raise PackageError("npm is not on PATH; install Node 26 or later") from None
    if done.returncode != 0:
        raise PackageError(f"npm {args[0]} failed:\n{done.stdout}{done.stderr}".rstrip())  # tsc reports on stdout


def packed(found, work: Path) -> dict[str, bytes]:
    """What npm packs of the tag's folder: the name of each file in the archive with its bytes."""
    listed = release_archive.git("ls-tree", "-r", "-z", "--name-only", "--full-tree", found.commit, "--", FOLDER)
    for path in filter(None, listed.decode().split("\0")):
        target = work / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(found.regular(path))
    # The flags hold whatever the caller's npm settings say: the build needs the development packages and `prepack`.
    npm(work / FOLDER, "ci", "--include=dev", "--ignore-scripts", "--no-audit", "--no-fund")
    npm(work / FOLDER, "pack", "--ignore-scripts=false", "--pack-destination", str(work))
    (archive,) = work.glob("*.tgz")
    with tarfile.open(archive, mode="r:gz") as tar:
        return {m.name: tar.extractfile(m).read() for m in tar.getmembers()}  # npm packs regular files only


def package(tag: str, output: Path) -> Path:
    found = release_archive.Tag(tag)
    check_version(found)
    licences = {f"{ROOT}/{name}": found.regular(name) for name in LICENCES}
    with tempfile.TemporaryDirectory(prefix="cicada-typescript.") as work:
        files = {**packed(found, Path(work)), **licences}
    members = {name: (files[name], 0o644) for name in sorted(files)}  # npm makes a command executable at the install
    archive = release_archive.build(members)
    release_archive.validate(archive, members, ROOT)
    return release_archive.write(output, f"cicada-typescript-{tag}.tgz", archive)


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print("usage: scripts/package-typescript.py vX.Y.Z OUTPUT_DIR", file=sys.stderr)
        return 2
    try:
        print(package(argv[0], Path(argv[1])))
    except PackageError as error:
        print(f"package-typescript: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
