#!/usr/bin/env python3
"""Count which history steps come back editable, for each output target.

    python3 scripts/rebuild-coverage.py --dutchman PATH --designs DIR --out DIR

It converts every design to every target, reads the JSON reports (docs/json.md), and writes
`rebuild-coverage.md` and `rebuild-coverage.json`. A script that no one has run in its program
counts as `written`, never as rebuilt. See docs/rebuild-coverage.md.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import uuid
import zipfile

TARGETS = {'freecad': 'FCMacro', 'fusion': 'py', 'solidworks': 'swb'}
DESIGN_SUFFIXES = ('.sc', '.solidcraft', '.f3d', '.f3z', '.ipt', '.sldprt', '.fcstd')
SETTINGS = ('DUTCHMAN_FEATURE_SC_INPUT', 'DUTCHMAN_FEATURE_FUSION_SCRIPT',
            'DUTCHMAN_FEATURE_SOLIDWORKS_MACRO')
MAX_JOBS = 8
MAX_JSON_BYTES = 64 * 1024 * 1024
RELATIVE = 1e-6
# For the box and the center of mass.
LENGTH_MM = 1e-3
RUN_OUTCOMES = ('rebuilt', 'failed', 'not_run')
# Marks every process a conversion starts, so that all of them can be ended.
MARKER = 'REBUILD_COVERAGE_RUN'
ID_LINE = b'DUTCHMAN_SCRIPT_ID'
HEX_ID = re.compile(rb'(?<![0-9a-fA-F])[0-9a-fA-F]{64}(?![0-9a-fA-F])')

# Every source step ends in exactly one of these, for one target.
OUTCOMES = (
    ('matched', 'Rebuilt and matching'),
    ('mismatched', 'Rebuilt, does not match'),
    ('written', 'Written, not run'),
    ('reference', 'Written, not in the final shape'),
    ('finished', 'Not rebuilt (finished shape)'),
    ('refused', 'Refused'),
    ('failed', 'Failed'),
    ('not_needed', 'Not needed'),
    ('left_out', 'Left out'),
    ('unreported', 'Not reported'),
)
CRASH_KINDS = ('panic', 'crash', 'worker_exit', 'out_of_memory', 'timeout', 'timed_out')
# Best first. A step that cannot be told apart from others takes the worst of their outcomes.
SEVERITY = ('matched', 'written', 'not_needed', 'reference', 'left_out', 'unreported',
            'finished', 'mismatched', 'refused', 'failed')

running = {}
running_lock = threading.Lock()
stopping = threading.Event()


def read_json(path):
    if path.stat().st_size > MAX_JSON_BYTES:
        raise ValueError('JSON file is too large')
    return json.loads(path.read_text(encoding='utf-8'))


def find_designs(folders):
    """`(label, path)` for every design, in a fixed order. Labels never hold the folder."""
    found = []
    for number, folder in enumerate(folders, 1):
        prefix = f'{number}/' if len(folders) > 1 else ''
        for root, directories, files in os.walk(folder):
            directories.sort()
            for name in sorted(files):
                path = Path(root) / name
                if path.suffix.lower() in DESIGN_SUFFIXES and not path.is_symlink():
                    found.append((prefix + path.relative_to(folder).as_posix(), path))
    return sorted(found)


def variant(row):
    """A short name for the form of one SolidCraft step, without names or sizes."""
    kind = row.get('type')
    words = []
    if kind == 'sketch':
        plane = row.get('plane') or {}
        base = plane.get('base') or plane
        if plane.get('type') == 'origin':
            words.append(f"{plane.get('name')} plane")
        elif plane.get('type') == 'offset':
            words.append(f"offset {base.get('name', 'plane')} plane")
        else:
            words.append(f"{plane.get('type', 'unknown')} plane")
    elif kind == 'extrude':
        extent = row.get('extent') or {}
        if extent.get('through_all'):
            words.append('through all')
        elif extent.get('to') is not None or extent.get('to_ref') is not None:
            words.append('to a face')
        elif extent.get('direction') == 'symmetric':
            words.append('symmetric')
        elif extent.get('distance2') is not None:
            words.append('two sides')
        else:
            words.append('distance')
        if extent.get('start_offset') is not None:
            words.append('start offset')
        if extent.get('taper') is not None:
            words.append('taper')
        if row.get('thin') is not None:
            words.append('thin')
        if extent.get('direction') == 'negative':
            words.append('negative')
        if extent.get('from') is not None or extent.get('from_ref') is not None:
            words.append('from an object')
    elif kind == 'revolve':
        if row.get('angle2') is not None:
            words.append('two sides')
        elif row.get('symmetric'):
            words.append('symmetric')
        else:
            words.append('full' if str(row.get('angle')) in ('360', '360 deg') else 'partial')
    elif kind == 'hole':
        words.append((row.get('hole') or {}).get('type', 'simple'))
        if row.get('to') is not None or row.get('to_ref') is not None:
            words.append('to a face')
        else:
            words.append('blind' if row.get('depth') is not None else 'through all')
        if row.get('points') is not None:
            words.append('sketch points')
    elif kind == 'fillet':
        if row.get('style') not in (None, 'constant') or row.get('radius2') is not None \
                or row.get('type_') == 'variable':
            words.append('variable')
        elif row.get('edge_radii'):
            words.append('radius per edge')
        else:
            words.append('constant radius')
    elif kind == 'shell':
        words.append(str(row.get('direction') or 'inside'))
    elif kind == 'draft':
        count = len(row.get('faces') or [])
        words.append('1 face' if count == 1 else f'{count} faces')
    elif kind == 'coil':
        words.append(f"{row.get('section', 'circular')} section")
    elif kind == 'chamfer':
        if row.get('angle') is not None:
            words.append('distance and angle')
        elif row.get('distance2') is not None:
            words.append('two distances')
        else:
            words.append('equal distance')
    elif kind == 'pattern':
        pattern = row.get('pattern') or {}
        words.append(str(pattern.get('type', 'unknown')))
        if pattern.get('type') == 'circular':
            full = str(pattern.get('angle', '360 deg')) in ('360', '360 deg')
            words.append('full' if full else 'partial')
        if pattern.get('dir2') is not None:
            words.append('two directions')
        if pattern.get('skip') or pattern.get('skip_members'):
            words.append('skipped copies')
        words.append('bodies' if row.get('bodies') else 'features')
    elif kind == 'mirror':
        words.append('bodies' if row.get('bodies') else 'features')
    elif kind == 'combine':
        words.append(str(row.get('operation', 'join')))
        if row.get('keep_tools'):
            words.append('keep tools')
    elif kind == 'move':
        if row.get('copy'):
            words.append('copy')
        words.append('rotate' if row.get('angle') is not None else 'translate')
    elif kind == 'thread':
        words.append('modeled' if row.get('modeled') else 'cosmetic')
    operation = row.get('operation')
    if kind in ('extrude', 'revolve', 'box', 'cylinder', 'sphere', 'torus', 'loft', 'sweep',
                'coil') and isinstance(operation, str):
        words.append(operation.replace('_', ' '))
    return ', '.join(words)


def is_saved_design(path):
    return path.suffix.lower() in ('.sc', '.solidcraft')


def source_step(row, components):
    """One step of a saved design. A field we do not expect costs the form name, never the step."""
    row = row if isinstance(row, dict) else {}
    try:
        form = variant(row)
    except Exception:  # Any shape of row still counts.
        form = 'unknown form'
    identity = row.get('id')
    component = row.get('component') or 0
    return {'id': None if identity is None else str(identity), 'name': str(row.get('name') or ''),
            'kind': str(row.get('type') or 'unknown'), 'variant': form,
            'component': components.get(str(component)) if component else None,
            'suppressed': row.get('suppressed') is True}


def source_steps(path):
    """The steps a saved SolidCraft design holds, read from the design and not from a report.

    Returns None for other formats, and for a design that cannot be read.
    """
    if not is_saved_design(path):
        return None
    try:
        if zipfile.is_zipfile(path):
            with zipfile.ZipFile(path) as archive:
                member = archive.getinfo('document.json')
                if member.file_size > MAX_JSON_BYTES:
                    return None
                document = json.loads(archive.read(member))
        else:
            document = read_json(path)
        rows = document['features']
        if not isinstance(rows, list):
            return None
        listed = document.get('components')
        components = {str(c.get('id')): str(c.get('name'))
                      for c in (listed if isinstance(listed, list) else [])
                      if isinstance(c, dict)}
        return [source_step(row, components) for row in rows]
    except Exception:  # A damaged design is reported, and the run goes on.
        return None


def path_forms(folder):
    """The ways a message can spell a folder: as it is, and escaped inside quotes."""
    forms = set()
    for text in (os.path.abspath(folder), os.path.realpath(folder)):
        for spelled in (text, text.replace('\\', '/')):
            forms.add(spelled)
            forms.add(spelled.replace('\\', '\\\\').replace('"', '\\"'))
            forms.add(spelled.replace("'", "\\'"))
    # The root folder is in every path, so replacing it would only damage messages.
    return {form for form in forms if Path(form) != Path(form).parent}


def scrub(text, folders=()):
    """Replaces the folders given to this run, and nothing else, in a message."""
    text = str(text)
    forms = set().union(*(path_forms(folder) for folder in folders)) if folders else set()
    flags = re.IGNORECASE if os.name == 'nt' else 0
    for form in sorted(forms, key=lambda form: (-len(form), form)):
        text = re.sub(re.escape(form) + r'(?![\w-]|\.\w)', '<folder>', text, flags=flags)
    return ' '.join(text.split())[:300]


def process_table():
    """`(pid, parent)` for every process, on systems with `ps`."""
    listing = subprocess.run(['ps', '-A', '-o', 'pid=', '-o', 'ppid='], capture_output=True,
                             text=True, timeout=30, check=False).stdout
    return [tuple(map(int, line.split())) for line in listing.splitlines()
            if len(line.split()) == 2]


def marked_processes(marker):
    """Processes that inherited this run's marker, even after their parent ended (Linux)."""
    wanted = f'{MARKER}={marker}'.encode()
    found = set()
    try:
        entries = os.listdir('/proc')
    except OSError:
        return found
    for entry in entries:
        if entry.isdigit():
            try:
                with open(f'/proc/{entry}/environ', 'rb') as environment:
                    if wanted in environment.read().split(b'\0'):
                        found.add(int(entry))
            except OSError:
                continue
    return found


