#!/usr/bin/env python3
"""Run a folder of Dutchman's FreeCAD rebuild macros, one FreeCAD process for each.

    python3 scripts/freecad-batch.py coverage/scripts/freecad

Each macro runs unchanged, in a new FreeCAD without its window, under a time limit that ends
everything it started. It leaves one `dutchman.rebuild-result/1` file, which
scripts/rebuild-coverage.py reads with `--results`. A macro whose result file is already there is
skipped, so a stopped run can be started again. See docs/rebuild-coverage.md.
"""
import argparse
import ast
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import threading

# The process handling is the same as the coverage table's.
_spec = importlib.util.spec_from_file_location(
    'rebuild_coverage', Path(__file__).with_name('rebuild-coverage.py'))
coverage = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(coverage)

RESULTS = 'freecad-results'
SUMMARY = 'summary.md'
# A file of this name in the folder stops the run before the next macro.
STOP = 'stop'
SCHEMA = 'dutchman.rebuild-result/1'
FLATPAK_APP = 'org.freecad.FreeCAD'
MAX_JOBS = 4
MEASURES = ('volume_mm3', 'area_mm2', 'bbox_mm', 'center_mm', 'bodies', 'faces')

# The macro's functions that each rebuild one step.
STEP_CALLS = ('rebuild', 'rebuild_bodies', 'rebuild_faces_in_bodies', 'copy_bodies')

