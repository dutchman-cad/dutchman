#!/usr/bin/env bash
# Decides, at run time, whether this run's Mac and Linux jobs use our self-hosted runners or
# GitHub-hosted ones. Our runners supplement GitHub's: a job goes to ours only when ours is idle,
# so a busy runner never makes a run wait. Any failure (no token, API error, bad answer) picks
# GitHub-hosted.
#
# Reads the jobs of this repository's queued and running workflow runs with the job's own
# GITHUB_TOKEN (needs `actions: read`), and counts the jobs that hold, or wait for, our runners:
#   mac=true    no job holds or may be about to request our Mac runner
#   flyer=true  fewer jobs than FLYER_SLOTS (default 6) are running on, or waiting for, a flyer runner
#   flyer_spare=true  at least four of those slots are free (pull requests use flyer only then, so
#               the merge queue and main always find a free slot)
# Both flyer answers also need flyer runners that are online and idle now: the repo variable
# FLYER_ONLINE (written every two minutes by flyer-online-sync) must be at least 1 for flyer and
# at least 4 for flyer_spare. Unset or not a number counts as none online, so an offline flyer
# never queues a job.
# Writes those three lines to $GITHUB_OUTPUT (or stdout outside Actions).
#
# Env: GH_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID (this run's own jobs are not counted),
#      FLYER_SLOTS (optional), FLYER_ONLINE (online, idle flyer runners; unset = none).
set -u

out="${GITHUB_OUTPUT:-/dev/stdout}"
pick() { printf 'mac=%s\nflyer=%s\nflyer_spare=%s\n' "$1" "$2" "$3" >>"$out"; echo "picked: mac=$1 flyer=$2 flyer_spare=$3 ($4)" >&2; exit 0; }

repo="${GITHUB_REPOSITORY:-}"
self="${GITHUB_RUN_ID:-0}"
slots="${FLYER_SLOTS:-6}"
[[ "$slots" =~ ^[0-9]+$ ]] || slots=6
[ -n "$repo" ] && [ -n "${GH_TOKEN:-}" ] || pick false false false "no repository or token"

runs=$(
  for status in in_progress queued; do
    gh api "repos/$repo/actions/runs?status=$status&per_page=100" --jq '
      if .total_count >= 100 then error("run list may be truncated")
      else .workflow_runs[] | [.id, .path] | @tsv end' || exit 1
  done
) || pick false false false "cannot list runs"

mac_jobs=0
flyer_jobs=0
while IFS=$'\t' read -r run workflow; do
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
    | "\([$ours[] | select((.labels // []) | index("macOS"))] + [$mac[] | select(.status != "completed")] | unique | length) \([$ours[] | select(.labels | index("flyer"))] | length) \([.jobs[] | select((.name == "changes" or .name == "resolve" or .name == "runners") and .status == "completed")] | length) \($mac | length)"
    end
  ') || pick false false false "cannot read jobs of run $run"
  read -r m f picked seen <<<"$counts"
  [[ "$m" =~ ^[0-9]+$ && "$f" =~ ^[0-9]+$ && "$picked" =~ ^[0-9]+$ && "$seen" =~ ^[0-9]+$ ]] || pick false false false "unexpected answer for run $run"
  # Job outputs are not exposed by the jobs API. A completed picker with no Mac
  # job yet is an unknown reservation: prefer GitHub until the job becomes visible.
  case "$workflow" in
    # ci.yml's test (macos-latest) always runs hosted, so only these two can hold our Mac runner.
    .github/workflows/nightly.yml|.github/workflows/first-run.yml)
      if [ "$picked" -gt 0 ] && [ "$seen" -eq 0 ]; then m=$((m + 1)); fi ;;
    "") pick false false false "missing workflow for run $run" ;;
  esac
  mac_jobs=$((mac_jobs + m))
  flyer_jobs=$((flyer_jobs + f))
done <<<"$runs"

mac=false
flyer=false
[ "$mac_jobs" -eq 0 ] && mac=true
[ "$flyer_jobs" -lt "$slots" ] && flyer=true
flyer_spare=false
[ $((flyer_jobs + 4)) -le "$slots" ] && flyer_spare=true
online="${FLYER_ONLINE:-}"
[[ "$online" =~ ^[0-9]+$ ]] || online=0
[ "$online" -ge 1 ] || flyer=false
[ "$online" -ge 4 ] || flyer_spare=false
pick "$mac" "$flyer" "$flyer_spare" "Mac jobs $mac_jobs, flyer jobs $flyer_jobs of $slots, $online flyer runners online and idle"
