#!/usr/bin/env bash
# Checks that a version can be released and prints its changelog section, which becomes the release notes.
#
#   scripts/release-check.sh [--before-push] vX.Y.Z
#
# Run it on the commit to release: the checked-out commit is the one checked, and a local tag of that name must point
# at it. It fails, naming the problem, when the tag is malformed or points elsewhere, the workspace version or the
# version of a consumer skill (skills/cicada/SKILL.md, skills/actor-design/SKILL.md) differs, the skill archive's
# format file (scripts/skill-archive-format) does not hold format 2 (ADR 0051), the plugin manifest
# (.claude-plugin/plugin.json) or the TypeScript package (typescript/package.json) is missing, is not JSON or has no
# string version equal to it, the changelog has no dated section for the version, or, without --before-push, the
# commit is not on origin/main after a fetch. scripts/gate.py release runs it with --before-push before main is pushed
# and without it afterwards.
# CHANGELOG_FILE reads another changelog than CHANGELOG.md.
set -euo pipefail

fail() {
    echo "release-check: $1" >&2
    exit 1
}

before_push=false
if [ "${1:-}" = "--before-push" ]; then
    before_push=true
    shift
fi
[ $# -eq 1 ] || fail "usage: scripts/release-check.sh [--before-push] vX.Y.Z"
tag=$1
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "'$tag' is not a version tag such as v1.2.3"
version=${tag#v}

# Every crate of the workspace, so also one that sets its own version.
versions=$(cargo metadata --no-deps --format-version 1 | jq -r '[.packages[].version] | unique | join(" ")')
[ "$versions" = "$version" ] || fail "the tag is $tag, but the workspace version is $versions"

skill=$(sed -n 's/^  cicada-version: *//p' skills/cicada/SKILL.md | head -n 1)
[ "$skill" = "$version" ] || fail "the tag is $tag, but skills/cicada/SKILL.md says cicada-version ${skill:-nothing}"

# Format 2 of the skill archive: the format file and the second skill, in the same version.
format_file=scripts/skill-archive-format
{ [ -f "$format_file" ] && [ ! -L "$format_file" ] && printf '2\n' | cmp -s - "$format_file"; } ||
    fail "the tag is $tag, but $format_file is missing or does not hold 2 and a newline"
design=$(sed -n 's/^  cicada-version: *//p' skills/actor-design/SKILL.md 2>/dev/null | head -n 1 || true)
[ "$design" = "$version" ] ||
    fail "the tag is $tag, but skills/actor-design/SKILL.md says cicada-version ${design:-nothing}"

plugin=.claude-plugin/plugin.json
[ -f "$plugin" ] || fail "the tag is $tag, but $plugin is missing"
plugin_version=$(jq -er '.version | strings' "$plugin" 2>/dev/null) ||
    fail "$plugin must be a JSON object with a string version"
[ "$plugin_version" = "$version" ] || fail "the tag is $tag, but $plugin says version $plugin_version"

package=typescript/package.json
[ -f "$package" ] || fail "the tag is $tag, but $package is missing"
package_version=$(jq -er '.version | strings' "$package" 2>/dev/null) ||
    fail "$package must be a JSON object with a string version"
[ "$package_version" = "$version" ] || fail "the tag is $tag, but $package says version $package_version"

changelog=${CHANGELOG_FILE:-CHANGELOG.md}
heading=$(grep -E "^## ${version//./\\.}( |$)" "$changelog" | head -n 1 || true)
[ -n "$heading" ] || fail "$changelog has no section for $version"
[[ $heading =~ ^##\ [0-9.]+\ —\ [0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] ||
    fail "the section of $version must be headed '## $version — YYYY-MM-DD', was '$heading'"

# The checked-out commit; a tag that already exists must point at it, not at another commit.
commit=$(git rev-parse HEAD)
tagged=$(git rev-parse --quiet --verify "refs/tags/$tag^{commit}" || true)
[ -z "$tagged" ] || [ "$tagged" = "$commit" ] || fail "tag $tag points at $tagged, not at the checked-out $commit"
if ! $before_push; then
    git fetch --quiet origin main
    git merge-base --is-ancestor "$commit" origin/main || fail "commit $commit is not on main"
fi

awk -v heading="$heading" '
    $0 == heading { found = 1; next }
    found && /^## / { exit }
    found { print }
' "$changelog"