# Runs inside FreeCAD. It executes the macro's own text, watches each call of those, and reads
# the rest from the document the macro leaves.
DRIVER = r'''
import json
import os
import sys

MACRO, NAME, OUTPUT, STEP_CALLS = %s


def message(error):
    return ('%%s: %%s' %% (type(error).__name__, error))[:1000]


def holds(obj, kind):
    """Why the document does not hold this step's object in working order, or None."""
    try:
        document = obj.Document
        if document.getObject(obj.Name) is None:
            return 'its object is no longer in the document'
        if 'Invalid' in obj.State:
            return 'FreeCAD marks its object as invalid'
        if kind != 'sketch' and (obj.Shape.isNull() or not obj.Shape.isValid()):
            return 'its object has no valid shape'
    except Exception:
        return 'its object is no longer in the document'
    return None


def main():
    import FreeCAD as App

    calls, made = [], []

    def watch(frame, event, argument):
        code = frame.f_code
        if event != 'call' or code.co_filename != NAME \
                or code.co_name not in STEP_CALLS:
            return None
        # `rebuild` builds a step in one body. The others are one step of a part with several
        # bodies: they call `rebuild`, or work on whole bodies by themselves.
        outer = code.co_name != 'rebuild'
        raised, last, first = [], [None], len(calls)

        def local(frame, event, argument):
            # Python reports the plain end of a loop over some iterators this way too.
            if event == 'exception' and issubclass(argument[0], StopIteration):
                return local
            if event == 'exception':
                raised.append(message(argument[1]))
            elif event == 'return':
                row = frame.f_locals.get('row')
                key = json.dumps(row, sort_keys=True)
                # An exception as the last event before the return leaves the function.
                left = last[0] == 'exception'
                if not (outer and any(call['key'] == key for call in calls[first:])):
                    calls.append({'key': key, 'kind': row.get('type'),
                                  'reason': (raised[-1] if raised else
                                             'the step did not finish') if left else None})
                    # What the macro holds for the step, if it is one object.
                    made.append(None if left or outer else
                                frame.f_locals.get('objects', {}).get(row.get('id')))
            last[0] = event
            return local

        return local

    result = {'error': None, 'calls': calls, 'finished_shape': False, 'notes': [],
              'measured': None}
    namespace = {'__name__': '__main__', '__file__': MACRO}
    with open(MACRO, 'rb') as stream:
        text = stream.read()
    try:
        code = compile(text, NAME, 'exec')
        sys.settrace(watch)
        try:
            exec(code, namespace)
        finally:
            sys.settrace(None)
    except BaseException as error:
        result['error'] = message(error)

    document = namespace.get('doc')
    try:
        if document is None:
            raise RuntimeError('the macro made no document')
        document.recompute()
        for call, obj in zip(calls, made):
            if call['reason'] is None and obj is not None:
                call['reason'] = holds(obj, call['kind'])
        records = namespace.get('dutchman_parts') or []
        notes = [str(record[3]) for record in records if record[3] is not None]
        originals = [obj for obj in document.Objects if obj.Name.startswith('OriginalBody')]
        result['notes'] = notes
        result['finished_shape'] = bool(notes) or any(obj.Visibility for obj in originals)
        if result['error'] is None:
            selected = [record[2] for record in records] or [
                obj for obj in document.Objects
                if obj.TypeId == 'PartDesign::Body' and obj.Visibility]
            result['measured'] = measure(selected)
    except Exception as error:
        result['notes'].append('not measured: ' + message(error))

    with open(OUTPUT + '.part', 'w', encoding='utf-8') as stream:
        json.dump(result, stream, allow_nan=False)
    os.replace(OUTPUT + '.part', OUTPUT)


# FreeCAD integrates a face over its whole width at once, which is too coarse along a spline or
# an ellipse: the area and the volume come out wrong by more than two programs may differ. Cut
# where the pieces of the curves meet, and once in the middle, each part is measured closely.
PLAIN_CURVES = ('Line', 'Circle')
PLAIN_FACES = ('Plane', 'Cylinder', 'Cone', 'Sphere', 'Toroid')
MOST_CUTS = 24
MOST_FACES = 60
# A cut that fails can lose a part, so a sum far from the plain measure is not used.
NEAR = 1e-3


def curve(edge):
    """The curve's type name. The edge at a sphere's pole is a point and has none."""
    try:
        return type(edge.Curve).__name__
    except Exception:
        return None


def curved(face):
    return type(face.Surface).__name__ not in PLAIN_FACES or any(
        curve(edge) not in (None, *PLAIN_CURVES) for edge in face.Edges)


def closely(shape, kind, size, halves):
    """`size` of `shape`, summed over the parts it is cut into, or as it is where that fails."""
    plain = getattr(shape, size)
    try:
        import FreeCAD as App
        import Part

        box = shape.BoundBox
        low, high = (box.XMin, box.YMin, box.ZMin), (box.XMax, box.YMax, box.ZMax)
        cuts = [set(), set(), set()]
        for edge in shape.Edges:
            if curve(edge) != 'BSplineCurve':
                continue
            for knot in edge.Curve.getKnots():
                if edge.FirstParameter + 1e-9 < knot < edge.LastParameter - 1e-9:
                    point = edge.Curve.value(knot)
                    for axis in range(3):
                        if low[axis] + 1e-4 < point[axis] < high[axis] - 1e-4:
                            cuts[axis].add(round(point[axis], 6))
        for axis in range(3):
            if halves and high[axis] - low[axis] > 1e-3:
                cuts[axis].add((low[axis] + high[axis]) / 2)
        if not 0 < sum(len(found) for found in cuts) <= MOST_CUTS:
            return plain
        parts = [shape]
        for axis in range(3):
            for at in sorted(cuts[axis]):
                sides = [high[i] - low[i] + 2 for i in range(3)]
                sides[axis] = at - low[axis] + 1
                block = Part.makeBox(*sides, App.Vector(*[value - 1 for value in low]))
                parts = [piece for part in parts for cut in (part.common(block), part.cut(block))
                         for piece in getattr(cut, kind)]
        total = sum(getattr(part, size) for part in parts)
    except Exception:
        return plain
    return total if abs(total - plain) <= NEAR * abs(plain) else plain


def close_area(shape):
    if sum(curved(face) for face in shape.Faces) > MOST_FACES:
        return shape.Area
    return sum(closely(face, 'Faces', 'Area', True) if curved(face) else face.Area
               for face in shape.Faces)


def close_volume(solid):
    return closely(solid, 'Solids', 'Volume', False)


def measure(objects):
    solids, faces, area, low, high = [], 0, 0.0, [], []
    for obj in objects:
        shape = obj.Shape.copy()
        parent = obj.getParentGeoFeatureGroup()
        if parent is not None:
            shape.Placement = parent.getGlobalPlacement().multiply(shape.Placement)
        solids += shape.Solids
        faces += len(shape.Faces)
        area += close_area(shape)
    if not solids:
        raise RuntimeError('the finished document has no solid')
    for solid in solids:
        # From the exact surfaces, not from a mesh, and without the tolerance margin.
        box = solid.optimalBoundingBox(False, False)
        low.append((box.XMin, box.YMin, box.ZMin))
        high.append((box.XMax, box.YMax, box.ZMax))
    volume = sum(solid.Volume for solid in solids)
    close = sum(close_volume(solid) for solid in solids)
    center = [sum(solid.Volume * solid.CenterOfMass[axis] for solid in solids) / volume
              for axis in range(3)]
    return {'volume_mm3': close, 'area_mm2': area,
            'bbox_mm': [[min(corner[a] for corner in low) for a in range(3)],
                        [max(corner[a] for corner in high) for a in range(3)]],
            'center_mm': center, 'bodies': len(solids), 'faces': faces}


main()
'''


