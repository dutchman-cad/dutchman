"""docs/examples/module-history: every example follows its schema, and every kind has an example.

Needs only Python's standard library. The checker below knows the JSON Schema words that
docs/schemas/dutchman.history-1.schema.json and dutchman.assembly-1.schema.json use. A schema that
starts to use another word fails here, so that a rule we don't check is never taken for a rule that
holds. After the schema come the rules it can't say: ids that name something, steps in order,
directions of length 1, boundaries that close, and joints whose frames are where the joint holds them.
"""
import copy
import json
import math
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCHEMAS = ROOT / "docs/schemas"
EXAMPLES = ROOT / "docs/examples/module-history"

# The two folders that `dutchman module export` wrote. Every other folder is made up.
EXPORTED = {"freecad-pad-pocket-fillet", "inventor-parameters"}
# Made up before there was a note to say so. The README says it.
MADE_UP_WITHOUT_A_NOTE = {"assembly-two-parts"}
# The note every other made-up history has.
BY_HAND = "example/written-by-hand"
# Has kinds that no schema knows, on purpose.
UNKNOWN_KINDS = "unknown-kinds"
FUTURE = "future_"
# Between them, these two have `null` in every place that allows it.
HISTORY_NULLS = "unread-and-null"
ASSEMBLY_NULLS = "assembly-joints-and-nulls"


# ---------------------------------------------------------------------------------------------
# Reading JSON


def read_text(text):
    """JSON as the standard has it: no NaN, no Infinity, and no key twice in one object."""

    def refuse(word):
        raise ValueError(f"{word} is not JSON")

    def once(pairs):
        found = dict(pairs)
        if len(found) != len(pairs):
            raise ValueError(f"a key is there twice: {[key for key, _ in pairs]}")
        return found

    return json.loads(text, parse_constant=refuse, object_pairs_hook=once)


def read(path):
    try:
        return read_text(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise ValueError(f"{path}: {error}") from error


def is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def same(a, b):
    """Equal as JSON values: `true` is not 1."""
    return isinstance(a, bool) == isinstance(b, bool) and a == b


# ---------------------------------------------------------------------------------------------
# JSON Schema, the part we use


class UnknownSchemaWord(ValueError):
    """The schema uses a word this checker doesn't know, so it can't say what the schema asks."""


# Words that say something about the schema and ask nothing of a value.
REMARKS = {"$schema", "$id", "title", "description"}
# Words that hold one schema, a list of schemas, or schemas by name.
ONE_SCHEMA = {"items", "if", "then", "else", "not", "additionalProperties"}
SCHEMA_LISTS = {"oneOf", "anyOf", "allOf"}
SCHEMAS_BY_NAME = {"$defs", "properties"}
RULES = {
    "$ref", "type", "required", "dependentRequired", "const", "enum", "minItems", "maxItems", "minLength",
    "minProperties", "pattern", "minimum", "maximum", "exclusiveMinimum",
}
WORDS = REMARKS | ONE_SCHEMA | SCHEMA_LISTS | SCHEMAS_BY_NAME | RULES

TYPES = {
    "object": lambda value: isinstance(value, dict),
    "array": lambda value: isinstance(value, list),
    "string": lambda value: isinstance(value, str),
    "boolean": lambda value: isinstance(value, bool),
    "null": lambda value: value is None,
    "number": is_number,
    "integer": lambda value: is_number(value) and float(value).is_integer(),
}


class Schema:
    """One schema. `check` says what is wrong with a value, and which named values it matched."""

    def __init__(self, document):
        self.document = document
        # Every schema inside the document, by its place in it.
        self.places = {}
        self._visit(document, "#")

    def _visit(self, schema, place):
        if not isinstance(schema, dict):
            raise UnknownSchemaWord(f"{place}: a schema must be an object, not {schema!r}")
        unknown = sorted(set(schema) - WORDS)
        if unknown:
            raise UnknownSchemaWord(
                f"{place}: this checker doesn't know {', '.join(unknown)}. Teach it the word, "
                "or it would skip the rule."
            )
        self.places[place] = schema
        if "$ref" in schema:
            self._target(schema["$ref"], place)
        for name in self._types(schema):
            if name not in TYPES:
                raise UnknownSchemaWord(f"{place}/type: this checker doesn't know the type {name!r}")
        for word in ONE_SCHEMA & set(schema):
            self._visit(schema[word], f"{place}/{word}")
        for word in SCHEMA_LISTS & set(schema):
            for at, inner in enumerate(schema[word]):
                self._visit(inner, f"{place}/{word}/{at}")
        for word in SCHEMAS_BY_NAME & set(schema):
            for name, inner in schema[word].items():
                self._visit(inner, f"{place}/{word}/{name}")

    @staticmethod
    def _types(schema):
        found = schema.get("type", [])
        return [found] if isinstance(found, str) else found

    def _target(self, reference, place):
        """The schema a `$ref` names. Only the document's own definitions."""
        name = re.fullmatch(r"#/\$defs/([A-Za-z0-9_]+)", reference)
        found = self.document.get("$defs", {}).get(name.group(1)) if name else None
        if found is None:
            raise UnknownSchemaWord(f"{place}: this checker can't follow the $ref {reference!r}")
        return found

    def named(self):
        """Every value the schema names with `const` or `enum`, and every place that allows `null`."""
        found = set()
        for place, schema in self.places.items():
            if "const" in schema:
                found.add((place, schema["const"]))
            for value in schema.get("enum", []):
                found.add((place, value))
            if "null" in self._types(schema):
                found.add((place, None))
        return found

    def kinds(self):
        """Every value of a field called `kind`, with its place in the schema."""
        return {(place, value) for place, value in self.named() if place.endswith("/properties/kind")}

    def nulls(self):
        return {place for place, value in self.named() if value is None}

    def check(self, value):
        """(problems, matched): what is wrong, and the values of `named()` that `value` has."""
        errors, matched = self._check(self.document, "#", value, "$")
        return [f"{path}: {message}" for path, _, message in errors], matched

    # An error is (path, word, message), where `word` is the schema word that failed.
    def _check(self, schema, place, value, path):
        errors, matched = [], set()

        def wrong(word, message):
            errors.append((path, word, message))

        def also(inner, inner_place, inner_value, inner_path):
            found, seen = self._check(inner, inner_place, inner_value, inner_path)
            errors.extend(found)
            matched.update(seen)

        if "$ref" in schema:
            also(self._target(schema["$ref"], place), schema["$ref"], value, path)
        types = self._types(schema)
        if types:
            if not any(TYPES[name](value) for name in types):
                wrong("type", f"{short(value)} is not {' or '.join(types)}")
            elif value is None:
                matched.add((place, None))
        if "const" in schema:
            if same(value, schema["const"]):
                matched.add((place, schema["const"]))
            else:
                wrong("const", f"{short(value)} is not {schema['const']!r}")
        if "enum" in schema:
            if any(same(value, item) for item in schema["enum"]):
                matched.add((place, value))
            else:
                wrong("enum", f"{short(value)} is not one of {schema['enum']}")

        if isinstance(value, dict):
            for name in schema.get("required", []):
                if name not in value:
                    wrong("required", f"`{name}` is missing")
            for name, others in schema.get("dependentRequired", {}).items():
                for other in others if name in value else []:
                    if other not in value:
                        wrong("dependentRequired", f"`{name}` is there, and `{other}` is missing")
            if len(value) < schema.get("minProperties", 0):
                wrong("minProperties", "too few fields")
            for name, inner in schema.get("properties", {}).items():
                if name in value:
                    also(inner, f"{place}/properties/{name}", value[name], f"{path}.{name}")
            if "additionalProperties" in schema:
                for name in value.keys() - schema.get("properties", {}).keys():
                    also(schema["additionalProperties"], f"{place}/additionalProperties", value[name], f"{path}.{name}")
        if isinstance(value, list):
            if len(value) < schema.get("minItems", 0):
                wrong("minItems", f"{len(value)} items, and {schema['minItems']} are the least")
            if len(value) > schema.get("maxItems", len(value)):
                wrong("maxItems", f"{len(value)} items, and {schema['maxItems']} are the most")
            if "items" in schema:
                for at, item in enumerate(value):
                    also(schema["items"], f"{place}/items", item, f"{path}[{at}]")
        if isinstance(value, str):
            if len(value) < schema.get("minLength", 0):
                wrong("minLength", "the text is too short")
            if "pattern" in schema and re.search(schema["pattern"], value) is None:
                wrong("pattern", f"{short(value)} doesn't match {schema['pattern']}")
        if is_number(value):
            if value < schema.get("minimum", value):
                wrong("minimum", f"{value} is below {schema['minimum']}")
            if value > schema.get("maximum", value):
                wrong("maximum", f"{value} is above {schema['maximum']}")
            if "exclusiveMinimum" in schema and value <= schema["exclusiveMinimum"]:
                wrong("exclusiveMinimum", f"{value} is not above {schema['exclusiveMinimum']}")

        for at, inner in enumerate(schema.get("allOf", [])):
            also(inner, f"{place}/allOf/{at}", value, path)
        for word in ("oneOf", "anyOf"):
            if word not in schema:
                continue
            branches = [
                self._check(inner, f"{place}/{word}/{at}", value, path)
                for at, inner in enumerate(schema[word])
            ]
            fits = [seen for found, seen in branches if not found]
            if not fits:
                errors.extend(closest([found for found, _ in branches], value, path, word))
            elif word == "oneOf" and len(fits) > 1:
                wrong(word, f"{len(fits)} of the choices fit, and only one may")
            else:
                for seen in fits:
                    matched.update(seen)
        if "if" in schema:
            against, _ = self._check(schema["if"], f"{place}/if", value, path)
            word = "else" if against else "then"
            if word in schema:
                also(schema[word], f"{place}/{word}", value, path)
        if "not" in schema:
            against, _ = self._check(schema["not"], f"{place}/not", value, path)
            if not against:
                wrong("not", f"{short(value)} is just what it must not be")
        return errors, matched


def closest(branches, value, path, word):
    """Of the choices that all failed, the errors of the one meant: the one whose `kind` fits."""
    kind = f"{path}.kind"

    def meant(errors):
        return not any(at == kind or (at == path and failed == "type") for at, failed, _ in errors)

    likely = [errors for errors in branches if meant(errors)]
    if len(likely) == 1:
        return likely[0]
    if not likely and isinstance(value, dict) and "kind" in value:
        return [(kind, word, f"the schema has no kind {short(value['kind'])} here")]
    return [(path, word, f"{short(value)} fits none of the choices")]


def short(value):
    text = json.dumps(value, ensure_ascii=False)
    return text if len(text) <= 60 else text[:57] + "..."


# ---------------------------------------------------------------------------------------------
# Beyond the schema: vectors and curves

# How far a point may be from where it should be, in mm, and a direction from length 1.
CLOSE = 1e-4
EXACT = 1e-6
DIRECTIONS = {
    "direction", "normal", "axis", "x_axis", "y_axis", "z_axis", "pull", "start_direction",
    "second_direction", "slide_direction",
}


def is_vector(value, size=3):
    return isinstance(value, list) and len(value) == size and all(is_number(item) for item in value)


def add(a, b, factor=1.0):
    return [x + factor * y for x, y in zip(a, b)]


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]


