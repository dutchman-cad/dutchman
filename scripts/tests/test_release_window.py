"""Keep scheduled workflows paused during releases, including status jobs."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
GATE = "github.event_name != 'schedule' || vars.RELEASE_WINDOW != '1'"


def scheduled_jobs(text):
    """Read job-level fields only; step conditions must not satisfy the check.

    Workflows use block mappings with two-space job names and four-space job
    fields, as in the other workflow text tests. Fail on unfamiliar job syntax
    rather than silently omitting a workflow from coverage.
    """
    header, separator, body = text.partition("\njobs:\n")
    if not re.search(r"^  schedule:", header, re.M):
        return None
    if not separator:
        raise AssertionError("scheduled workflow has no block jobs mapping")
    parts = re.split(r"^  ([\w-]+):\n", body, flags=re.M)
    if len(parts) == 1:
        raise AssertionError("scheduled workflow has no readable jobs")
    return dict(zip(parts[1::2], parts[2::2]))


def unguarded_jobs(text):
    jobs = scheduled_jobs(text)
    if jobs is None:
        return []
    missing = []
    for name, block in jobs.items():
        condition = re.search(r"^    if: (.+)$", block, re.M)
        expression = condition[1] if condition else ""
        needs = re.search(r"^    needs:", block, re.M)
        status = re.search(r"\b(always|cancelled|failure|success)\s*\(", expression)
        # Ordinary downstream jobs skip automatically. Status functions bypass
        # that rule, so they need an explicit gate just like entry jobs.
        if needs and not status:
            continue
        if expression != GATE and not expression.startswith(f"({GATE}) && ("):
            missing.append(name)
    return missing


class ReleaseWindowTests(unittest.TestCase):
    def test_every_scheduled_workflow_is_guarded(self):
        scheduled = []
        for path in sorted((ROOT / ".github/workflows").glob("*.y*ml")):
            with self.subTest(workflow=path.name):
                text = path.read_text()
                if scheduled_jobs(text) is not None:
                    scheduled.append(path.name)
                    self.assertEqual(unguarded_jobs(text), [])
        self.assertTrue(scheduled, "must discover scheduled workflows")

    def test_entry_jobs_and_status_jobs_require_gates(self):
        text = """on:
  schedule:
    - cron: '0 0 * * *'
jobs:
  entry:
    runs-on: ubuntu-latest
    steps:
      - if: github.event_name != 'schedule' || vars.RELEASE_WINDOW != '1'
        run: true
  child:
    needs: entry
    runs-on: ubuntu-latest
  report:
    needs: child
    if: always()
    runs-on: ubuntu-latest
"""
        self.assertEqual(unguarded_jobs(text), ["entry", "report"])
        guarded = text.replace("  entry:\n", f"  entry:\n    if: {GATE}\n")
        guarded = guarded.replace("    if: always()", f"    if: ({GATE}) && (always())")
        self.assertEqual(unguarded_jobs(guarded), [])

    def test_dispatch_only_workflow_needs_no_gate(self):
        self.assertIsNone(scheduled_jobs("on:\n  workflow_dispatch:\njobs:\n  run:\n"))

    def test_unrecognized_jobs_fail_closed(self):
        with self.assertRaises(AssertionError):
            scheduled_jobs("on:\n  schedule:\n    - cron: daily\njobs: {}\n")


if __name__ == "__main__":
    unittest.main()
