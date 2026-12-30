#!/usr/bin/env bash
# Writes a version into Cargo.toml and Cargo.lock, for the build of a release.
# The result is not committed: the tag of the release is what counts.
#
#   scripts/set-version.sh 1.2.3
set -euo pipefail

version=${1:?a version such as 1.2.3}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "not a version: $version" >&2; exit 1; }
cd "$(dirname "$0")/.."
sed -i "s/^version = \"[0-9.]*\"/version = \"$version\"/" Cargo.toml
# Every program and library of Crate is called crate-something.
sed -i "/^name = \"crate-/{n;s/^version = \"[0-9.]*\"/version = \"$version\"/}" Cargo.lock