def near(a, b, tolerance=CLOSE):
    return math.dist(a, b) <= tolerance


def walk(value, path="$"):
    """Every object inside `value`, itself included, with its path."""
    if isinstance(value, dict):
        yield path, value
        for key, inner in value.items():
            yield from walk(inner, f"{path}.{key}")
    elif isinstance(value, list):
        for at, inner in enumerate(value):
            yield from walk(inner, f"{path}[{at}]")


def spline_point(curve, t):
    """De Boor's algorithm. None for a spline whose knots don't run the full length."""
    degree, knots, poles = curve["degree"], curve["knots"], curve["poles"]
    if len(knots) != len(poles) + degree + 1:
        return None
    weights = curve.get("weights") or [1.0] * len(poles)
    span = degree
    while span < len(poles) - 1 and t >= knots[span + 1]:
        span += 1
    rows = [
        [weights[at] * part for part in poles[at]] + [weights[at]]
        for at in range(span - degree, span + 1)
    ]
    for level in range(1, degree + 1):
        for at in range(degree, level - 1, -1):
            low = knots[span - degree + at]
            high = knots[span + 1 + at - level]
            share = 0.0 if high == low else (t - low) / (high - low)
            rows[at] = add([(1 - share) * part for part in rows[at - 1]], rows[at], share)
    return [part / rows[degree][-1] for part in rows[degree][:-1]]


def curve_point(curve, t):
    """The point at `t` of a curve in a sketch or in the model, or None for a form not worked out."""
    kind = curve.get("kind")
    if kind == "line":
        return add(curve["start"], add(curve["end"], curve["start"], -1.0), t)
    if kind == "spline":
        return spline_point(curve, t)
    if kind not in ("circle", "arc", "ellipse"):
        return None
    if len(curve["center"]) == 2:
        turn = curve.get("major_angle", 0.0)
        x, y = [math.cos(turn), math.sin(turn)], [-math.sin(turn), math.cos(turn)]
    elif "x_axis" in curve:
        x, y = curve["x_axis"], cross(curve["axis"], curve["x_axis"])
    else:
        return None
    major = curve.get("major_radius", curve.get("radius"))
    minor = curve.get("minor_radius", curve.get("radius"))
    return add(add(curve["center"], x, major * math.cos(t)), y, minor * math.sin(t))


def signed_area(points):
    """Positive when the closed line through `points` runs counterclockwise."""
    pairs = zip(points, points[1:] + points[:1])
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in pairs) / 2