def send(pid, number):
    try:
        os.kill(pid, number)
    except OSError:
        pass


def end_tree(process, marker):
    """Ends a process and everything it started, including children in their own groups.

    Nothing here may stop the run, so every failure is passed over.
    """
    try:
        if os.name == 'nt':
            subprocess.run(['taskkill', '/T', '/F', '/PID', str(process.pid)],
                           capture_output=True, timeout=30, check=False)
            process.kill()
            return
        found = {process.pid}
        send(process.pid, signal.SIGSTOP)
        # Stop each one as it is found, so none starts another while we look.
        for _ in range(20):
            try:
                table = process_table()
            except (OSError, ValueError, subprocess.SubprocessError):
                table = []
            new = {pid for pid, parent in table if parent in found} | marked_processes(marker)
            new -= found | {os.getpid()}
            if not new:
                break
            for pid in new:
                send(pid, signal.SIGSTOP)
            found |= new
        for pid in found:
            send(pid, signal.SIGKILL)
        os.killpg(process.pid, signal.SIGKILL)
    except (OSError, subprocess.SubprocessError):
        pass


def stop_everything():
    """Ends every conversion now running, and lets no other start."""
    stopping.set()
    with running_lock:
        current = list(running.items())
    for process, marker in current:
        end_tree(process, marker)


