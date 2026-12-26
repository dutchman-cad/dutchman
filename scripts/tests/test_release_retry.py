"""Offline release recovery with made-up GitHub API responses, including pagination."""
from copy import deepcopy
from datetime import datetime, timedelta, timezone
import importlib.util
import json
import os
import re
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('retry', ROOT / 'scripts/rerun-unacquired-release.py')
retry = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(retry)
NOW = datetime(2026, 1, 2, 12, tzinfo=timezone.utc)
FINISHED = (NOW - timedelta(minutes=60)).isoformat()
REPO = 'example/project'
BASE = f'repos/{REPO}/'
ANNOTATION = {'message': 'The job was not acquired by Runner of type hosted even after multiple attempts'}


def run(run_id=10, tag='v1.2.3-rc.1', **changes):
    record = dict(id=run_id, event='push', status='completed', conclusion='failure',
                  run_attempt=1, head_branch=tag, head_sha='a' * 40,
                  created_at=(NOW - timedelta(hours=2)).isoformat())
    record.update(changes)
    return record


def job(name, conclusion='success', **changes):
    result = dict(name=name, status='completed', conclusion=conclusion,
                  runner_name='hosted', runner_id=42,
                  steps=[dict(name='Build', conclusion=conclusion)], completed_at=FINISHED)
    result.update(changes)
    return result


def lost(name='macos', job_id=100):
    return job(name, 'cancelled', id=job_id, runner_name='', runner_id=0, steps=[],
               check_run_url=f'https://api.github.com/{BASE}check-runs/{job_id + 1000}')


def result(name):
    step = next(iter(retry.SUMMARY_STEPS[name]))
    return job(name, 'failure', steps=[dict(name=step, conclusion='failure')])


def gate():
    return job('ci-gate', 'failure', steps=[dict(name=retry.CI_GATE_STEP, conclusion='failure')])


class FakeAPI:
    """Exercise the real gh adapter without a process or a network connection."""
    def __init__(self):
        self.replies = {}
        self.reads = []
        self.posts = []
        self.ci = []
        self.replies['releases?per_page=100'] = [[]]
        since = (NOW - timedelta(days=7)).strftime('%Y-%m-%dT%H:%M:%SZ')
        self.scan = f'created=%3E%3D{since}'
        for workflow in retry.WORKFLOWS:
            self.replies[f'actions/workflows/{workflow}/runs?per_page=100&{self.scan}'] = [dict(workflow_runs=[])]
            self.replies[f'actions/workflows/{workflow}/runs?per_page=100'] = [dict(workflow_runs=[])]

    def add(self, workflow, record, jobs, history=None):
        record = deepcopy(record)
        if workflow == 'ci.yml':
            self.ci[:] = [ci for ci in self.ci if ci['id'] != record['id']]
            self.ci.append(record)
            query = f"head_sha={record['head_sha']}&event=push"
            self.replies[f'actions/workflows/ci.yml/runs?per_page=100&{query}'] = [dict(workflow_runs=self.ci)]
        else:
            self.replies[f'actions/workflows/{workflow}/runs?per_page=100'][0]['workflow_runs'].append(record)
            if retry.timestamp(record['created_at']) >= NOW - timedelta(days=7):
                self.replies[f'actions/workflows/{workflow}/runs?per_page=100&{self.scan}'][0]['workflow_runs'].append(record)
        path = f"actions/runs/{record['id']}"
        self.replies[path] = [record]
        attempts = history or {number: jobs for number in range(1, record['run_attempt'] + 1)}
        self.replies[path + '/jobs?filter=all&per_page=100'] = [dict(jobs=[j for js in attempts.values() for j in js])]
        for attempt, attempt_jobs in attempts.items():
            self.replies[path + f'/attempts/{attempt}/jobs?per_page=100'] = [dict(jobs=deepcopy(attempt_jobs))]
            for item in attempt_jobs:
                if retry.never_started(item) and 'id' in item:
                    check_id = item['id'] + 1000
                    self.replies[f'check-runs/{check_id}/annotations?per_page=100'] = [[ANNOTATION]]

    def read(self, args):
        assert args[:2] == ['gh', 'api'], args
        assert '--paginate' in args and '--slurp' in args, args
        path = args[2].removeprefix(BASE)
        self.reads.append(path)
        reply = self.replies[path]
        if isinstance(reply, Exception):
            raise reply
        return json.dumps(reply).encode()

    def write(self, args, check):
        assert check and args[:4] == ['gh', 'api', '--method', 'POST'], args
        self.posts.append(args[4])

    def recover(self, now=NOW):
        lines = []
        with patch.object(retry.subprocess, 'check_output', side_effect=self.read), \
                patch.object(retry.subprocess, 'run', side_effect=self.write):
            retry.recover(retry.GitHub(REPO), now, lines.append)
        return lines


