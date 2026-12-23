# -*- coding: utf-8 -*-
"""Run a folder of Dutchman's Fusion rebuild scripts in one go, from inside Fusion.

Start it once from Utilities > Scripts and Add-Ins and pick the folder. Each script makes its
own new, unsaved design; this closes it without saving and goes on to the next. Each script
leaves a result file in `fusion-results` inside the folder, beside `summary.md`. A script whose
result file is already there is skipped, so a stopped run can be started again.
See docs/fusion-batch.md.

Calls marked "unverified" have not been run on Fusion.
"""
import hashlib
import json
import os
import re
import traceback

RESULTS = 'fusion-results'
SUMMARY = 'summary.md'
# A file of this name in the folder stops the run before the next script.
STOP = 'stop'
FOLDER_VARIABLE = 'DUTCHMAN_FUSION_BATCH_FOLDER'
SCHEMA = 'dutchman.rebuild-result/1'
DESIGN_SUFFIXES = ('.sc', '.solidcraft', '.f3d', '.f3z', '.ipt', '.sldprt', '.fcstd')
ID_LINE = b'DUTCHMAN_SCRIPT_ID'
HEX_ID = re.compile(rb'(?<![0-9a-fA-F])[0-9a-fA-F]{64}(?![0-9a-fA-F])')
TITLE = 'Dutchman batch'


def script_identity(content):
    """Whether a file states a script id, and that id when it is right: the SHA-256 of the
    file with the line that states it left out."""
    lines = content.splitlines(keepends=True)
    stated = [(number, match.group().decode().lower()) for number, line in enumerate(lines)
              if ID_LINE in line for match in [HEX_ID.search(line)] if match]
    if len(stated) == 1:
        number, found = stated[0]
        rest = b''.join(lines[:number] + lines[number + 1:])
        if hashlib.sha256(rest).hexdigest() == found:
            return True, found
    return bool(stated), None


def find_scripts(folder):
    """`(design name, path)` for every rebuild script under the folder, in a fixed order."""
    found = []
    for root, directories, files in os.walk(folder):
        directories[:] = sorted(d for d in directories if d != RESULTS)
        for file in sorted(files):
            path = os.path.join(root, file)
            if not file.lower().endswith('.py') or os.path.islink(path):
                continue
            with open(path, 'rb') as stream:
                if script_identity(stream.read())[0]:
                    found.append(path)
    stems = [os.path.splitext(os.path.basename(path))[0] for path in found]
    named = []
    for path, stem in zip(found, stems):
        name = stem
        if stems.count(stem) > 1:
            relative = os.path.relpath(path, folder).replace(os.sep, '/')
            parent = relative.rpartition('/')[0]
            # scripts/rebuild-coverage.py keeps each script in a folder named for its design.
            name = parent if parent.lower().endswith(DESIGN_SUFFIXES) \
                else os.path.splitext(relative)[0]
        named.append((name, path))
    return sorted(named)


def result_file(results, name):
    return os.path.join(results, name.replace('/', '__') + '.result.json')


def read_result(path):
    """The result file's content, or None when there is none that can be read."""
    try:
        with open(path, encoding='utf-8') as stream:
            result = json.load(stream)
    except (OSError, ValueError, RecursionError):
        return None
    if isinstance(result, dict) and result.get('schema') == SCHEMA \
            and result.get('target') == 'fusion':
        return result
    return None


def scrub(text, folder=None):
    """A message without folder paths, which can hold a user name."""
    text = str(text)
    for known, word in ((folder, '<folder>'), (os.path.expanduser('~'), '<home>')):
        if known and len(known) > 1:
            text = text.replace(known, word).replace(known.replace('\\', '/'), word)
    return re.sub(r'(?<![\w<>.])(?:[A-Za-z]:[\\/]|\\\\|/(?=[\w.~-]+/))[^\s\'"<>]+', '<path>',
                  text)


def last_line(text):
    lines = [line.strip() for line in str(text).splitlines() if line.strip()]
    return lines[-1] if lines else 'no reason given'


# --- documents ----------------------------------------------------------------------------

def open_documents(app):
    documents = app.documents
    # unverified: Documents.count and Documents.item
    return [documents.item(index) for index in range(documents.count)]


def among(document, documents):
    return any(document == other for other in documents)  # unverified: Document ==


def close_new(app, before):
    """Close, without saving, the documents that were not open in `before`. Returns why some
    were left open, or None. Nothing is closed unless the new ones can be told apart."""
    if before is None:
        return 'the open documents cannot be listed, so its design was left open'
    try:
        now = open_documents(app)
        new = [document for document in now if not among(document, before)]
        if len(new) != max(len(now) - len(before), 0):
            return 'new documents cannot be told from the ones open before, so none was closed'
        left = 0
        for document in reversed(new):
            # unverified: Document.isSaved. A saved document is not one a script made.
            if document.isSaved or not document.close(False):
                left += 1
    except Exception as error:
        return 'its design was left open: %s' % last_line(error)
    return '%d new documents were left open' % left if left else None


def active_document(app):
    try:
        return app.activeDocument  # unverified: Application.activeDocument
    except Exception:
        return None


def activate(document):
    try:
        if document is not None:
            document.activate()  # unverified: Document.activate
    except Exception:
        pass


# --- one script ---------------------------------------------------------------------------

def outcome_of(result):
    """What a result file says happened, in a few words. It does not compare the shape."""
    if result.get('error'):
        return 'did not finish', last_line(result['error'])
    for step in result.get('steps') or []:
        if isinstance(step, dict) and step.get('outcome') == 'failed':
            return 'stopped', '%s: %s' % (step.get('name'), step.get('reason'))
    if result.get('finished_shape'):
        notes = result.get('notes') or ['the finished shape was brought in']
        return 'differs', str(notes[0])
    if result.get('ok') is False:
        notes = result.get('notes') or ['see the result file']
        return 'check', str(notes[0])
    return 'ran', ''


