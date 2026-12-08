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
#   flyer_pr=true  the queue and main would still keep FLYER_PR_RESERVE (default 3) idle runners after a pull request run
#               puts its FLYER_PR_JOBS (default 2: clippy and the Linux test job) on flyer, i.e. flyer jobs <= slots - reserve - PR jobs
# Writes those two lines to $GITHUB_OUTPUT (or stdout outside Actions).
#
# Env: GH_TOKEN, GITHUB_REPOSITORY, GITHUB_RUN_ID (this run's own jobs are not counted),
#      FLYER_SLOTS (optional).
set -u

out="${GITHUB_OUTPUT:-/dev/stdout}"
pick() { printf 'mac=%s\nflyer=%s\nflyer_pr=%s\n' "$1" "$2" "${4:-false}" >>"$out"; echo "picked: mac=$1 flyer=$2 flyer_pr=${4:-false} ($3)" >&2; exit 0; }

repo="${GITHUB_REPOSITORY:-}"
self="${GITHUB_RUN_ID:-0}"
slots="${FLYER_SLOTS:-6}"
[[ "$slots" =~ ^[0-9]+$ ]] || slots=6
[ -n "$repo" ] && [ -n "${GH_TOKEN:-}" ] || pick false false "no repository or token"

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
reserve="${FLYER_PR_RESERVE:-3}"; prjobs="${FLYER_PR_JOBS:-2}"
[[ "$reserve" =~ ^[0-9]+$ ]] || reserve=3; [[ "$prjobs" =~ ^[0-9]+$ ]] || prjobs=2
flyer_pr=false
[ "$((flyer_jobs + prjobs + reserve))" -le "$slots" ] && flyer_pr=true
pick "$mac" "$flyer" "Mac jobs $mac_jobs, flyer jobs $flyer_jobs of $slots" "$flyer_pr"
