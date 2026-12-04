"""scripts/pick-runners.sh: our runners only when idle, GitHub-hosted otherwise or on any failure."""

import json
import os
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "pick-runners.sh"
WORKFLOWS = Path(__file__).resolve().parents[2] / ".github" / "workflows"

# A fake `gh api` that answers from a JSON file: {"runs": {status: [ids]}, "jobs": {id: [jobs]}}.
FAKE_GH = textwrap.dedent(
    """\
    #!/usr/bin/env python3
    import json, os, re, subprocess, sys
    data = json.load(open(os.environ["FAKE_GH_DATA"]))
    if data.get("fail"):
        sys.exit(1)
    path = sys.argv[2]
    jq = sys.argv[sys.argv.index("--jq") + 1]
    m = re.search(r"runs/(\\d+)/jobs", path)
    if m:
        doc = {"jobs": data["jobs"].get(m.group(1), [])}
    else:
        status = re.search(r"status=(\\w+)", path).group(1)
        doc = {"workflow_runs": [{"id": i} for i in data["runs"].get(status, [])]}
    out = subprocess.run(["jq", "-r", jq], input=json.dumps(doc), capture_output=True, text=True)
    sys.stdout.write(out.stdout)
    sys.exit(out.returncode)
    """
)


def job(status, *labels):
    return {"status": status, "labels": list(labels)}


class PickRunners(unittest.TestCase):
    def pick(self, data, token="t", slots=None, run_id="1"):
        with tempfile.TemporaryDirectory() as tmp:
            gh = Path(tmp) / "gh"
            gh.write_text(FAKE_GH)
            gh.chmod(0o755)
            (Path(tmp) / "data.json").write_text(json.dumps(data))
            env = {
                "PATH": f"{tmp}:{os.environ['PATH']}",
                "FAKE_GH_DATA": str(Path(tmp) / "data.json"),
                "GITHUB_REPOSITORY": "o/r",
                "GITHUB_RUN_ID": run_id,
                "GITHUB_OUTPUT": str(Path(tmp) / "out"),
            }
            if token:
                env["GH_TOKEN"] = token
            if slots is not None:
                env["FLYER_SLOTS"] = slots
            done = subprocess.run(["bash", str(SCRIPT)], env=env, capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stderr)
            lines = (Path(tmp) / "out").read_text().split()
            return dict(line.split("=", 1) for line in lines)

    def test_idle_runners_are_ours(self):
        data = {"runs": {"in_progress": [2]}, "jobs": {"2": [job("in_progress", "ubuntu-latest")]}}
        self.assertEqual(self.pick(data), {"mac": "true", "flyer": "true"})

    def test_a_running_or_waiting_mac_job_sends_macos_to_github(self):
        for status in ("in_progress", "queued"):
            data = {
                "runs": {status: [2]},
                "jobs": {"2": [job(status, "self-hosted", "macOS", "ARM64")]},
            }
            self.assertEqual(self.pick(data)["mac"], "false", status)

    def test_finished_jobs_do_not_count(self):
        data = {
            "runs": {"in_progress": [2]},
            "jobs": {"2": [job("completed", "self-hosted", "macOS")]},
        }
        self.assertEqual(self.pick(data)["mac"], "true")

    def test_flyer_is_busy_only_when_every_slot_is_taken(self):
        flyer = job("in_progress", "self-hosted", "flyer")
        for count in (5, 6):
            data = {"runs": {"in_progress": [2]}, "jobs": {"2": [flyer] * count}}
            self.assertEqual(self.pick(data)["flyer"], "true" if count < 6 else "false")

    def test_flyer_slot_override_is_respected(self):
        flyer = job("queued", "self-hosted", "flyer")
        data = {"runs": {"queued": [2]}, "jobs": {"2": [flyer] * 2}}
        self.assertEqual(self.pick(data, slots="3")["flyer"], "true")
        self.assertEqual(self.pick(data, slots="2")["flyer"], "false")
        self.assertEqual(self.pick(data, slots="0")["flyer"], "false")

    def test_empty_or_invalid_slot_setting_uses_six_slots(self):
        flyer = job("in_progress", "self-hosted", "flyer")
        for slots in ("", "not-a-number"):
            for count in (5, 6):
                data = {"runs": {"in_progress": [2]}, "jobs": {"2": [flyer] * count}}
                self.assertEqual(
                    self.pick(data, slots=slots)["flyer"], "true" if count < 6 else "false"
                )

    def test_this_runs_own_jobs_do_not_count(self):
        data = {"runs": {"in_progress": [7]}, "jobs": {"7": [job("queued", "self-hosted", "macOS")]}}
        self.assertEqual(self.pick(data, run_id="7")["mac"], "true")

    def test_any_failure_picks_github(self):
        self.assertEqual(self.pick({"fail": True}), {"mac": "false", "flyer": "false"})
        self.assertEqual(self.pick({"runs": {}}, token=""), {"mac": "false", "flyer": "false"})

    def test_every_self_hosted_mac_job_goes_through_the_pick(self):
        for path in WORKFLOWS.glob("*.yml"):
            for line in path.read_text().splitlines():
                if "runs-on:" in line and '"macOS"' in line:
                    self.assertIn("outputs.mac != 'true'", line, f"{path.name}: {line.strip()}")


if __name__ == "__main__":
    unittest.main()
