#!/bin/sh
# Prepare a release: set the version in Cargo.toml, run the tests, commit and tag.
# Push it yourself from your Mac (the tag starts .github/workflows/release.yml):
#   scripts/release.sh 0.1.0 && git push origin main v0.1.0
set -eu
cd "$(dirname "$0")/.."
version="${1:?usage: scripts/release.sh <version, such as 0.1.0>}"
version="${version#v}"
case "$version" in
  *[!0-9.]* | "" ) echo "version must look like 1.2.3" >&2; exit 2 ;;
esac
if [ -n "$(git status --porcelain)" ]; then
  echo "Commit or stash your changes first." >&2
  exit 1
fi
if git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
  echo "Tag v$version already exists." >&2
  exit 1
fi
# Only the [workspace.package] version; perl works the same on macOS and Linux.
perl -0pi -e 's/(\[workspace\.package\][^\[]*?\nversion = )"[^"]*"/$1"'"$version"'"/' Cargo.toml
grep -q "^version = \"$version\"" Cargo.toml || { echo "Couldn't set the version in Cargo.toml." >&2; exit 1; }
cargo update --workspace --quiet
cargo test --workspace --locked --quiet
# Cargo.toml may already have this version (the first release).
if [ -n "$(git status --porcelain)" ]; then
  git commit -q -am "Release $version"
fi
git tag -a "v$version" -m "Cue $version"
echo "Tagged v$version."
echo "Push with: git push origin main v$version"
