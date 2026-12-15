#!/usr/bin/env python3
"""Require the ci-result job of full CI for the exact release commit.

ci-result encodes the required set of jobs. Reported-only jobs (the Docker image build) are
neither waited for nor required, because no release step consumes them.
"""
import argparse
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


def wait(repo, sha, tag, timeout=21600):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        pages = json.loads(subprocess.check_output([
            "gh", "api", f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&per_page=100",
            "--paginate", "--slurp",
        ]))
        runs = [run for page in pages for run in page["workflow_runs"]
                # Full CI on main, its merge queue, or the tag; never a pull request's own run,
                # whose path filters skip jobs.
                if run["head_sha"] == sha and run["event"] in ("push", "merge_group")]
        pending = False
        failures = []
        for run in runs:
            job = ci_result_job(run_jobs(repo, run["id"]))
            label = f"{run['event']} run {run['id']}: {run['html_url']}"
            if job and job["status"] == "completed":
                if job["conclusion"] == "success":
                    print(f"ci-result passed for {tag} at {sha}: {label}")
                    return
                failures.append(f"{label} (ci-result: {job['conclusion']})")
            elif not job and run["status"] == "completed":
                failures.append(f"{label} (no ci-result job; run: {run['conclusion']})")
            else:
                pending = True
        if runs and not pending:
            raise SystemExit(
                f"No passing ci-result for {tag} at {sha}: " + "; ".join(failures))
        time.sleep(30)
    raise SystemExit(f"No passing ci-result for {tag} at {sha} within {timeout}s")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo")
    parser.add_argument("sha")
    parser.add_argument("tag")
    args = parser.parse_args()
    wait(args.repo, args.sha, args.tag)
