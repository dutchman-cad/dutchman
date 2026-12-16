#!/usr/bin/env python3
"""Require full CI for the exact release commit.

Either the ci-result job of a push run (main or the tag) passed on it, which is the full matrix. Or the
merge queue's ci-result passed on it, which is the Linux set, and the Windows, macOS and ARM tests are
each green on it or on a newer main commit that contains it: main runs one CI run at a time, so a
commit's own run can be replaced by a newer commit's while it waits.

ci-result encodes the required set of jobs. Reported-only jobs (the Docker image build) are
neither waited for nor required, because no release step consumes them.
"""
import argparse
import functools
import json
import subprocess
import time


def ci_result_job(jobs):
    matches = [job for job in jobs if job["name"] == "ci-result"]
    return max(matches, key=lambda job: job["id"], default=None)


def run_jobs(repo, run_id):
    pages = json.loads(subprocess.check_output([
        "gh", "api", f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100&filter=latest",
        "--paginate", "--slurp",
    ]))
    return [job for page in pages for job in page["jobs"]]


PLATFORMS = {
    "Windows": {"test (windows-latest)"},
    "macOS": {"test (macos-latest)"},
    "ARM": {"test (ubuntu-24.04-arm)", "test (ubuntu-24.04-arm, again)"},
}


def get(path):
    return json.loads(subprocess.check_output(["gh", "api", path, "--paginate", "--slurp"]))


def contains(repo, sha, head):
    """Whether the commit `head` has `sha` in its history."""
    if head == sha:
        return True
    compared = json.loads(subprocess.check_output(["gh", "api", f"repos/{repo}/compare/{sha}...{head}?per_page=1"]))
    return compared["status"] == "ahead"


def platforms(repo, sha, since, jobs_of):
    """(systems still without a green test on `sha` or a newer main commit, whether one may still come)."""
    runs = {}
    for event in ("push", "schedule"):
        for page in get(f"repos/{repo}/actions/workflows/ci.yml/runs"
                        f"?branch=main&event={event}&created=%3E%3D{since}&per_page=100"):
            for run in page["workflow_runs"]:
                if run["head_branch"] == "main" and run["event"] == event:
                    runs[run["id"]] = run
    missing, pending = set(PLATFORMS), False
    for run in sorted(runs.values(), key=lambda run: run["id"]):
        if not contains(repo, sha, run["head_sha"]):
            continue
        for job in jobs_of(run["id"]):
            for system, names in PLATFORMS.items():
                if job["name"] in names and job["conclusion"] == "success":
                    if system in missing:
                        print(f"{system} tests passed at {run['head_sha']}: {run['html_url']}")
                    missing.discard(system)
        if not missing:
            return missing, False
        pending = pending or run["status"] != "completed"
    return missing, pending


def wait(repo, sha, tag, timeout=21600):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        pages = get(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&per_page=100")
        runs = [run for page in pages for run in page["workflow_runs"]
                # Full CI on main, its merge queue, or the tag; never a pull request's own run,
                # whose path filters skip jobs.
                if run["head_sha"] == sha and run["event"] in ("push", "merge_group")]
        jobs_of = functools.cache(lambda run_id: run_jobs(repo, run_id))  # read once per round
        pending = False
        failures = []
        queue_green = None
        for run in runs:
            job = ci_result_job(jobs_of(run["id"]))
            label = f"{run['event']} run {run['id']}: {run['html_url']}"
            if job and job["status"] == "completed":
                if job["conclusion"] == "success" and run["event"] == "push":
                    print(f"ci-result passed for {tag} at {sha}: {label}")
                    return
                if job["conclusion"] == "success":
                    queue_green = run
                    continue
                failures.append(f"{label} (ci-result: {job['conclusion']})")
            elif not job and run["status"] == "completed":
                failures.append(f"{label} (no ci-result job; run: {run['conclusion']})")
            else:
                pending = True
        if queue_green:
            missing, later = platforms(repo, sha, queue_green["created_at"], jobs_of)
            if not missing:
                print(f"The merge queue's ci-result passed for {tag} at {sha}: {queue_green['html_url']}")
                return
            pending = pending or later
            failures.append("the merge queue passed, but no green " + ", ".join(sorted(missing))
                            + " tests on this commit or a newer main commit that contains it")
        if runs and not pending:
            raise SystemExit(
                f"No passing CI for {tag} at {sha}: " + "; ".join(failures))
        time.sleep(30)
    raise SystemExit(f"No passing CI for {tag} at {sha} within {timeout}s")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo")
    parser.add_argument("sha")
    parser.add_argument("tag")
    args = parser.parse_args()
    wait(args.repo, args.sha, args.tag)