def run_script(app, name, path, results):
    """One summary row: run the script in its own new document, then close it."""
    target = result_file(results, name)
    with open(path, 'rb') as stream:
        content = stream.read()
    identity = script_identity(content)[1]
    if identity is None:
        return name, 'not run', 'the script was changed after it was written'
    earlier = read_result(target)
    if earlier is not None and earlier.get('script_id') == identity:
        outcome, detail = outcome_of(earlier)
        return name, outcome + ' (earlier run)', detail
    if os.path.exists(target):
        os.remove(target)
    try:
        before = open_documents(app)
    except Exception:
        before = None
    active = active_document(app)
    failure = None
    try:
        # The file's name alone, so that a traceback holds no folder.
        code = compile(content, os.path.basename(path), 'exec')
        namespace = {'__name__': 'dutchman_rebuild', '__file__': path}
        exec(code, namespace)
        namespace['run']({'result_path': target, 'design': name})
    except (Exception, SystemExit) as error:
        failure = '%s: %s' % (type(error).__name__, last_line(error))
    finally:
        left = close_new(app, before)
        activate(active)
    result = read_result(target)
    if failure:
        outcome, detail = 'raised', failure
    elif result is None or result.get('script_id') != identity:
        outcome, detail = 'no result', 'the script left no result file'
    else:
        outcome, detail = outcome_of(result)
    if left:
        detail = '%s; %s' % (detail, left) if detail else left
    return name, outcome, detail


# --- the run ------------------------------------------------------------------------------

def cell(text, folder):
    text = scrub(text, folder).replace('\r', ' ').replace('\n', ' ').replace('|', '\\|')
    return text if len(text) <= 300 else text[:297] + '...'


def write_summary(folder, rows, total, ending):
    lines = ['# Dutchman batch in Fusion', '',
             '%d of %d scripts listed. %s' % (len(rows), total, ending), '',
             '"ran" means every step ran. It does not mean the shape matches; check that with '
             '`scripts/fusion-batch-check.py`.', '',
             '| Design | Outcome | Detail |', '| --- | --- | --- |']
    lines += ['| %s |' % ' | '.join(cell(part, folder) for part in row) for row in rows]
    with open(os.path.join(folder, RESULTS, SUMMARY), 'w', encoding='utf-8') as stream:
        stream.write('\n'.join(lines) + '\n')


class Progress:
    """A progress box with a Cancel button, when Fusion gives one."""

    def __init__(self, adsk_module, ui, total):
        self.adsk = adsk_module
        try:
            self.box = ui.createProgressDialog()  # unverified: ProgressDialog
            self.box.isCancelButtonShown = True
            self.box.show(TITLE, 'Script %v of %m', 0, total)
        except Exception:
            self.box = None

    def cancelled(self, done):
        try:
            self.adsk.doEvents()
            if self.box is None:
                return False
            self.box.progressValue = done
            return bool(self.box.wasCancelled)
        except Exception:
            return False

    def hide(self):
        try:
            if self.box is not None:
                self.box.hide()
        except Exception:
            pass


def choose_folder(adsk_module, ui, context):
    given = context.get('folder') if isinstance(context, dict) else None
    given = given or os.environ.get(FOLDER_VARIABLE)
    if given:
        return given
    dialog = ui.createFolderDialog()  # unverified: FolderDialog
    dialog.title = 'Folder of Dutchman Fusion scripts'
    if dialog.showDialog() != adsk_module.core.DialogResults.DialogOK:
        return None
    return dialog.folder


def run_batch(adsk_module, app, folder):
    """Run every script in the folder. Returns the summary rows and how the run ended."""
    scripts = find_scripts(folder)
    results = os.path.join(folder, RESULTS)
    os.makedirs(results, exist_ok=True)
    stop = os.path.join(folder, STOP)
    if os.path.isfile(stop):
        os.remove(stop)
    rows, ending = [], 'The run finished.'
    write_summary(folder, rows, len(scripts), 'The run has not finished.')
    progress = Progress(adsk_module, app.userInterface, len(scripts))
    try:
        for done, (name, path) in enumerate(scripts):
            if progress.cancelled(done) or os.path.exists(stop):
                ending = 'The run was stopped. Start it again to go on.'
                break
            try:
                rows.append(run_script(app, name, path, results))
            except Exception as error:
                rows.append((name, 'raised', '%s: %s' % (type(error).__name__, error)))
            write_summary(folder, rows, len(scripts), 'The run has not finished.')
    finally:
        progress.hide()
    write_summary(folder, rows, len(scripts), ending)
    return rows, ending


def run(context):
    import adsk
    import adsk.core

    app = adsk.core.Application.get()
    ui = app.userInterface
    try:
        folder = choose_folder(adsk, ui, context)
        if folder is None:
            return
        if not find_scripts(folder):
            ui.messageBox('There is no Dutchman Fusion script in that folder. Nothing was run.')
            return
        rows, ending = run_batch(adsk, app, folder)
        ran = sum(1 for row in rows if row[1].split(' (')[0] == 'ran')
        ui.messageBox('%s\n%d of %d listed scripts ran every step.\nResults and %s are in the '
                      '"%s" folder.' % (ending, ran, len(rows), SUMMARY, RESULTS))
    except Exception:
        ui.messageBox('The batch did not finish:\n' + traceback.format_exc())
