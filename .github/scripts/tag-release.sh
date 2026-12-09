#!/usr/bin/env bash
# Cut a release: read the workspace version, tag v<version> at HEAD and push
# the tag. The Release workflow then builds ots for Windows and Linux and
# publishes the GitHub release with the binaries attached.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "Commit your work first; the tree is not clean." >&2
  exit 1
fi

ver="$(cargo pkgid -p wts-app | sed 's/.*#//')"
tag="v$ver"

if git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
  echo "Tag $tag already exists; raise the version in the root Cargo.toml." >&2
  exit 1
fi

git tag -a "$tag" -m "ots $tag"
git push origin "$tag"
echo "Tagged $tag. The Release workflow is building it:"
echo "  https://github.com/$(
  git remote get-url origin | sed -E 's#.*github.com[:/]##; s#\.git$##'
)/actions"
