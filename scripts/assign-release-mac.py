#!/usr/bin/env python3
"""Reserve idle release Macs once per run; any lookup uncertainty uses hosted runners."""
import json
import os
import subprocess

LABELS = {'self-hosted', 'macOS', 'dutchman-release'}
# Compile jobs dominate packaging time; GUI links are the slowest.
JOBS = [f'{target}/{program}' for program in
        ('dutchman-gui', 'dutchman', 'dutchman-mcp', 'dutchman-sync')
        for target in ('aarch64-apple-darwin', 'x86_64-apple-darwin')]
JOBS += ['archive/aarch64-apple-darwin', 'archive/x86_64-apple-darwin', 'universal']


def api(path):
    return json.loads(subprocess.check_output(['gh', 'api', path], timeout=30))


def assign(env, read=api):
    if env.get('MAC_RELEASE') != '1' or env.get('TARGETS') == 'linux-x86_64':
        return []
    if env.get('EVENT') not in ('push', 'workflow_dispatch', 'workflow_call'):
        return []
    repo = env.get('GITHUB_REPOSITORY', '')
    if env.get('HEAD_REPO', repo) != repo:
        return []
    try:
        runners = read(f'repos/{repo}/actions/runners?per_page=100')
        if runners['total_count'] >= 100:
            return []
        idle = sum(r['status'] == 'online' and r['busy'] is False and
                   LABELS <= {label['name'] for label in r['labels']}
                   for r in runners['runners'])
        # Outputs are not visible through the jobs API. Treat another active release
        # as a reservation, even before its matrix jobs appear. Includes queued runs.
        for status in ('queued', 'in_progress', 'waiting', 'pending', 'requested'):
            runs = read(f'repos/{repo}/actions/runs?status={status}&per_page=100')
            if runs['total_count'] >= 100:
                return []
            if any(str(r['id']) != env.get('GITHUB_RUN_ID') and
                   (r['path'] == '.github/workflows/release-build.yml' or
                    r['path'] == '.github/workflows/ci.yml') for r in runs['workflow_runs']):
                return []
        return JOBS[:idle]
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError):
        return []


if __name__ == '__main__':
    print('mac_jobs=' + json.dumps(assign(os.environ)))