def run_tool(command, timeout, environment, directory):
    """Runs a command and ends its whole process tree at the time limit.

    Returns `(exit status, stdout, stderr)`; the status is None at the time limit.
    """
    marker = uuid.uuid4().hex
    with tempfile.TemporaryFile(dir=directory) as stdout, \
            tempfile.TemporaryFile(dir=directory) as stderr:
        with running_lock:
            if stopping.is_set():
                raise OSError(0, 'the run was stopped')
            process = subprocess.Popen(
                command, stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr,
                env=dict(environment, **{MARKER: marker}), start_new_session=True)
            running[process] = marker
        timed_out = False
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
        finally:
            if process.poll() is None:
                end_tree(process, marker)
                try:
                    process.wait(timeout=30)
                except subprocess.TimeoutExpired:
                    pass
            with running_lock:
                running.pop(process, None)
        stdout.seek(0)
        stderr.seek(0)
        return (None if timed_out else process.returncode,
                stdout.read(MAX_JSON_BYTES).decode('utf-8', 'replace'),
                stderr.read(1 << 16).decode('utf-8', 'replace'))


def script_identity(path):
    """The SHA-256 of a script, and the id it embeds when that id is right.

    The id is the SHA-256 of the script with the line that states it left out.
    """
    content = path.read_bytes()
    lines = content.splitlines(keepends=True)
    stated = [(number, match.group().decode().lower()) for number, line in enumerate(lines)
              if ID_LINE in line for match in [HEX_ID.search(line)] if match]
    identity = {'script_sha256': hashlib.sha256(content).hexdigest(), 'script_id': None}
    if len(stated) == 1:
        number, found = stated[0]
        rest = b''.join(lines[:number] + lines[number + 1:])
        if hashlib.sha256(rest).hexdigest() == found:
            identity['script_id'] = found
    return identity