def boundary_problems(boundary, curves, path, turns_left):
    """What is wrong with one closed boundary. `turns_left`: it has to run counterclockwise."""
    problems, points = [], []
    for at, piece in enumerate(boundary):
        here = f"{path}[{at}]"
        curve = curves.get(piece["curve"])
        if curve is None:
            problems.append(f"{here}: the sketch has no curve {piece['curve']!r}")
            return problems
        if not piece["from"] < piece["to"]:
            problems.append(f"{here}: `from` is not below `to`")
        low, high = piece["from"], piece["to"]
        ends = (high, low) if piece["reversed"] else (low, high)
        for name, t in zip(("start", "end"), ends):
            found = curve_point(curve, t)
            if found is not None and not near(found, piece[name]):
                problems.append(f"{here}: `{name}` is {piece[name]}, and the curve is at {found} there")
        following = boundary[(at + 1) % len(boundary)]
        if not near(piece["end"], following["start"]):
            problems.append(f"{here}: the boundary is open: {piece['end']} is not {following['start']}")
        points.append(piece["start"])
        if curve["kind"] != "line":
            for part in range(1, 32):
                found = curve_point(curve, ends[0] + (ends[1] - ends[0]) * part / 32)
                if found is not None:
                    points.append(found)
    area = signed_area(points)
    if turns_left and area <= 0:
        problems.append(f"{path}: an outer boundary runs clockwise")
    if not turns_left and area >= 0:
        problems.append(f"{path}: a hole runs counterclockwise")
    return problems


def surface_distance(surface, point):
    """How far `point` is from a surface, or None for a form not worked out."""
    kind = surface.get("kind")
    if kind == "plane":
        return abs(dot(add(point, surface["origin"], -1.0), surface["normal"]))
    if kind == "sphere":
        return abs(math.dist(point, surface["center"]) - surface["radius"])
    if kind not in ("cylinder", "cone", "torus"):
        return None
    away = add(point, surface["center" if kind == "torus" else "origin"], -1.0)
    along = dot(away, surface["axis"])
    across = math.hypot(*add(away, surface["axis"], -along))
    if kind == "cylinder":
        return abs(across - surface["radius"])
    if kind == "torus":
        return abs(math.hypot(across - surface["major_radius"], along) - surface["minor_radius"])
    # Some formats widen a cone along its axis and some narrow it, so take the nearer one.
    slope = math.tan(surface["half_angle"]) * along
    return min(abs(across - abs(surface["radius"] + slope)), abs(across - abs(surface["radius"] - slope)))


def geometry_problems(document):
    """Directions of length 1, right-handed frames, and picks that agree with themselves."""
    problems = []
    for path, item in walk(document):
        for key in sorted(DIRECTIONS & set(item)):
            if is_vector(item[key]) and abs(math.hypot(*item[key]) - 1) > EXACT:
                problems.append(f"{path}.{key}: the length of {item[key]} is not 1")
        if all(is_vector(item.get(key)) for key in ("x_axis", "y_axis", "normal")):
            if not near(cross(item["x_axis"], item["y_axis"]), item["normal"], EXACT):
                problems.append(f"{path}: x_axis, y_axis, and normal are not right-handed")
        for key in ("x_axis", "second_direction"):
            if is_vector(item.get("axis")) and is_vector(item.get(key)):
                if abs(dot(item["axis"], item[key])) > EXACT:
                    problems.append(f"{path}: `{key}` is not square to `axis`")
        curve = item.get("curve")
        if isinstance(curve, dict) and "from" in item and "to" in item:
            if not item["from"] < item["to"]:
                problems.append(f"{path}: `from` is not below `to`")
            for name, t in (("start", item["from"]), ("end", item["to"])):
                found = curve_point(curve, t)
                if found is not None and name in item and not near(found, item[name]):
                    problems.append(f"{path}.{name}: {item[name]}, and the curve is at {found} there")
        surface = item.get("surface", item.get("lies_on"))
        if isinstance(surface, dict) and is_vector(item.get("point")):
            distance = surface_distance(surface, item["point"])
            if distance is not None and distance > CLOSE:
                problems.append(f"{path}.point: {item['point']} is not on the surface")
    return problems


# ---------------------------------------------------------------------------------------------
# Beyond the schema: the history


def ids_of(rows):
    return [row["id"] for row in rows]


def twice(names):
    return sorted({name for name in names if names.count(name) > 1})


def history_problems(history):
    """What is wrong with a history that its schema can't say."""
    problems = geometry_problems(history)
    steps, sketches = history["steps"], history["sketches"]
    spatial, rules = history.get("sketches_3d", []), history.get("sheet_rules", [])
    places = {step["id"]: at for at, step in enumerate(steps)}
    parameters = {row["id"]: row for row in history["parameters"]}
    by_sketch = {sketch["id"]: sketch for sketch in sketches}

    for name, rows in (
        ("steps", steps), ("sketches", sketches), ("sketches_3d", spatial), ("sheet_rules", rules),
        ("parameters", history["parameters"]), ("bodies", history["bodies"]),
    ):
        for found in twice(ids_of(rows)):
            problems.append(f"$.{name}: two entries have the id {found!r}")

    def known(path, name, among, what):
        if name not in among:
            problems.append(f"{path}: there is no {what} {name!r}")

    # State, and the numbers of the steps.
    unread = [step["id"] for step in steps if step["operation"]["kind"] == "unread"]
    state = "none" if not steps else "partial" if unread else "read"
    if history["state"] != state:
        problems.append(f"$.state: {history['state']!r}, and the steps say {state!r}")
    if (state == "none") != ("reason" in history):
        problems.append("$.reason: there is one exactly when there are no steps")
    numbers = [re.fullmatch(r"step-(\d+)", step["id"]) for step in steps]
    if any(numbers) and [found and int(found.group(1)) for found in numbers] != list(
        range(1, len(steps) + 1)
    ):
        problems.append("$.steps: the numbers of the steps are not in order")

    # Sizes, parameters, and rules, wherever they are.
    for path, item in walk(history):
        if "parameter" in item:
            known(path, item["parameter"], parameters, "parameter")
            value = parameters.get(item["parameter"], {}).get("value")
            if is_number(value) and is_number(item.get("value")):
                if not math.isclose(item["value"], item.get("factor", 1) * value, rel_tol=1e-9, abs_tol=1e-9):
                    problems.append(f"{path}: {item['value']} is not `factor` times {value}")
        if "rule" in item:
            known(path, item["rule"], ids_of(rules), "sheet rule")
    for at, row in enumerate(history["parameters"]):
        for name in row.get("reads", []):
            known(f"$.parameters[{at}].reads", name, parameters, "parameter")
    for name, rows in (
        ("parameters", history["parameters"]), ("sketches", sketches), ("sketches_3d", spatial),
        ("bodies", history["bodies"]),
    ):
        for at, row in enumerate(rows):
            if "step" in row:
                known(f"$.{name}[{at}].step", row["step"], places, "step")
    for at, row in enumerate(history["notes"]):
        for name in row.get("steps", []):
            known(f"$.notes[{at}].steps", name, places, "step")

    # Sketches: a constraint and a role name a curve of the same sketch.
    for name, rows in (("sketches", sketches), ("sketches_3d", spatial)):
        for at, sketch in enumerate(rows):
            path = f"$.{name}[{at}]"
            curves = ids_of(sketch["curves"])
            for found in twice(curves) + twice(ids_of(sketch["constraints"])):
                problems.append(f"{path}: two entries have the id {found!r}")
            for part in ("curves", "constraints"):
                for inner, item in walk(sketch[part], f"{path}.{part}"):
                    if isinstance(item.get("curve"), str):
                        known(inner, item["curve"], curves, "curve")

    bodies = set(ids_of(history["bodies"]))
    for step in steps:
        bodies.update(step.get("makes", []), step.get("bodies_before", []))
    for path, item in walk(history):
        if "surface" in item and item.get("body") is not None:
            known(path, item["body"], bodies, "body")
    for at, step in enumerate(steps):
        problems += step_problems(history, at, places, parameters, by_sketch, ids_of(spatial), bodies)
    return problems


