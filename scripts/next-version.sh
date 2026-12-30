#!/usr/bin/env bash
# Prints the version of the next release. Reads the existing tags, one per line.
#
#   git tag | scripts/next-version.sh patch
#
# Without a release so far, it is the version in Cargo.toml, whatever the bump.
set -euo pipefail

bump=${1:?major, minor or patch}
case $bump in major | minor | patch) ;; *) echo "unknown bump: $bump" >&2; exit 1 ;; esac

last=$({ grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' || true; } | sed 's/^v//' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
if [ -z "$last" ]; then
  version=$(sed -n 's/^version = "\([0-9.]*\)"\r\{0,1\}$/\1/p' "$(dirname "$0")/../Cargo.toml" | head -n 1)
  echo "${version:?no version in Cargo.toml}"
  exit
fi
IFS=. read -r major minor patch <<< "$last"
case $bump in
  major) echo "$((major + 1)).0.0" ;;
  minor) echo "$major.$((minor + 1)).0" ;;
  patch) echo "$major.$minor.$((patch + 1))" ;;
esac
