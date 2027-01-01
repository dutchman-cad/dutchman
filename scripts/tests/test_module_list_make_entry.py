"""packaging/module-list/make-entry.py: an entry from the files of a release, by Dutchman's own rules."""
import ast
import contextlib
import gzip
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import stat
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "packaging/module-list/make-entry.py"

spec = importlib.util.spec_from_file_location("make_entry", SCRIPT)
make = importlib.util.module_from_spec(spec)
spec.loader.exec_module(make)

WINDOWS = "x86_64-pc-windows-msvc"
MAC = "macos-universal"
LINUX = "x86_64-unknown-linux-gnu"
ARM = "aarch64-unknown-linux-gnu"

EXE = b"MZ" + b"\0" * 30
FAT = b"\xca\xfe\xba\xbe" + b"\0" * 30
SCRIPT_PROGRAM = b"#!/usr/bin/env python3\n"


def elf(machine):
    return b"\x7fELF\x02\x01\x01" + b"\0" * 9 + b"\x02\x00" + machine.to_bytes(2, "little") + b"\0" * 20


INTEL = elf(62)
ARM64 = elf(183)


def tar_gz(*entries, close=True):
    """A gzipped tar of (name, kind, body)."""
    out = b""
    for name, kind, body in entries:
        header = bytearray(512)
        header[:len(name)] = name.encode()
        header[100:108] = b"0000755\0"
        header[124:136] = b"%011o\0" % len(body)
        header[156:157] = kind
        header[257:263] = b"ustar\0"
        header[148:156] = b" " * 8
        header[148:156] = b"%06o\0 " % sum(header)
        out += bytes(header) + body + b"\0" * (-len(body) % 512)
    return gzip.compress(out + (b"\0" * 1024 if close else b""), mtime=0)


def zipped(*entries, mode=0o100755, method=zipfile.ZIP_DEFLATED):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", method) as archive:
        for name, body in entries:
            info = zipfile.ZipInfo(name)
            info.external_attr = mode << 16
            info.compress_type = method
            archive.writestr(info, body)
    return out.getvalue()


