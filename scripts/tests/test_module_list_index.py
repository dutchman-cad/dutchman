"""packaging/module-list/build-index.py: every rule of the list has a message that says what to change."""
import contextlib
import copy
import importlib.util
import io
import json
from pathlib import Path
import re
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
LIST = ROOT / "packaging/module-list"
SCHEMA = json.loads((LIST / "dutchman.module-list-1.schema.json").read_text(encoding="utf-8"))

spec = importlib.util.spec_from_file_location("build_index", LIST / "build-index.py")
rules = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rules)

LINUX = "x86_64-unknown-linux-gnu"
URL = "https://github.com/acme/widget/releases/download/v1.0.0/"
MISSING = object()


def entry(**changes):
    made = {
        "name": "widget",
        "display_name": "Widget",
        "description": "Reads widget files.",
        "author": "Acme",
        "repository": "https://github.com/acme/widget",
        "license": "MIT",
        "standing": "unverified",
        "reads": ["wdg"],
        "writes": ["step"],
        "interface": 1,
        "version": "1.0.0",
        "files": {LINUX: {"url": URL + "widget.zip", "sha256": "ab" * 32, "size": 12}},
    }
    for key, value in changes.items():
        if value is MISSING:
            del made[key]
        else:
            made[key] = value
    return made


def filed(**changes):
    made = entry()
    for key, value in changes.items():
        if value is MISSING:
            del made["files"][LINUX][key]
        else:
            made["files"][LINUX][key] = value
    return made


def follows(value, rule, whole=SCHEMA):
    """Whether `value` follows a JSON schema, for the few words our schema uses."""
    if "$ref" in rule:
        target = whole
        for part in rule["$ref"].removeprefix("#/").split("/"):
            target = target[part]
        if not follows(value, target, whole):
            return False
    kinds = rule.get("type")
    if kinds:
        kinds = [kinds] if isinstance(kinds, str) else kinds
        fits = {
            "object": isinstance(value, dict), "array": isinstance(value, list),
            "string": isinstance(value, str), "null": value is None,
            "boolean": isinstance(value, bool),
            "integer": isinstance(value, int) and not isinstance(value, bool),
        }
        if not any(fits[kind] for kind in kinds):
            return False
    if "const" in rule and value != rule["const"] or "enum" in rule and value not in rule["enum"]:
        return False
    if isinstance(value, str):
        # `$` in Python also matches before a last line break, and in JSON schema it does not.
        pattern = re.sub(r"\$$", r"\\Z", rule["pattern"]) if "pattern" in rule else ""
        return (rule.get("minLength", 0) <= len(value) <= rule.get("maxLength", len(value))
                and re.search(pattern, value) is not None)
    if isinstance(value, int) and not isinstance(value, bool):
        return rule.get("minimum", value) <= value <= rule.get("maximum", value)
    if isinstance(value, list):
        return (len(value) <= rule.get("maxItems", len(value))
                and all(follows(item, rule.get("items", {}), whole) for item in value))
    if isinstance(value, dict):
        known = rule.get("properties", {})
        return (all(key in value for key in rule.get("required", ()))
                and rule.get("minProperties", 0) <= len(value) <= rule.get("maxProperties", len(value))
                and all(follows(item, known.get(key, rule.get("additionalProperties", {})), whole)
                        for key, item in value.items()))
    return True


def follows_schema(value):
    return follows(value, SCHEMA["$defs"]["entry"])