# --- finding FreeCAD ------------------------------------------------------------------------

def flatpak_installed():
    places = [Path('/var/lib/flatpak/app'), Path.home() / '.local/share/flatpak/app']
    return any((place / FLATPAK_APP).is_dir() for place in places)


def find_freecad(given=None, environment=None, applications=None):
    """`(command, Flatpak application or None)`, or None. The order is Dutchman's own."""
    environment = os.environ if environment is None else environment
    search = environment.get('PATH', '')
    given = given or environment.get('FREECAD_CMD')
    if given:
        words = given.split()
        # `flatpak run --command=FreeCADCmd org.freecad.FreeCAD`, so that a folder can be shared.
        if not Path(given).is_file() and len(words) > 1 and Path(words[0]).name == 'flatpak' \
                and words[-1].startswith('org.freecad.'):
            program = shutil.which(words[0], path=search)
            return ([program, *words[1:-1]], words[-1]) if program else None
        program = shutil.which(given, path=search)
        return ([program], None) if program else None
    for name in ('freecadcmd', 'FreeCADCmd'):
        program = shutil.which(name, path=search)
        if program:
            return [program], None
    if applications is None:
        applications = [Path('/Applications/FreeCAD.app'),
                        Path.home() / 'Applications/FreeCAD.app']
    for application in applications:
        for name in ('freecadcmd', 'FreeCADCmd'):
            program = application / 'Contents/Resources/bin' / name
            if program.is_file():
                return [str(program)], None
    program = shutil.which('flatpak', path=search)
    if program and flatpak_installed():
        return [program, 'run', '--command=FreeCADCmd'], FLATPAK_APP
    return None


def process_of(freecad, share, script):
    command, application = freecad
    command = list(command)
    if application:
        command += ['--die-with-parent', f'--filesystem={share}', application]
    return command + [str(script)]


# --- the macros -----------------------------------------------------------------------------

def find_macros(folder, results):
    """`(design name, path)` for every macro under the folder, in a fixed order."""
    found = []
    for root, directories, files in os.walk(folder):
        directories[:] = sorted(d for d in directories
                                if Path(root, d).resolve() != results)
        for file in sorted(files):
            path = Path(root) / file
            if path.suffix.lower() == '.fcmacro' and not path.is_symlink():
                found.append(path)
    stems = [path.stem for path in found]
    named = []
    for path in found:
        name = path.stem
        if stems.count(name) > 1:
            relative = path.relative_to(folder)
            parent = relative.parent.as_posix()
            # rebuild-coverage.py keeps each macro in a folder named for its design.
            name = parent if parent.lower().endswith(coverage.DESIGN_SUFFIXES) \
                else relative.with_suffix('').as_posix()
        named.append((name, path))
    return sorted(named)