class ModuleListMakeEntry(unittest.TestCase):
    ANSWERS = ("--name", "widget", "--display-name", "Widget", "--description", "Reads widget files.",
               "--author", "Acme", "--repository", "https://github.com/acme/widget", "--license", "MIT",
               "--version", "1.0.0", "--reads", ".WDG, wd2", "--writes", "none")

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.release = self.root / "release"
        self.release.mkdir()
        self.out = self.root / "widget.json"

    def put(self, **files):
        for platform, (end, data) in files.items():
            name = {"windows": WINDOWS, "mac": MAC, "linux": LINUX, "arm": ARM}[platform]
            (self.release / f"dutchman-widget-1.0.0-{name}{end}").write_bytes(data)

    def run_main(self, *args, ask=None, out=True):
        said, problems = io.StringIO(), io.StringIO()
        args = [str(self.release), *args] + (["--out", str(self.out)] if out else [])
        with contextlib.redirect_stdout(said), contextlib.redirect_stderr(problems):
            code = make.main(args, ask or (lambda question: None))
        return code, said.getvalue(), problems.getvalue()

    def refused(self, *args, part):
        code, _, problems = self.run_main(*(args or self.ANSWERS))
        self.assertEqual(code, 1, problems)
        self.assertIn(part, problems)
        self.assertIn("Nothing was written.", problems)
        self.assertFalse(self.out.exists())
        return problems

    def test_an_entry_for_all_four_platforms_has_the_true_sizes_and_checksums(self):
        self.put(
            windows=(".zip", zipped(("dutchman-widget.exe", EXE))),
            mac=(".tar.gz", tar_gz(("dutchman-widget", b"0", FAT))),
            linux=(".tgz", tar_gz(("dutchman-widget", b"\0", INTEL), close=False)),
            arm=("", ARM64),
        )
        (self.release / "SHA256SUMS").write_text("x")
        (self.release / f"dutchman-widget-1.0.0-{ARM}.sha256").write_text("x")
        code, said, notes = self.run_main(*self.ANSWERS, "--assemblies", "yes",
                                          "--help-page", "https://example.com/widget")
        self.assertEqual(code, 0, notes)
        self.assertIn("4 of 4 platforms", said)
        self.assertIn("build-index.py", said)
        self.assertEqual(notes.count("Skipped"), 2, notes)
        entry = json.loads(self.out.read_text(encoding="utf-8"))
        self.assertEqual(make.rules.check(entry, "widget"), [])
        self.assertEqual(entry["reads"], ["wdg", "wd2"])
        self.assertEqual(entry["writes"], [])
        self.assertEqual(entry["standing"], "unverified")
        self.assertEqual(entry["interface"], 1)
        self.assertIs(entry["assemblies"], True)
        self.assertEqual(entry["help"], "https://example.com/widget")
        self.assertEqual(set(entry["files"]), set(make.rules.PLATFORMS))
        for file in entry["files"].values():
            name = file["url"].removeprefix("https://github.com/acme/widget/releases/download/v1.0.0/")
            data = (self.release / name).read_bytes()
            self.assertEqual(file["size"], len(data))
            self.assertEqual(file["sha256"], hashlib.sha256(data).hexdigest())

    def test_what_is_not_said_is_left_out_and_not_guessed(self):
        self.put(linux=("", INTEL))
        self.assertEqual(self.run_main(*self.ANSWERS)[0], 0)
        entry = json.loads(self.out.read_text(encoding="utf-8"))
        self.assertNotIn("assemblies", entry)
        self.assertNotIn("help", entry)
        self.assertNotIn("withdrawn", entry)
        self.assertEqual(list(entry["files"]), [LINUX])
        self.assertTrue(entry["files"][LINUX]["url"].endswith(LINUX))

    def test_an_archive_dutchman_refuses_is_refused_here(self):
        program = ("dutchman-widget", b"0", INTEL)
        for data, part in (
            (tar_gz(program, ("README", b"0", b"hi")), 'also holds "README"'),
            (tar_gz(("README", b"0", b"hi"), program), 'starts with "README"'),
            (tar_gz(("./dutchman-widget", b"0", INTEL)), "no ./ before the name"),
            (tar_gz(("widget/", b"5", b""), ("widget/dutchman-widget", b"0", INTEL)), "no folder"),
            (tar_gz(("../dutchman-widget", b"0", INTEL)), "only dutchman-widget"),
            (tar_gz(("._dutchman-widget", b"0", b"x"), program), "COPYFILE_DISABLE=1"),
            (tar_gz(("PaxHeaders/x", b"x", b"9 a=b\n"), program), "--format=ustar"),
            (tar_gz(("dutchman-widget", b"2", b"")), "is a link or a folder"),
            (tar_gz(("dutchman-widget", b"0", b"")), "is empty"),
            (tar_gz(), "The archive is empty"),
            (tar_gz(program)[:40], "Make it again"),
            (b"not a gzip file", "could not be read as a .tar.gz"),
            (tar_gz(("dutchman-gadget", b"0", INTEL)), "only dutchman-widget"),
        ):
            with self.subTest(part=part):
                self.put(linux=(".tar.gz", data))
                self.refused(part=part)

    def test_a_zip_dutchman_refuses_is_refused_here(self):
        program = ("dutchman-widget.exe", EXE)
        for data, part in (
            (zipped(program, ("README", b"hi")), "holds 2 entries"),
            (zipped(("dutchman-widget", EXE)), "only dutchman-widget.exe"),
            (zipped(("folder/dutchman-widget.exe", EXE)), "no folder"),
            (zipped(("../dutchman-widget.exe", EXE)), "no folder"),
            (zipped(("dutchman-widget.exe", b"")), "is empty"),
            (zipped(("dutchman-widget.exe", b"target"), mode=stat.S_IFLNK | 0o777), "not a regular file"),
            (zipped(program, method=zipfile.ZIP_BZIP2), "deflate"),
            (zipped(), "holds 0 entries"),
            (b"PK\x03\x04 cut short", "could not be read as a .zip"),
        ):
            with self.subTest(part=part):
                self.put(windows=(".zip", data))
                self.refused(part=part)

    def test_a_program_for_another_computer_is_refused(self):
        for platform, data, part in (
            ("linux", EXE, "a Windows program"), ("linux", ARM64, "another processor"),
            ("linux", FAT, "a Mac program"), ("arm", INTEL, "another processor"),
            ("mac", INTEL, "a Linux program"), ("mac", EXE, "a Windows program"),
            ("windows", INTEL, "not a Windows program"), ("windows", SCRIPT_PROGRAM, "a script does not run there"),
        ):
            with self.subTest(platform=platform, part=part), tempfile.TemporaryDirectory() as tmp:
                self.release = Path(tmp)
                self.put(**{platform: ("", data)})
                self.refused(part=part)

    def test_a_script_is_a_program_and_an_odd_one_is_only_noted(self):
        self.put(linux=("", SCRIPT_PROGRAM), mac=("", b"\xcf\xfa\xed\xfe" + b"\0" * 30), arm=("", b"something"))
        code, _, notes = self.run_main(*self.ANSWERS)
        self.assertEqual(code, 0, notes)
        self.assertIn("lipo -create", notes)
        self.assertIn("could not tell what kind of program", notes)
        self.assertEqual(len(notes.splitlines()), 2, notes)

    def test_an_archive_with_another_ending_is_not_taken_for_the_program(self):
        for end, data in ((".tar.xz", b"\xfd7zXZ\x00rest"), (".gz", gzip.compress(INTEL)), (".7z", b"7z\xbc\xaf\x27\x1crest")):
            with self.subTest(end=end), tempfile.TemporaryDirectory() as tmp:
                self.release = Path(tmp)
                self.put(linux=(end, data))
                self.refused(part="does not end in .zip, .tar.gz, or .tgz")

    def test_files_are_matched_to_platforms_and_a_doubt_is_a_question(self):
        self.refused(part="No file in the folder names a platform")
        self.put(linux=("", INTEL))
        self.put(linux=(".tgz", tar_gz(("dutchman-widget", b"0", INTEL))))
        self.refused(part=f"both for {LINUX}")
        chosen = f"{LINUX}=dutchman-widget-1.0.0-{LINUX}.tgz"
        code, _, notes = self.run_main(*self.ANSWERS, "--file", chosen)
        self.assertEqual(code, 0, notes)
        self.assertIn("--file names another", notes)
        self.out.unlink()
        for given, part in (
            ("linux=x", "names no platform Dutchman knows"),
            (f"{ARM}=missing", "no such file"),
            (f"{ARM}=../widget.json", "no such file"),
            (ARM, "no such file"),
        ):
            with self.subTest(given=given):
                self.refused(*self.ANSWERS, "--file", chosen, "--file", given, part=part)

    def test_a_name_that_changes_on_github_and_an_odd_tag_are_refused(self):
        (self.release / f"dutchman widget {LINUX}").write_bytes(INTEL)
        self.refused(part="GitHub changes a file name")
        (self.release / f"dutchman widget {LINUX}").unlink()
        self.put(linux=("", INTEL))
        self.refused(*self.ANSWERS, "--tag", "release/1.0.0", part="The tag")

    def test_the_answers_follow_the_rules_of_the_list(self):
        self.put(linux=("", INTEL))
        for option, value, part in (
            ("--name", "Widget", "not a name a module can have"),
            ("--name", "electronics", "Dutchman keeps for itself"),
            ("--repository", "https://gitlab.com/acme/widget", '"repository" is'),
            ("--version", "v1.0.0", 'without a "v"'),
            ("--writes", "sc", "which Dutchman writes itself"),
            ("--help-page", "http://example.com/", "not a plain web address"),
            ("--assemblies", "maybe", "Answer yes or no"),
            ("--author", " ", "--author is missing"),
            ("--reads", "", "--reads is missing"),
        ):
            with self.subTest(option=option, value=value):
                # The last one given counts.
                self.refused(*self.ANSWERS, option, value, part=part)

    def test_without_anybody_to_ask_every_missing_answer_is_named(self):
        self.put(linux=("", INTEL))
        problems = self.refused("--name", "widget", part="--display-name is missing")
        for option in ("--description", "--author", "--repository", "--license", "--version", "--reads", "--writes"):
            self.assertIn(f"{option} is missing", problems)

    def test_the_questions_fill_in_what_is_not_given(self):
        self.put(linux=("", INTEL))
        answers = iter(["Widget", "Reads widget files.", "Acme", "https://github.com/acme/widget/", "MIT",
                        "1.0.0", "wdg", "none", "", ""])
        asked = []

        def ask(question):
            asked.append(question)
            return next(answers)

        code, _, problems = self.run_main("--name", "widget", ask=ask)
        self.assertEqual(code, 0, problems)
        self.assertEqual(len(asked), len(make.QUESTIONS) - 1)
        entry = json.loads(self.out.read_text(encoding="utf-8"))
        self.assertEqual(entry["reads"], ["wdg"])
        self.assertEqual(entry["repository"], "https://github.com/acme/widget")
        self.assertNotIn("assemblies", entry)

    def test_a_new_version_keeps_the_other_answers_and_the_standing(self):
        self.put(linux=("", INTEL), arm=("", ARM64))
        self.assertEqual(self.run_main(*self.ANSWERS)[0], 0)
        old = json.loads(self.out.read_text(encoding="utf-8"))
        old["standing"] = "community"
        old["withdrawn"] = {"reason": "It lost data."}
        self.out.write_text(json.dumps(old), encoding="utf-8")
        (self.release / f"dutchman-widget-1.0.0-{ARM}").unlink()
        # Another entry of that name is not written over by chance.
        code, _, problems = self.run_main(*self.ANSWERS)
        self.assertEqual(code, 1)
        self.assertIn("--replace", problems)
        # The version is asked for again: the old one is not the new one.
        code, _, problems = self.run_main("--from", str(self.out))
        self.assertEqual(code, 1)
        self.assertIn("--version is missing", problems)
        code, _, notes = self.run_main("--from", str(self.out), "--version", "1.1.0")
        self.assertEqual(code, 0, notes)
        self.assertIn(f"had a download for {ARM}", notes)
        self.assertIn("is withdrawn", notes)
        new = json.loads(self.out.read_text(encoding="utf-8"))
        self.assertEqual(new["version"], "1.1.0")
        self.assertEqual(new["standing"], "community")
        self.assertEqual(new["withdrawn"], old["withdrawn"])
        self.assertEqual(new["description"], old["description"])
        self.assertIn("/download/v1.1.0/", new["files"][LINUX]["url"])
        self.assertEqual(list(new["files"]), [LINUX])
        # Nothing is left beside it.
        self.assertEqual(sorted(path.name for path in self.root.iterdir()), ["release", "widget.json"])

    def test_an_old_entry_that_breaks_a_rule_is_not_built_on(self):
        self.put(linux=("", INTEL))
        old = self.root / "old.json"
        old.write_text('{"name": "widget", "name": "gadget"}', encoding="utf-8")
        self.refused("--from", str(old), "--version", "1.1.0", part="is there twice")
        old.write_text('{"name": "widget"}', encoding="utf-8")
        self.refused("--from", str(old), "--version", "1.1.0", part='"license" is missing')
        old.write_text("[]", encoding="utf-8")
        self.refused("--from", str(old), "--version", "1.1.0", part="JSON object")

    def test_the_script_runs_no_program_and_uses_no_network(self):
        used = set()
        for path in (SCRIPT, SCRIPT.with_name("build-index.py")):
            for node in ast.walk(ast.parse(path.read_text(encoding="utf-8"))):
                if isinstance(node, ast.Import):
                    used |= {name.name for name in node.names}
                elif isinstance(node, ast.ImportFrom):
                    used.add(node.module)
        self.assertEqual(used, {"argparse", "hashlib", "importlib.util", "json", "os", "re", "stat", "sys",
                                "tempfile", "zipfile", "zlib", "pathlib"})


if __name__ == "__main__":
    unittest.main()
