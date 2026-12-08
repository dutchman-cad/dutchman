#!/usr/bin/env bash
# Decides, at run time, whether this run's Mac and Linux jobs use our self-hosted runners or
# GitHub-hosted ones. Pull requests use ours only when idle; merge groups wait for ours.
# For other events, a job goes to ours only when ours is idle,
# so a busy runner never makes a run wait. Any failure (no token, API error, bad answer) picks
# GitHub-hosted.
#
# Reads the jobs of this repository's queued and running workflow runs with the job's own
# GITHUB_TOKEN (needs `actions: read`), and counts the jobs that hold, or wait for, our runners:
#   mac=true    no job holds or may be about to request our Mac runner
#   flyer=true  fewer jobs than FLYER_SLOTS (default 6) are running on, or waiting for, a flyer runner
# Writes those two lines to $GITHUB_OUTPUT (or stdout outside Actions).
#
# Env: GH_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID (this run's own jobs are not counted),
#      FLYER_SLOTS (optional).
set -u

out="${GITHUB_OUTPUT:-/dev/stdout}"
pick() { printf 'mac=%s\nflyer=%s\n' "$1" "$2" >>"$out"; echo "picked: mac=$1 flyer=$2 ($3)" >&2; exit 0; }

repo="${GITHUB_REPOSITORY:-}"
self="${GITHUB_RUN_ID:-0}"
slots="${FLYER_SLOTS:-6}"
[[ "$slots" =~ ^[0-9]+$ ]] || slots=6
[ -n "$repo" ] && [ -n "${GH_TOKEN:-}" ] || pick false false "no repository or token"

# The queue may wait for busy runners, but must not wait for an offline pool.
# Repository runner visibility requires runner-read permission on the supplied token.
queue_flyer=false
if [ "${GITHUB_EVENT_NAME:-}" = merge_group ]; then
  online=$(gh api "repos/$repo/actions/runners?per_page=100" --jq '
    if .total_count >= 100 then error("runner list may be truncated") else
    [.runners[] | select(.status == "online")
      | select(any(.labels[]; .name == "flyer"))] | length end')     || pick false false "cannot list online runners"
  [[ "$online" =~ ^[0-9]+$ ]] || pick false false "unexpected runner answer"
  [ "$online" -gt 0 ] && queue_flyer=true
fi

runs=$(
  for status in in_progress queued; do
    gh api "repos/$repo/actions/runs?status=$status&per_page=100" --jq '
      if .total_count >= 100 then error("run list may be truncated")
      else .workflow_runs[] | [.id, .path] | @tsv end' || exit 1
  done
) || pick false false "cannot list runs"

mac_jobs=0
flyer_jobs=0
while IFS=$'\t' read -r run workflow; do
  [ -n "$run" ] || continue
  [ "$run" = "$self" ] && continue
  counts=$(gh api "repos/$repo/actions/runs/$run/jobs?filter=latest&per_page=100" --jq '
    # A full page may hide a reservation or a later Mac matrix job. Fail safe.
    if .total_count >= 100 then error("job list may be truncated") else
    def mac_name:
      (.name // "") | test("^(test [(]macos-latest[)]|macos-build( [(].*[)])?|macOS [(].*[)]|macos)$");
    [.jobs[] | select(.status == "in_progress" or .status == "queued" or .status == "waiting")
             | select((.labels // []) | index("self-hosted"))] as $ours
    | [.jobs[] | select(mac_name)] as $mac
    | "\([$ours[] | select((.labels // []) | index("macOS"))] + [$mac[] | select(.status != "completed")] | unique | length) \([$ours[] | select(.labels | index("flyer"))] | length) \([.jobs[] | select((.name == "changes" or .name == "resolve" or .name == "runners") and .status == "completed")] | length) \($mac | length)"
    end
  ') || pick false false "cannot read jobs of run $run"
  read -r m f picked seen <<<"$counts"
  [[ "$m" =~ ^[0-9]+$ && "$f" =~ ^[0-9]+$ && "$picked" =~ ^[0-9]+$ && "$seen" =~ ^[0-9]+$ ]] || pick false false "unexpected answer for run $run"
  # Job outputs are not exposed by the jobs API. A completed picker with no Mac
  # job yet is an unknown reservation: prefer GitHub until the job becomes visible.
  case "$workflow" in
    .github/workflows/ci.yml|.github/workflows/nightly.yml|.github/workflows/first-run.yml)
      if [ "$picked" -gt 0 ] && [ "$seen" -eq 0 ]; then m=$((m + 1)); fi ;;
    "") pick false false "missing workflow for run $run" ;;
  esac
  mac_jobs=$((mac_jobs + m))
  flyer_jobs=$((flyer_jobs + f))
done <<<"$runs"

mac=false
flyer=false
[ "$mac_jobs" -eq 0 ] && mac=true
[ "$flyer_jobs" -lt "$slots" ] && flyer=true
if [ "${GITHUB_EVENT_NAME:-}" = merge_group ]; then flyer=$queue_flyer; fi
pick "$mac" "$flyer" "Mac jobs $mac_jobs, flyer jobs $flyer_jobs of $slots"
