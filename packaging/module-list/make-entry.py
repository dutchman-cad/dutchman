#!/usr/bin/env python3
"""Write modules/<name>.json for your module, from the files of a release and a few answers.

    python3 make-entry.py FOLDER                      # asks for what it needs
    python3 make-entry.py FOLDER --from modules/mine.json --version 1.1.0

FOLDER holds the files you attach to the release, exactly as you attach them. This works out each
file's size and SHA-256, and checks names, platforms, and archives the way Dutchman does before it
installs a module, so a slip shows here and not on somebody's computer. It runs none of the files,
and it never uploads or downloads: you make the release and the pull request yourself. Uses only
Python's standard library, and the rules in build-index.py beside it.
"""
import argparse
import hashlib
import importlib.util
import json
import os
import re
import stat
import sys
import tempfile
import zipfile
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load_rules():
    spec = importlib.util.spec_from_file_location("build_index", HERE / "build-index.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


rules = load_rules()

BLOCK = 512
# Files people put beside a release that are not a program.
BESIDE = (".sha256", ".sha256sum", ".sha512", ".md5", ".sig", ".asc", ".minisig", ".pem", ".txt",
          ".md", ".json")
# What a file starts with when it is packed in a way Dutchman does not unpack.
PACKED = {
    b"PK\x03\x04": "a zip file", b"\x1f\x8b": "a gzip file", b"\xfd7zXZ\x00": "an xz file",
    b"BZh": "a bzip2 file", b"7z\xbc\xaf\x27\x1c": "a 7z file", b"\x28\xb5\x2f\xfd": "a zstd file",
}
FAT_MACHO = (b"\xca\xfe\xba\xbe", b"\xca\xfe\xba\xbf")
THIN_MACHO = (b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe")
# The machine number in an ELF header.
ELF_MACHINES = {"x86_64-unknown-linux-gnu": 62, "aarch64-unknown-linux-gnu": 183}


class Refused(Exception):
    """A release file Dutchman would not install, and what to change."""


# ---------------------------------------------------------------------------------------------
# Taking the program out of a download, as `extract` in module_package.rs does

def packing(file_name):
    """How Dutchman opens a download. It goes by the end of the file name alone."""
    lower = file_name.lower()
    if lower.endswith(".zip"):
        return "zip"
    if lower.endswith((".tar.gz", ".tgz")):
        return "tar.gz"
    return "plain"


def program_name(name, platform):
    return f"dutchman-{name}" + (".exe" if "windows" in platform else "")


def only(expected):
    return (f"Make the archive again with only {expected} in it: no folder, no other file, and no "
            "./ before the name.")


def from_zip(path, expected, limit):
    try:
        with zipfile.ZipFile(path) as archive:
            entries = archive.infolist()
            names = [entry.filename for entry in entries]
            if len(entries) != 1:
                raise Refused(f"The archive holds {len(entries)} entries ({listed(names)}). {only(expected)}")
            entry = entries[0]
            # The name as it is in the file: zipfile tidies the one in `filename`.
            if entry.orig_filename != expected or entry.filename != expected:
                raise Refused(f"The archive holds {rules.shown(entry.orig_filename)}. {only(expected)}")
            kind = entry.external_attr >> 16
            if entry.is_dir() or (stat.S_IFMT(kind) and not stat.S_ISREG(kind)):
                raise Refused(f"{expected} in the archive is not a regular file. {only(expected)}")
            if entry.flag_bits & 1:
                raise Refused("The archive has a password. Make it again without one.")
            if entry.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED):
                raise Refused("The archive is compressed in a way Dutchman does not read. "
                              "Make it again with the usual method (deflate).")
            with archive.open(entry) as program:
                data = program.read(limit + 1)
    except (zipfile.BadZipFile, zlib.error, EOFError, NotImplementedError) as error:
        raise Refused(f"The file could not be read as a .zip ({error}). Make it again.") from error
    if len(data) > limit:
        raise Refused(f"The program is over {limit} bytes, the most Dutchman takes.")
    return data


class Unzipped:
    """The bytes in the first gzip member of a file, at most `limit` of them, like Dutchman's
    own reader. A file made of several gzip members ends after the first."""

    def __init__(self, handle, limit):
        self.handle = handle
        self.left = limit
        self.gzip = zlib.decompressobj(31)
        self.ready = b""

    def read(self, count):
        """`count` bytes, or fewer at the end."""
        parts = []
        while count > 0:
            if not self.ready and not self.more():
                break
            part = self.ready[:count]
            self.ready = self.ready[count:]
            count -= len(part)
            parts.append(part)
        return b"".join(parts)

    def more(self):
        while not self.ready:
            if self.gzip.eof or self.left <= 0:
                return False
            packed = self.gzip.unconsumed_tail or self.handle.read(1 << 16)
            if not packed:
                raise Refused("The archive ends early. Make it again.")
            self.ready = self.gzip.decompress(packed, min(self.left, 1 << 20))
            self.left -= len(self.ready)
        return True


def tar_hint(kind, name):
    if name.startswith("._") or name.startswith("./._"):
        return " A Mac adds hidden ._ files. Use COPYFILE_DISABLE=1 tar --format ustar -czf ..."
    if kind in (b"x", b"g", b"L", b"K"):
        return " tar put an extra header before the program. Add --format=ustar to the tar command."
    return ""


def from_tar(path, expected, limit):
    """Reads the first entry of a gzipped tar and requires it to be the only one."""
    with open(path, "rb") as handle:
        tar = Unzipped(handle, limit + 1)
        try:
            header = tar.read(BLOCK)
            if len(header) != BLOCK or not any(header):
                raise Refused(f"The archive is empty. {only(expected)}")
            name = header[:100].rstrip(b"\0").decode("utf-8", "backslashreplace")
            kind = header[156:157]
            if name != expected:
                raise Refused(f"The archive starts with {rules.shown(name)}."
                              f"{tar_hint(kind, name)} {only(expected)}")
            if kind not in (b"0", b"\0"):
                raise Refused(f"{expected} in the archive is a link or a folder, not a regular "
                              f"file. {only(expected)}")
            digits = header[124:136].strip(b"\0 ")
            if not re.fullmatch(rb"[0-7]+", digits):
                raise Refused("The size in the archive could not be read. Make it again with "
                              "tar --format=ustar.")
            size = int(digits, 8)
            padded = (size + BLOCK - 1) // BLOCK * BLOCK
            if BLOCK + padded > limit:
                raise Refused(f"The program is over {limit} bytes, the most Dutchman takes.")
            data = tar.read(size)
            if len(data) != size:
                raise Refused("The archive ends before the program does. Make it again.")
            tar.read(padded - size)
            after = tar.read(BLOCK)
            if len(after) == BLOCK and any(after):
                second = after[:100].rstrip(b"\0").decode("utf-8", "backslashreplace")
                raise Refused(f"The archive also holds {rules.shown(second)}."
                              f"{tar_hint(after[156:157], second)} {only(expected)}")
        except zlib.error as error:
            raise Refused(f"The file could not be read as a .tar.gz ({error}). Make it again.") from error
    return data


# ---------------------------------------------------------------------------------------------
# One release file

def built_for(data, platform):
    """Refuses a program that can't run on `platform`, and returns a warning for one that may
    not. A script (`#!`) can be the program on a Mac and on Linux."""
    windows = "windows" in platform
    if data[:2] == b"MZ":
        if not windows:
            raise Refused(f"This is a Windows program, and the name says {platform}. Swap the files.")
        return None
    if windows:
        raise Refused("This is not a Windows program (.exe). Build one for "
                      f"{platform}; a script does not run there.")
    if data[:4] == b"\x7fELF":
        wanted = ELF_MACHINES.get(platform)
        if wanted is None:
            raise Refused(f"This is a Linux program, and the name says {platform}. Swap the files.")
        order = "big" if data[5:6] == b"\x02" else "little"
        if int.from_bytes(data[18:20], order) != wanted:
            raise Refused(f"This Linux program is for another processor than {platform}. Swap the "
                          "files, or build it again for that one.")
        return None
    if data[:4] in FAT_MACHO or data[:4] in THIN_MACHO:
        if platform != "macos-universal":
            raise Refused(f"This is a Mac program, and the name says {platform}. Swap the files.")
        if data[:4] in THIN_MACHO:
            return ("this program runs on one kind of Mac only. Build it for Apple silicon and "
                    "Intel, and join the two with lipo -create.")
        return None
    if data[:2] == b"#!":
        return None
    return "we could not tell what kind of program this is. Try it on that computer first."


def look_at(path, name, platform):
    """The size and SHA-256 of a release file, and a warning or None. Raises Refused."""
    if not rules.WORD.fullmatch(path.name) or path.name in (".", ".."):
        raise Refused("GitHub changes a file name like this one. Use only letters, digits, and "
                      ". _ - + in it.")
    size = path.stat().st_size
    if not 1 <= size <= rules.MAX_SIZE:
        raise Refused(f"It is {size} bytes. Dutchman takes 1 to {rules.MAX_SIZE}.")
    digest = hashlib.sha256()
    length = 0
    with open(path, "rb") as handle:
        while chunk := handle.read(1 << 20):
            digest.update(chunk)
            length += len(chunk)
    if length != size:
        raise Refused("It changed while we read it. Try again when nothing writes to it.")
    expected = program_name(name, platform)
    kind = packing(path.name)
    if kind == "zip":
        data = from_zip(path, expected, rules.MAX_SIZE)
    elif kind == "tar.gz":
        data = from_tar(path, expected, rules.MAX_SIZE)
    else:
        data = path.read_bytes()
        for start, what in PACKED.items():
            if data.startswith(start):
                raise Refused(f"It is {what}, and its name does not end in .zip, .tar.gz, or .tgz, "
                              "so Dutchman would take it for the program itself. Pack it as one of "
                              "those, and name it so.")
    if not data:
        raise Refused("The program in it is empty.")
    return size, digest.hexdigest(), built_for(data, platform)


def listed(names):
    some = ", ".join(rules.shown(name) for name in names[:5])
    return some + (", ..." if len(names) > 5 else "")


def sort_files(folder, given):
    """Which file is for which platform: as `given` with --file, else by the platform id in its
    name. Returns ({platform: path}, [problem], [note])."""
    chosen, problems, notes = {}, [], []
    for text in given:
        platform, _, file = text.partition("=")
        path = folder / file
        if platform not in rules.PLATFORMS:
            problems.append(f"--file {rules.shown(text)} names no platform Dutchman knows. Use one of "
                            + ", ".join(rules.PLATFORMS) + ".")
        elif not file or file in (".", "..") or Path(file).name != file or not path.is_file():
            problems.append(f"--file {rules.shown(text)}: there is no such file directly in the folder.")
        elif platform in chosen:
            problems.append(f"--file names two files for {platform}. Keep one.")
        else:
            chosen[platform] = path
    taken = set(chosen.values())
    by_hand = set(chosen)
    for path in sorted(folder.iterdir()):
        if path in taken:
            continue
        name = path.name.lower()
        if path.is_symlink() or not path.is_file():
            notes.append(f"Skipped {rules.shown(path.name)}: not a regular file.")
        elif name.endswith(BESIDE):
            notes.append(f"Skipped {rules.shown(path.name)}: not a program or an archive.")
        else:
            fits = [platform for platform in rules.PLATFORMS if platform in name]
            if not fits:
                notes.append(f"Skipped {rules.shown(path.name)}: no platform in its name. "
                             "If it is a download, add --file PLATFORM=FILE.")
            elif len(fits) > 1:
                problems.append(f"{rules.shown(path.name)} names more than one platform. "
                                "Say which with --file PLATFORM=FILE.")
            elif fits[0] in by_hand:
                notes.append(f"Skipped {rules.shown(path.name)}: --file names another for {fits[0]}.")
            elif fits[0] in chosen:
                problems.append(f"{rules.shown(path.name)} and {rules.shown(chosen[fits[0]].name)} are "
                                f"both for {fits[0]}. Keep one, or say which with --file PLATFORM=FILE.")
            else:
                chosen[fits[0]] = path
    if not chosen and not problems:
        problems.append("No file in the folder names a platform. Put one of these in each file "
                        "name, or use --file PLATFORM=FILE: " + ", ".join(rules.PLATFORMS) + ".")
    return chosen, problems, notes


# ---------------------------------------------------------------------------------------------
# The answers

def extension_list(text):
    """`step, .STL` is ["step", "stl"], and `none` is []."""
    words = re.split(r"[\s,]+", text.strip())
    words = [word.lower().removeprefix(".") for word in words if word]
    return [] if words == ["none"] else list(dict.fromkeys(words))


def yes_or_no(text):
    """True, False, or None for no answer. A ValueError for anything else."""
    word = text.strip().lower()
    if word in ("y", "yes", "true"):
        return True
    if word in ("n", "no", "false"):
        return False
    if word:
        raise ValueError("Answer yes or no, or nothing.")
    return None


# (field, option, question, needed)
QUESTIONS = (
    ("name", "--name", "The module's name (its program is dutchman-<name>)", True),
    ("display_name", "--display-name", "The name people see", True),
    ("description", "--description", "What it does, in a sentence or two", True),
    ("author", "--author", "Who makes it", True),
    ("repository", "--repository", "Its repository (https://github.com/<owner>/<repository>)", True),
    ("license", "--license", "Its license (an SPDX id, such as MIT)", True),
    ("version", "--version", "The version, as the program's `info` says it (such as 1.0.0)", True),
    ("reads", "--reads", "The file extensions it reads, with commas (or none)", True),
    ("writes", "--writes", "The file extensions it writes, with commas (or none)", True),
    ("assemblies", "--assemblies", "Does it take assemblies? yes, no, or nothing to not say", False),
    ("help", "--help-page", "An https page with help, or nothing", False),
)


def gather(args, old, ask):
    """The answers by field: from the options, then the old entry, then `ask` (None when there is
    nobody to ask). Returns (answers, [problem])."""
    answers, problems = {}, []
    for field, option, question, needed in QUESTIONS:
        said = getattr(args, field)
        if said is None and field in old and field != "version":
            answers[field] = old[field]
            continue
        if said is None and ask is not None and (needed or not old):
            said = ask(question)
        # An empty answer is no answer: a module that reads nothing says `none`.
        if said is None or not said.strip():
            if needed:
                problems.append(f"{option} is missing. {question}.")
            continue
        said = said.strip()
        if field == "repository":
            said = said.rstrip("/")
        if field in ("reads", "writes"):
            answers[field] = extension_list(said)
        elif field == "assemblies":
            try:
                answer = yes_or_no(said)
            except ValueError as error:
                problems.append(f"{option}: {error}")
            else:
                if answer is not None:
                    answers[field] = answer
        else:
            answers[field] = said
    return answers, problems


def make(folder, answers, tag, given, old):
    """The entry, or None, with ([problem], [note])."""
    chosen, problems, notes = sort_files(folder, given)
    name = answers["name"]
    if not rules.NAME.fullmatch(name) or len(name) > rules.MAX_NAME:
        # The archives are checked against the name, so nothing after this would be true.
        checker = rules.Checker()
        checker.name({"name": name}, name)
        return None, checker.problems + problems, notes
    if not rules.WORD.fullmatch(tag) or tag in (".", ".."):
        problems.append(f"The tag {rules.shown(tag)} can't be in a download address Dutchman takes. "
                        "Use only letters, digits, and . _ - + in it.")
    files = {}
    for platform in rules.PLATFORMS:
        path = chosen.get(platform)
        if path is None:
            continue
        try:
            size, sha256, warning = look_at(path, name, platform)
        except (Refused, OSError) as error:
            problems.append(f"{rules.shown(path.name)}: {error}")
            continue
        if warning:
            notes.append(f"{rules.shown(path.name)}: {warning}")
        files[platform] = {
            "url": f"{answers['repository']}/releases/download/{tag}/{path.name}",
            "sha256": sha256,
            "size": size,
        }
    if problems:
        return None, problems, notes
    for platform in old.get("files", {}):
        if platform not in files:
            notes.append(f"The old entry had a download for {platform}, and the folder has none, so "
                         "the new entry has none.")
    entry = dict(answers, standing=old.get("standing", "unverified"), interface=rules.INTERFACE, files=files)
    if old.get("withdrawn") is not None:
        entry["withdrawn"] = old["withdrawn"]
        notes.append('The old entry is withdrawn, and the new one still is. Delete "withdrawn" by '
                     "hand to bring the module back.")
    entry = {key: entry[key] for key in (
        "name", "display_name", "description", "author", "repository", "license", "standing",
        "reads", "writes", "assemblies", "help", "interface", "version", "files", "withdrawn",
    ) if key in entry}
    problems = rules.check(entry, name)
    return (None if problems else entry), problems, notes


def write(entry, target):
    """Puts the whole file in place in one step, so a stop leaves the old one."""
    text = json.dumps(entry, indent=2, ensure_ascii=False) + "\n"
    handle, temporary = tempfile.mkstemp(prefix=".make-entry-", dir=target.parent)
    try:
        with os.fdopen(handle, "w", encoding="utf-8", newline="\n") as out:
            out.write(text)
        os.chmod(temporary, 0o644)
        os.replace(temporary, target)
    except BaseException:
        os.unlink(temporary)
        raise


def arguments(argv):
    parser = argparse.ArgumentParser(
        description="Write an entry for the list of community modules from the files of a release. "
                    "It asks for what is not given. It never uploads or downloads.")
    parser.add_argument("folder", type=Path, help="the folder with the files you attach to the release")
    for field, option, question, _ in QUESTIONS:
        parser.add_argument(option, dest=field, metavar="TEXT", help=question)
    parser.add_argument("--tag", help="the release's tag (default: v and the version)")
    parser.add_argument("--file", action="append", default=[], metavar="PLATFORM=FILE", dest="files",
                        help="which file is for a platform, when its name does not say (repeatable)")
    parser.add_argument("--from", dest="old", type=Path, metavar="ENTRY",
                        help="an entry to take the other answers from, for a new version")
    parser.add_argument("--out", type=Path, metavar="FILE",
                        help="where to write the entry (default: modules/<name>.json beside this script)")
    parser.add_argument("--replace", action="store_true",
                        help="replace the file when it is there and is not the one given with --from")
    return parser.parse_args(argv)


def prompt(question):
    try:
        return input(f"{question}: ")
    except EOFError:
        return None


def fail(problems):
    for problem in problems:
        print(problem, file=sys.stderr)
    print("Nothing was written.", file=sys.stderr)
    return 1


def main(argv=None, ask=None):
    args = arguments(argv)
    if ask is None and sys.stdin is not None and sys.stdin.isatty():
        ask = prompt
    if not args.folder.is_dir():
        return fail([f"{args.folder} is not a folder."])
    old = {}
    if args.old:
        try:
            old = rules.parse(args.old.read_bytes())
        except (OSError, ValueError) as error:
            return fail([f"{args.old}: {error}"])
        found = rules.check(old, old.get("name") if isinstance(old, dict) else None)
        if found:
            return fail([f"{args.old}: {problem}" for problem in found])
    answers, problems = gather(args, old, ask)
    if problems:
        return fail(problems)
    entry, problems, notes = make(args.folder, answers, args.tag or f"v{answers['version']}", args.files, old)
    for note in notes:
        print(note, file=sys.stderr)
    if entry is None:
        return fail(problems)
    target = args.out or HERE / "modules" / f"{entry['name']}.json"
    if not target.parent.is_dir():
        return fail([f"There is no folder {target.parent}. Say where to write the entry with --out."])
    same = args.old is not None and target.exists() and os.path.samefile(args.old, target)
    if (target.exists() or target.is_symlink()) and not (same or args.replace):
        return fail([f"{target} is already there. To replace it, add --replace, or give it with "
                     "--from to keep its other answers."])
    write(entry, target)
    print(f"Wrote {target} for {entry['name']} {entry['version']}, with {len(entry['files'])} of "
          f"{len(rules.PLATFORMS)} platforms.")
    print("Next: attach these very files to the release (a new build has another checksum), then run "
          "python3 build-index.py and open a pull request.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