def step_problems(history, at, places, parameters, sketches, spatial, bodies):
    """One step: it names what is there, and only steps before it."""
    problems = []
    steps = history["steps"]
    step, top = steps[at], f"$.steps[{at}]"

    def known(path, name, among, what):
        if name not in among:
            problems.append(f"{path}: there is no {what} {name!r}")

    def earlier(path, name, kind=None):
        if name not in places:
            problems.append(f"{path}: there is no step {name!r}")
        elif places[name] >= at:
            problems.append(f"{path}: {name!r} is not an earlier step")
        elif kind and steps[places[name]]["operation"]["kind"] != kind:
            problems.append(f"{path}: {name!r} is not a {kind} step")

    for name in step.get("uses", []):
        earlier(f"{top}.uses", name)
    for name in step.get("uses_parameters", []):
        known(f"{top}.uses_parameters", name, parameters, "parameter")
    if "part_of" in step:
        # The sketches of a step come right before it.
        owner = next((row["id"] for row in steps[at + 1:] if row.get("part_of") != step["part_of"]), None)
        if owner != step["part_of"]:
            problems.append(f"{top}.part_of: {step['part_of']!r} is not the step right after it")

    before = set(step["bodies_before"]) if "bodies_before" in step else bodies
    for path, item in walk(step["operation"], f"{top}.operation"):
        kind = item.get("kind")
        if item.get("stated") == "listed":
            if not item.get("ids"):
                problems.append(f"{path}: `listed` with no ids")
            for name in item.get("ids", []):
                known(path, name, before, "body before the step")
        elif "stated" in item and "ids" in item:
            problems.append(f"{path}: ids without `listed`")
        # A pattern or mirror has a `result` too, and it names no bodies.
        if "result" in item and "repeats" not in item and (item["result"] == "new_body") == ("bodies" in item):
            problems.append(f"{path}: `bodies` is there exactly when the result is not `new_body`")
        if "surface" in item and item.get("body") in bodies:
            known(path, item["body"], before, "body before the step")
        if "sketch" in item:
            if kind == "sketch_3d":
                known(path, item["sketch"], spatial, "3D sketch")
            else:
                known(path, item["sketch"], sketches, "sketch")
            sketch = sketches.get(item["sketch"])
            if sketch is not None:
                problems += profile_problems(item, sketch, path)
                if "step" in sketch and kind != "sketch":
                    earlier(path, sketch["step"])
        if "repeats" in item:
            repeats = item["repeats"]
            for name in repeats.get("steps", []):
                earlier(f"{path}.repeats", name)
            for name in repeats.get("bodies", []):
                known(f"{path}.repeats", name, before, "body before the step")
            if ("copies" in item) != (repeats["kind"] == "steps"):
                problems.append(f"{path}: `copies` is there exactly when steps are repeated")
        for name in ("plate", "bend"):
            if name in item:
                earlier(f"{path}.{name}", item[name], {"plate": "sheet_attached_plate"}.get(name))
        if kind == "plane" and "step" in item:
            earlier(f"{path}.step", item["step"], "plane")
        if kind == "table":
            for name in item["parameters"]:
                known(f"{path}.parameters", name, parameters, "parameter")
            for row in item["rows"]:
                if len(row["values"]) != len(item["parameters"]):
                    problems.append(f"{path}.rows: a row needs one value for each parameter")
        problems += count_problems(item, path)
    return problems


def profile_problems(item, sketch, path):
    """The curves and boundaries a profile, path, or tool takes from its sketch."""
    problems = []
    curves = {curve["id"]: curve for curve in sketch["curves"]}
    for name in item.get("curves", []):
        if name not in curves:
            problems.append(f"{path}: the sketch has no curve {name!r}")
    for at, area in enumerate(item.get("areas", [])):
        problems += boundary_problems(area["outer"], curves, f"{path}.areas[{at}].outer", True)
        for inner, hole in enumerate(area["holes"]):
            problems += boundary_problems(hole, curves, f"{path}.areas[{at}].holes[{inner}]", False)
    for at, boundary in enumerate(item.get("boundaries", [])):
        problems += boundary_problems(boundary, curves, f"{path}.boundaries[{at}]", True)
    return problems


def count_problems(item, path):
    """Numbers in one object that follow from each other."""
    problems = []

    def equal(found, wanted, what):
        if not math.isclose(found, wanted, rel_tol=1e-9, abs_tol=1e-9):
            problems.append(f"{path}: {what} is {found}, and {wanted} follows from the rest")

    if {"pitch", "height", "turns"} <= set(item):
        equal(item["height"]["value"], item["pitch"]["value"] * item["turns"]["value"], "`height`")
        if len(set(item.get("stated", []))) != 2:
            problems.append(f"{path}.stated: it names two different sizes")
    if "start_direction" in item and isinstance(item.get("axis"), dict):
        if abs(dot(item["start_direction"], item["axis"]["direction"])) > EXACT:
            problems.append(f"{path}.start_direction: it is not square to the axis")
    count = item.get("count")
    spacing = item.get("spacing")
    if isinstance(count, dict) and isinstance(spacing, dict):
        if "from" in item:
            equal(count["value"], item["to"] - item["from"] + 1, "`count`")
        if spacing["kind"] == "gaps":
            equal(count["value"], len(spacing["gaps"]) + 1, "`count`")
        if spacing["kind"] == "pitch_and_span":
            equal(count["value"], 1 + spacing["span"]["value"] / spacing["pitch"]["value"], "`count`")
        if item.get("symmetric") and count["value"] % 2 == 0:
            problems.append(f"{path}: a symmetric run has an odd count")
    if len(item.get("arms", [])) == 2:
        first, second = item["arms"]
        if first["from"] != 0 or second["to"] != 0:
            problems.append(f"{path}.arms: the first arm goes along the run, and the second against it")
    for row in item.get("skipped", []):
        if not any(row):
            problems.append(f"{path}.skipped: the original can't be left out")
        if "runs" in item and len(row) != len(item["runs"]):
            problems.append(f"{path}.skipped: {row} needs one step for each run")
    if "inner_diameter" in item:
        if item["inner_diameter"]["value"] >= item["diameter"]["value"]:
            problems.append(f"{path}: the inner diameter is not below the outer one")
    return problems


