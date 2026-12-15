#!/usr/bin/env bash
# Decides, at run time, whether this run's Mac and Linux jobs use our self-hosted runners or
# GitHub-hosted ones. Our runners supplement GitHub's: a job goes to ours only when ours is idle,
# so a busy runner never makes a run wait. Any failure (no token, API error, bad answer) picks
# GitHub-hosted.
#
# Reads the jobs of this repository's queued and running workflow runs with the job's own
# GITHUB_TOKEN (needs `actions: read` and `contents: read`), and counts the jobs that hold, or wait for, our runners:
#   mac=true    no job holds or may be about to request our Mac runner
#   flyer_free=N  free slots on our heavy flyer runners: FLYER_SLOTS (default 4), or FLYER_ONLINE
#               when fewer are online, less the jobs that run on, or wait for, one of them.
#               FLYER_ONLINE counts the runners that are online, busy or not (a repo variable
#               written every two minutes by flyer-online-sync). Unset or not a number counts as
#               none, so an offline flyer never queues a job. scripts/assign-flyer.py hands these
#               out, one per job.
#   flyer=true  at least one slot is free
#   flyer_spare=true  at least two are, so a pull request that takes one leaves one for the merge
#               queue and main
# The labels flyer and flyer-wasm name the same runners, so jobs waiting for either count.
# Writes those four lines to $GITHUB_OUTPUT (or stdout outside Actions).
#
# Env: GH_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID (this run's own jobs are not counted),
#      FLYER_SLOTS (optional), FLYER_ONLINE (flyer runners online, busy or not; unset = none).
set -u

out="${GITHUB_OUTPUT:-/dev/stdout}"
# pick MAC FREE WHY
pick() {
  local flyer=false spare=false
  [ "$2" -ge 1 ] && flyer=true
  [ "$2" -ge 2 ] && spare=true
  printf 'mac=%s\nflyer=%s\nflyer_spare=%s\nflyer_free=%s\n' "$1" "$flyer" "$spare" "$2" >>"$out"
  echo "picked: mac=$1 flyer_free=$2 ($3)" >&2
  exit 0
}

repo="${GITHUB_REPOSITORY:-}"
self="${GITHUB_RUN_ID:-0}"
slots="${FLYER_SLOTS:-4}"
[[ "$slots" =~ ^[0-9]+$ ]] || slots=4
[ -n "$repo" ] && [ -n "${GH_TOKEN:-}" ] || pick false 0 "no repository or token"

runs=$(
  for status in in_progress queued; do
    gh api "repos/$repo/actions/runs?status=$status&per_page=100" --jq '
      if .total_count >= 100 then error("run list may be truncated")
      else .workflow_runs[] | [.id, .path, (.event // "-"), (.head_branch // "-")] | @tsv end' || exit 1
  done
) || pick false 0 "cannot list runs"

mac_jobs=0
flyer_jobs=0
queue_refs_loaded=false
queue_refs=""
while IFS=$'\t' read -r run workflow event branch; do
  [ -n "$run" ] || continue
  [ "$run" = "$self" ] && continue
  counts=$(gh api "repos/$repo/actions/runs/$run/jobs?filter=latest&per_page=100" --jq '
    # A full page may hide a reservation or a later Mac matrix job. Fail safe.
    if .total_count >= 100 then error("job list may be truncated") else
    def mac_name:
      (.name // "") | test("^(macos-build( [(].*[)])?|macOS [(].*[)]|macos)$");
    [.jobs[] | select(.status == "in_progress" or .status == "queued" or .status == "waiting")
             | select((.labels // []) | index("self-hosted"))] as $ours
    | [.jobs[] | select(mac_name)] as $mac
    | "\([$ours[] | select((.labels // []) | index("macOS"))] + [$mac[] | select(.status != "completed")] | unique | length) \([$ours[] | select(.labels | (index("flyer") or index("flyer-wasm")))] | length) \([.jobs[] | select((.name == "changes" or .name == "resolve" or .name == "runners") and .status == "completed")] | length) \($mac | length) \([$ours[] | select((.status == "queued" or .status == "waiting") and (.labels | (index("flyer") or index("flyer-wasm"))))] | length)"
    end
  ') || pick false 0 "cannot read jobs of run $run"
  read -r m f picked seen waiting <<<"$counts"
  [[ "$m" =~ ^[0-9]+$ && "$f" =~ ^[0-9]+$ && "$picked" =~ ^[0-9]+$ && "$seen" =~ ^[0-9]+$ && "$waiting" =~ ^[0-9]+$ ]] || pick false 0 "unexpected answer for run $run"
  # Only a missing merge queue ref proves these waiting heavy jobs obsolete.
  # Keep running jobs, Mac reservations, and anything uncertain counted.
  if [ "$event" = merge_group ] && [[ "$branch" =~ ^gh-readonly-queue/main/pr-[0-9]+-[0-9a-f]+$ ]] && [ "$waiting" -gt 0 ]; then
    if [ "$queue_refs_loaded" = false ]; then
      queue_refs_loaded=true
      # Matching refs returns the whole matching namespace (not a paginated list).
      # contents: read permits this read-only Git refs endpoint. Cache failures too.
      queue_refs=$(gh api "repos/$repo/git/matching-refs/heads/gh-readonly-queue/" --jq '
        if type != "array" then error("unexpected refs answer")
        elif any(.[]; (.ref | type) != "string") then error("missing ref")
        elif any(.[]; (.ref | startswith("refs/heads/gh-readonly-queue/") | not)) then error("unexpected ref")
        else "verified", (.[].ref) end
      ') || queue_refs=""
    fi
    if [[ "$queue_refs" = verified || "$queue_refs" = verified$'\n'* ]]; then
      if [[ $'\n'"$queue_refs"$'\n' != *$'\n'"refs/heads/$branch"$'\n'* ]]; then
        f=$((f - waiting))
      fi
    fi
  fi
  # Job outputs are not exposed by the jobs API. A completed picker with no Mac
  # job yet is an unknown reservation: prefer GitHub until the job becomes visible.
  case "$workflow" in
    # ci.yml's test (macos-latest) always runs hosted, so only these two can hold our Mac runner.
    .github/workflows/nightly.yml|.github/workflows/first-run.yml)
      if [ "$picked" -gt 0 ] && [ "$seen" -eq 0 ]; then m=$((m + 1)); fi ;;
    "") pick false 0 "missing workflow for run $run" ;;
  esac
  mac_jobs=$((mac_jobs + m))
  flyer_jobs=$((flyer_jobs + f))
done <<<"$runs"

mac=false
[ "$mac_jobs" -eq 0 ] && mac=true
online="${FLYER_ONLINE:-}"
[[ "$online" =~ ^[0-9]+$ ]] || online=0
free=$((10#$slots))
[ "$free" -le "$((10#$online))" ] || free=$((10#$online))
free=$((free - flyer_jobs))
[ "$free" -ge 0 ] || free=0
pick "$mac" "$free" "Mac jobs $mac_jobs, flyer jobs $flyer_jobs of $slots, $online flyer runners online"
