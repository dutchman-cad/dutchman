#!/usr/bin/env bash
# Points the `latest-release` branch at a published final release:
#
#   scripts/release-branch.sh vX.Y.Z
#
# Run from a clone that has the release tags (release-branch.yml checks out with full history).
# The branch only moves to a newer version: when the release it holds has the same or a higher
# version number (a fix release for an older line), it stays where it is and the script says so.
# Versions are compared as numbers, not by history, because a release can be tagged on a release
# branch that a later release, tagged on main, does not contain (v0.3.0 and v0.4.0 were).
# Pushes to REMOTE (default origin), only if the branch is still where it was read.
# Checking that the tag is a published release, not a draft or a prerelease, is release-branch.yml's.
set -euo pipefail

if [[ $# -ne 1 ]]; then
  sed -n '2,12p' "$0" >&2
  exit 2
fi
tag=$1
remote=${REMOTE:-origin}
final='^v[0-9]+\.[0-9]+\.[0-9]+$'

if ! [[ "$tag" =~ $final ]]; then
  echo "$tag is not a final release tag (vX.Y.Z); the latest-release branch is unchanged."
  exit 0
fi
if ! commit=$(git rev-list -n 1 "refs/tags/$tag" 2>/dev/null); then
  echo "There is no tag $tag in this clone; the latest-release branch is unchanged." >&2
  exit 1
fi

if line=$(git ls-remote --exit-code "$remote" refs/heads/latest-release); then
  current=${line%%[[:space:]]*}
else
  current=
fi

if [[ -n "$current" ]]; then
  if [[ "$current" == "$commit" ]]; then
    echo "The latest-release branch already points at $tag ($commit)."
    exit 0
  fi
  # The newest final release tagged on the branch's commit. A commit without one (the branch
  # was moved by hand) never holds the branch back.
  held=$(git tag --points-at "$current" | grep -E "$final" | sort -V | tail -n 1 || true)
  if [[ -n "$held" ]]; then
    newest=$(printf '%s\n%s\n' "$held" "$tag" | sort -V | tail -n 1)
    if [[ "$newest" != "$tag" || "$held" == "$tag" ]]; then
      echo "The latest-release branch holds $held, which is not older than $tag; it is unchanged."
      exit 0
    fi
  fi
  git push --force-with-lease="refs/heads/latest-release:$current" \
    "$remote" "$commit:refs/heads/latest-release"
else
  git push "$remote" "$commit:refs/heads/latest-release"
fi
echo "The latest-release branch now points at $tag ($commit)."
