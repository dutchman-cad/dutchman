#!/usr/bin/env python3
"""Retry a release candidate once when its only fault is jobs that no machine picked up."""
import json
import os
import re
import subprocess


def should_rerun(run, jobs):
    if (run.get('run_attempt') != 1 or run.get('event') != 'push' or
            run.get('status') != 'completed' or
            not re.fullmatch(r'v.*-rc\..+', run.get('head_branch', '')) or
            not jobs or any(j.get('status') != 'completed' for j in jobs)):
        return False
    dropped = [j for j in jobs if never_started(j)]
    # A dropped job skips the jobs that need it and fails the summary job. Neither is a fault of
    # its own; every other job must have passed.
    others = [j for j in jobs if not never_started(j) and j.get('conclusion') != 'skipped'
              and j.get('name') != 'required']
    return bool(dropped) and all(j.get('conclusion') == 'success' for j in others)


def never_started(job):
    return (job.get('conclusion') == 'cancelled' and job.get('runner_name') in ('', None)
            and job.get('runner_id') in (0, None) and job.get('steps') == [])


def not_acquired(annotations):
    """GitHub's own word that no machine took the job. A job somebody cancels while it waits looks the same otherwise."""
    return any('was not acquired by Runner' in (a.get('message') or '') for a in annotations)


def main():
    with open(os.environ['GITHUB_EVENT_PATH']) as source:
        run = json.load(source)['workflow_run']
    repo = os.environ['GITHUB_REPOSITORY']
    path = f"repos/{repo}/actions/runs/{int(run['id'])}"
    # Paginate the exact completed attempt, never mix jobs from different attempts.
    pages = json.loads(subprocess.check_output([
        'gh', 'api', '--paginate', '--slurp',
        path + f"/attempts/{int(run['run_attempt'])}/jobs?per_page=100"]))
    jobs = [j for page in pages for j in page['jobs']]
    if should_rerun(run, jobs) and all(
            not_acquired(json.loads(subprocess.check_output([
                'gh', 'api', f"repos/{repo}/check-runs/{int(j['id'])}/annotations?per_page=100"])))
            for j in jobs if never_started(j)):
        subprocess.run(['gh', 'api', '--method', 'POST', path + '/rerun-failed-jobs'], check=True)
        print('Requested one retry for jobs that never acquired a runner.')
    else:
        print('No automatic retry: the run does not meet the unacquired-job rule.')


if __name__ == '__main__':
    main()