def literal_json(node):
    """The value of a `json.loads("...")` argument, or None."""
    if isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) \
            and node.func.attr == 'loads' and len(node.args) == 1 \
            and isinstance(node.args[0], ast.Constant) and isinstance(node.args[0].value, str):
        return json.loads(node.args[0].value)
    return None


def macro_rows(content):
    """The rows the macro rebuilds, in its order, read from its text without running it."""
    calls = []
    for node in ast.walk(ast.parse(content)):
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.args:
            if node.func.id in STEP_CALLS:
                calls.append((node.lineno, [literal_json(node.args[0])]))
            elif node.func.id == 'partial_history':
                both = [literal_json(argument) or [] for argument in node.args[:2]]
                calls.append((node.lineno, [row for rows in both for row in rows]))
    return [row for _, rows in sorted(calls, key=lambda call: call[0])
            for row in rows if isinstance(row, dict)]


def added_sketch(row, following):
    """Whether this sketch is one the macro adds for a box, a cylinder, or a placed hole.

    It has an id above every id of the design, so above the id of the step it was made for,
    which comes right after it and is named like it. The design has no such step of its own.
    """
    if row.get('type') != 'sketch' or following is None:
        return False
    identity, owner = row.get('id'), following.get('id')
    used = following.get('sketch', (following.get('points') or {}).get('sketch'))
    return isinstance(identity, int) and isinstance(owner, int) and used == identity \
        and identity > owner \
        and str(row.get('name', '')).rstrip('_') == f"{following.get('name')} sketch"


def step_outcomes(rows, calls):
    """One entry for each row: `rebuilt`, `failed`, or `not_run`."""
    keys = [json.dumps(row, sort_keys=True) for row in rows]
    steps = []
    for row, key in zip(rows, keys):
        mine = [call for call in calls if call['key'] == key]
        good = sum(call['reason'] is None for call in mine)
        if good and good >= keys.count(key):
            outcome, reason = 'rebuilt', None
        elif good:
            outcome = 'failed'
            reason = 'cannot tell which of the equal steps in the macro was rebuilt'
        elif mine:
            outcome, reason = 'failed', mine[-1]['reason']
        else:
            outcome, reason = 'not_run', 'the macro did not build this step'
        identity = row.get('id')
        steps.append({'id': identity, 'name': str(row.get('name') or row.get('type') or ''),
                      'outcome': outcome, 'reason': reason})
    return steps


def design_steps(rows, steps):
    """The steps of the design: an added sketch is counted with the step it was made for."""
    kept, carried = [], None
    for number, (row, step) in enumerate(zip(rows, steps)):
        following = rows[number + 1] if number + 1 < len(rows) else None
        if added_sketch(row, following):
            carried = None if step['outcome'] == 'rebuilt' else step
            continue
        if carried:
            reason = carried['reason']
            if reason != step['reason']:
                reason = f'its sketch: {reason}'
            step = dict(step, outcome=carried['outcome'], reason=reason)
            carried = None
        kept.append(step)
    # A component that stands in several places is rebuilt for each: its steps count once.
    once = {}
    for number, step in enumerate(kept):
        key = number if step['id'] is None else ('id', step['id'])
        if key not in once or once[key]['outcome'] == 'rebuilt':
            once[key] = step
    return list(once.values())


# --- one macro ------------------------------------------------------------------------------

def run_freecad(freecad, content, name, results, timeout, environment):
    """Runs the macro's bytes. Returns `(what the driver saw or None, problem)`."""
    with tempfile.TemporaryDirectory(prefix='run-', dir=results,
                                     ignore_cleanup_errors=True) as work:
        work = Path(work)
        macro, output, driver = work / 'macro.py', work / 'seen.json', work / 'driver.py'
        macro.write_bytes(content)
        paths = json.dumps([str(macro), name, str(output), STEP_CALLS])
        driver.write_text(DRIVER % paths, encoding='utf-8')
        for _ in range(3):
            code, stdout, stderr = coverage.run_tool(
                process_of(freecad, work, driver), timeout, environment, work)
            # Two sandboxes that start at once can get in each other's way.
            if code in (None, 0) or output.is_file() or not stderr.startswith('bwrap: '):
                break
        if output.is_file():
            # Written last and in one piece, so it is complete even if FreeCAD then hangs.
            return coverage.read_json(output), ''
        if code is None:
            return None, f'FreeCAD was stopped after {timeout} seconds'
        lines = [line for line in (stdout + '\n' + stderr).splitlines() if line.strip()]
        detail = ': ' + coverage.scrub(lines[-1], [work, results]) if lines else ''
        return None, f'FreeCAD ended without a result, exit status {code}{detail}'


