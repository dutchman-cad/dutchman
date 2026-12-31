"""Runs the rebuild script over rows.json, with a stand-in for FreeCAD.

Fails when the script reads a field that the history does not write. Run by the crate's
`the_macro_reads_only_fields_the_history_writes` test, or by hand from the repository root:

    python3 -I crates/dutchman-freecad/tests/fields/check.py .
"""

import ast
import json
import pathlib
import re
import sys

CRATES = pathlib.Path(sys.argv[1]) / "crates"
HISTORY = CRATES / "dutchman-solidcraft" / "src" / "history"
FREECAD = CRATES / "dutchman-freecad"
# The script's own bookkeeping, and the geometry it derives itself.
OWN = {"body", "objects", "names", "tip"}


class Unwritten(BaseException):
    """A field no producer writes. Not an Exception, so the script cannot catch it."""


class Row(dict):
    """A mapped object that refuses a field its producer does not write."""

    known = set()

    def __getitem__(self, key):
        if key not in self:
            raise Unwritten(f"reads {key!r}, which only has {sorted(self)}")
        return super().__getitem__(key)

    def __contains__(self, key):
        if key not in Row.known:
            raise Unwritten(f"looks for {key!r}, which no feature has")
        return super().__contains__(key)

    def get(self, key, default=None):
        return super().__getitem__(key) if key in self else default


class Stand:
    """Stands in for every FreeCAD object: any member, call, or arithmetic gives another."""

    def __init__(self, name=""):
        self.__dict__["_name"] = name

    def __getattr__(self, name):
        if name.startswith("__"):
            raise AttributeError(name)
        return Stand(name)

    def __call__(self, *_args):
        return False if self._name == "isNull" else Stand()

    def _another(self, *_other):
        return Stand()

    def _no(self, _other):
        return False

    __add__ = __radd__ = __sub__ = __rsub__ = __mul__ = __rmul__ = _another
    __truediv__ = __neg__ = __abs__ = __getitem__ = _another
    __lt__ = __gt__ = __le__ = __ge__ = __contains__ = _no

    def __iter__(self):
        return iter([Stand(), Stand(), Stand()])

    def __len__(self):
        return 1

    def __float__(self):
        return 1.0


class Quantity:
    def __init__(self, text):
        number = re.fullmatch(r"([0-9.]+(?:[eE][+-]?[0-9]+)?)\s*(?:mm|deg)?", text)
        if not number:
            raise ValueError(f"{text!r} is not a quantity FreeCAD reads")
        self.Value = float(number.group(1))


def fields(value):
    """Every field name and every `type` in a row, at any depth."""
    if isinstance(value, list):
        for item in value:
            yield from fields(item)
    elif isinstance(value, dict):
        for key, item in value.items():
            yield key, item if key == "type" else None
            yield from fields(item)


def shipped(path):
    """A producer's source without its unit tests, which also spell out source files."""
    text = path.read_text(encoding="utf-8")
    return re.split(r"^#\[cfg\(test\)\]\n(?:#.*\n)*mod ", text, flags=re.M)[0]


def prelude(path):
    text = path.read_text(encoding="utf-8")
    return re.search(r'const PRELUDE: &str = r#"(.*?)"#;', text, re.S).group(1)


def literal_reads(script):
    """Field names the script spells out, also in branches the rows do not reach."""
    for function in ast.parse(script).body:
        # The parameter table and placements are not mapped features.
        if not isinstance(function, ast.FunctionDef) or function.name == "parameter_table":
            continue
        for node in ast.walk(function):
            key = None
            if isinstance(node, ast.Subscript):
                key = node.slice
            elif isinstance(node, ast.Compare) and isinstance(node.ops[0], (ast.In, ast.NotIn)):
                key = node.left if isinstance(node.comparators[0], ast.Name) else None
            elif isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute):
                key = node.args[0] if node.func.attr == "get" and node.args else None
            if isinstance(key, ast.Constant) and isinstance(key.value, str):
                yield function.name, key.value


def main():
    table = json.loads((FREECAD / "tests" / "fields" / "rows.json").read_text(encoding="utf-8"))
    problems = []
    for entry in table:
        written = "".join(shipped(HISTORY / name) for name in entry["from"])
        for key, kind in fields(entry["row"]):
            Row.known.add(key)
            where = f"{entry['row']['name']}: {entry['from']} "
            if not re.search(rf'"{key}"(?::|\.to_owned\(\))', written):
                problems.append(where + f"never writes {key!r}")
            if kind is not None and f'"{kind}"' not in written:
                problems.append(where + f"has no type {kind!r}")

    script = prelude(FREECAD / "src" / "generate.rs") + prelude(FREECAD / "src" / "bodies.rs")
    problems += [
        f"{function}() reads {key!r}, which no feature has"
        for function, key in literal_reads(script)
        if key not in Row.known | OWN
    ]

    app = Stand()
    app.Units = Stand()
    app.Units.Quantity = Quantity
    for name in ("FreeCAD", "FreeCADGui", "Part", "Sketcher"):
        sys.modules[name] = app
    space = {"fallback_label": "Part"}
    exec(compile(script, "macro", "exec"), space)
    space["parameter_values"] = {"Turns": "4", "Pitch": "5 mm"}
    objects, names, states, sketches = {}, {}, [], {}
    for entry in table:
        row = json.loads(json.dumps(entry["row"]), object_hook=Row)
        for run in (
            lambda: space["rebuild"](row, Stand(), objects, names, Stand()),
            lambda: space["rebuild_bodies"](row, states, sketches),
        ):
            try:
                run()
            except Unwritten as error:
                problems.append(f"{row['name']}: the macro {error}")
            except Exception as error:
                problems.append(f"{row['name']}: the macro fails: {error!r}")
    if problems:
        sys.exit("\n".join(problems))


main()