class RetryRelease(unittest.TestCase):
    def setUp(self):
        self.api = FakeAPI()
        self.release = run()
        self.ci = run(20)
        self.ci['conclusion'] = 'success'

    def green_ci(self, tag=None):
        ci = dict(self.ci)
        if tag:
            ci['head_branch'] = tag
            ci['id'] += 1
        self.api.add('ci.yml', ci, [job('ci-result')])

    def add_release(self, jobs=None, workflow='release-build.yml', **changes):
        self.release.update(changes)
        self.api.add(workflow, self.release, jobs if jobs is not None else [lost(), result('required')])

    def assert_no_retry(self, text):
        lines = self.api.recover()
        self.assertEqual(self.api.posts, [])
        self.assertTrue(any(text in line for line in lines), lines)
        return lines

    def test_candidate_lost_build_and_dependent_summary(self):
        self.add_release([lost(), result('required'), job('build', 'skipped', steps=[])])
        self.green_ci()
        lines = self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])
        self.assertIn('lost macos; request release attempt 2/4', lines[0])
        self.assertEqual(len(lines), 1)

    def test_final_tag_builds(self):
        self.add_release(head_branch='v1.2.3')
        self.green_ci('v1.2.3')
        self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])

    def test_final_promotion_lost_find_before_publishing(self):
        self.add_release([lost('find'), job('draft-release', 'skipped', steps=[]),
                          job('arch-package', 'skipped', steps=[])],
                         workflow='release.yml', head_branch='v1.2.3')
        self.green_ci('v1.2.3')
        self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])

    def test_ci_loss_then_running_then_green(self):
        self.add_release([gate(), result('required'), job('build')])
        ci_jobs = [lost('test (macos-latest)'), result('ci-result')]
        self.ci['conclusion'] = 'failure'
        self.api.add('ci.yml', self.ci, ci_jobs)
        lines = self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/20/rerun-failed-jobs'])
        self.assertIn('CI test (macos-latest)', lines[0])
        self.assertIn('request CI run 20 attempt 2/4', lines[0])

        self.api.posts.clear()
        self.ci.update(run_attempt=2, status='in_progress', conclusion=None)
        self.api.add('ci.yml', self.ci, [], history={1: ci_jobs, 2: []})
        self.assert_no_retry('wait for CI to finish')

        self.ci.update(status='completed', conclusion='success')
        passed = [job('test (macos-latest)'), job('ci-result')]
        self.api.add('ci.yml', self.ci, passed, history={1: ci_jobs, 2: passed})
        lines = self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])
        self.assertIn('request release attempt 2/4', lines[0])

    def test_ci_running_even_without_failed_gate_blocks_release(self):
        self.add_release()
        self.ci.update(status='in_progress', conclusion=None)
        self.api.add('ci.yml', self.ci, [])
        self.assert_no_retry('wait for CI to finish')

    def test_real_release_failure_alongside_machine_loss(self):
        self.add_release([lost(), result('required'), job('build', 'failure')])
        self.assert_no_retry('a job failed or was canceled: build')

    def test_real_ci_failure_alongside_machine_loss(self):
        self.add_release([lost(), gate(), result('required')])
        self.ci['conclusion'] = 'failure'
        self.api.add('ci.yml', self.ci, [lost(), job('clippy', 'failure'), result('ci-result')])
        self.assert_no_retry('CI has a job failure or cancellation: clippy')

    def test_release_history_cannot_hide_a_real_failure(self):
        self.release['run_attempt'] = 2
        self.api.add('release-build.yml', self.release, [lost()],
                     history={1: [job('build', 'failure')], 2: [lost()]})
        self.assert_no_retry('a job failed or was canceled: build')

    def test_ci_green_does_not_hide_previous_real_failure(self):
        self.add_release([gate(), result('required')])
        self.ci['run_attempt'] = 2
        self.api.add('ci.yml', self.ci, [job('ci-result')],
                     history={1: [lost(), job('test', 'failure'), result('ci-result')],
                              2: [job('test'), job('ci-result')]})
        self.assert_no_retry('CI has a job failure')

    def test_summary_checkout_failure_is_real(self):
        for name in ('ci-result', 'required'):
            with self.subTest(name=name):
                failure = result(name)
                failure['steps'].append(dict(name='Run actions/checkout@v7', conclusion='failure'))
                lost_jobs, bad = retry.failures(retry.GitHub(REPO), [failure], name)
                self.assertEqual(lost_jobs, [])
                self.assertEqual(bad, [name])

    def test_gate_checkout_failure_is_real(self):
        self.add_release([lost(), job('ci-gate', 'failure'), result('required')])
        self.assert_no_retry('a job failed or was canceled: ci-gate')

    def test_gate_failure_without_ci_loss_is_not_retried(self):
        self.add_release([gate(), result('required')])
        self.green_ci()
        self.assert_no_retry('ci-gate failed without a confirmed CI machine loss')

    def test_backoff_grows_and_allows_exact_deadline(self):
        for attempt, minutes in ((1, 10), (2, 20), (3, 40)):
            with self.subTest(attempt=attempt):
                self.setUp()
                finish = NOW - timedelta(minutes=minutes) + timedelta(seconds=1)
                dropped = dict(lost(), completed_at=finish.isoformat())
                self.add_release([dropped], run_attempt=attempt)
                self.green_ci()
                self.assert_no_retry(f'attempt {attempt + 1}/4')
                dropped['completed_at'] = (finish - timedelta(seconds=1)).isoformat()
                self.api.replies[f'actions/runs/10/attempts/{attempt}/jobs?per_page=100'] = [dict(jobs=[dropped])]
                lines = self.api.recover()
                self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])
                self.assertIn(f'request release attempt {attempt + 1}/4', lines[0])

    def test_ci_obeys_its_own_backoff(self):
        self.add_release([gate(), result('required')])
        self.ci.update(run_attempt=3, conclusion='failure')
        missing = dict(lost(), completed_at=(NOW - timedelta(minutes=39)).isoformat())
        attempts = {n: [missing, result('ci-result')] for n in (1, 2, 3)}
        self.api.add('ci.yml', self.ci, attempts[3], history=attempts)
        self.assert_no_retry('CI run 20 attempt 4/4')

    def test_four_release_attempts_used(self):
        self.add_release(run_attempt=4)
        self.assert_no_retry('four attempts used up')

    def test_four_ci_attempts_used(self):
        self.add_release([gate(), result('required')])
        self.ci.update(run_attempt=4, conclusion='failure')
        attempts = {n: [lost(), result('ci-result')] for n in (1, 2, 3, 4)}
        self.api.add('ci.yml', self.ci, attempts[4], history=attempts)
        self.assert_no_retry('CI run 20 used four attempts')

    def test_publishing_done_or_started_in_any_attempt(self):
        for name in retry.PUBLISHERS:
            for publishing in (job(name), job(name, 'failure'),
                               job(name, None, status='in_progress'),
                               job(name, 'cancelled', steps=[], runner_name='', runner_id=0,
                                   started_at=FINISHED)):
                with self.subTest(name=name, publishing=publishing):
                    self.setUp()
                    self.add_release()
                    promotion = run(30, tag=self.release['head_branch'])
                    promotion['run_attempt'] = 2
                    self.api.add('release.yml', promotion, [lost('find')],
                                 history={1: [publishing], 2: [lost('find')]})
                    self.assert_no_retry(f'publishing job {name} in run 30 already started')

    def test_missing_publishing_data_blocks_recovery(self):
        self.add_release()
        promotion = run(30, tag=self.release['head_branch'])
        self.api.add('release.yml', promotion, [])
        self.assert_no_retry('publishing job data is missing')

    def test_unknown_publisher_state_blocks_recovery(self):
        self.assertTrue(retry.publisher_started(dict(name='draft-release', status='completed')))
        self.assertFalse(retry.publisher_started(job('draft-release', None, status='queued',
                                                     steps=[], runner_name='', runner_id=0)))

    def test_dispatch_for_another_tag_does_not_block(self):
        self.add_release()
        self.green_ci()
        promotion = run(30, tag='main', event='workflow_dispatch',
                        display_title='Release v2.0.0', created_at=FINISHED)
        self.api.add('release.yml', promotion, [job('draft-release')])
        self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])
        self.assertNotIn('actions/runs/30/jobs?filter=all&per_page=100', self.api.reads)

    def test_dispatch_for_this_tag_that_published_blocks(self):
        self.add_release(head_branch='v1.2.3')
        promotion = run(30, tag='main', event='workflow_dispatch',
                        display_title='Release v1.2.3', conclusion='success')
        self.api.add('release.yml', promotion, [job('draft-release')])
        self.assert_no_retry('publishing job draft-release in run 30 already started')

    def test_legacy_dispatch_only_blocks_when_started_later(self):
        for offset, blocks in ((-1, False), (0, False), (1, True)):
            for title in (None, 'Release'):
                with self.subTest(offset=offset, title=title):
                    self.setUp()
                    self.add_release()
                    self.green_ci()
                    started = retry.timestamp(self.release['created_at']) + timedelta(seconds=offset)
                    promotion = run(30, tag='main', event='workflow_dispatch',
                                    display_title=title, created_at=started.isoformat())
                    self.api.add('release.yml', promotion, [job('draft-release')])
                    if blocks:
                        self.assert_no_retry('publishing job draft-release')
                    else:
                        self.api.recover()
                        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])

    def test_overtaken_candidates_produce_one_line_and_no_job_reads(self):
        for number in (1, 2, 3):
            self.api.add('release-build.yml', run(number, f'v0.6.5-rc.{number}',
                                                conclusion='cancelled'), [lost()])
        self.api.add('release-build.yml', run(4, 'v0.6.5-rc.4', conclusion='success'), [job('required')])
        self.api.replies['releases?per_page=100'] = [[dict(tag_name='v0.6.5')]]
        lines = self.assert_no_retry('Left 3 release runs alone')
        self.assertEqual(len(lines), 1)
        self.assertFalse(any(path.startswith('actions/runs/') for path in self.api.reads))

    def test_candidate_numbers_are_compared_as_numbers(self):
        for candidate, other, skip in ((9, 10, True), (10, 9, False)):
            with self.subTest(candidate=candidate, other=other):
                self.setUp()
                tag = f'v1.2.3-rc.{candidate}'
                self.add_release(head_branch=tag)
                self.api.add('release-build.yml', run(30, f'v1.2.3-rc.{other}',
                                                    conclusion='success'), [job('required')])
                self.green_ci(tag)
                if skip:
                    self.assertEqual(len(self.assert_no_retry('Left 1 release runs alone')), 1)
                else:
                    self.api.recover()
                    self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])

    def test_final_or_higher_patch_run_or_release_overtakes_candidate(self):
        for tag in ('v1.2.3', 'v1.2.10-rc.1', 'v1.2.10'):
            for source in ('run', 'release'):
                with self.subTest(tag=tag, source=source):
                    self.setUp()
                    self.add_release()
                    if source == 'run':
                        # A dispatch's ref is main; its title supplies the version.
                        self.api.add('release.yml', run(30, 'main', event='workflow_dispatch',
                                                        display_title='Release ' + tag), [])
                    else:
                        self.api.replies['releases?per_page=100'] = [[], [dict(tag_name=tag)]]
                    self.assertEqual(len(self.assert_no_retry('Left 1 release runs alone')), 1)
                    self.assertFalse(any(path.startswith('actions/runs/') for path in self.api.reads))

    def test_higher_patch_is_compared_as_a_number(self):
        self.add_release(head_branch='v1.2.9-rc.1')
        self.api.add('release-build.yml', run(30, 'v1.2.10-rc.1', conclusion='success'), [])
        self.assert_no_retry('Left 1 release runs alone')

    def test_newer_run_outside_retry_window_still_overtakes_candidate(self):
        self.add_release()
        older = run(30, 'v1.2.3-rc.2', conclusion='success',
                    created_at=(NOW - timedelta(days=8)).isoformat())
        self.api.add('release-build.yml', older, [])
        self.assert_no_retry('Left 1 release runs alone')

    def test_other_lines_lower_patches_and_unrelated_tags_do_not_overtake(self):
        for tag in ('v1.3.0', 'v2.2.4', 'v1.2.2-rc.100', 'v1.2.2', 'v1.2.3-rc.10', 'nightly'):
            with self.subTest(tag=tag):
                self.setUp()
                self.add_release()
                self.green_ci()
                self.api.replies['releases?per_page=100'] = [[dict(tag_name=tag)]]
                self.api.recover()
                self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])

    def test_lost_job_25_hours_ago_is_left_alone_before_publication_checks(self):
        self.add_release([dict(lost(), completed_at=(NOW - timedelta(hours=25)).isoformat())])
        # Missing publisher data would block a detailed decision, but age is checked first.
        self.api.add('release.yml', run(30, conclusion='success'), [])
        lines = self.assert_no_retry('Left 1 release runs alone')
        self.assertEqual(len(lines), 1)
        self.assertNotIn('actions/runs/30/jobs?filter=all&per_page=100', self.api.reads)
        self.assertFalse(any('annotations' in path or 'ci.yml' in path for path in self.api.reads))

    def test_overtaken_and_old_runs_share_one_count_beside_current_detail(self):
        self.add_release()
        self.green_ci()
        self.api.add('release-build.yml', run(30, 'v1.3.0-rc.1'), [lost()])
        self.api.add('release-build.yml', run(31, 'v1.3.0-rc.2', conclusion='success'), [])
        old = dict(lost(), completed_at=(NOW - timedelta(hours=25)).isoformat())
        self.api.add('release-build.yml', run(40, 'v2.0.0'), [old])
        lines = self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])
        self.assertEqual(len(lines), 2)
        self.assertIn('v1.2.3-rc.1 run 10', lines[0])
        self.assertIn('Left 2 release runs alone', lines[1])
        self.assertNotIn('v1.3.0-rc.1', '\n'.join(lines))
        self.assertNotIn('v2.0.0', '\n'.join(lines))

    def test_age_uses_last_job_of_newest_attempt_and_allows_exact_deadline(self):
        old = dict(lost(), completed_at=(NOW - timedelta(hours=25)).isoformat())
        for hours in (1, 24):
            with self.subTest(hours=hours):
                self.setUp()
                newest = dict(lost(), completed_at=(NOW - timedelta(hours=hours)).isoformat())
                self.release['run_attempt'] = 2
                self.api.add('release-build.yml', self.release, [old, newest],
                             history={1: [old], 2: [old, newest]})
                self.green_ci()
                self.api.recover()
                self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs'])

    def test_two_tags_are_independent_even_on_same_commit(self):
        self.add_release()
        self.green_ci()
        other = run(11, tag='v1.3.0')
        self.api.add('release.yml', other, [lost('find')])
        self.green_ci('v1.3.0')
        lines = self.api.recover()
        self.assertEqual(self.api.posts, [BASE + 'actions/runs/10/rerun-failed-jobs',
                                         BASE + 'actions/runs/11/rerun-failed-jobs'])
        self.assertEqual(len(lines), 2)
        self.assertTrue(all(len(line.splitlines()) == 1 for line in lines))

    def test_annotation_and_jobs_pagination_and_check_id(self):
        self.add_release([lost()])
        self.green_ci()
        self.api.replies['actions/runs/10/attempts/1/jobs?per_page=100'] = [dict(jobs=[job('plan')]), dict(jobs=[lost()])]
        self.api.replies['check-runs/1100/annotations?per_page=100'] = [[], [ANNOTATION]]
        self.api.recover()
        self.assertEqual(len(self.api.posts), 1)
        self.assertIn('check-runs/1100/annotations?per_page=100', self.api.reads)

    def test_only_githubs_own_word_counts(self):
        for annotations in ([], [{'message': None}], [{'message': 'The run was canceled.'}],
                            [{'message': 'macOS runners may experience longer queue times.'}]):
            with self.subTest(annotations=annotations):
                self.setUp()
                self.add_release()
                self.api.replies['check-runs/1100/annotations?per_page=100'] = [annotations]
                self.assert_no_retry('a job failed or was canceled')

    def test_manual_cancellation_after_start_is_not_a_loss(self):
        for change in (dict(runner_name='runner'), dict(runner_id=42),
                       dict(steps=[dict(name='Build', conclusion='cancelled')]), dict(steps=None)):
            with self.subTest(change=change):
                self.setUp()
                self.add_release([dict(lost(), **change)])
                self.assert_no_retry('a job failed or was canceled')

    def test_non_tag_and_non_push_runs_are_ignored(self):
        for tag, event in (('main', 'push'), ('v1.2.3-beta.1', 'push'),
                           ('v1.2.3', 'pull_request'), ('v1.2.3', 'workflow_dispatch')):
            with self.subTest(tag=tag, event=event):
                self.setUp()
                self.add_release(head_branch=tag, event=event)
                self.assert_no_retry('No recent failed release tag runs')

    def test_only_exact_tag_ci_counts(self):
        self.add_release()
        self.green_ci('main')
        self.assert_no_retry('wait for CI on this exact tag and commit')

    def test_ci_success_without_result_job_does_not_allow_release(self):
        self.add_release()
        self.api.add('ci.yml', self.ci, [job('test')])
        self.assert_no_retry('CI has no passing ci-result')

    def test_ci_on_other_commit_does_not_allow_release(self):
        self.add_release()
        other_ci = dict(self.ci, head_sha='b' * 40)
        query = f"actions/workflows/ci.yml/runs?per_page=100&head_sha={self.release['head_sha']}&event=push"
        self.api.replies[query] = [dict(workflow_runs=[other_ci])]
        self.assert_no_retry('wait for CI on this exact tag and commit')

    def test_missing_or_incomplete_job_data_blocks_retry(self):
        for jobs in ([], [job('build', None, status='in_progress')]):
            with self.subTest(jobs=jobs):
                self.setUp()
                self.add_release(jobs)
                self.assert_no_retry('completed job data is missing')

    def test_missing_completion_time_fails_before_request(self):
        self.add_release([dict(lost(), completed_at=None)])
        self.green_ci()
        with self.assertRaisesRegex(ValueError, 'job completion time'):
            self.api.recover()
        self.assertEqual(self.api.posts, [])

    def test_api_error_does_nothing_even_with_two_tags(self):
        self.add_release()
        self.green_ci()
        self.api.add('release-build.yml', run(11, tag='v1.3.0'), [lost()])
        self.api.replies['actions/runs/11'] = subprocess.CalledProcessError(1, 'gh api')
        with self.assertRaises(subprocess.CalledProcessError):
            self.api.recover()
        self.assertEqual(self.api.posts, [])

    def test_main_fails_loudly_and_writes_plain_summary(self):
        with tempfile.TemporaryDirectory(dir=ROOT / '.lane') as scratch:
            summary = Path(scratch) / 'summary'
            with patch.dict(os.environ, GITHUB_REPOSITORY=REPO, GITHUB_STEP_SUMMARY=str(summary)), \
                    patch.object(retry.subprocess, 'check_output', side_effect=subprocess.CalledProcessError(1, 'gh api')), \
                    patch('builtins.print'):
                self.assertEqual(retry.main(), 1)
            line = summary.read_text()
            self.assertEqual(len(line.splitlines()), 1)
            self.assertIn('Retry check failed:', line)
            self.assertIn('recovery stopped', line)

    def test_known_publishers_and_result_step_names_match_workflows(self):
        release = (ROOT / '.github/workflows/release.yml').read_text()
        parts = re.split(r'^  ([\w-]+):\n', release.split('\njobs:\n', 1)[1], flags=re.M)
        jobs = dict(zip(parts[1::2], parts[2::2]))
        self.assertEqual({name for name, text in jobs.items() if 'contents: write' in text},
                         retry.PUBLISHERS)
        builds = (ROOT / '.github/workflows/release-build.yml').read_text()
        required = builds.split('  required:\n', 1)[1].split('\n  plan:', 1)[0]
        command = required.split('        run: |\n', 1)[1].splitlines()[0].strip()
        self.assertIn('Run ' + command, retry.SUMMARY_STEPS['required'])
        ci = (ROOT / '.github/workflows/ci.yml').read_text()
        for step in retry.SUMMARY_STEPS['ci-result']:
            self.assertIn('- name: ' + step, ci)
        self.assertIn('- name: ' + retry.CI_GATE_STEP, builds)

    def test_workflow_uses_only_default_branch_code_and_minimal_permissions(self):
        workflow = (ROOT / '.github/workflows/release-retry.yml').read_text()
        self.assertIn("cron: '7,22,37,52 * * * *'", workflow)
        self.assertIn('ref: ${{ github.event.repository.default_branch }}', workflow)
        self.assertIn('persist-credentials: false', workflow)
        self.assertIn('group: release-machine-recovery', workflow)
        self.assertNotIn('workflow_run:', workflow)
        self.assertNotIn('download-artifact', workflow)
        self.assertIn('  actions: write', workflow)
        self.assertIn('  contents: read', workflow)
        self.assertIn('  checks: read', workflow)
        self.assertNotIn('contents: write', workflow)

    def test_manual_release_title_records_the_input_tag(self):
        workflow = (ROOT / '.github/workflows/release.yml').read_text()
        self.assertIn('run-name: Release ${{ inputs.tag || github.ref_name }}', workflow)


if __name__ == '__main__':
    unittest.main()