def convert(args, path, target, output, work):
    """One conversion: `(report or None, script identity or None, problem)`."""
    command = [args.dutchman, 'convert', str(path), str(output), '--to', target, '--json',
               '--quiet', '--no-link-record']
    if args.solidcraft_cli:
        command += ['--solidcraft', args.solidcraft_cli]
    environment = dict(os.environ, **{name: '1' for name in SETTINGS})
    try:
        code, stdout, stderr = run_tool(command, args.timeout, environment, work)
    except OSError as error:
        return None, None, f'could not run the converter: {error.strerror}'
    if code is None:
        return None, None, f'stopped after {args.timeout} seconds'
    try:
        report = json.loads(stdout)
        if report['schema'] != 'dutchman.convert/1':
            raise ValueError
        if report['ok'] and code != 0:
            raise ValueError
    except (ValueError, KeyError, TypeError, RecursionError):
        lines = stderr.strip().splitlines()
        detail = f': {lines[0]}' if lines else ''
        return None, None, f'no report, exit status {code}{detail}'
    identity = None
    try:
        if output.is_file():
            identity = script_identity(output)
    except OSError as error:
        return None, None, f'could not read the script: {error.strerror}'
    if identity is None and report['ok']:
        return None, None, 'the report says it converted, but there is no output file'
    return report, identity, ''


def conversion_state(report, problem):
    """`converted`, `incomplete`, `refused`, or `failed`, with the reason."""
    if report is None:
        return 'failed', problem
    if report['ok']:
        return 'converted', ''
    error = report.get('error')
    if error:
        code = str(error.get('code') or '')
        crashed = error.get('kind') in CRASH_KINDS or code == 'panic' \
            or code.startswith(('signal_', 'exit_'))
        return ('failed' if crashed else 'refused'), error.get('message', '')
    return 'incomplete', (report.get('reason') or {}).get('message', '')


def is_candidate(step, row, components):
    """Whether a report row can be this step, going by component, kind, and name or id."""
    if str(row.get('kind')) != step['kind']:
        return False
    name = str(row.get('name') or '')
    prefix = name[:-len(step['name']) - 2] if name.endswith(f": {step['name']}") else None
    if step['component'] is None:
        # The top component goes by the design's name, or by none.
        placed = name == step['name'] or (prefix is not None and prefix not in components)
    else:
        placed = name == step['name'] or prefix == step['component']
    identity = row.get('source_id')
    if identity is not None and step['id'] is not None:
        return str(identity) == step['id']
    return bool(step['name']) and placed


def pair_rows(steps, rows):
    """For each step, `(report rows it may be, whether one could be missing)`."""
    components = {step['component'] for step in steps if step['component'] is not None}
    candidates = [[number for number, row in enumerate(rows)
                   if is_candidate(step, row, components)] for step in steps]
    wanted = {}
    for numbers in candidates:
        for number in numbers:
            wanted[number] = wanted.get(number, 0) + 1
    pairs = []
    for numbers in candidates:
        # Steps that compete for too few rows cannot say which of them was left out.
        short = any(wanted[number] > len(numbers) for number in numbers)
        pairs.append(([rows[number] for number in numbers], short))
    return pairs


def row_outcome(row, mode, stopped, state):
    status = row.get('status')
    if status == 'blocked':
        return 'finished'
    if status in ('not_needed', 'left_out'):
        return status
    if status != 'mapped':
        return 'unreported'
    if mode == 'import':
        return 'finished'
    if stopped or state == 'incomplete' or row.get('reapplied'):
        return 'reference'
    return 'written'


