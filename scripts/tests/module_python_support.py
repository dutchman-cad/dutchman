"""What the tests of the larger Python example modules share."""
from pathlib import Path
import json
import subprocess
import sys
import types

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / "docs/examples/module-history"
DRAWING = ROOT / "examples/module-python-drawing/dutchman-sketch-svg"
REPORT = ROOT / "examples/module-python-report/dutchman-html-report"


def load(path):
    """An example as a Python module. It has no .py in its name, so `import` can't find it."""
    module = types.ModuleType(path.name)
    exec(compile(path.read_text(encoding="utf-8"), str(path), "exec"), module.__dict__)
    return module


def run_module(path, *args):
    """Runs an example the way Dutchman does. A traceback has no JSON on standard output."""
    done = subprocess.run([sys.executable, "-I", str(path), *args], capture_output=True, text=True)
    return done.returncode, json.loads(done.stdout), done.stderr


def handover(tmp, history, name="handover", /, **manifest):
    """A folder like the one Dutchman hands to a module."""
    folder = Path(tmp) / name
    folder.mkdir(parents=True, exist_ok=True)
    fields = {"schema": "dutchman.handover/1", "name": "made up", "history": "history.json", "shape": None}
    fields.update(manifest)
    (folder / "manifest.json").write_text(json.dumps(fields), encoding="utf-8")
    (folder / "history.json").write_text(json.dumps(history), encoding="utf-8")
    return folder


def history_of(steps=(), sketches=(), **more):
    """A small history with the fields every history has."""
    history = {"schema": "dutchman.history/1", "source": {"format": "made_up", "name": "made up"},
               "units": {"length": "mm", "angle": "rad"}, "state": "read", "parameters": [],
               "sketches": list(sketches), "steps": list(steps), "bodies": [], "notes": []}
    history.update(more)
    return history


def sketch_of(curves, constraints=(), **more):
    sketch = {"id": "s", "name": "S", "step": "s-step", "curves": list(curves), "constraints": list(constraints),
              "plane": {"origin": [0, 0, 0], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0], "normal": [0, 0, 1]}}
    sketch.update(more)
    return sketch


SKETCH_STEP = {"id": "s-step", "name": "S step", "suppressed": False, "rolled_back": False,
               "operation": {"kind": "sketch", "sketch": "s"}}


def damaged(value):
    """Copies of a JSON value in which one place is broken: null, of another type, or gone.

    Places that differ only in their position in a list count as one, so this stays small."""
    seen = set()

    def places(node, path):
        entries = node.items() if isinstance(node, dict) else enumerate(node) if isinstance(node, list) else ()
        for key, child in entries:
            here = path + (key,)
            pattern = tuple("*" if isinstance(part, int) else part for part in here)
            if pattern not in seen:
                seen.add(pattern)
                yield here
            yield from places(child, here)

    text = json.dumps(value)
    for path in list(places(value, ())):
        for broken in (None, [], {}, [None], "x", 1e300, True, "gone"):
            copy = json.loads(text)
            node = copy
            for key in path[:-1]:
                node = node[key]
            if broken == "gone":
                del node[path[-1]]
            else:
                node[path[-1]] = broken
            yield path, broken, copy


def schema_vocabulary(node):
    """All discriminator values and field names, including nested alternatives."""
    kinds, fields = set(), set()
    if isinstance(node, dict):
        fields.update(node.get("properties", {}))
        kind = node.get("properties", {}).get("kind", {})
        kinds.update(value for value in [kind.get("const")] + kind.get("enum", [])
                     if isinstance(value, str))
        for child in node.values():
            more_kinds, more_fields = schema_vocabulary(child)
            kinds.update(more_kinds)
            fields.update(more_fields)
    elif isinstance(node, list):
        for child in node:
            more_kinds, more_fields = schema_vocabulary(child)
            kinds.update(more_kinds)
            fields.update(more_fields)
    return kinds, fields
