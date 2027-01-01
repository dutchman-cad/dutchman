#!/usr/bin/env python3
"""Recover recent release runs only when GitHub could not assign their jobs a machine."""
from datetime import datetime, timedelta, timezone
import json
import os
import re
import subprocess
import sys


TAG = re.compile(r'v(?P<major>[0-9]+)\.(?P<minor>[0-9]+)\.(?P<patch>[0-9]+)(?:-rc\.(?P<rc>[0-9]+))?')
WORKFLOWS = ('release-build.yml', 'release.yml')
PUBLISHERS = {'draft-release', 'arch-package'}
PAUSES = {1: 10, 2: 20, 3: 40}
SUMMARY_STEPS = {
    'required': {'Run echo "result=$RESULT" >> "$GITHUB_OUTPUT"'},
    'ci-result': {'Check the results of every job'},
}
CI_GATE_STEP = 'Require full CI on the release commit'


def never_started(job):
    return (job.get('conclusion') == 'cancelled' and job.get('runner_name') in ('', None)
            and job.get('runner_id') in (0, None) and job.get('steps') == [])


def not_acquired(annotations):
    """A manual cancellation while queued otherwise looks just like a lost machine."""
    return any('was not acquired by Runner' in (a.get('message') or '') for a in annotations)


def result_failure(job, names):
    """Exempt only the result step, never a checkout or another failed step in that job."""
    steps = job.get('steps') or []
    failed = [step for step in steps if step.get('conclusion') == 'failure']
    return (job.get('conclusion') == 'failure' and bool(failed)
            and all(step.get('name') in names for step in failed)
            and all(step.get('conclusion') in ('success', 'skipped', 'failure') for step in steps))


def timestamp(value):
    if not isinstance(value, str):
        raise ValueError('GitHub did not return a job completion time')
    parsed = datetime.fromisoformat(value.replace('Z', '+00:00'))
    if parsed.tzinfo is None:
        raise ValueError('GitHub did not return a time zone for the job completion time')
    return parsed


class GitHub:
    def __init__(self, repo):
        self.root = f'repos/{repo}'
        self.cache = {}

    def get(self, path):
        if path not in self.cache:
            self.cache[path] = json.loads(subprocess.check_output(
                ['gh', 'api', self.root + '/' + path, '--paginate', '--slurp']))
        return self.cache[path]

    def runs(self, workflow, query):
        suffix = '&' + query if query else ''
        return [run for page in self.get(f'actions/workflows/{workflow}/runs?per_page=100{suffix}')
                for run in page['workflow_runs']]

    def release_tags(self):
        return [release['tag_name'] for page in self.get('releases?per_page=100')
                for release in page]

    def run(self, run_id):
        pages = self.get(f'actions/runs/{int(run_id)}')
        return next(iter(pages))

    def jobs(self, run, attempt=None):
        path = f"actions/runs/{int(run['id'])}"
        path += f'/attempts/{attempt}/jobs?per_page=100' if attempt else '/jobs?filter=all&per_page=100'
        return [job for page in self.get(path) for job in page['jobs']]

    def lost(self, job):
        if not never_started(job):
            return False
        # A job ID need not be its check-run ID. Use only a check URL in this repository.
        url = job.get('check_run_url') or ''
        prefix = f'https://api.github.com/{self.root}/check-runs/'
        check_id = url.removeprefix(prefix)
        if not url.startswith(prefix) or not check_id.isdecimal():
            raise ValueError('GitHub did not return the lost job\'s check-run URL')
        pages = self.get(f'check-runs/{int(check_id)}/annotations?per_page=100')
        return not_acquired([annotation for page in pages for annotation in page])

    def rerun(self, run):
        subprocess.run(['gh', 'api', '--method', 'POST',
                        f"{self.root}/actions/runs/{int(run['id'])}/rerun-failed-jobs"], check=True)


def failures(api, jobs, summary, gate=False):
    """Return confirmed losses and unexplained failures for one exact attempt."""
    lost = [job for job in jobs if api.lost(job)]
    bad = []
    for job in jobs:
        if job in lost or job.get('conclusion') in ('success', 'skipped'):
            continue
        if lost or gate:
            if job.get('name') == summary and result_failure(job, SUMMARY_STEPS.get(summary, set())):
                continue
        if gate and job.get('name') == 'ci-gate' and result_failure(job, {CI_GATE_STEP}):
            continue
        bad.append(job.get('name', 'unnamed job'))
    return lost, bad


