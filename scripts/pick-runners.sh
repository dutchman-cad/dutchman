#!/usr/bin/env bash
# Decides, at run time, whether this run's Mac and Linux jobs use our self-hosted runners or
# GitHub-hosted ones. Our runners supplement GitHub's: a job goes to ours only when ours is idle,
# so a busy runner never makes a run wait. Any failure (no token, API error, bad answer) picks
# GitHub-hosted.
#
# Reads the jobs of this repository's queued and running workflow runs with the job's own
# GITHUB_TOKEN (needs `actions: read`), and counts the jobs that hold, or wait for, our runners:
#   mac=true    no job is running on, or waiting for, our Mac runner (labels self-hosted + macOS)
#   flyer=true  fewer jobs than FLYER_SLOTS (default 3) are running on, or waiting for, a flyer runner
# Writes those two lines to $GITHUB_OUTPUT (or stdout outside Actions).
#
# Env: GH_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID (this run's own jobs are not counted),
#      FLYER_SLOTS (optional).
set -u

out="${GITHUB_OUTPUT:-/dev/stdout}"
pick() { printf 'mac=%s\nflyer=%s\n' "$1" "$2" >>"$out"; echo "picked: mac=$1 flyer=$2 ($3)" >&2; exit 0; }

repo="${GITHUB_REPOSITORY:-}"
self="${GITHUB_RUN_ID:-0}"
slots="${FLYER_SLOTS:-3}"
[[ "$slots" =~ ^[0-9]+$ ]] || slots=3
[ -n "$repo" ] && [ -n "${GH_TOKEN:-}" ] || pick false false "no repository or token"

runs=$(
  for status in in_progress queued; do
    gh api "repos/$repo/actions/runs?status=$status&per_page=100" --jq '.workflow_runs[].id' || exit 1
  done
) || pick false false "cannot list runs"

mac_jobs=0
flyer_jobs=0
for run in $runs; do
  [ "$run" = "$self" ] && continue
  counts=$(gh api "repos/$repo/actions/runs/$run/jobs?filter=latest&per_page=100" --jq '
    [.jobs[] | select(.status == "in_progress" or .status == "queued" or .status == "waiting")
             | select(.labels | index("self-hosted"))] as $ours
    | "\([$ours[] | select(.labels | index("macOS"))] | length) \([$ours[] | select(.labels | index("flyer"))] | length)"
  ') || pick false false "cannot read jobs of run $run"
  read -r m f <<<"$counts"
  [[ "$m" =~ ^[0-9]+$ && "$f" =~ ^[0-9]+$ ]] || pick false false "unexpected answer for run $run"
  mac_jobs=$((mac_jobs + m))
  flyer_jobs=$((flyer_jobs + f))
done

mac=false
flyer=false
[ "$mac_jobs" -eq 0 ] && mac=true
[ "$flyer_jobs" -lt "$slots" ] && flyer=true
pick "$mac" "$flyer" "Mac jobs $mac_jobs, flyer jobs $flyer_jobs of $slots"