def classify(steps, report, state, reason):
    """One record per source step: id, name, kind, variant, outcome, and reason."""
    history = (report or {}).get('history') or {}
    rows = history.get('features') or []
    mode = (report or {}).get('mode')
    stopped = mode in ('import', 'partial_history') \
        or any(row.get('status') == 'blocked' for row in rows)
    if steps is None:
        steps = [{'id': row.get('source_id'), 'name': str(row.get('name') or ''),
                  'kind': str(row.get('kind') or 'unknown'),
                  'variant': str(row.get('variant') or '')} for row in rows]
        pairs = [([row], False) for row in rows]
    else:
        steps = [step for step in steps if not step['suppressed']]
        pairs = pair_rows(steps, rows)
    records = []
    for step, (found, short) in zip(steps, pairs):
        if state in ('refused', 'failed'):
            outcome, note = state, reason
        else:
            choices = [(row_outcome(row, mode, stopped, state), row.get('reason') or '')
                       for row in found]
            if short or not found:
                choices.append(('finished' if mode == 'import' else 'unreported', ''))
            outcome, note = max(choices, key=lambda choice: SEVERITY.index(choice[0]))
        records.append({'id': step['id'], 'name': step['name'], 'kind': step['kind'],
                        'variant': step['variant'], 'outcome': outcome, 'reason': note})
    return records


def load_results(folder, warnings):
    """Result files from real runs, keyed by `(target, design)`. None marks a repeated key."""
    results = {}
    for path in sorted(Path(folder).rglob('*.json')):
        try:
            result = read_json(path)
            if result['schema'] != 'dutchman.rebuild-result/1':
                raise ValueError
            key = (result['target'], result['design'])
            if not all(isinstance(part, str) for part in key):
                raise ValueError
        except (OSError, ValueError, KeyError, TypeError, RecursionError):
            warnings.append(f'{path.name}: not a result file; ignored')
            continue
        results[key] = None if key in results else result
    return results


def measurement_matches(result, reference):
    """Whether the two shapes agree, or None when either measurement is not complete.

    Faces are compared only for designs that mark it, because programs split them differently.
    """
    try:
        same = True
        for name in ('volume_mm3', 'area_mm2'):
            found, expected = float(result[name]), float(reference[name])
            same &= math.isclose(found, expected, rel_tol=RELATIVE)
        for name, size in (('bbox_mm', 6), ('center_mm', 3)):
            found, expected = (
                [float(value) for value in (
                    [v for corner in shape[name] for v in corner] if size == 6 else shape[name])]
                for shape in (result, reference))
            if len(found) != size or len(expected) != size:
                return None
            same &= all(abs(a - b) <= LENGTH_MM for a, b in zip(found, expected))
        counts = ['bodies', 'faces']
        if any(type(result[name]) is not int for name in counts):
            return None
        for name in counts:
            if name == 'bodies' or reference.get('compare_faces'):
                same &= result[name] == int(reference[name])
        return same
    except (KeyError, TypeError, ValueError, OverflowError):
        return None


def eval_measurement(report):
    """The same measures from `solidcraft-cli eval`, of the solid bodies only.

    A design can keep open sheets. The rebuild scripts measure solids, so the sheets and their
    area are left out here too.
    """
    bodies = [body for body in report['bodies'] if body['closed']]
    boxes = [body['bbox'] for body in bodies]
    volume = sum(body['volume_mm3'] for body in bodies)
    return {'volume_mm3': volume,
            'area_mm2': sum(body['area_mm2'] for body in bodies),
            'bbox_mm': [[min(b['min'][a] for b in boxes) for a in range(3)],
                        [max(b['max'][a] for b in boxes) for a in range(3)]],
            'center_mm': [sum(b['volume_mm3'] * b['center_of_mass'][a] for b in bodies) / volume
                          for a in range(3)],
            'bodies': len(bodies),
            'faces': sum(body['faces'] for body in bodies)}


def reference_measurement(args, path):
    """The original's measures: from `expected.json` beside it, else SolidCraft."""
    listing = path.parent / 'expected.json'
    try:
        if listing.is_file():
            entry = read_json(listing).get(path.stem)
            if entry:
                return entry
        if args.solidcraft_cli and is_saved_design(path):
            with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as work:
                measured = Path(work) / 'measure.json'
                code, _, _ = run_tool(
                    [args.solidcraft_cli, 'eval', str(path), '--json-out', str(measured),
                     '--quiet'], args.timeout, dict(os.environ), work)
                if code == 0:
                    return eval_measurement(read_json(measured))
    except (OSError, ValueError, KeyError, TypeError, AttributeError, ZeroDivisionError,
            RecursionError):
        return None
    return None