def result_file(results, name):
    return results / (name.replace('/', '__') + '.result.json')


def read_result(path):
    """The result file's content, or None when there is none that can be read."""
    try:
        result = coverage.read_json(path)
    except (OSError, ValueError, RecursionError):
        return None
    if isinstance(result, dict) and result.get('schema') == SCHEMA \
            and result.get('target') == 'freecad':
        return result
    return None


def build_result(name, identity, rows, seen, problem, folders):
    clean = lambda text: None if text is None else coverage.scrub(text, folders)
    if seen is None:
        steps = [{'id': row.get('id'), 'name': str(row.get('name') or row.get('type') or ''),
                  'outcome': 'not_run', 'reason': f'cannot tell: {problem}'} for row in rows]
        seen = {'error': problem, 'finished_shape': False, 'notes': [], 'measured': None}
    else:
        steps = step_outcomes(rows, seen['calls'])
    steps = design_steps(rows, steps)
    for step in steps:
        step['reason'] = clean(step['reason'])
    measured = seen.get('measured') or {}
    result = {'schema': SCHEMA, 'target': 'freecad', 'design': name, 'script_sha256': identity,
              'steps': steps, 'finished_shape': seen['finished_shape'],
              **{key: measured.get(key) for key in MEASURES},
              'notes': [clean(note) for note in seen['notes']]}
    if seen['error']:
        result['error'] = clean(seen['error'])
    return result


def outcome_of(result):
    """What a result file says happened, in a few words. It does not compare the shape."""
    if result.get('error'):
        return 'did not finish', result['error']
    for step in result.get('steps') or []:
        if step.get('outcome') == 'failed':
            return 'stopped', f"{step.get('name')}: {step.get('reason')}"
    if result.get('finished_shape'):
        notes = result.get('notes') or ['the finished shape was brought in']
        return 'differs', notes[0]
    if not result.get('steps'):
        return 'check', 'the macro has no step to rebuild'
    for step in result['steps']:
        if step.get('outcome') != 'rebuilt':
            return 'check', f"{step.get('name')}: {step.get('reason')}"
    if result.get('volume_mm3') is None:
        return 'check', (result.get('notes') or ['not measured'])[0]
    return 'ran', ''


def run_macro(freecad, name, path, folder, results, timeout, environment):
    """One summary row. Writes the result file, unless the run is being stopped."""
    content = path.read_bytes()
    identity = hashlib.sha256(content).hexdigest()
    target = result_file(results, name)
    earlier = read_result(target)
    if earlier is not None and earlier.get('script_sha256') == identity:
        outcome, detail = outcome_of(earlier)
        return name, f'{outcome} (earlier run)', detail
    target.unlink(missing_ok=True)
    try:
        rows = macro_rows(content)
    except (SyntaxError, ValueError, RecursionError):
        rows = []
    seen, problem = run_freecad(freecad, content, path.name, results, timeout, environment)
    if coverage.stopping.is_set():
        return name, 'not run', 'the run was stopped'
    result = build_result(name, identity, rows, seen, problem, [folder, results])
    part = target.with_name(target.name + '.part')
    part.write_text(json.dumps(result, indent=1, allow_nan=False) + '\n', encoding='utf-8')
    os.replace(part, target)
    return (name, *outcome_of(result))


# --- the run --------------------------------------------------------------------------------

