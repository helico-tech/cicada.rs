# T11 — The TypeScript package in a release

Source: ADR 0108, decision 8. It comes after T04.

## Problem

A release attaches two archives, the skill and the fixtures (`scripts/gate.py`, around line 1143:
`scripts/package-skill.py` and `scripts/package-fixtures.py`). The TypeScript package needs to reach users the same
way: npm cannot install from a folder of a private git repository.

## Change

1. **`scripts/package-typescript.py vX.Y.Z <dir>`**, like the two packagers: from the tagged tree it runs `npm ci`
   and `npm pack` and writes `cicada-typescript-vX.Y.Z.tgz`. The same tag gives the same bytes: check it, and fix
   what makes them differ.
2. **`scripts/gate.py release`** builds, verifies and attaches it as the third asset. Read how a resumed release
   pins its assets and their digests (`docs/how-to/releasing.md`, Resume a release) and keep those rules: a release
   that was started with two assets is finished by the driver of its own commit.
3. **`scripts/release-check.sh`** refuses a tag whose `typescript/package.json` has another version (if T01 has not
   done it).
4. **Licences** (from the review of T01): the tarball holds no licence text, because `LICENSE-MIT` and
   `LICENSE-APACHE` are in the root and npm packs only `typescript/`. The packager puts both in.
5. Tests in `scripts/test_gate_release.py` and a test file for the packager, in the style of
   `scripts/test_package_fixtures.py`.
6. **Docs**: `docs/how-to/releasing.md` names the third asset; `docs/how-to/install.md` and
   `docs/guide/typescript.md` say how to install it:

   ```sh
   gh release download vX.Y.Z --repo helico-tech/cicada.rs --pattern 'cicada-typescript-*.tgz'
   npm install ./cicada-typescript-vX.Y.Z.tgz
   ```

   and, for the owner, the one command that would publish it to GitHub Packages. Do not run it.

## Done when

- [x] The packager's tests pass: the archive of a tag holds `dist/` with its declarations, `package.json` at
      that version and both licences; packing twice gives the same bytes; a tag with another version is refused.
- [x] The tests of the release driver pass with three assets, and a resumed two-asset release is still handled as
      the rules say.
- [x] The script tests pass (Python 3.11 or later).

## Check

```sh
python3 -B -m unittest discover -s scripts -p 'test_*.py'
```

## Out of scope

Publishing to a registry. A real release.
