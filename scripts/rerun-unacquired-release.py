#!/usr/bin/env python3
"""Retry an RC once only when all unsuccessful jobs never acquired a runner."""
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
    unsuccessful = [j for j in jobs if j.get('conclusion') != 'success']
    return bool(unsuccessful) and all(
        j.get('conclusion') == 'cancelled' and j.get('runner_name') in ('', None)
        and j.get('runner_id') in (0, None) and j.get('steps') == []
        for j in unsuccessful)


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
    if should_rerun(run, jobs):
        subprocess.run(['gh', 'api', '--method', 'POST', path + '/rerun-failed-jobs'], check=True)
        print('Requested one retry for jobs that never acquired a runner.')
    else:
        print('No automatic retry: the run does not meet the unacquired-job rule.')


if __name__ == '__main__':
    main()