def publisher_started(job):
    if job.get('name') not in PUBLISHERS:
        return False
    # A skipped job's timestamps do not mean it ran. Anything else uncertain blocks recovery.
    if job.get('conclusion') == 'skipped' and job.get('steps') == []:
        return False
    if (job.get('steps') == [] and not job.get('runner_name') and not job.get('runner_id')
            and not job.get('started_at') and (never_started(job)
                or job.get('status') in ('queued', 'waiting', 'pending'))):
        return False
    return True


def retry_at(run, jobs):
    minutes = PAUSES.get(run['run_attempt'])
    if minutes is None:
        return None
    # updated_at is not a completion time: unrelated API changes can move it.
    finished = max(timestamp(job['completed_at']) for job in jobs)
    return finished + timedelta(minutes=minutes)


def run_tag(run):
    if run.get('event') == 'workflow_dispatch':
        title = run.get('display_title') or ''
        tag = title.removeprefix('Release ') if title.startswith('Release ') else ''
    else:
        tag = run.get('head_branch') if run.get('event') == 'push' else ''
    return tag if TAG.fullmatch(tag or '') else None


def overtaken(tag, run_tags, release_tags):
    version = TAG.fullmatch(tag or '')
    if not version or version.group('rc') is None:
        return False
    major, minor, patch, candidate = (int(version.group(part))
                                      for part in ('major', 'minor', 'patch', 'rc'))
    for known in run_tags | release_tags:
        newer = TAG.fullmatch(known or '')
        if not newer:
            continue
        other_major, other_minor, other_patch = (int(newer.group(part))
                                                for part in ('major', 'minor', 'patch'))
        if (major, minor) != (other_major, other_minor):
            continue
        if other_patch > patch or (other_patch == patch and
                (newer.group('rc') is None or
                 (known in run_tags and int(newer.group('rc')) > candidate))):
            return True
    return False


def too_old(api, run, now):
    if run['status'] != 'completed':
        return False
    jobs = api.jobs(run, run['run_attempt'])
    if not jobs or any(job.get('status') != 'completed' for job in jobs):
        return False
    return max(timestamp(job.get('completed_at')) for job in jobs) < now - timedelta(hours=24)


def promotion_applies(promotion, run):
    tag = run_tag(promotion)
    if tag:
        return tag == run['head_branch']
    # Older dispatches did not record their input tag. Only a later one can block this run.
    return (promotion.get('event') == 'workflow_dispatch'
            and timestamp(promotion['created_at']) > timestamp(run['created_at']))