# What breaks a rule, a part of the message about it, and a part of what it says to do.
# These are the rules of the schema: the schema refuses each of them too.
SCHEMA_RULES = [
    (entry(name="Widget"), '"name" is "Widget"', "lowercase"),
    (entry(name="1widget"), "not a name a module can have", "start with a letter"),
    (entry(name="widget-"), "not a name a module can have", "hyphen"),
    (entry(name="wid_get"), "not a name a module can have", "lowercase"),
    (entry(name="w" * 41), "not a name a module can have", "at most 40"),
    (entry(name=7), '"name" is 7', "lowercase"),
    (entry(display_name=MISSING), '"display_name" is missing', "Add"),
    (entry(display_name="w" * 81), '"display_name" is 81 bytes long', "Shorten it to 80"),
    (entry(display_name=""), '"display_name" is empty', "at least one character"),
    (entry(display_name="Wid\u200dget"), "U+200D at position 4", "Delete it"),
    (entry(description=MISSING), '"description" is missing', "Add"),
    (entry(description="d" * 501), '"description" is 501 bytes long', "Shorten it to 500"),
    (entry(description="   "), '"description" is empty', "at least one character"),
    (entry(description="red \x1b[31m"), "U+001B at position 5", "Delete it"),
    (entry(description="two\nlines"), "U+000A", "one line"),
    (entry(description="flip \u202egnp"), "U+202E", "Delete it"),
    (entry(description="zero\u200bwidth"), "U+200B", "Delete it"),
    (entry(description="tag\U000e0041"), "U+E0041", "Delete it"),
    (entry(author=["Acme"]), '"author" is ["Acme"], which is not text', "double quotes"),
    (entry(author="a" * 101), '"author" is 101 bytes long', "Shorten it to 100"),
    (entry(author="Ac\u3164me"), "U+3164", "Delete it"),
    (entry(display_name="Wid\u1160get"), "U+1160", "Delete it"),
    (entry(repository=MISSING), '"repository" is missing', "https://github.com/<owner>/<repository>"),
    (entry(repository="http://github.com/acme/widget"), '"repository" is', "https://github.com/"),
    (entry(repository="https://github.com/acme/widget/"), '"repository" is', "no slash"),
    (entry(repository="https://gitlab.com/acme/widget"), '"repository" is', "https://github.com/"),
    (entry(license=MISSING), '"license" is missing', "Add"),
    (entry(license="MIT*"), "not an SPDX license id", "spdx.org"),
    (entry(license="M" * 65), '"license" is 65 bytes long', "Shorten it to 64"),
    (entry(standing="trusted"), '"standing" is "trusted"', 'Write "unverified"'),
    (entry(standing=MISSING), '"standing" is null', 'Write "unverified"'),
    (entry(reads=MISSING), '"reads" is missing', "or []"),
    (entry(reads="wdg"), '"reads" is "wdg", which is not a list', "or []"),
    (entry(reads=[".WDG"]), '"reads" holds ".WDG"', 'Write "wdg".'),
    (entry(writes=["a..b"]), '"writes" holds "a..b"', "only between them"),
    (entry(writes=["x" * 17]), '"writes" holds', "1 to 16"),
    (entry(writes=[5]), '"writes" holds 5', "1 to 16"),
    (entry(reads=[f"e{n}" for n in range(65)]), '"reads" has 65 extensions', "Keep 64"),
    (entry(interface="1"), '"interface" is "1"', 'Write "interface": 1.'),
    (entry(interface=-1), '"interface" is -1', "write 1"),
    (entry(interface=MISSING), '"interface" is null', 'Write "interface": 1.'),
    (entry(version=MISSING), '"version" is null', "three numbers"),
    (entry(version="v1.0.0"), '"version" is "v1.0.0"', 'without a "v"'),
    (entry(version="1.0"), '"version" is "1.0"', "three numbers"),
    (entry(version="1.02.0"), '"version" is "1.02.0"', "three numbers"),
    (entry(version="1.0.0-01"), '"version" is "1.0.0-01"', "three numbers"),
    (entry(version="\u0661.0.0"), '"version" is', "three numbers"),
    (entry(version="1.0.0+" + "a" * 60), '"version" is', "at most 64"),
    (entry(files=MISSING), '"files" is missing', LINUX),
    (entry(files=[]), '"files" is [], which is not an object', LINUX),
    (entry(files={}), '"files" names no download', LINUX),
    (entry(files={LINUX: "widget.zip"}), f"The file for {LINUX}", '"url"'),
    (entry(files={f"p{n}": filed()["files"][LINUX] for n in range(17)}), "names 17 platforms", "Keep 16"),
    (filed(url=MISSING), '"url" is null', "releases/download"),
    (filed(url=URL.replace("https", "http") + "x"), "not a release file", "https://github.com/acme/widget"),
    (filed(url=URL + "x?y=1"), "not a release file", "releases/download"),
    (filed(url=URL + "a%2Fb"), "not a release file", "only letters"),
    (filed(url=URL + "a" * 512), "not a release file", "at most 512"),
    (filed(url="https://github.com/acme/widget/archive/main.zip"), "not a release file", "releases/download"),
    (filed(url="https://github.com/acme/widget/releases/latest/download/x"), "not a release file", "<tag>"),
    (filed(sha256="ab"), "not 64 hex digits", "sha256sum"),
    (filed(sha256=MISSING), '"sha256" is null', "sha256sum"),
    (filed(size=0), '"size" is 0', "from 1 to 268435456"),
    (filed(size=(256 << 20) + 1), '"size" is 268435457', "from 1 to 268435456"),
    (filed(size="12"), '"size" is "12"', "whole number"),
    (filed(size=MISSING), '"size" is null', "in bytes"),
    (entry(assemblies="yes"), '"assemblies" is "yes"', "true"),
    (entry(assemblies=1), '"assemblies" is 1', "without quotes"),
    (entry(help="http://example.com/"), '"help" is', "https"),
    (entry(help="https://user@example.com/"), '"help" is', "no user name"),
    (entry(help="https://example.com:8443/"), '"help" is', "port"),
    (entry(help="https://xn--xample-9uf.com/"), '"help" is', "lowercase host name"),
    (entry(help="https://127.0.0.1/"), '"help" is', "host name"),
    (entry(help="https://example.com/" + "a" * 512), '"help" is 532 bytes long', "Shorten it to 512"),
    (entry(help=5), '"help" is 5, which is not text', "double quotes"),
    (entry(withdrawn=True), '"withdrawn" is true', '{"reason": "..."}'),
    (entry(withdrawn={}), 'The "reason" in "withdrawn" is missing', "Add"),
    (entry(withdrawn={"reason": ""}), 'The "reason" in "withdrawn" is empty', "at least one character"),
    (entry(withdrawn={"reason": "r" * 501}), 'The "reason" in "withdrawn" is 501 bytes', "Shorten it to 500"),
]

