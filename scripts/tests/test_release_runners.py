import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / 'scripts' / (name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


mac = load('assign-release-mac')
retry = load('rerun-unacquired-release')


class ReleaseMac(unittest.TestCase):
    def assign(self, count=1, **changes):
        env = dict(MAC_RELEASE='1', EVENT='push', GITHUB_REPOSITORY='we/repo', GITHUB_RUN_ID='1')
        env.update(changes)
        def read(path):
            if '/runners?' in path:
                return dict(total_count=count, runners=[dict(status='online', busy=False,
                    labels=[dict(name=n) for n in mac.LABELS])] * count)
            return dict(total_count=0, workflow_runs=[])
        return mac.assign(env, read)

    def test_capacity_and_priority(self):
        for count in range(12):
            self.assertEqual(self.assign(count), mac.JOBS[:count])
        self.assertEqual(self.assign()[0], 'aarch64-apple-darwin/dutchman-gui')

    def test_opt_in_and_forks(self):
        for changes in [dict(MAC_RELEASE=''), dict(MAC_RELEASE='true'), dict(EVENT='pull_request'),
                        dict(HEAD_REPO='fork/repo'), dict(TARGETS='linux-x86_64')]:
            self.assertEqual(self.assign(**changes), [])

    def test_lookup_failure(self):
        def fail(path):
            raise OSError('offline')
        self.assertEqual(mac.assign(dict(MAC_RELEASE='1', EVENT='push'), fail), [])

    def test_busy_offline_and_other_release(self):
        env = dict(MAC_RELEASE='1', EVENT='push', GITHUB_RUN_ID='1')
        for status, busy in [('offline', False), ('online', True)]:
            def read(path):
                if '/runners?' in path:
                    return dict(total_count=1, runners=[dict(status=status, busy=busy,
                        labels=[dict(name=n) for n in mac.LABELS])])
                return dict(total_count=0, workflow_runs=[])
            self.assertEqual(mac.assign(env, read), [])
        def reserved(path):
            if '/runners?' in path:
                return dict(total_count=1, runners=[dict(status='online', busy=False,
                    labels=[dict(name=n) for n in mac.LABELS])])
            return dict(total_count=1, workflow_runs=[dict(id=2, path='.github/workflows/release-build.yml')])
        self.assertEqual(mac.assign(env, reserved), [])


class RetryRelease(unittest.TestCase):
    def setUp(self):
        self.run = dict(run_attempt=1, event='push', status='completed', head_branch='v1.2.3-rc.1')
        self.drop = dict(status='completed', conclusion='cancelled', runner_name='', runner_id=0, steps=[])

    def test_dropped_jobs(self):
        self.assertTrue(retry.should_rerun(self.run, [self.drop, dict(status='completed', conclusion='success')]))

    def test_real_failure(self):
        self.assertFalse(retry.should_rerun(self.run, [self.drop, dict(status='completed', conclusion='failure')]))

    def test_second_attempt(self):
        self.run['run_attempt'] = 2
        self.assertFalse(retry.should_rerun(self.run, [self.drop]))

    def test_person_cancelled_running_job(self):
        for change in [dict(runner_name='runner'), dict(runner_id=42), dict(steps=[{'name': 'Build'}])]:
            self.assertFalse(retry.should_rerun(self.run, [dict(self.drop, **change)]))

    def test_skips_missing_data_and_non_rc(self):
        for jobs in [[], [dict(status='completed', conclusion='skipped')], [dict(self.drop, steps=None)]]:
            self.assertFalse(retry.should_rerun(self.run, jobs))
        self.run['head_branch'] = 'main'
        self.assertFalse(retry.should_rerun(self.run, [self.drop]))