def write_summary(results, rows, total, ending):
    lines = ['# Dutchman batch in FreeCAD', '',
             f'{len(rows)} of {total} macros listed. {ending}', '',
             '"ran" means every step was rebuilt. It does not mean the shape matches; check that '
             'with `scripts/rebuild-coverage.py --results`.', '',
             '| Design | Outcome | Detail |', '| --- | --- | --- |']
    lines += ['| %s |' % ' | '.join(coverage.cell(part)[:300] for part in row)
              for row in sorted(rows)]
    (results / SUMMARY).write_text('\n'.join(lines) + '\n', encoding='utf-8')


def run_batch(freecad, folder, results, jobs=1, timeout=300, environment=None):
    """Runs every macro in the folder. Returns the summary rows and how the run ended."""
    environment = dict(os.environ) if environment is None else environment
    macros = find_macros(folder, results)
    stop = folder / STOP
    stop.unlink(missing_ok=True)
    rows, lock, stopped = [], threading.Lock(), []

    def one(name, path):
        if stop.exists():
            stopped.append(name)
            return
        try:
            row = run_macro(freecad, name, path, folder, results, timeout, environment)
        except (OSError, ValueError, KeyError, TypeError) as error:
            text = f'{type(error).__name__}: {error}'
            row = name, 'raised', coverage.scrub(text, [folder, results])
        with lock:
            rows.append(row)
            write_summary(results, rows, len(macros), 'The run has not finished.')
            print(f'{row[0]}: {row[1]}', flush=True)

    write_summary(results, rows, len(macros), 'The run has not finished.')
    coverage.run_all(jobs, macros, one)
    ending = 'The run was stopped. Start it again to go on.' if stopped else 'The run finished.'
    write_summary(results, rows, len(macros), ending)
    return sorted(rows), ending


def starts(freecad, results, timeout, environment):
    """Why FreeCAD cannot be used here, or None. Checked once, before any result is written."""
    probe = b'import FreeCAD as App\ndoc = App.newDocument("Probe")\n'
    try:
        seen, problem = run_freecad(freecad, probe, 'probe.FCMacro', results, timeout,
                                    environment)
    except OSError as error:
        return error.strerror or str(error)
    if seen is None:
        return problem
    return seen['error']


def positive(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError('must be at least 1')
    return value


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('folder', type=Path, help='a folder of generated .FCMacro files')
    parser.add_argument('--out', type=Path, help=f'where results go (default: FOLDER/{RESULTS})')
    parser.add_argument('--freecad', help='FreeCADCmd (default: FREECAD_CMD, PATH, or Flatpak)')
    parser.add_argument('--jobs', type=int, choices=range(1, MAX_JOBS + 1), default=1,
                        help='FreeCAD processes at once (default: 1)')
    parser.add_argument('--timeout', type=positive, default=300,
                        help='seconds for each macro (default: 300)')
    args = parser.parse_args(argv)
    folder = args.folder.resolve()
    if not folder.is_dir():
        parser.error('the folder of macros does not exist')
    results = (args.out or folder / RESULTS).resolve()
    if not find_macros(folder, results):
        print('There is no FreeCAD macro in that folder. Nothing was run.', file=sys.stderr)
        return 1
    freecad = find_freecad(args.freecad)
    if freecad is None:
        print('FreeCAD was not found. Give its command line program with --freecad.',
              file=sys.stderr)
        return 2
    results.mkdir(parents=True, exist_ok=True)
    environment = dict(os.environ)
    try:
        problem = starts(freecad, results, args.timeout, environment)
        if problem:
            print(f'FreeCAD cannot run a macro here: {problem}. Nothing was run.',
                  file=sys.stderr)
            return 2
        rows, ending = run_batch(freecad, folder, results, args.jobs, args.timeout, environment)
    except KeyboardInterrupt:
        print('Stopped. Start it again to go on.', file=sys.stderr)
        return 130
    ran = sum(row[1].split(' (')[0] == 'ran' for row in rows)
    print(f'{ending} {ran} of {len(rows)} listed macros rebuilt every step.')
    return 0 if ran == len(rows) else 1


if __name__ == '__main__':
    sys.exit(main())