def apply_result(records, result, reference, identity, target, by_id):
    """Turns `written` into a run's verdict. Returns a note when the result proves nothing.

    Steps are paired by id. For formats whose report does not give the script's row ids
    (`by_id` false), a name pairs only when it is unique on both sides.
    """
    field = 'script_sha256' if target == 'freecad' else 'script_id'
    if not identity or not identity.get(field):
        return 'the script has no usable id; result not used'
    if result.get(field) != identity[field]:
        return 'the result is for a different script; not used'
    try:
        ran = [(str(step['id' if by_id else 'name']), step['outcome'])
               for step in result['steps']]
    except (KeyError, TypeError):
        return 'the result does not list its steps; not used'
    if any(outcome not in RUN_OUTCOMES for _, outcome in ran):
        return 'the result has an unknown step outcome; not used'
    listed = {}
    for key, outcome in ran:
        listed.setdefault(key, []).append(outcome)
    keys = [record['id' if by_id else 'name'] for record in records]
    written = [(key, record) for key, record in zip(keys, records)
               if record['outcome'] in ('written', 'reference')]
    finished = result.get('finished_shape')
    stopped = finished is True or any(outcome != 'rebuilt' for _, outcome in ran) \
        or any(record['outcome'] in ('reference', 'finished') for record in records)
    note = ''
    if finished is not False and finished is not True:
        note = 'the result does not say whether the finished shape was brought in'
    elif set(listed) - set(keys) or any(len(found) != 1 for found in listed.values()):
        note = 'the result lists a step twice, or one the design does not have'
    elif any(keys.count(key) != 1 or key not in listed for key, _ in written):
        note = 'the result does not list every written step exactly once'
    same = None if reference is None else measurement_matches(result, reference)
    if not note and reference is None:
        note = 'no measurement of the original to compare with'
    elif not note and same is None:
        note = 'the measurements are not complete'
    for key, record in written:
        failed = [outcome for outcome in listed.get(key, []) if outcome != 'rebuilt']
        if failed:
            record['outcome'] = 'finished'
            record['reason'] = f'the run reported {failed[0]}'
        elif stopped:
            record['outcome'] = 'reference'
        elif not note:
            record['outcome'] = 'matched' if same else 'mismatched'
    return f'{note}; no step counts as matching' if note else ''


def measure_design(args, results, shared, folders, label, path, target):
    steps = source_steps(path)
    unreadable = steps is None and is_saved_design(path)
    home = args.out / 'scripts' / target / label
    shutil.rmtree(home, ignore_errors=True)
    identity = None
    with tempfile.TemporaryDirectory(prefix='rebuild-coverage-',
                                     ignore_cleanup_errors=True) as work:
        folders = folders + [work]
        output = home / f'{path.stem}.{TARGETS[target]}'
        try:
            home.mkdir(parents=True, exist_ok=True)
            report, identity, problem = convert(args, path, target, output, work)
        except OSError as error:
            report, problem = None, f'could not prepare the conversion: {error.strerror}'
    state, reason = conversion_state(report, problem)
    records = classify(steps, report, state, reason)
    note = ''
    if unreadable:
        # Without the design's own list, no row can be checked against it.
        for record in records:
            if record['outcome'] in ('written', 'reference'):
                record['outcome'] = 'unreported'
    elif state == 'converted':
        keys = [(target, label)]
        if path.stem not in shared and path.stem != label:
            keys.append((target, path.stem))
        found = [results[key] for key in keys if key in results]
        if len(found) > 1 or None in found:
            note = 'more than one result file; none used'
        elif found:
            note = apply_result(records, found[0], reference_measurement(args, path), identity,
                                target, is_saved_design(path))
    for record in records:
        record['reason'] = scrub(record['reason'], folders) if record['reason'] else ''
    script = None
    if identity:
        script = (home / f'{path.stem}.{TARGETS[target]}').relative_to(args.out).as_posix()
    else:
        try:
            home.rmdir()
        except OSError:
            pass
    return {'design': scrub(label, folders), 'target': target, 'conversion': state,
            'reason': scrub(reason, folders) if reason else '', 'note': note,
            'unreadable': unreadable, 'script': script,
            'script_id': (identity or {}).get('script_id'),
            'script_sha256': (identity or {}).get('script_sha256'), 'steps': records}


def tally(records):
    counts = {name: 0 for name, _ in OUTCOMES}
    for record in records:
        counts[record['outcome']] += 1
    return {'steps': len(records), **counts}