def manifest_problems(folder):
    """The manifest agrees with the files beside it."""
    manifest = read(folder / "manifest.json")
    history = read(folder / "history.json")
    problems = []

    def equal(name, found, wanted):
        if found != wanted:
            problems.append(f"{name}: {found!r}, and the files beside it say {wanted!r}")

    unread = sum(step["operation"]["kind"] == "unread" for step in history["steps"])
    equal("schema", manifest.get("schema"), "dutchman.handover/1")
    equal("history", manifest.get("history"), "history.json")
    equal("name", manifest.get("name"), history["source"]["name"])
    equal("source", manifest.get("source"), {"format": history["source"]["format"]})
    equal("units", manifest.get("units"), history["units"])
    equal("steps", manifest.get("steps"), {"total": len(history["steps"]), "unread": unread})
    equal("shape_missing", "shape_missing" in manifest, manifest.get("shape") is None)
    is_assembly = (folder / "assembly.json").exists()
    equal("kind", manifest.get("kind"), "assembly" if is_assembly else None)
    if is_assembly:
        assembly = read(folder / "assembly.json")
        equal("assembly", manifest.get("assembly"), "assembly.json")
        for name in ("parts", "instances"):
            rows = assembly[name]
            missing = sum(row["state"] == "unread" for row in rows)
            equal(name, manifest.get(name), {"total": len(rows), "unread": missing})
    return problems


# ---------------------------------------------------------------------------------------------
# Beyond the schema: the assembly

FREE_MOTIONS = {
    "rigid": set(), "revolute": {"turn"}, "slider": {"slide"}, "cylindrical": {"turn", "slide"},
    "pin_slot": {"turn", "slide"}, "planar": {"turn", "shift"}, "ball": set(),
}


def follow(folder, ids):
    """Whether a path of instance ids leads somewhere, through the folders of sub-assemblies."""
    for at, name in enumerate(ids):
        if not (folder / "assembly.json").exists():
            return False
        assembly = read(folder / "assembly.json")
        found = [row for row in assembly["instances"] if row["id"] == name]
        if len(found) != 1:
            return False
        part = next((row for row in assembly["parts"] if row["id"] == found[0]["part"]), None)
        if at + 1 < len(ids):
            if part is None or part["folder"] is None:
                return False
            folder = folder / part["folder"]
    return True


def assembly_problems(folder):
    """What is wrong with an assembly.json that its schema can't say."""
    assembly = read(folder / "assembly.json")
    problems = geometry_problems(assembly)
    parts = {row["id"]: row for row in assembly["parts"]}
    joints = assembly.get("joint_list", [])
    for name in ("parts", "instances", "joint_list"):
        for found in twice(ids_of(assembly.get(name, []))):
            problems.append(f"$.{name}: two entries have the id {found!r}")
    if assembly["own_part"] is not None and assembly["own_part"] not in parts:
        problems.append(f"$.own_part: there is no part {assembly['own_part']!r}")

    for at, part in enumerate(assembly["parts"]):
        path = f"$.parts[{at}]"
        if (part["state"] == "unread") != (part["folder"] is None) or (part["folder"] is None) != ("reason" in part):
            problems.append(f"{path}: an unread part has a reason and no folder, and no other part")
        if part["folder"] is not None:
            inner = folder / part["folder"]
            if not (inner / "manifest.json").exists():
                problems.append(f"{path}.folder: there is no {part['folder']}/manifest.json")
                continue
            if read(inner / "manifest.json").get("steps") != part.get("steps"):
                problems.append(f"{path}.steps: the part's own manifest counts others")
            if (part["kind"] == "assembly") != (inner / "assembly.json").exists():
                problems.append(f"{path}.kind: a sub-assembly has an assembly.json, and a part has none")

    for at, instance in enumerate(assembly["instances"]):
        path = f"$.instances[{at}]"
        if instance["part"] is not None and instance["part"] not in parts:
            problems.append(f"{path}: there is no part {instance['part']!r}")
        placement = instance.get("placement")
        placed = instance["state"] == "placed"
        if placed != (placement is not None) or placed == ("reason" in instance):
            problems.append(f"{path}: a placed instance has a placement, and an unread one a reason")
        if placement is not None:
            side = -1.0 if instance.get("mirrored") else 1.0
            wanted = [side * part for part in cross(placement["x_axis"], placement["y_axis"])]
            if not near(wanted, placement["z_axis"], EXACT):
                problems.append(f"{path}.placement: the axes are not {'left' if side < 0 else 'right'}-handed")

    if assembly["joints_in_source"] != len(joints):
        problems.append("$.joints_in_source: it is the length of joint_list")
    if (assembly["joints"] == "in_joint_list") != bool(joints):
        problems.append("$.joints: it says whether joint_list has joints")
    for name in ("held", "grounded"):
        for ids in assembly.get(name, []):
            if not follow(folder, ids):
                problems.append(f"$.{name}: {ids} leads to no instance")
    if assembly.get("held_in_source", len(assembly["held"])) < len(assembly["held"]):
        problems.append("$.held_in_source: fewer than `held` has")
    for at, joint in enumerate(joints):
        problems += joint_problems(joint, folder, f"$.joint_list[{at}]")
    return problems


def joint_problems(joint, folder, path):
    problems = []
    sides = [joint[side] for side in ("first", "second") if side in joint]
    for side in sides:
        if not follow(folder, side["instance"]):
            problems.append(f"{path}: {side['instance']} leads to no instance")
    for name, limits in joint.get("limits", {}).items():
        if limits.get("min", -math.inf) > limits.get("max", math.inf):
            problems.append(f"{path}.limits.{name}: `min` is above `max`")
    if joint["state"] != "described" or joint["type"] not in FREE_MOTIONS:
        return problems
    free, position = FREE_MOTIONS[joint["type"]], joint["position"]
    if ("slide_direction" in joint) != (joint["type"] == "pin_slot"):
        problems.append(f"{path}.slide_direction: only a pin_slot has one, and it always does")
        return problems
    if set(joint["limits"]) - free:
        problems.append(f"{path}.limits: a {joint['type']} joint has no such motion")
    first, second = (side["frame"] for side in sides)
    axis, across = first["axis"], first["second_direction"]
    # Dutchman leaves such a joint unread, even one that is switched off.
    if "slide" in joint["limits"] and dot(axis, second["axis"]) > 0:
        problems.append(f"{path}: a joint with slide limits has axes that face each other")
    apart = add(second["origin"], first["origin"], -1.0)
    # A joint that is switched off holds nothing, so its parts may be anywhere.
    if position is not None or joint["suppressed"] is not True:
        problems += held_problems(joint, axis, second["axis"], apart, path)
    if position is None:
        if free and joint["suppressed"] is not True:
            problems.append(f"{path}.position: it says where {sorted(free)} is")
        return problems
    if set(position) != free:
        problems.append(f"{path}.position: a {joint['type']} joint has {sorted(free)}")
        return problems

    for name, limits in joint["limits"].items():
        if name in position:
            tolerance = CLOSE if name == "slide" else EXACT
            low, high = limits.get("min", -math.inf), limits.get("max", math.inf)
            if not low - tolerance <= position[name] <= high + tolerance:
                problems.append(f"{path}.position.{name}: {position[name]} is outside its limits")

    # The position follows from the two frames.
    if "turn" in free:
        turn = math.atan2(dot(cross(across, second["second_direction"]), axis), dot(across, second["second_direction"]))
        if abs(math.remainder(turn - position["turn"], math.tau)) > EXACT:
            problems.append(f"{path}.position.turn: the frames are turned by {turn}")
    if "slide" in free:
        slide = dot(apart, joint.get("slide_direction", axis))
        if abs(slide - position["slide"]) > CLOSE:
            problems.append(f"{path}.position.slide: the frames are {slide} apart")
    if "shift" in free:
        shift = [dot(apart, across), dot(apart, cross(axis, across))]
        if not near(shift, position["shift"]):
            problems.append(f"{path}.position.shift: the frames are {shift} apart")
    return problems