# Rules a schema can't say, or that only the README has.
OTHER_RULES = [
    (entry(name="gadget"), "the file is widget.json", "Make them the same"),
    (entry(name="electronics"), "Dutchman keeps for itself", "another name"),
    (entry(name="e1ectronics"), 'looks like Dutchman\'s own "electronics"', "can't be mistaken"),
    (entry(name="convert-aii"), 'looks like Dutchman\'s own "convert-all"', "can't be mistaken"),
    (entry(display_name="\u00e9" * 41), '"display_name" is 82 bytes long', "2 or more"),
    (entry(description="half \ud83d"), "half of a character", "both halves"),
    (entry(repository="https://github.com/acme/.."), '"repository" is', "<repository>"),
    (entry(writes=["sc"]), '"writes" holds "sc"', "Delete it"),
    (entry(writes=["solidcraft"]), '"writes" holds "solidcraft"', "Delete it"),
    (entry(interface=2), '"interface" is 2', "interface 1"),
    (entry(version="99999999999999999999.0.0"), "not a SemVer version", "three numbers"),
    (entry(files={"linux-x64": filed()["files"][LINUX]}), 'the platform "linux-x64"', "macos-universal"),
    (filed(url=URL.replace("acme", "mallory") + "x"), "not a release file", "https://github.com/acme/widget"),
    (filed(url=URL.replace("widget", "other") + "x"), "not a release file", "https://github.com/acme/widget"),
    (filed(url=URL + ".."), "not a release file", "releases/download"),
    (filed(sha256="0" * 64), "all zeros", "SHA-256 of the file you attached"),
    (entry(helpp="https://example.com/"), 'a field "helpp"', "correct its spelling"),
    (filed(note="x"), 'a field "note"', "url, sha256, size"),
    (entry(withdrawn={"reason": "Old.", "by": "me"}), 'a field "by"', "reason"),
]


