#!/usr/bin/env bash
# Gives every program the version named by a release tag. Usage: scripts/set-version.sh 1.2.3
set -euo pipefail
cd "$(dirname "$0")/.."
version="${1:?Name a version, such as 1.2.3}"
if ! [[ "$version" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "\"$version\" is not a version number such as 1.2.3 or 1.2.3-beta.1" >&2
  exit 1
fi
sed -i -E "0,/^version = \".*\"/s//version = \"$version\"/" Cargo.toml
cargo update --workspace --quiet   # writes the new version to Cargo.lock; other packages stay as they are
grep -m1 '^version' Cargo.toml