def held_problems(joint, axis, other_axis, apart, path):
    """Whether the frames are where the joint holds them. A rigid joint, a pin_slot, and a planar
    joint can state an offset that the file doesn't repeat, so that part can't be checked."""
    if joint["type"] == "ball":
        return [] if math.hypot(*apart) <= CLOSE else [f"{path}: the centers of a ball joint are apart"]
    problems = []
    if math.hypot(*cross(axis, other_axis)) > EXACT:
        problems.append(f"{path}: the two axes are not parallel")
    if joint["type"] in ("revolute", "slider", "cylindrical"):
        if math.hypot(*add(apart, axis, -dot(apart, axis))) > CLOSE:
            problems.append(f"{path}: the second frame is not on the first one's axis")
    if joint["type"] == "pin_slot":
        if abs(dot(apart, cross(axis, joint["slide_direction"]))) > CLOSE:
            problems.append(f"{path}: the pin is beside its slot")
    return problems


# ---------------------------------------------------------------------------------------------
# The example with kinds we don't know


def is_future(value):
    return isinstance(value, str) and value.startswith(FUTURE)


def as_an_older_reader(history):
    """What a reader makes of kinds it doesn't know: the step, curve, or constraint is unread."""
    history = copy.deepcopy(history)

    def unread(kind):
        return {"kind": "unread", "source_kind": kind, "reason": f"we don't know the kind {kind}"}

    for step in history["steps"]:
        unknown = [item["kind"] for _, item in walk(step["operation"]) if is_future(item.get("kind"))]
        if unknown:
            step["operation"] = unread(unknown[0])
    for sketch in history["sketches"] + history.get("sketches_3d", []):
        for item in sketch["curves"] + sketch["constraints"]:
            if is_future(item["kind"]):
                item.update(unread(item["kind"]))
    return history


# ---------------------------------------------------------------------------------------------
# A small history to break

SQUARE = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]


def small_history():
    """A square with a round hole, extruded by 10, whose upper front edge is rounded."""
    corners = list(zip(SQUARE, SQUARE[1:] + SQUARE[:1]))
    lines = [
        {"id": f"c{at}", "construction": False, "kind": "line", "start": start, "end": end}
        for at, (start, end) in enumerate(corners)
    ]
    circle = {"id": "hole", "construction": False, "kind": "circle", "center": [10.0, 10.0], "radius": 5.0}
    outer = [
        {"curve": f"c{at}", "from": 0.0, "to": 1.0, "reversed": False, "start": start, "end": end}
        for at, (start, end) in enumerate(corners)
    ]
    hole = {"curve": "hole", "from": 0.0, "to": math.tau, "reversed": True, "start": [15.0, 10.0], "end": [15.0, 10.0]}
    frame = {"origin": [0.0, 0.0, 0.0], "x_axis": [1.0, 0.0, 0.0], "y_axis": [0.0, 1.0, 0.0], "normal": [0.0, 0.0, 1.0]}
    step = {"suppressed": False, "rolled_back": False}
    return {
        "schema": "dutchman.history/1",
        "source": {"format": "handwritten_example", "name": "small"},
        "units": {"length": "mm", "angle": "rad"},
        "state": "read",
        "parameters": [{"id": "height", "name": "height", "value": 5.0, "unit": "mm"}],
        "sketches": [{"id": "sketch", "step": "step-1", "plane": frame, "curves": lines + [circle], "constraints": [
            {"id": "k1", "kind": "horizontal", "on": [{"curve": "c0"}]}]}],
        "steps": [
            {"id": "step-1", "name": "Sketch", **step, "operation": {"kind": "sketch", "sketch": "sketch"}},
            {"id": "step-2", "name": "Block", **step, "uses": ["step-1"], "makes": ["body"], "operation": {
                "kind": "extrude",
                "profile": {"kind": "areas", "sketch": "sketch", "areas": [{"outer": outer, "holes": [[hole]]}]},
                "direction": [0.0, 0.0, 1.0],
                "start": {"kind": "profile"},
                "first": {"kind": "distance", "distance": {"value": 10.0, "unit": "mm", "parameter": "height", "factor": 2}},
                "effect": {"result": "new_body"}}},
            {"id": "step-3", "name": "Fillet", **step, "bodies_before": ["body"], "operation": {
                "kind": "fillet",
                "sets": [{"along_tangent_edges": False, "size": {"kind": "radius", "radius": {"value": 1.0, "unit": "mm"}},
                          "edges": [{"of": "edge", "known": "stored", "id": "edge", "edge": {
                              "start": [0.0, 0.0, 10.0], "end": [20.0, 0.0, 10.0], "from": 0.0, "to": 1.0,
                              "curve": {"kind": "line", "start": [0.0, 0.0, 10.0], "end": [20.0, 0.0, 10.0]},
                              "faces": [{"id": "front", "body": "body", "point": [10.0, 0.0, 5.0], "point_on": "inside",
                                         "surface": {"kind": "plane", "origin": [0.0, 0.0, 0.0], "normal": [0.0, -1.0, 0.0]}}]}}]}]}},
        ],
        "bodies": [{"id": "body", "kind": "solid", "step": "step-2"}],
        "notes": [],
    }


# Each way to break the small history, and a word the answer has to have.
BREAKS = {
    "a parameter that isn't there": (
        lambda h: h["steps"][1]["operation"]["first"]["distance"].update(parameter="width"), "no parameter 'width'"),
    "a factor that doesn't fit": (
        lambda h: h["steps"][1]["operation"]["first"]["distance"].update(factor=3), "is not `factor` times"),
    "a later step": (lambda h: h["steps"][1].update(uses=["step-3"]), "is not an earlier step"),
    "a step that isn't there": (lambda h: h["steps"][1].update(uses=["step-9"]), "no step 'step-9'"),
    "steps out of order": (lambda h: h["steps"].reverse(), "not in order"),
    "an owner that doesn't follow": (lambda h: h["steps"][0].update(part_of="step-3"), "not the step right after it"),
    "a sketch that isn't there": (
        lambda h: h["steps"][1]["operation"]["profile"].update(sketch="other"), "no sketch 'other'"),
    "a constraint on a curve that isn't there": (
        lambda h: h["sketches"][0]["constraints"][0].update(on=[{"curve": "c9"}]), "no curve 'c9'"),
    "a body that isn't there": (
        lambda h: h["steps"][1]["operation"].update(effect={"result": "join", "bodies": {"stated": "listed", "ids": ["x"]}}),
        "no body before the step 'x'"),
    "a pick on a body that isn't there yet": (
        lambda h: h["steps"][2].update(bodies_before=[]), "no body before the step 'body'"),
    "a result without its bodies": (
        lambda h: h["steps"][1]["operation"].update(effect={"result": "cut"}), "exactly when the result"),
    "an id twice": (lambda h: h["bodies"].append(dict(h["bodies"][0])), "two entries have the id 'body'"),
    "a long direction": (lambda h: h["steps"][1]["operation"].update(direction=[0.0, 0.0, 2.0]), "is not 1"),
    "a left-handed sketch": (lambda h: h["sketches"][0]["plane"].update(normal=[0.0, 0.0, -1.0]), "not right-handed"),
    "an open boundary": (lambda h: outer_of(h).pop(), "the boundary is open"),
    "a clockwise outer boundary": (lambda h: turn_around(outer_of(h)), "runs clockwise"),
    "a counterclockwise hole": (
        lambda h: turn_around(h["steps"][1]["operation"]["profile"]["areas"][0]["holes"][0]), "runs counterclockwise"),
    "a piece that leaves its curve": (lambda h: outer_of(h)[0].update(to=0.5), "the curve is at"),
    "a piece that runs backward": (lambda h: outer_of(h)[0].update({"from": 1.0, "to": 0.0}), "`from` is not below"),
    "an edge that ends elsewhere": (
        lambda h: h["steps"][2]["operation"]["sets"][0]["edges"][0]["edge"].update(end=[0.0, 0.0, 0.0]), "the curve is at"),
    "a point beside its face": (
        lambda h: h["steps"][2]["operation"]["sets"][0]["edges"][0]["edge"]["faces"][0].update(point=[10.0, 3.0, 5.0]),
        "not on the surface"),
    "a state that doesn't fit": (lambda h: h.update(state="partial"), "the steps say 'read'"),
}