def summarize(conversions, targets):
    summary, by_kind, by_variant = [], [], []
    for target in targets:
        mine = [c for c in conversions if c['target'] == target]
        steps = [step for c in mine for step in c['steps']]
        states = {f'{state}_designs': sum(c['conversion'] == state for c in mine)
                  for state in ('converted', 'incomplete', 'refused', 'failed')}
        summary.append({'target': target, 'designs': len(mine), **states, **tally(steps)})
        for kind in sorted({step['kind'] for step in steps}):
            of_kind = [step for step in steps if step['kind'] == kind]
            by_kind.append({'kind': kind, 'target': target, **tally(of_kind)})
            for form in sorted({step['variant'] for step in of_kind}):
                by_variant.append({
                    'kind': kind, 'variant': form, 'target': target,
                    **tally([step for step in of_kind if step['variant'] == form])})
    order = lambda row: (row['kind'], row.get('variant', ''), targets.index(row['target']))
    return summary, sorted(by_kind, key=order), sorted(by_variant, key=order)


def cell(text):
    return str(text).replace('\\', '\\\\').replace('|', '\\|').replace('\n', ' ')


def table(headings, rows):
    lines = ['| ' + ' | '.join(headings) + ' |', '|' + ' --- |' * len(headings)]
    lines += ['| ' + ' | '.join(cell(value) for value in row) + ' |' for row in rows]
    return lines


def markdown(data):
    headings = ['Steps'] + [title for _, title in OUTCOMES]
    keys = ['steps'] + [name for name, _ in OUTCOMES]
    lines = ['# Rebuild coverage', '',
             'Only "Rebuilt and matching" steps are proven editable: a real run rebuilt them, '
             'and the volume, area, and box agree with the original. See '
             'docs/rebuild-coverage.md.', '']
    if data['unreadable']:
        lines += [f"**{len(data['unreadable'])} designs could not be read. Their steps are not "
                  'counted from the design, so these tables are incomplete.**', '']
        lines += [f'- {cell(name)}' for name in data['unreadable']] + ['']
    lines += ['## Targets', '']
    lines += table(
        ['Target', 'Designs', 'Converted', 'Incomplete', 'Refused designs', 'Failed designs']
        + headings,
        [[row[key] for key in ['target', 'designs', 'converted_designs', 'incomplete_designs',
                               'refused_designs', 'failed_designs'] + keys]
         for row in data['summary']])
    lines += ['', '## Step kinds', '']
    lines += table(['Kind', 'Target'] + headings,
                   [[row[key] for key in ['kind', 'target'] + keys] for row in data['by_kind']])
    lines += ['', '## Variants', '']
    lines += table(['Kind', 'Variant', 'Target'] + headings,
                   [[row[key] for key in ['kind', 'variant', 'target'] + keys]
                    for row in data['by_variant']])
    problems = []
    for conversion in data['conversions']:
        where = [conversion['design'], conversion['target']]
        if conversion['conversion'] != 'converted':
            problems.append(where + ['(whole design)', conversion['conversion'],
                                     conversion['reason']])
        else:
            problems += [where + [step['name'], step['outcome'], step['reason']]
                         for step in conversion['steps']
                         if step['outcome'] in ('mismatched', 'finished', 'unreported')]
        if conversion['unreadable']:
            problems.append(where + ['(whole design)', 'unreadable', ''])
        if conversion['note']:
            problems.append(where + ['(whole design)', 'note', conversion['note']])
    lines += ['', '## What did not come back', '']
    lines += table(['Design', 'Target', 'Step', 'Outcome', 'Reason'], problems) \
        if problems else ['Nothing to list.']
    if data['warnings']:
        lines += ['', '## Warnings', ''] + [f'- {cell(w)}' for w in data['warnings']]
    return '\n'.join(lines) + '\n'


def run_all(count, jobs, work):
    """Runs `work` for each job. An interrupt ends the running conversions at once."""
    stopping.clear()
    pool = ThreadPoolExecutor(count)
    try:
        futures = [pool.submit(work, *job) for job in jobs]
        done = [future.result() for future in futures]
    except BaseException:
        stop_everything()
        pool.shutdown(wait=True, cancel_futures=True)
        raise
    pool.shutdown()
    return done