def decide(api, run, promotions, now):
    """Read everything before requesting a rerun; return one summary line and an optional target."""
    attempt = run['run_attempt']
    label = f"{run['head_branch']} run {run['id']} attempt {attempt}/4"
    losses = []

    def answer(action, target=None):
        missing = ', '.join(dict.fromkeys(losses)) or 'none confirmed'
        return f'{label}: lost {missing}; {action}.', target

    if run['status'] != 'completed':
        return answer('wait for the release run to finish')
    if attempt not in range(1, 5):
        return answer('no retry, four attempts used up; review the run')

    # Inspect every attempt, including earlier successful publishers omitted by a failed-job rerun.
    for promotion in promotions:
        if promotion_applies(promotion, run):
            publishing_jobs = api.jobs(promotion)
            if not publishing_jobs:
                return answer('no retry, publishing job data is missing; review the release')
            for job in publishing_jobs:
                if publisher_started(job):
                    return answer(f"no retry, publishing job {job['name']} in run {promotion['id']} "
                                  'already started; review the release')

    jobs = api.jobs(run, attempt)
    if not jobs or any(job.get('status') != 'completed' for job in jobs):
        return answer('no retry, completed job data is missing; review the run')
    gate = False
    for number in range(1, attempt + 1):
        previous = api.jobs(run, number)
        if not previous or any(job.get('status') != 'completed' for job in previous):
            return answer('no retry, release job history is missing; review the run')
        failed_gate = any(job.get('name') == 'ci-gate' and job.get('conclusion') == 'failure'
                          for job in previous)
        gate = gate or failed_gate
        dropped, bad = failures(api, previous, 'required', gate=failed_gate)
        losses.extend(job['name'] for job in dropped)
        if bad:
            return answer('no retry, a job failed or was canceled: ' + ', '.join(bad))
    if not dropped and not failed_gate:
        return answer('no retry, no confirmed machine loss')
    if attempt == 4:
        return answer('no retry, four attempts used up; review the run')

    ci_runs = api.runs('ci.yml', f"head_sha={run['head_sha']}&event=push")
    ci_runs = [api.run(ci['id']) for ci in ci_runs
               if ci['head_sha'] == run['head_sha'] and ci['head_branch'] == run['head_branch']
               and ci['event'] == 'push']
    if not ci_runs:
        return answer('wait for CI on this exact tag and commit; no release retry yet')
    if any(ci['status'] != 'completed' for ci in ci_runs):
        return answer('wait for CI to finish; no release retry yet')

    ci_targets, ci_loss = [], False
    for ci in ci_runs:
        ci_attempt = ci['run_attempt']
        if ci_attempt not in range(1, 5):
            return answer('no retry, CI used four attempts; review CI')
        # A later green result must not hide a real failure in an earlier attempt.
        for number in range(1, ci_attempt + 1):
            ci_jobs = api.jobs(ci, number)
            if not ci_jobs or any(job.get('status') != 'completed' for job in ci_jobs):
                return answer('no retry, CI job data is missing; review CI')
            missing, bad = failures(api, ci_jobs, 'ci-result')
            ci_loss = ci_loss or bool(missing)
            losses.extend(f"CI {job['name']}" for job in missing)
            if bad:
                return answer('no retry, CI has a job failure or cancellation: ' + ', '.join(bad))
        if ci['conclusion'] == 'success':
            if not any(job.get('name') == 'ci-result' and job.get('conclusion') == 'success'
                       for job in ci_jobs):
                return answer('no retry, CI has no passing ci-result; review CI')
        else:
            if not missing:
                return answer('no retry, CI has no confirmed machine loss; review CI')
            ci_targets.append((ci, ci_jobs))
    if gate and not ci_loss:
        return answer('no retry, ci-gate failed without a confirmed CI machine loss; review the gate')

    target, target_jobs = next(iter(ci_targets), (run, jobs))
    ready = retry_at(target, target_jobs)
    target_label = f"CI run {target['id']}" if ci_targets else 'release'
    if ready is None:
        return answer(f'no retry, {target_label} used four attempts; review the run')
    next_attempt = target['run_attempt'] + 1
    if now < ready:
        return answer(f'wait until {ready.isoformat()} for {target_label} attempt {next_attempt}/4')
    return answer(f'request {target_label} attempt {next_attempt}/4, failed jobs only', target)


def recover(api, now, report):
    since = (now - timedelta(days=7)).strftime('%Y-%m-%dT%H:%M:%SZ')
    query = f'created=%3E%3D{since}'
    listed = {workflow: api.runs(workflow, query) for workflow in WORKFLOWS}
    candidates = [candidate for runs in listed.values() for candidate in runs
                  if candidate.get('event') == 'push' and run_tag(candidate)
                  and candidate.get('conclusion') not in ('success', 'skipped')]
    run_tags, release_tags = set(), set()
    if any('-rc.' in candidate['head_branch'] for candidate in candidates):
        # A newer tag can have a run or release older than the seven-day retry window.
        release_tags.update(api.release_tags())
        for workflow in WORKFLOWS:
            run_tags.update(run_tag(run) for run in api.runs(workflow, ''))
    plans = []
    skipped = 0
    for candidate in candidates:
        if overtaken(candidate['head_branch'], run_tags, release_tags):
            skipped += 1
            continue
        run = api.run(candidate['id'])
        if run['head_sha'] != candidate['head_sha'] or run['conclusion'] == 'success':
            continue
        if too_old(api, run, now):
            skipped += 1
            continue
        plans.append(decide(api, run, listed['release.yml'], now))
    # Finish all reads first. An API read error must not cause partial recovery of two tags.
    targets = set()
    for line, target in plans:
        if target and target['id'] not in targets:
            api.rerun(target)
            targets.add(target['id'])
        report(line)
    if skipped:
        report(f'Left {skipped} release runs alone: overtaken or finished more than 24 hours ago; '
               'review them manually if needed.')
    if not plans and not skipped:
        report('No recent failed release tag runs; nothing to retry.')


def summary(line):
    line = ' '.join(line.splitlines())
    print(line)
    with open(os.environ['GITHUB_STEP_SUMMARY'], 'a') as output:
        output.write(line + '\n')


def main():
    try:
        recover(GitHub(os.environ['GITHUB_REPOSITORY']), datetime.now(timezone.utc), summary)
    except (subprocess.CalledProcessError, ValueError, KeyError, TypeError, StopIteration) as error:
        summary(f'Retry check failed: {error}; recovery stopped; review the API error before retrying.')
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