# Each way to break a joint of the assembly example, by the joint's type.
JOINT_BREAKS = {
    "slide limits and axes that point the same way": (
        "slider", lambda j: j["second"]["frame"].update(axis=list(j["first"]["frame"]["axis"])), "face each other"),
    "a slide past its limits": ("slider", lambda j: j["limits"]["slide"].update(max=10.0), "outside its limits"),
    "a turn before its limits": ("revolute", lambda j: j["limits"]["turn"].update(min=2.0), "outside its limits"),
    "limits the wrong way round": ("cylindrical", lambda j: j["limits"]["slide"].update(min=30.0), "is above `max`"),
    "axes that cross": (
        "revolute", lambda j: j["second"]["frame"].update(axis=[1.0, 0.0, 0.0]), "not parallel"),
    "a hinge beside its axis": ("revolute", lambda j: moved(j, [0.0, 2.0, 0.0]), "not on the first one's axis"),
    "a slider beside its axis": ("slider", lambda j: moved(j, [0.0, 2.0, 0.0]), "not on the first one's axis"),
    "a pin beside its slot": ("pin_slot", lambda j: moved(j, [0.0, 2.0, 0.0]), "beside its slot"),
    "a ball beside its center": ("ball", lambda j: moved(j, [0.0, 0.0, 2.0]), "are apart"),
    "a limit on a motion that isn't free": (
        "revolute", lambda j: j["limits"].update(slide={"min": 0.0}), "no such motion"),
}


def moved(joint, by):
    frame = joint["second"]["frame"]
    frame["origin"] = add(frame["origin"], by)


def outer_of(history):
    return history["steps"][1]["operation"]["profile"]["areas"][0]["outer"]


def turn_around(boundary):
    boundary.reverse()
    for piece in boundary:
        piece["reversed"] = not piece["reversed"]
        piece["start"], piece["end"] = piece["end"], piece["start"]


# ---------------------------------------------------------------------------------------------


class SchemaChecker(unittest.TestCase):
    """The checker itself, on small schemas."""

    def problems(self, schema, value):
        return Schema(schema).check(value)[0]

    def test_an_unknown_word_fails_wherever_it_is(self):
        for schema in (
            {"additionalProperties": False},
            {"$defs": {"a": {"uniqueItems": True}}},
            {"properties": {"a": {"items": {"format": "date"}}}},
            {"oneOf": [{"type": "null"}, {"multipleOf": 2}]},
            {"if": {"dependentSchemas": {}}},
            {"type": "decimal"},
            {"$ref": "other.json#/$defs/a"},
            {"$ref": "#/$defs/missing"},
            {"items": True},
        ):
            with self.subTest(schema=schema), self.assertRaises(UnknownSchemaWord):
                Schema(schema)

    def test_each_word_is_applied(self):
        choice = {"oneOf": [
            {"properties": {"kind": {"const": "a"}, "x": {"type": "number"}}, "required": ["kind", "x"]},
            {"properties": {"kind": {"const": "b"}}, "required": ["kind"]},
        ]}
        when = {"if": {"required": ["a"]}, "then": {"required": ["b"]}, "else": {"required": ["c"]}}
        for schema, good, bad in (
            ({"type": "integer"}, [1, 1.0], [1.5, True, "1", None]),
            ({"type": "number"}, [1, 1.5], [True, "1"]),
            ({"type": ["boolean", "null"]}, [True, None], [0, "true"]),
            ({"const": True}, [True], [1, "true"]),
            ({"enum": ["a", None]}, ["a", None], ["b", False]),
            ({"required": ["a"]}, [{"a": 1}, 5], [{}]),
            ({"properties": {"a": {"type": "string"}}}, [{}, {"a": "x"}, {"b": 1}], [{"a": 1}]),
            ({"minProperties": 1}, [{"a": 1}], [{}]),
            ({"dependentRequired": {"a": ["b"]}}, [{}, {"b": 1}, {"a": 1, "b": 1}], [{"a": 1}]),
            ({"properties": {"a": {"type": "string"}}, "additionalProperties": {"type": "number"}},
             [{}, {"a": "x", "b": 1}], [{"a": "x", "b": "y"}, {"b": None}]),
            ({"items": {"type": "string"}, "minItems": 1, "maxItems": 2}, [["a"]], [[], ["a", "b", "c"], [1]]),
            ({"minLength": 1, "pattern": "^#[0-9]+$"}, ["#12"], ["", "12"]),
            ({"minimum": 0, "maximum": 1}, [0, 1], [-1, 2]),
            ({"exclusiveMinimum": 0}, [0.1], [0]),
            ({"allOf": [{"minimum": 0}, {"maximum": 1}]}, [0.5], [-1, 2]),
            ({"anyOf": [{"required": ["a"]}, {"required": ["b"]}]}, [{"a": 1}, {"a": 1, "b": 1}], [{}]),
            ({"not": {"const": "a"}}, ["b"], ["a"]),
            ({"$defs": {"n": {"type": "number"}}, "$ref": "#/$defs/n", "minimum": 1}, [1], [0, "1"]),
            (choice, [{"kind": "a", "x": 1}, {"kind": "b"}], [{"kind": "a"}, {"kind": "c"}, {"x": 1}]),
            ({"oneOf": [{"minimum": 0}, {"maximum": 1}]}, [-1, 2], [0.5]),
            (when, [{"a": 1, "b": 1}, {"c": 1}], [{"a": 1}, {}]),
        ):
            for value in good:
                with self.subTest(schema=schema, good=value):
                    self.assertEqual(self.problems(schema, value), [])
            for value in bad:
                with self.subTest(schema=schema, bad=value):
                    self.assertNotEqual(self.problems(schema, value), [])

    def test_a_failed_choice_names_the_field_that_is_wrong(self):
        schema = Schema(read(SCHEMAS / "dutchman.history-1.schema.json"))
        history = small_history()
        del history["steps"][1]["operation"]["first"]["distance"]["unit"]
        self.assertEqual(schema.check(history)[0], ["$.steps[1].operation.first.distance: `unit` is missing"])
        history = small_history()
        history["steps"][1]["operation"]["kind"] = "future_extrude"
        self.assertEqual(len(schema.check(history)[0]), 1)
        self.assertIn("$.steps[1].operation.kind", schema.check(history)[0][0])

    def test_json_that_is_not_json_is_refused(self):
        for text in ('{"a": NaN}', '{"a": 1, "a": 2}', '[1, Infinity]'):
            with self.subTest(text=text), self.assertRaises(ValueError):
                read_text(text)