def measure(args):
    """The whole measurement as data."""
    warnings = []
    results = load_results(args.results, warnings) if args.results else {}
    found = find_designs(args.designs)
    jobs = [(label, path, target) for label, path in found for target in args.targets]
    stems = [path.stem for _, path in found]
    shared = {stem for stem in stems if stems.count(stem) > 1}
    folders = [str(folder) for folder in [*args.designs, args.out, args.results] if folder]
    folders += [str(Path(tool).parent) for tool in (args.dutchman, args.solidcraft_cli) if tool]
    conversions = run_all(
        args.jobs, jobs,
        lambda *job: measure_design(args, results, shared, folders, *job))
    used = {(target, name) for label, path, target in jobs
            for name in (label, path.stem) if name == label or name not in shared}
    # A result may name anything as its design, so only the last part is repeated.
    named = lambda key: re.split(r'[\\/]', key[1])[-1]
    warnings += [f'{named(key)} for {key[0]}: no such design and target in this run'
                 for key in sorted(results) if key not in used]
    warnings += [f'{named(key)} for {key[0]}: more than one result file; none used'
                 for key in sorted(results) if results[key] is None]
    summary, by_kind, by_variant = summarize(conversions, args.targets)
    unreadable = sorted({c['design'] for c in conversions if c['unreadable']})
    return {'schema': 'dutchman.rebuild-coverage/1', 'targets': args.targets,
            'designs': len(found), 'unreadable': unreadable, 'summary': summary,
            'by_kind': by_kind, 'by_variant': by_variant, 'conversions': conversions,
            'warnings': [scrub(warning, folders) for warning in warnings]}


def program(name):
    """An absolute path for a program given as a path or a name on PATH."""
    found = shutil.which(name)
    return str(Path(found).resolve()) if found else None


def parse(argv):
    parser = argparse.ArgumentParser(description=__doc__.split('\n', 1)[0])
    parser.add_argument('--dutchman', required=True, help='the dutchman program to measure')
    parser.add_argument('--designs', type=Path, action='append', required=True,
                        help='a folder of public designs (repeatable)')
    parser.add_argument('--targets', default=','.join(TARGETS),
                        help='comma-separated: freecad, fusion, solidworks')
    parser.add_argument('--out', type=Path, required=True, help='folder for the two reports')
    parser.add_argument('--jobs', type=int, default=4, help='designs converted at once, 1 to 8')
    parser.add_argument('--timeout', type=int, default=600, help='seconds per conversion')
    parser.add_argument('--results', type=Path, help='folder of result files from real runs')
    parser.add_argument('--solidcraft-cli', help='solidcraft-cli, for finished shapes and '
                        'measurements of the originals (default: the one on PATH)')
    args = parser.parse_args(argv)
    args.targets = list(dict.fromkeys(args.targets.split(',')))
    if not set(args.targets) <= set(TARGETS):
        parser.error(f'--targets takes {", ".join(TARGETS)}')
    if not 1 <= args.jobs <= MAX_JOBS:
        parser.error(f'--jobs must be 1 to {MAX_JOBS}')
    if args.timeout < 1:
        parser.error('--timeout must be at least 1 second')
    if not all(folder.is_dir() for folder in args.designs):
        parser.error('every --designs must be a folder')
    if args.results and not args.results.is_dir():
        parser.error('--results must be a folder')
    args.dutchman = program(args.dutchman)
    if not args.dutchman:
        parser.error('--dutchman is not a program')
    if args.solidcraft_cli:
        args.solidcraft_cli = program(args.solidcraft_cli)
        if not args.solidcraft_cli:
            parser.error('--solidcraft-cli is not a program')
    else:
        args.solidcraft_cli = program('solidcraft-cli')
    # The converter gets absolute paths, so a message names a folder only in that form.
    args.designs = [folder.resolve() for folder in args.designs]
    args.out = args.out.resolve()
    return args


def interrupt(number, frame):
    raise KeyboardInterrupt


def main(argv=None):
    args = parse(argv)
    if threading.current_thread() is threading.main_thread():
        signal.signal(signal.SIGTERM, interrupt)
    try:
        data = measure(args)
    except KeyboardInterrupt:
        print('stopped; no report written', file=sys.stderr)
        return 130
    if not data['designs']:
        print('no designs found', file=sys.stderr)
        return 2
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / 'rebuild-coverage.json').write_text(
        json.dumps(data, indent=1) + '\n', encoding='utf-8')
    (args.out / 'rebuild-coverage.md').write_text(markdown(data), encoding='utf-8')
    for name in data['unreadable']:
        print(f'could not read {name}; its steps are not counted', file=sys.stderr)
    for row in data['summary']:
        print(f"{row['target']}: {row['matched']} of {row['steps']} steps rebuilt and matching, "
              f"{row['written']} written and not run")
    return 0


if __name__ == '__main__':
    sys.exit(main())
