#!/usr/bin/env python3
"""Check every modules/<name>.json and build index.json from them.

    python3 build-index.py          # write index.json
    python3 build-index.py --check  # fail if a file breaks a rule or index.json is out of date

The rules are the ones Dutchman applies when it reads the list, and a few more that catch a slip
before it is public: a field nobody reads, a platform Dutchman does not know, the example's
checksum, and a name that looks like another one. Each message says what to change. Uses only
Python's standard library, and never the network. make-entry.py uses the same rules.
"""
import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SCHEMA = "dutchman.module-list/1"
INTERFACE = 1
# As in module_package.rs.
PLATFORMS = (
    "x86_64-pc-windows-msvc",
    "macos-universal",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
)
# As in module_host.rs: Dutchman's own programs and commands.
RESERVED = {
    "electronics", "print", "printers", "pilot", "fixtures", "mcp", "web", "serve", "sync",
    "gui", "launcher", "multicall", "telemetry", "plugin", "dxf", "freecad", "solidworks",
    "solidcraft", "onshape", "version", "from-solidcraft", "batch-report", "preflight",
    "report", "doctor", "investigate", "repro", "diagnose", "watch", "addin", "module",
    "convert", "convert-all", "formats", "layers", "contents", "inspect", "help",
}
# As in module_host.rs: Dutchman writes these itself.
OWN_EXTENSIONS = ("sc", "solidcraft")

MAX_NAME = 40
MAX_URL = 512
MAX_VERSION = 64
MAX_LICENSE = 64
MAX_EXTENSIONS = 64
MAX_FILES = 16
MAX_SIZE = 256 << 20
MAX_MODULES = 2000
MAX_INDEX = 4 << 20
# In bytes of UTF-8, as Dutchman counts them.
LIMITS = {"display_name": 80, "description": 500, "author": 100}
MAX_REASON = 500
# The fields that hold a name, where a character that can't be seen makes two names look the same.
NAMES = {"display_name", "author"}

REQUIRED = (
    "name", "display_name", "description", "author", "repository", "license", "standing",
    "reads", "writes", "interface", "version", "files",
)
OPTIONAL = ("assemblies", "help", "withdrawn")
FILE_FIELDS = ("url", "sha256", "size")