class BeyondTheSchema(unittest.TestCase):
    """Each check beyond the schema catches what it is for."""

    def test_the_small_history_is_fine(self):
        schema = Schema(read(SCHEMAS / "dutchman.history-1.schema.json"))
        self.assertEqual(schema.check(small_history())[0], [])
        self.assertEqual(history_problems(small_history()), [])

    def test_each_break_is_found(self):
        for name, (change, answer) in BREAKS.items():
            with self.subTest(name):
                history = small_history()
                change(history)
                problems = history_problems(history)
                self.assertTrue(any(answer in problem for problem in problems), problems)

    def test_a_joint_position_follows_from_its_frames(self):
        folder = EXAMPLES / ASSEMBLY_NULLS
        joints = read(folder / "assembly.json")["joint_list"]
        for joint in joints:
            for name, value in (joint.get("position") or {}).items():
                with self.subTest(joint=joint["name"], motion=name):
                    changed = copy.deepcopy(joint)
                    changed["position"][name] = [part + 1 for part in value] if isinstance(value, list) else value + 1
                    self.assertNotEqual(joint_problems(changed, folder, "$"), [])

    def test_each_broken_joint_is_found(self):
        folder = EXAMPLES / ASSEMBLY_NULLS
        joints = read(folder / "assembly.json")["joint_list"]
        for name, (kind, change, answer) in JOINT_BREAKS.items():
            with self.subTest(name):
                joint = copy.deepcopy(next(row for row in joints if row["type"] == kind))
                self.assertEqual(joint_problems(joint, folder, "$"), [])
                change(joint)
                problems = joint_problems(joint, folder, "$")
                self.assertTrue(any(answer in problem for problem in problems), problems)

    def test_a_joint_that_is_switched_off_holds_nothing(self):
        folder = EXAMPLES / ASSEMBLY_NULLS
        joints = read(folder / "assembly.json")["joint_list"]
        joint = copy.deepcopy(next(row for row in joints if row["suppressed"] is True))
        moved(joint, [5.0, 5.0, 5.0])
        self.assertEqual(joint_problems(joint, folder, "$"), [])
        joint["suppressed"] = False
        self.assertNotEqual(joint_problems(joint, folder, "$"), [])


class Examples(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.history_schema = Schema(read(SCHEMAS / "dutchman.history-1.schema.json"))
        cls.assembly_schema = Schema(read(SCHEMAS / "dutchman.assembly-1.schema.json"))
        cls.histories = sorted(EXAMPLES.rglob("history.json"))
        cls.assemblies = sorted(EXAMPLES.rglob("assembly.json"))

    @staticmethod
    def top(path):
        """The example a file belongs to: the folder right under module-history."""
        return path.relative_to(EXAMPLES).parts[0]

    def matched(self, schema, paths):
        found = set()
        for path in paths:
            found |= schema.check(read(path))[1]
        return found

    def test_every_folder_is_complete(self):
        self.assertTrue(self.histories)
        self.assertTrue(self.assemblies)
        for folder in sorted(path for path in EXAMPLES.iterdir() if path.is_dir()):
            with self.subTest(folder.name):
                self.assertTrue((folder / "history.json").is_file())
        for path in self.histories:
            with self.subTest(path.relative_to(EXAMPLES).as_posix()):
                self.assertEqual(manifest_problems(path.parent), [])

    def test_every_history_follows_the_schema(self):
        for path in self.histories:
            if self.top(path) != UNKNOWN_KINDS:
                with self.subTest(path.relative_to(EXAMPLES).as_posix()):
                    self.assertEqual(self.history_schema.check(read(path))[0], [])

    def test_every_history_holds_together(self):
        for path in self.histories:
            with self.subTest(path.relative_to(EXAMPLES).as_posix()):
                self.assertEqual(history_problems(read(path)), [])

    def test_every_assembly_follows_the_schema_and_holds_together(self):
        for path in self.assemblies:
            with self.subTest(path.relative_to(EXAMPLES).as_posix()):
                self.assertEqual(self.assembly_schema.check(read(path))[0], [])
                self.assertEqual(assembly_problems(path.parent), [])

    def test_every_kind_has_an_example(self):
        for schema, paths in ((self.history_schema, self.histories), (self.assembly_schema, self.assemblies)):
            kinds = schema.kinds()
            self.assertTrue(kinds)
            missing = sorted(f"{value} ({place})" for place, value in kinds - self.matched(schema, paths))
            self.assertEqual(
                missing, [],
                "these kinds have no example. Add each one to a folder in docs/examples/module-history "
                "that says it is written by hand.",
            )

    def test_null_is_everywhere_it_can_be(self):
        for schema, folder, name in (
            (self.history_schema, HISTORY_NULLS, "history.json"),
            (self.assembly_schema, ASSEMBLY_NULLS, "assembly.json"),
        ):
            with self.subTest(folder):
                matched = self.matched(schema, [EXAMPLES / folder / name])
                found = {place for place, value in matched if value is None}
                self.assertEqual(sorted(schema.nulls() - found), [], f"no null there in {folder}/{name}")

    def test_the_unknown_kinds_are_the_only_thing_wrong_with_their_example(self):
        history = read(EXAMPLES / UNKNOWN_KINDS / "history.json")
        problems = self.history_schema.check(history)[0]
        self.assertTrue(problems)
        for problem in problems:
            self.assertIn(FUTURE, problem)
        older = as_an_older_reader(history)
        self.assertEqual(self.history_schema.check(older)[0], [])
        before = [step["operation"] for step in history["steps"]]
        after = [step["operation"] for step in older["steps"]]
        self.assertTrue(any(a == b for a, b in zip(before, after)), "a known step should stay as it is")

    def test_made_up_examples_say_so(self):
        for path in self.histories:
            if self.top(path) in EXPORTED | MADE_UP_WITHOUT_A_NOTE:
                continue
            with self.subTest(path.relative_to(EXAMPLES).as_posix()):
                history = read(path)
                manifest = read(path.parent / "manifest.json")
                self.assertIn(BY_HAND, [note.get("code") for note in history["notes"]])
                self.assertEqual(history["source"]["format"], "handwritten_example")
                self.assertEqual(manifest["dutchman"], "0.0.0")
                self.assertIsNone(manifest["shape"])

    def test_the_readme_lists_every_example(self):
        readme = (EXAMPLES / "README.md").read_text(encoding="utf-8")
        for folder in sorted(path.name for path in EXAMPLES.iterdir() if path.is_dir()):
            with self.subTest(folder):
                self.assertIn(f"({folder}/", readme)


if __name__ == "__main__":
    unittest.main()
