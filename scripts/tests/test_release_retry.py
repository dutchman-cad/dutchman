import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / 'scripts' / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


retry = load('rerun-unacquired-release')


class RetryRelease(unittest.TestCase):
    def setUp(self):
        self.run = dict(run_attempt=1, event='push', status='completed', head_branch='v1.2.3-rc.1')
        self.drop = dict(status='completed', conclusion='cancelled', runner_name='', runner_id=0, steps=[])

    def test_dropped_jobs(self):
        self.assertTrue(retry.should_rerun(self.run, [self.drop, dict(status='completed', conclusion='success')]))

    def test_what_a_dropped_job_takes_down_with_it(self):
        jobs = [self.drop, dict(status='completed', conclusion='success', name='plan'),
                dict(status='completed', conclusion='failure', name='required'),
                dict(status='completed', conclusion='skipped', name='build')]
        self.assertTrue(retry.should_rerun(self.run, jobs))
        self.assertFalse(retry.should_rerun(self.run, jobs[1:]))

    def test_real_failure(self):
        self.assertFalse(retry.should_rerun(self.run, [self.drop, dict(status='completed', conclusion='failure')]))

    def test_second_attempt(self):
        self.run['run_attempt'] = 2
        self.assertFalse(retry.should_rerun(self.run, [self.drop]))

    def test_person_cancelled_running_job(self):
        for change in [dict(runner_name='runner'), dict(runner_id=42), dict(steps=[{'name': 'Build'}])]:
            self.assertFalse(retry.should_rerun(self.run, [dict(self.drop, **change)]))

    def test_only_githubs_own_word_counts(self):
        said = dict(message='The job was not acquired by Runner of type hosted even after multiple attempts')
        longer = dict(message='jobs targeting macOS arm64 runners may experience longer queue times.')
        self.assertTrue(retry.not_acquired([longer, said]))
        for other in [[], [longer], [dict(message='The run was canceled by @someone.')], [dict(message=None)]]:
            self.assertFalse(retry.not_acquired(other))

    def test_skips_missing_data_and_non_rc(self):
        for jobs in [[], [dict(status='completed', conclusion='skipped')], [dict(self.drop, steps=None)]]:
            self.assertFalse(retry.should_rerun(self.run, jobs))
        self.run['head_branch'] = 'main'
        self.assertFalse(retry.should_rerun(self.run, [self.drop]))