NAME = re.compile(r"[a-z]([a-z0-9-]*[a-z0-9])?")
REPOSITORY = re.compile(
    r"https://github\.com/([A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?)/([A-Za-z0-9._-]{1,100})"
)
LICENSE = re.compile(r"[A-Za-z0-9.+() -]+")
EXTENSION = re.compile(r"(?=.{1,16}$)[a-z0-9]+(\.[a-z0-9]+)*")
WORD = re.compile(r"[A-Za-z0-9._+-]+")
SHA256 = re.compile(r"[0-9A-Fa-f]{64}")
SEMVER = re.compile(
    r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(-(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
    r"(\.(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*)?"
    r"(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?"
)
HOST_LABEL = r"(?!xn--)[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?"
PAGE = re.compile(
    r"https://(?=[^/]{1,253}(/|$))(" + HOST_LABEL + r"\.)+(?=[a-z])" + HOST_LABEL
    + r"(/[A-Za-z0-9/._~%+=&?#,:;@!*()-]*)?"
)


def hidden(char, in_name):
    """Whether Dutchman refuses this character: it can't be seen, or it reorders the text."""
    code = ord(char)
    if code < 0x20 or 0x7F <= code <= 0x9F:
        return True
    if code in (0xAD, 0x61C, 0x180E, 0x200B, 0x200E, 0x200F, 0x2028, 0x2029, 0xFEFF):
        return True
    if (0x202A <= code <= 0x202E or 0x2060 <= code <= 0x206F or 0xFFF9 <= code <= 0xFFFB
            or 0xE0000 <= code <= 0xE007F):
        return True
    # Joiners and blank letters. Some scripts need them in running text, and a name can do without.
    return in_name and code in (
        0x34F, 0x115F, 0x1160, 0x17B4, 0x17B5, 0x200C, 0x200D, 0x2800, 0x3164, 0xFFA0)


def look(name):
    """What a name looks like at a glance: two names with the same look can be mistaken."""
    seen = name.replace("-", "").replace("0", "o").replace("1", "l").replace("i", "l")
    return seen.replace("rn", "m").replace("vv", "w")


def shown(value):
    """A value from a file, short, and safe to print."""
    text = json.dumps(value)
    return text if len(text) <= 60 else text[:57] + "..."


def file_name(name):
    """A file name can hold anything, also what a terminal would act on."""
    return name if name.isascii() and name.isprintable() else shown(name)


class Checker:
    """Collects one message for each rule an entry breaks."""

    def __init__(self):
        self.problems = []

    def say(self, what, change):
        self.problems.append(f"{what}. {change}")

    def text(self, fields, key, limit, label=None):
        """A field that holds text for people. Returns it when nothing is wrong with it."""
        label = label or f'"{key}"'
        value = fields.get(key)
        if key not in fields:
            self.say(f"{label} is missing", f'Add "{key}": "..." with 1 to {limit} bytes of text.')
        elif not isinstance(value, str):
            self.say(f"{label} is {shown(value)}, which is not text", "Put it in double quotes.")
        elif not value.strip():
            self.say(f"{label} is empty", "Write at least one character that can be seen.")
        elif any(0xD800 <= ord(c) <= 0xDFFF for c in value):
            self.say(f"{label} holds half of a character (an escape like \\ud83d alone)",
                     "Type the character itself, or write both halves.")
        elif len(value.encode()) > limit:
            self.say(f"{label} is {len(value.encode())} bytes long",
                     f"Shorten it to {limit} bytes at most (a letter like \u00e9 takes 2 or more).")
        else:
            for position, char in enumerate(value, 1):
                if hidden(char, key in NAMES):
                    self.say(
                        f"{label} holds the character U+{ord(char):04X} at position {position}, "
                        "which can't be seen or changes how the text looks",
                        "Delete it, and type the text again if you pasted it. "
                        "Text is one line, without tabs.")
                    return None
            return value
        return None

    def name(self, entry, stem):
        name = entry.get("name")
        if name != stem:
            self.say(f'"name" is {shown(name)}, and the file is {file_name(f"{stem}.json")}',
                     "Make them the same: the file is named <name>.json.")
        if not isinstance(name, str) or len(name) > MAX_NAME or not NAME.fullmatch(name):
            self.say(f'"name" is {shown(name)}, which is not a name a module can have',
                     f"Use at most {MAX_NAME} lowercase letters, digits, and hyphens, start with a "
                     "letter, and do not end with a hyphen.")
        elif name in RESERVED:
            self.say(f'"name" is "{name}", which Dutchman keeps for itself', "Choose another name.")
        else:
            for own in sorted(RESERVED):
                if look(own) == look(name):
                    self.say(f'"name" is "{name}", which looks like Dutchman\'s own "{own}"',
                             "Choose a name that can't be mistaken for it.")
                    break

    def license(self, entry):
        value = self.text(entry, "license", MAX_LICENSE)
        if value is not None and not LICENSE.fullmatch(value):
            self.say(f'"license" is {shown(value)}, which is not an SPDX license id',
                     'Use an id from https://spdx.org/licenses, such as "MIT" or "Apache-2.0".')

    def repository(self, entry):
        """The owner and repository, when they are ones GitHub can have."""
        value = entry.get("repository")
        match = REPOSITORY.fullmatch(value) if isinstance(value, str) else None
        if match and match.group(2) not in (".", ".."):
            return match.groups()
        what = f'"repository" is {shown(value)}' if "repository" in entry else '"repository" is missing'
        self.say(what, "Write it as https://github.com/<owner>/<repository>, "
                       "with no slash or anything else after it.")
        return None

    def standing(self, entry):
        if entry.get("standing") not in ("official", "community", "unverified"):
            self.say(f'"standing" is {shown(entry.get("standing"))}',
                     'Write "unverified". We decide which of official, community, and unverified '
                     "an entry gets.")

    def extensions(self, entry, key):
        items = entry.get(key)
        if not isinstance(items, list):
            what = f'"{key}" is {shown(items)}, which is not a list' if key in entry else f'"{key}" is missing'
            self.say(what, f'Write a list such as ["step"], or [] when the module {key} none.')
            return
        if len(items) > MAX_EXTENSIONS:
            self.say(f'"{key}" has {len(items)} extensions', f"Keep {MAX_EXTENSIONS} at most.")
        for item in items:
            if not isinstance(item, str) or not EXTENSION.fullmatch(item):
                better = item.strip().lower().lstrip(".") if isinstance(item, str) else ""
                hint = f'Write "{better}".' if EXTENSION.fullmatch(better) else (
                    "Use 1 to 16 lowercase letters and digits, with a dot only between them.")
                self.say(f'"{key}" holds {shown(item)}, which is not an extension', hint)
            elif key == "writes" and item in OWN_EXTENSIONS:
                self.say(f'"writes" holds "{item}", which Dutchman writes itself',
                         "Delete it: Dutchman refuses a module that claims it.")

    def interface(self, entry):
        value = entry.get("interface")
        if isinstance(value, bool) or not isinstance(value, int):
            self.say(f'"interface" is {shown(value)}, which is not a whole number',
                     f'Write "interface": {INTERFACE}.')
        elif value != INTERFACE:
            self.say(f'"interface" is {shown(value)}, and Dutchman installs only modules with '
                     f"interface {INTERFACE}",
                     f"Build the module for interface {INTERFACE}, and write {INTERFACE}.")

    def version(self, entry):
        value = entry.get("version")
        match = SEMVER.fullmatch(value) if isinstance(value, str) and len(value) <= MAX_VERSION else None
        # The numbers have to fit in 64 bits.
        if not match or any(int(part) >= 1 << 64 for part in match.group(1, 2, 3)):
            self.say(f'"version" is {shown(value)}, which is not a SemVer version',
                     'Write three numbers with dots, such as "1.2.0", without a "v", exactly as '
                     f"the program's own `info` says it, in at most {MAX_VERSION} characters.")

    def files(self, entry, repository):
        files = entry.get("files")
        if not isinstance(files, dict) or not files:
            what = '"files" names no download' if isinstance(files, dict) else (
                f'"files" is {shown(files)}, which is not an object' if "files" in entry else '"files" is missing')
            self.say(what, "Add one download for each computer you support, by platform: "
                           + ", ".join(PLATFORMS) + ".")
            return
        if len(files) > MAX_FILES:
            self.say(f'"files" names {len(files)} platforms', f"Keep {MAX_FILES} at most.")
        for platform, file in files.items():
            if platform not in PLATFORMS:
                self.say(f'"files" names the platform {shown(platform)}, which Dutchman does not know',
                         "Use one of " + ", ".join(PLATFORMS) + ".")
            elif not isinstance(file, dict):
                self.say(f"The file for {platform} is {shown(file)}, which is not an object",
                         'Write {"url": "...", "sha256": "...", "size": 123}.')
            else:
                self.file(platform, file, repository)

    def file(self, platform, file, repository):
        self.unknown(file, FILE_FIELDS, f"The file for {platform}")
        url = file.get("url")
        good = False
        if isinstance(url, str) and len(url.encode("utf-8", "replace")) <= MAX_URL and url.startswith("https://github.com/"):
            parts = url.split("/")
            good = (len(parts) == 9 and parts[5:7] == ["releases", "download"]
                    and all(WORD.fullmatch(part) and part not in (".", "..") for part in parts[7:])
                    # Without a usable repository there is nothing to compare with yet.
                    and (repository is None
                         or [part.lower() for part in parts[3:5]] == [part.lower() for part in repository]))
        if not good:
            place = "https://github.com/" + ("/".join(repository) if repository else "<owner>/<repository>")
            self.say(f'{platform}: "url" is {shown(url)}, which is not a release file of the '
                     "module's own repository",
                     f"Use {place}/releases/download/<tag>/<file>, at most {MAX_URL} characters, "
                     "with only letters, digits, and . _ - + in the tag and the file name.")
        sha = file.get("sha256")
        if not isinstance(sha, str) or not SHA256.fullmatch(sha):
            self.say(f'{platform}: "sha256" is {shown(sha)}, which is not 64 hex digits',
                     "Run `sha256sum FILE` (Linux), `shasum -a 256 FILE` (Mac), or "
                     "`certutil -hashfile FILE SHA256` (Windows) on the file you attached.")
        elif not sha.strip("0"):
            self.say(f'{platform}: "sha256" is all zeros, as in the example',
                     "Write the SHA-256 of the file you attached.")
        size = file.get("size")
        if isinstance(size, bool) or not isinstance(size, int) or not 1 <= size <= MAX_SIZE:
            self.say(f'{platform}: "size" is {shown(size)}',
                     f"Write the size of the download in bytes, a whole number from 1 to {MAX_SIZE}.")

    def assemblies(self, entry):
        value = entry.get("assemblies")
        if value is not None and not isinstance(value, bool):
            self.say(f'"assemblies" is {shown(value)}',
                     "Write true when the module takes an assembly and false when it does not, "
                     "without quotes, or leave the field out.")

    def help(self, entry):
        if entry.get("help") is None:
            return
        value = self.text(entry, "help", MAX_URL)
        if value is not None and not PAGE.fullmatch(value):
            self.say(f'"help" is {shown(value)}, which is not a plain web address',
                     "Use an address like https://example.com/help: https, a lowercase host name, "
                     "no user name or port, and no spaces.")

    def withdrawn(self, entry):
        value = entry.get("withdrawn")
        if value is None:
            return
        if not isinstance(value, dict):
            self.say(f'"withdrawn" is {shown(value)}, which is not an object',
                     'Write {"reason": "..."}, or leave the field out when the module is not withdrawn.')
            return
        self.unknown(value, ("reason",), '"withdrawn"')
        self.text(value, "reason", MAX_REASON, 'The "reason" in "withdrawn"')

    def unknown(self, fields, known, where):
        for key in fields:
            if key not in known:
                self.say(f"{where} has a field {shown(key)}, which nothing reads",
                         "Delete it, or correct its spelling. The fields are " + ", ".join(known) + ".")


def check(entry, stem):
    """What is wrong with an entry from modules/<stem>.json, one message for each rule."""
    if not isinstance(entry, dict):
        return ["The file does not hold a JSON object. Start from example/example-module.json."]
    checker = Checker()
    checker.unknown(entry, REQUIRED + OPTIONAL, "The entry")
    checker.name(entry, stem)
    for key, limit in LIMITS.items():
        checker.text(entry, key, limit)
    repository = checker.repository(entry)
    checker.license(entry)
    checker.standing(entry)
    checker.extensions(entry, "reads")
    checker.extensions(entry, "writes")
    checker.interface(entry)
    checker.version(entry)
    checker.files(entry, repository)
    checker.assemblies(entry)
    checker.help(entry)
    checker.withdrawn(entry)
    return checker.problems


def parse(raw):
    """The JSON in `raw` bytes. A ValueError says what to change.

    A field that is there twice is refused: programs differ on which of the two counts, so a
    person could read one and Dutchman the other.
    """
    def once(pairs):
        fields = {}
        for key, value in pairs:
            if key in fields:
                raise ValueError(f"The field {shown(key)} is there twice. Delete one of them.")
            fields[key] = value
        return fields

    def constant(word):
        raise ValueError(f"{word} is not a number JSON has. Write a number.")

    if raw.startswith(b"\xef\xbb\xbf"):
        raise ValueError("The file starts with a byte order mark. Save it as UTF-8 without one.")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as error:
        raise ValueError("The file is not UTF-8 text. Save it as UTF-8.") from error
    try:
        return json.loads(text, object_pairs_hook=once, parse_constant=constant)
    except json.JSONDecodeError as error:
        raise ValueError(f"The file is not JSON: {error.msg} at line {error.lineno}, column "
                         f"{error.colno}. Look for a missing comma, quote, or bracket there.") from error
    except RecursionError as error:
        raise ValueError("The file has too many levels. An entry has three at most.") from error


def together(entries):
    """What is wrong between entries: a list of (file name, message). `entries` maps names."""
    problems = []
    looks = {}
    for name in sorted(entries):
        looks.setdefault(look(name), []).append(name)
    for alike in looks.values():
        for name in alike[1:]:
            problems.append((f"{name}.json",
                             f'"{name}" looks like "{alike[0]}", which is on the list too. '
                             "Give the newer of the two a name that can't be mistaken."))
    if len(entries) > MAX_MODULES:
        problems.append(("modules", f"There are {len(entries)} entries, and Dutchman refuses a list "
                                    f"with more than {MAX_MODULES}. Remove withdrawn ones nobody has."))
    return problems


def index_text(entries):
    return json.dumps({"schema": SCHEMA, "modules": entries}, indent=2) + "\n"


def build(root):
    """The text of index.json for the entries in root/modules, and every problem as
    (file name, message). The text is None when there is a problem."""
    problems = []
    entries = {}
    folder = root / "modules"
    if not folder.is_dir():
        return None, [("modules", "There is no folder modules/ beside this script. Run it in the "
                                  "repository that holds the list.")]
    for path in sorted(folder.iterdir()):
        if path.name == ".gitkeep":
            continue
        if path.is_symlink() or not path.is_file() or path.suffix != ".json":
            problems.append((path.name, "Only files named <name>.json belong in modules/. "
                                        "Move this somewhere else."))
            continue
        try:
            entry = parse(path.read_bytes())
        except ValueError as error:
            problems.append((path.name, str(error)))
            continue
        found = check(entry, path.stem)
        problems += [(path.name, message) for message in found]
        if not found:
            entries[path.stem] = entry
    problems += together(entries)
    if problems:
        return None, problems
    text = index_text([entries[name] for name in sorted(entries)])
    if len(text.encode()) > MAX_INDEX:
        return None, [("index.json", f"The list is {len(text.encode())} bytes, and Dutchman refuses "
                                     f"one over {MAX_INDEX}. Shorten the longest descriptions.")]
    return text, []


def main(argv=None, root=ROOT):
    parser = argparse.ArgumentParser(description="Check modules/*.json and build index.json.")
    parser.add_argument("--check", action="store_true",
                        help="write nothing; fail when a rule is broken or index.json is out of date")
    args = parser.parse_args(argv)
    text, problems = build(root)
    for name, message in problems:
        print(f"{file_name(name)}: {message}")
    if text is None:
        return 1
    target = root / "index.json"
    if args.check:
        if not target.is_file() or target.read_bytes() != text.encode():
            print("index.json is out of date. Run python3 build-index.py, and add the new "
                  "index.json to your change.")
            return 1
        return 0
    target.write_bytes(text.encode())
    count = json.loads(text)["modules"]
    print(f"Wrote index.json with {len(count)} module{'' if len(count) == 1 else 's'}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