class ModuleListIndex(unittest.TestCase):
    def list_folder(self, tmp, **files):
        root = Path(tmp)
        (root / "modules").mkdir()
        (root / "modules/.gitkeep").touch()
        for name, value in files.items():
            text = value if isinstance(value, str) else json.dumps(value)
            (root / "modules" / f"{name.replace('_', '-')}.json").write_text(text, encoding="utf-8")
        return root

    def run_main(self, root, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = rules.main(list(args), root)
        return code, out.getvalue()

    def assert_refused(self, made, what, change):
        stem = made["name"] if made.get("name") not in ("gadget",) else "widget"
        problems = rules.check(made, stem)
        hits = [problem for problem in problems if what in problem]
        self.assertTrue(hits, f"nothing says {what!r}: {problems}")
        self.assertTrue(any(change in problem for problem in hits), f"no {change!r} in {hits}")
        for problem in problems:
            self.assertTrue(problem.isprintable(), repr(problem))

    def test_a_good_entry_and_the_example_follow_every_rule(self):
        for made in (
            entry(), entry(withdrawn=None, assemblies=None, help=None),
            entry(withdrawn={"reason": "It lost data."}, assemblies=True, help="https://example.com/a?b=1#c"),
            entry(version="1.2.3-rc.1+build.05", license="Apache-2.0 OR MIT", reads=[], writes=["x.y"]),
            entry(description="\u0645\u06cc\u200c\u062e\u0648\u0627\u0647\u0645"),
            filed(url=URL.replace("acme/widget", "ACME/Widget") + "w.tar.gz", sha256="AB" * 32),
        ):
            with self.subTest(made=made):
                self.assertEqual(rules.check(made, "widget"), [])
                self.assertTrue(follows_schema(made))
        example = json.loads((LIST / "example/example-module.json").read_text(encoding="utf-8"))
        self.assertTrue(follows_schema(example))
        # Only its made-up checksums stop it, so nobody lists it as it is.
        problems = rules.check(example, "example-module")
        self.assertEqual(len(problems), len(example["files"]), problems)
        self.assertTrue(all("all zeros" in problem for problem in problems))

    def test_every_rule_of_the_schema_has_a_message_that_says_what_to_change(self):
        for made, what, change in SCHEMA_RULES:
            with self.subTest(what=what, change=change):
                self.assert_refused(made, what, change)
                self.assertFalse(follows_schema(made), "the schema allows it")

    def test_every_other_rule_has_a_message_that_says_what_to_change(self):
        for made, what, change in OTHER_RULES:
            with self.subTest(what=what, change=change):
                self.assert_refused(made, what, change)

    def test_no_field_of_the_schema_is_without_a_rule_here(self):
        fields = SCHEMA["$defs"]["entry"]["properties"]
        self.assertEqual(set(fields), set(rules.REQUIRED + rules.OPTIONAL))
        self.assertEqual(set(SCHEMA["$defs"]["entry"]["required"]), set(rules.REQUIRED))
        self.assertEqual(set(SCHEMA["$defs"]["file"]["properties"]), set(rules.FILE_FIELDS))
        tested = {key for made, _, _ in SCHEMA_RULES for key in fields
                  if made.get(key, MISSING) != entry().get(key, MISSING)}
        self.assertEqual(tested, set(fields))
        # The sizes are the schema's, too.
        self.assertEqual(rules.LIMITS, {key: fields[key]["maxLength"] for key in rules.LIMITS})
        self.assertEqual(rules.MAX_NAME, fields["name"]["maxLength"])
        self.assertEqual(rules.MAX_LICENSE, fields["license"]["maxLength"])
        self.assertEqual(rules.MAX_VERSION, fields["version"]["maxLength"])
        self.assertEqual(rules.MAX_EXTENSIONS, fields["reads"]["maxItems"])
        self.assertEqual(rules.MAX_FILES, fields["files"]["maxProperties"])
        self.assertEqual(rules.MAX_SIZE, SCHEMA["$defs"]["file"]["properties"]["size"]["maximum"])
        self.assertEqual(rules.MAX_MODULES, SCHEMA["properties"]["modules"]["maxItems"])

    def test_the_names_and_platforms_are_the_ones_dutchman_uses(self):
        host = (ROOT / "crates/dutchman-core/src/module_host.rs").read_text(encoding="utf-8")
        block = re.search(r"const RESERVED: &\[&str\] = &\[(.*?)\];", host, re.S).group(1)
        self.assertEqual(set(re.findall(r'"([^"]+)"', block)), rules.RESERVED)
        package = (ROOT / "crates/dutchman-core/src/module_package.rs").read_text(encoding="utf-8")
        block = re.search(r"pub const PLATFORMS: \[&str; \d+\] = \[(.*?)\];", package, re.S).group(1)
        self.assertEqual(tuple(re.findall(r'"([^"]+)"', block)), rules.PLATFORMS)
        listing = (ROOT / "crates/dutchman/src/module_list.rs").read_text(encoding="utf-8")
        reserved = re.search(r"const RESERVED: \[&str; \d+\] = \[(.*?)\];", listing, re.S).group(1)
        self.assertLessEqual(set(re.findall(r'"([^"]+)"', reserved)), rules.RESERVED)

    def test_the_characters_that_cannot_be_seen_are_the_ones_dutchman_refuses(self):
        listing = (ROOT / "crates/dutchman/src/module_list.rs").read_text(encoding="utf-8")
        body = re.search(r"\nfn hidden\(c: char\) -> bool \{(.*?)\n\}", listing, re.S).group(1)
        self.assertIn("c.is_control()", body)
        dutchman = set(range(0x20)) | set(range(0x7F, 0xA0))
        for first, last in re.findall(r"'\\u\{(\w+)\}'(?:\.\.='\\u\{(\w+)\}')?", body):
            dutchman |= set(range(int(first, 16), int(last or first, 16) + 1))
        ours = {code for code in range(0x110000) if rules.hidden(chr(code), False)}
        self.assertEqual(ours, dutchman)
        body = re.search(r"\nfn label\((.*?)\n\}", listing, re.S).group(1)
        names = {int(code, 16) for code in re.findall(r"'\\u\{(\w+)\}'", body)}
        self.assertEqual({code for code in range(0x110000) if rules.hidden(chr(code), True)} - ours, names)

    def test_the_schema_names_the_same_characters(self):
        for name, in_name in (("text", False), ("label", True)):
            pattern = re.compile(re.sub(r"\$$", r"\\Z", SCHEMA["$defs"][name]["pattern"]))
            # Half of a character has its own message, and JSON schema has no word for it.
            wrong = [f"U+{code:04X}" for code in range(0x110000)
                     if not 0xD800 <= code <= 0xDFFF
                     and (pattern.search(f"a{chr(code)}b") is None) != rules.hidden(chr(code), in_name)]
            with self.subTest(name=name):
                self.assertEqual(wrong, [])

    def test_a_field_that_is_there_twice_is_refused_at_every_level(self):
        good = json.dumps(entry())
        for text, field in (
            (good.replace('{"name"', '{"name": "gadget", "name"', 1), "name"),
            (good.replace('"url"', '"url": "https://example.com/", "url"', 1), "url"),
            (good[:-1] + ', "withdrawn": {"reason": "a"}, "withdrawn": null}', "withdrawn"),
        ):
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, f'"{field}" is there twice'):
                rules.parse(text.encode())

    def test_a_file_that_is_not_plain_json_says_what_to_do(self):
        for raw, what in (
            (b'{"name": "widget",}', "line 1, column"),
            (b"\xef\xbb\xbf{}", "byte order mark"),
            (b'{"name": "\xff"}', "Save it as UTF-8"),
            (b'{"size": NaN}', "NaN is not a number"),
            (b"", "not JSON"),
        ):
            with self.subTest(raw=raw), self.assertRaisesRegex(ValueError, what):
                rules.parse(raw)
        self.assertIn("JSON object", rules.check([1], "widget")[0])

    def test_the_index_is_built_checked_and_noticed_when_out_of_date(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.list_folder(tmp, widget=entry(), gadget=entry(name="gadget"))
            code, out = self.run_main(root, "--check")
            self.assertEqual(code, 1)
            self.assertIn("Run python3 build-index.py", out)
            self.assertFalse((root / "index.json").exists())
            code, out = self.run_main(root)
            self.assertEqual((code, out), (0, "Wrote index.json with 2 modules.\n"))
            index = json.loads((root / "index.json").read_text(encoding="utf-8"))
            self.assertTrue(follows(index, SCHEMA))
            self.assertEqual([made["name"] for made in index["modules"]], ["gadget", "widget"])
            self.assertEqual(self.run_main(root, "--check"), (0, ""))
            (root / "modules/gadget.json").unlink()
            self.assertEqual(self.run_main(root, "--check")[0], 1)

    def test_one_broken_entry_stops_the_index_and_every_problem_is_shown(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.list_folder(tmp, widget=entry(license="*", version="one"), gadget="{", cog=entry(name="cog"))
            code, out = self.run_main(root)
            self.assertEqual(code, 1)
            self.assertEqual(sorted(line.split(":")[0] for line in out.splitlines()),
                             ["gadget.json", "widget.json", "widget.json"])
            self.assertFalse((root / "index.json").exists())

    def test_two_names_that_look_alike_are_refused(self):
        for one, other in (("widget", "wldget"), ("step-reader", "stepreader"), ("corner", "comer"),
                           ("tool0", "toolo"), ("view", "vievv")):
            with self.subTest(one=one, other=other):
                self.assertEqual(rules.look(one), rules.look(other))
                found = rules.together({one: {}, other: {}})
                self.assertEqual(len(found), 1)
                self.assertIn("looks like", found[0][1])
                self.assertIn("can't be mistaken", found[0][1])
        self.assertEqual(rules.together({"widget": {}, "gadget": {}, "step2": {}, "step3": {}}), [])

    def test_only_entries_belong_in_the_folder_and_an_odd_file_name_is_shown_plainly(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = self.list_folder(tmp, widget=entry())
            (root / "modules/notes.txt").write_text("x", encoding="utf-8")
            (root / "modules/more").mkdir()
            (root / "modules/link.json").symlink_to(root / "modules/widget.json")
            (root / "modules/r\x1b[31m.json").write_text("{}", encoding="utf-8")
            code, out = self.run_main(root)
            self.assertEqual(code, 1)
            self.assertEqual(out.count("Move this somewhere else."), 3, out)
            self.assertNotIn("\x1b", out)
        with tempfile.TemporaryDirectory() as tmp:
            code, out = self.run_main(Path(tmp))
            self.assertEqual(code, 1)
            self.assertIn("no folder modules/", out)

    def test_a_list_dutchman_would_refuse_is_not_written(self):
        many = {f"m{number:04}x": {} for number in range(rules.MAX_MODULES + 1)}
        found = [message for name, message in rules.together(many) if name == "modules"]
        self.assertEqual(len(found), 1)
        self.assertIn("more than 2000", found[0])
        with tempfile.TemporaryDirectory() as tmp:
            root = self.list_folder(tmp, widget=entry())
            before = rules.MAX_INDEX
            rules.MAX_INDEX = 100
            try:
                code, out = self.run_main(root)
            finally:
                rules.MAX_INDEX = before
            self.assertEqual(code, 1)
            self.assertIn("Shorten the longest descriptions", out)

    def test_the_list_in_this_repository_is_empty_and_up_to_date(self):
        self.assertEqual(self.run_main(LIST, "--check"), (0, ""))
        index = json.loads((LIST / "index.json").read_text(encoding="utf-8"))
        self.assertEqual(index, {"schema": "dutchman.module-list/1", "modules": []})

    def test_the_rules_never_change_an_entry(self):
        made = entry(reads=[".WDG"], helpp="x")
        before = copy.deepcopy(made)
        rules.check(made, "widget")
        self.assertEqual(made, before)


if __name__ == "__main__":
    unittest.main()
