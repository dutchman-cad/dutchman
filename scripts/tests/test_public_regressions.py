"""The daily check of public designs: what counts as a regression, with made-up results."""
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import re
import subprocess
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/public-regressions.py"
SPEC = importlib.util.spec_from_file_location("public_regressions", SCRIPT)
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

GB = 1024 * 1024  # in the kB the results use


def row(path="cad/part.f3d", source="owner/designs", status="converted", **fields):
    result = {"source": source, "path": path, "status": status, "wall_s": 30.0, "peak_rss_kb": GB,
              "solids": 2, "parts": 0, "history_rebuilt": 5}
    if status != "converted":
        result.update(solids=None, parts=None, history_rebuilt=None,
                      error={"message": "a number in the file is not finite"})
    result.update(fields)
    return result


class Case(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def write(self, name, content):
        path = self.folder / name
        path.write_text(content if isinstance(content, str) else json.dumps(content))
        return str(path)

    def run_check(self, before, after, *extra, accepted=None, plan=None):
        """(exit code, stdout lines, stderr) of the script's main."""
        args = ["--after", self.write("after.json", after if isinstance(after, str) else {"files": after})]
        if before is not None:
            args += ["--before", self.write("before.json",
                                            before if isinstance(before, str) else {"files": before})]
        if accepted is not None:
            args += ["--accepted", self.write("accepted.txt", accepted)]
        if plan is not None:
            args += ["--plan", self.write("plan.json", {"chunks": [{"files": plan}]})]
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = check.main([*args, *extra])
        return code, out.getvalue().splitlines(), err.getvalue()

    def assert_regressed(self, before, after, *words, extra=()):
        code, lines, _ = self.run_check([before], [after], *extra)
        self.assertEqual(code, 1, lines)
        self.assertEqual(len(lines), 2, lines)
        for word in ("REGRESSED", before["source"], before["path"], *words):
            self.assertIn(word, lines[0])

    def assert_passes(self, before, after, *extra):
        code, lines, _ = self.run_check([before], [after], *extra)
        self.assertEqual(code, 0, lines)
        return lines


class RuleTests(Case):
    def test_same_results_pass_without_a_line(self):
        self.assertEqual(self.assert_passes(row(), row()), ["1 designs, 1 compared, 0 regressed"])

    def test_no_file_now(self):
        self.assert_regressed(row(), row(status="failed"), "gives no file",
                              "now: a number in the file is not finite")
        self.assert_regressed(row(), row(status="needs_memory", error={"message": "needs about 20 GB"}),
                              "more memory than the runner has", "now: needs about 20 GB")

    def test_a_timeout(self):
        self.assert_regressed(row(), row(status="timeout", wall_s=900.0, error={"message": "timed out"}),
                              "ran out of time", "now: timed out")
        self.assert_passes(row(status="timeout"), row(status="timeout"))

    def test_an_error_stays_on_one_line_and_is_cut(self):
        _, lines, _ = self.run_check([row()], [row(status="failed", error={"message": "a\n::error::b" + "x" * 900})])
        self.assertEqual(len(lines), 2)
        self.assertLess(len(lines[0]), 500)
        self.assert_regressed(row(), row(status="failed", error=None), "now: no message")

    def test_an_empty_file_now(self):
        empty = row(solids=0, parts=0)
        self.assert_regressed(row(), empty, "no solids and no parts")
        # Earlier results that hold no counts still mean the design gave something.
        self.assert_regressed(row(solids=None, parts=None), empty, "no solids and no parts")
        # A design of sketches only was as empty before; surfaces only is a part without a solid.
        self.assert_passes(empty, empty)
        self.assert_passes(row(), row(solids=0, parts=1))
        self.assert_passes(row(), row(solids=None, parts=None))

    def test_memory(self):
        self.assert_regressed(row(peak_rss_kb=2 * GB), row(peak_rss_kb=3 * GB + 1), "memory 2.0 GB -> 3.0 GB")
        self.assert_passes(row(peak_rss_kb=2 * GB), row(peak_rss_kb=3 * GB))  # exactly 1.5 times
        self.assert_passes(row(peak_rss_kb=GB), row(peak_rss_kb=2 * GB))  # exactly 2 GB
        self.assert_regressed(row(peak_rss_kb=GB), row(peak_rss_kb=2 * GB + 1), "memory")
        self.assert_passes(row(peak_rss_kb=None), row(peak_rss_kb=9 * GB))

    def test_time(self):
        self.assert_regressed(row(wall_s=40.0), row(wall_s=81.0), "time 40 s -> 81 s")
        self.assert_passes(row(wall_s=40.0), row(wall_s=80.0))
        self.assert_passes(row(wall_s=5.0), row(wall_s=60.0))
        self.assert_regressed(row(wall_s=0.0), row(wall_s=61.0), "time")
        self.assert_passes(row(wall_s=None), row(wall_s=500.0))

    def test_several_changes_share_the_line(self):
        self.assert_regressed(row(), row(wall_s=100.0, peak_rss_kb=4 * GB), "memory", "; time")

    def test_lost_steps_are_listed_and_fail_only_when_asked(self):
        lines = self.assert_passes(row(), row(history_rebuilt=3))
        self.assertRegex(lines[0], r"^note .*rebuilt steps 5 -> 3")
        self.assert_regressed(row(), row(history_rebuilt=3), "rebuilt steps 5 -> 3",
                              extra=["--fail-on-lost-steps"])
        self.assert_regressed(row(), row(history_rebuilt=None), "5 -> 0", extra=["--fail-on-lost-steps"])
        self.assert_passes(row(), row(history_rebuilt=6), "--fail-on-lost-steps")

    def test_better_results_pass(self):
        lines = self.assert_passes(row(status="failed"), row())
        self.assertIn("gave no file, now gives a file", lines[0])


class MissingDesignTests(Case):
    def test_new_and_removed_designs_are_listed_and_pass(self):
        code, lines, _ = self.run_check([row(), row("old.f3d")], [row(), row("new.f3d", status="failed")])
        self.assertEqual(code, 0)
        self.assertRegex(lines[0], r"^note .*new\.f3d  new here; gives no file  now: a number")
        self.assertRegex(lines[1], r"^note .*old\.f3d  no longer converted here")

    def test_a_planned_design_without_a_result_fails(self):
        code, lines, _ = self.run_check([row(), row("lost.f3d")], [row()], plan=[row(), row("lost.f3d")])
        self.assertEqual(code, 1)
        self.assertRegex(lines[0], r"^REGRESSED .*lost\.f3d  was not tried: its job left no result")

    def test_a_design_that_was_not_tried_fails(self):
        for after in (row(status="failed", not_run=True, error={"message": "could not fetch the file"}),
                      row(status="skipped", error={"message": "chunk time budget used up"})):
            self.assert_regressed(row(), after, "was not tried", after["error"]["message"])

    def test_first_run(self):
        code, lines, _ = self.run_check(None, [row(status="failed")])
        self.assertEqual((code, lines), (0, ["1 designs, no earlier results to compare with, 0 regressed"]))
        self.assertEqual(self.run_check(None, [row(status="skipped")])[0], 1)
        self.assertEqual(self.run_check(None, [], plan=[row()])[0], 1)


class AcceptedTests(Case):
    LINE = "owner/designs/cad/part.f3d | refused on purpose | 2026-12-21\n"

    def test_an_accepted_change_passes(self):
        code, lines, _ = self.run_check([row()], [row(status="failed")], accepted="# why\n\n" + self.LINE)
        self.assertEqual(code, 0)
        self.assertRegex(lines[0], r"^accepted .*gives no file.*accepted 2026-12-21: refused on purpose")
        self.assertNotIn("unused", "".join(lines))

    def test_only_the_named_design_is_accepted(self):
        after = [row(status="failed"), row("b.f3d", status="failed")]
        code, lines, _ = self.run_check([row(), row("b.f3d")], after, accepted=self.LINE)
        self.assertEqual(code, 1)
        self.assertRegex(lines[0], r"^REGRESSED .*b\.f3d")

    def test_a_line_that_matches_nothing_is_reported(self):
        for before in (row(), row(status="failed")):
            code, lines, _ = self.run_check([before], [row()], accepted=self.LINE)
            self.assertEqual(code, 0)
            self.assertTrue(any(l.startswith("unused  owner/designs/cad/part.f3d") for l in lines), lines)

    def test_an_accepted_line_for_lost_steps_is_used(self):
        _, lines, _ = self.run_check([row()], [row(history_rebuilt=1)], accepted=self.LINE)
        self.assertFalse(any(l.startswith("unused") for l in lines))

    def test_a_name_may_hold_the_separator(self):
        code, _, _ = self.run_check([row("a | b.f3d")], [row("a | b.f3d", status="failed")],
                                    accepted="owner/designs/a | b.f3d | known | 2026-12-21")
        self.assertEqual(code, 0)

    def test_a_line_without_a_reason_or_date_is_refused(self):
        for line in ("owner/designs/x.f3d", "owner/designs/x.f3d | | 2026-12-21",
                     "owner/designs/x.f3d | why | soon", self.LINE + self.LINE):
            code, _, err = self.run_check([row()], [row()], accepted=line)
            self.assertEqual(code, 2, line)
            self.assertIn("accepted.txt:", err)

    def test_the_repository_file_reads(self):
        check.read_accepted(ROOT / "corpus/accepted-regressions.txt")


class BadInputTests(Case):
    def test_broken_results_say_so(self):
        good = [row()]
        for broken in ('{"files": [', "", "[]", '{"files": 3}', '{"files": [3]}', '{"files": [{"source": "a"}]}',
                       '{"files": [{"source": "a", "path": "b"}]}', json.dumps({"files": good + good})):
            for before, after in ((broken, good), (good, broken)):
                code, lines, err = self.run_check(before, after)
                self.assertEqual((code, lines), (2, []), broken)
                self.assertIn("Could not compare", err)

    def test_missing_file_and_no_designs(self):
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(check.main(["--after", str(self.folder / "none.json")]), 2)
        self.assertEqual(self.run_check(None, [])[0], 2)

    def test_odd_numbers_are_not_compared(self):
        for odd in ("12", True, float("nan"), float("inf"), [1]):
            self.assert_passes(row(), row(wall_s=odd, peak_rss_kb=odd, solids=odd))


class ReportTests(Case):
    def test_issue_and_report(self):
        issue, report = self.folder / "issue.md", self.folder / "report.md"
        extra = ["--issue", str(issue), "--report", str(report), "--run-url", "https://example/run"]
        self.run_check([row()], [row()], *extra)
        self.assertFalse(issue.exists())
        after = [row(status="failed", error={"message": "```\n@someone"}), row("new.f3d")]
        self.run_check([row()], after, *extra)
        text = issue.read_text()
        self.assertIn("https://example/run", text)
        self.assertNotIn("new.f3d", text)
        self.assertEqual(text.count("```"), 2)  # nothing in an error closes the block
        self.assertIn("new.f3d", report.read_text())

    def test_a_long_list_fits_an_issue(self):
        text = check.issue_text(["x" * 700] * 500, "", "accepted.txt")
        self.assertLess(len(text), 65536)
        self.assertIn("420 more", text)


class WorkflowTests(unittest.TestCase):
    TEXT = (ROOT / ".github/workflows/public-regressions.yml").read_text()

    def job(self, name):
        return re.search(rf"^  {name}:\n((?:    .*\n|\n|  #.*\n)+)", self.TEXT, re.M)[1]

    def test_only_the_issue_job_may_write(self):
        self.assertEqual(re.findall(r"^ +([\w-]+): write$", self.TEXT, re.M), ["issues"])
        self.assertIn("issues: write", self.job("report"))
        self.assertNotIn("secrets.", self.TEXT)

    def test_only_a_green_run_on_main_becomes_the_reference(self):
        step = self.job("compare").split("- uses:")[-1]
        self.assertIn("name: public-regressions-green", step)
        self.assertIn("if: success() && github.ref == 'refs/heads/main'", step)

    def test_shell_steps_parse(self):
        steps = re.findall(r"^        run: \|\n((?:          .*\n|\n)+)", self.TEXT, re.M)
        self.assertGreater(len(steps), 5)
        for step in steps:
            script = re.sub(r"^          ", "", step, flags=re.M)
            script = re.sub(r"\$\{\{.*?\}\}", "value", script)
            done = subprocess.run(["bash", "-n"], input=script, text=True, capture_output=True)
            self.assertEqual(done.returncode, 0, done.stderr + script)

    def test_selection_names_every_format_once(self):
        with (ROOT / "corpus/daily.toml").open("rb") as f:
            settings = tomllib.load(f)
        globs = [g for fmt in settings["format"] for g in fmt["globs"]]
        self.assertEqual(len(globs), len(set(globs)))
        for fmt in settings["format"]:
            self.assertGreaterEqual(fmt["files"], 3, fmt["name"])
            self.assertGreaterEqual(fmt["largest"], 1, fmt["name"])
        # Every file type docs/formats.md says is read from one file of a CAD program.
        table = (ROOT / "docs/formats.md").read_text().split("<!-- /formats -->")[0]
        for line in table.splitlines():
            if "| Reads geometry |" in line:
                for ext in re.findall(r"`(\.[^`]+)`", line.split("|")[2]):
                    if ext != ".prt.N":
                        self.assertIn("*" + ext.lower(), globs)


if __name__ == "__main__":
    unittest.main()
