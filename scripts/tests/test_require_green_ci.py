"""Release publication requires the ci-result job of full CI on the exact release commit."""
import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("green_ci", ROOT / "scripts/require-green-ci.py")
ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ci)


class ReleaseCiTests(unittest.TestCase):
    def setUp(self):
        # A finite clock makes unexpected polling fail immediately, even if sleep is mocked.
        clock = patch.object(ci.time, "monotonic", side_effect=range(0, 300, 10))
        clock.start()
        self.addCleanup(clock.stop)
        sleep = patch.object(ci.time, "sleep")
        sleep.start()
        self.addCleanup(sleep.stop)

    def make_run(self, **values):
        return {"id": 10, "head_sha": "abc", "head_branch": "v1.0.0", "event": "push",
                "status": "completed", "conclusion": "success", "html_url": "https://example/run", **values}

    def make_job(self, name="ci-result", status="completed", conclusion="success", **values):
        return {"id": 1, "name": name, "status": status, "conclusion": conclusion, **values}

    def fake_gh(self, run, jobs):
        runs = run if isinstance(run, list) else [run] if run else []
        def check_output(cmd):
            if "/jobs?" in cmd[2]:
                run_id = int(cmd[2].split("/runs/")[1].split("/")[0])
                run_jobs = jobs[run_id] if isinstance(jobs, dict) else jobs
                return json.dumps([{"jobs": run_jobs}]).encode()
            self.assertIn("workflows/ci.yml/runs?head_sha=abc&", cmd[2])
            self.assertNotIn("event=", cmd[2])
            return json.dumps([{"workflow_runs": runs}]).encode()
        return patch.object(ci.subprocess, "check_output", side_effect=check_output)

    def test_pull_request_run_on_the_same_commit_does_not_count(self):
        run = self.make_run(id=2, event="pull_request", head_branch="feature")
        with self.fake_gh(run, [self.make_job()]), patch.object(ci.time, "sleep"):
            with self.assertRaises(SystemExit):
                ci.wait("owner/repo", "abc", "v1.0.0", timeout=20)

    def test_ci_result_success_passes_while_docker_still_runs(self):
        run = self.make_run(status="in_progress", conclusion=None)
        jobs = [self.make_job(), self.make_job("docker", "in_progress", None, id=2)]
        with self.fake_gh(run, jobs), patch.object(ci.time, "sleep") as sleep:
            ci.wait("owner/repo", "abc", "v1.0.0")
            sleep.assert_not_called()

    def test_ci_result_not_success_is_refused(self):
        for conclusion in ("failure", "cancelled", "skipped", "timed_out"):
            jobs = [self.make_job(conclusion=conclusion), self.make_job("docker", conclusion="success", id=2)]
            with self.subTest(conclusion=conclusion), self.fake_gh(self.make_run(), jobs):
                with self.assertRaises(SystemExit):
                    ci.wait("owner/repo", "abc", "v1.0.0")

    def test_completed_run_without_ci_result_is_refused(self):
        with self.fake_gh(self.make_run(), [self.make_job("docker", id=2)]):
            with self.assertRaises(SystemExit):
                ci.wait("owner/repo", "abc", "v1.0.0")

    def test_no_run_is_refused(self):
        with self.fake_gh(None, []), patch.object(ci.time, "sleep"):
            with self.assertRaises(SystemExit):
                ci.wait("owner/repo", "abc", "v1.0.0", timeout=20)

    def test_merge_group_success_passes(self):
        run = self.make_run(event="merge_group", head_branch="gh-readonly-queue/main/group")
        with self.fake_gh(run, [self.make_job()]):
            ci.wait("owner/repo", "abc", "v1.0.0")

    def test_any_success_passes(self):
        runs = [self.make_run(id=1, head_branch="main"),
                self.make_run(id=2, event="merge_group")]
        jobs = {1: [self.make_job(conclusion="failure")], 2: [self.make_job()]}
        with self.fake_gh(runs, jobs), patch.object(ci.time, "sleep") as sleep:
            ci.wait("owner/repo", "abc", "v1.0.0")
            sleep.assert_not_called()

    def test_all_failed_lists_every_run(self):
        runs = [self.make_run(id=1, html_url="https://example/1"),
                self.make_run(id=2, event="merge_group", html_url="https://example/2")]
        jobs = {1: [self.make_job(conclusion="failure")],
                2: [self.make_job(conclusion="cancelled")]}
        with self.fake_gh(runs, jobs):
            with self.assertRaises(SystemExit) as error:
                ci.wait("owner/repo", "abc", "v1.0.0")
        for detail in ("push run 1", "merge_group run 2", "https://example/1",
                       "https://example/2", "failure", "cancelled"):
            self.assertIn(detail, str(error.exception))

    def test_wrong_commit_success_does_not_count(self):
        runs = [self.make_run(id=1, head_sha="old"), self.make_run(id=2)]
        jobs = {1: [self.make_job()], 2: [self.make_job(conclusion="failure")]}
        with self.fake_gh(runs, jobs):
            with self.assertRaises(SystemExit):
                ci.wait("owner/repo", "abc", "v1.0.0")

    def test_running_ci_result_waits(self):
        run = self.make_run(status="in_progress", conclusion=None)
        states = [[self.make_job(status="in_progress", conclusion=None)], [self.make_job()]]
        def check_output(cmd):
            if "/jobs?" in cmd[2]:
                return json.dumps([{"jobs": [self.make_job(conclusion="failure")]
                                   if "/runs/9/" in cmd[2] else states.pop(0)}]).encode()
            return json.dumps([{"workflow_runs": [self.make_run(id=9), run]}]).encode()
        with patch.object(ci.subprocess, "check_output", side_effect=check_output), patch.object(ci.time, "sleep") as sleep:
            ci.wait("owner/repo", "abc", "v1.0.0")
            sleep.assert_called_once_with(30)
