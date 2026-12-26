#!/bin/sh
# check-release.sh TAG: fails unless the checked out commit may be released as TAG. The tag must be `v` and the version in
# Cargo.toml, the commit must be on master, and CHANGELOG.md must have an entry. Prints that entry: the release notes.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n '/^\[workspace\.package\]$/,/^$/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
# `latest` is moved to every release, so there is no tag for a trial version such as 1.0.0-rc.1.
echo "$version" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+' || { echo "Can't release version '$version'" >&2; exit 1; }
[ "$1" = "v$version" ] || { echo "The tag is $1, but Cargo.toml has version $version" >&2; exit 1; }
git merge-base --is-ancestor HEAD origin/master || { echo "This commit is not on master" >&2; exit 1; }
notes=$(awk -v heading="## $version" '/^## / { found = $0 == heading; next } found' CHANGELOG.md)
[ -n "$notes" ] || { echo "CHANGELOG.md has no entry '## $version'" >&2; exit 1; }
printf '%s\n' "$notes"
