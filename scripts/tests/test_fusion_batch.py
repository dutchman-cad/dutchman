"""The Fusion batch runner and its check, against a stand-in for `adsk`."""
import contextlib
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[1]
RUNTIME = SCRIPTS.parent / 'crates' / 'dutchman-fusion'


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CHECK = load('fusion_batch_check', SCRIPTS / 'fusion-batch-check.py')
BATCH = CHECK.BATCH


class Document:
    def __init__(self, documents, saved=False):
        self.documents, self.isSaved, self.closed_with = documents, saved, None

    def close(self, save):
        self.closed_with = save
        self.documents.open.remove(self)
        return True

    def activate(self):
        self.documents.active = self


class Documents:
    def __init__(self):
        # The person's own work: one saved design and one that was never saved.
        self.open = [Document(self, saved=True), Document(self)]
        self.mine = list(self.open)
        self.made = []
        self.active = self.mine[1]

    @property
    def count(self):
        return len(self.open)

    def item(self, index):
        return self.open[index]

    def add(self, kind):
        document = Document(self)
        self.open.append(document)
        self.made.append(document)
        self.active = document
        return document


class Application:
    def __init__(self):
        self.documents = Documents()
        self.messages = []
        self.userInterface = types.SimpleNamespace(messageBox=self.messages.append)

    @property
    def activeDocument(self):
        return self.documents.active


def fake_adsk(app):
    adsk = types.ModuleType('adsk')
    adsk.core = types.ModuleType('adsk.core')
    adsk.core.Application = types.SimpleNamespace(get=lambda: app)
    adsk.doEvents = lambda: None
    return {'adsk': adsk, 'adsk.core': adsk.core}


def written(rows, body):
    """A script as the writer lays one out: data, `run`, and its own id line."""
    data = json.dumps(json.dumps({'name': 'Part', 'rows': rows}))
    head = 'import json\n'
    tail = 'DESIGN = json.loads(%s)\n\n\ndef run(context):\n%s' % (data, body)
    identity = hashlib.sha256((head + tail).encode()).hexdigest()
    return "%sDUTCHMAN_SCRIPT_ID = '%s'\n%s" % (head, identity, tail)


ROWS = [{'id': 1, 'name': 'Block'}, {'id': 2, 'name': 'Off', 'suppressed': True},
        {'id': 3, 'name': 'Round'}]
EXPECTED = {'volume_mm3': 1000.0, 'area_mm2': 600.0, 'bbox_mm': [[0, 0, 0], [10, 10, 10]],
            'center_mm': [5, 5, 5], 'bodies': 1, 'faces': 6}

# A script that leaves its new document open, as every generated script does.
GOOD = '''    import adsk.core
    adsk.core.Application.get().documents.add(0)
    steps = [{'id': i, 'name': n, 'outcome': 'rebuilt', 'reason': None}
             for i, n in ((1, 'Block'), (3, 'Round'))]
    result = {'schema': 'dutchman.rebuild-result/1', 'target': 'fusion',
              'design': context['design'], 'script_id': DUTCHMAN_SCRIPT_ID, 'steps': steps,
              'finished_shape': False, 'volume_mm3': 1000.0, 'area_mm2': 600.0,
              'bbox_mm': [[0, 0, 0], [10, 10, 10]], 'center_mm': [5, 5, 5], 'bodies': 1,
              'faces': 6}
    with open(context['result_path'], 'w') as stream:
        json.dump(result, stream)
'''
RAISES = '''    import adsk.core
    adsk.core.Application.get().documents.add(0)
    raise ValueError('broken in /home/someone/parts/x.step')
'''


class Batch(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.folder = Path(self.temporary.name)
        self.app = Application()
        patch = mock.patch.dict(sys.modules, fake_adsk(self.app))
        patch.start()
        self.addCleanup(patch.stop)

    def script(self, name, body=GOOD, rows=ROWS):
        path = self.folder / (name + '.py')
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(written(rows, body), encoding='utf-8', newline='\n')
        return path

    def batch(self):
        BATCH.run({'folder': str(self.folder)})
        return (self.folder / 'fusion-results' / 'summary.md').read_text(encoding='utf-8')

    def result(self, name):
        path = self.folder / 'fusion-results' / (name + '.result.json')
        return json.loads(path.read_text(encoding='utf-8'))

    def report(self, expected=None):
        results = CHECK.load_results(self.folder / 'fusion-results')
        names = [name for name, _ in BATCH.find_scripts(str(self.folder))]
        return CHECK.table(str(self.folder), results,
                           expected or {name: EXPECTED for name in names})

    def row(self, name, text):
        line = next(line for line in text.splitlines() if line.startswith('| %s |' % name))
        return [part.strip() for part in line.strip('|').split(' | ')]

    def assert_only_new_documents_closed(self):
        documents = self.app.documents
        self.assertEqual(documents.open, documents.mine)
        self.assertEqual([d.closed_with for d in documents.mine], [None, None])
        self.assertEqual([d.closed_with for d in documents.made],
                         [False] * len(documents.made))
        self.assertIs(documents.active, documents.mine[1])

    def test_a_raising_script_does_not_stop_the_others(self):
        self.script('a', RAISES)
        self.script('b')
        summary = self.batch()
        self.assertIn('| a | raised | ValueError: broken in <path> |', summary)
        self.assertIn('| b | ran |  |', summary)
        self.assertNotIn('someone', summary)
        self.assertEqual(len(self.app.documents.made), 2)
        self.assert_only_new_documents_closed()
        text, all_match = self.report()
        self.assertFalse(all_match)
        self.assertEqual(self.row('a', text)[7], 'not matching')
        self.assertEqual(self.row('b', text)[1:8], ['yes'] * 6 + ['matching'])

    def test_a_resumed_run_skips_only_the_same_script(self):
        self.script('a')
        self.script('b')
        self.batch()
        self.script('b', GOOD + '    # written again\n')
        summary = self.batch()
        self.assertIn('| a | ran (earlier run) |', summary)
        self.assertIn('| b | ran |', summary)
        self.assertEqual(len(self.app.documents.made), 3)
        self.assert_only_new_documents_closed()

    def test_a_stop_file_stops_before_the_next_script(self):
        self.script('a', GOOD + '    open(__file__[:-4] + "stop", "w").close()\n')
        self.script('b')
        summary = self.batch()
        self.assertIn('1 of 2 scripts listed. The run was stopped.', summary)
        self.assertIn('| b | ran |', self.batch())

    def test_nothing_is_closed_when_documents_cannot_be_told_apart(self):
        self.script('a')
        with mock.patch.object(BATCH, 'among', lambda document, others: False):
            # The runner loaded by the test is the one `run` uses.
            summary = self.batch()
        self.assertIn('none was closed', summary)
        self.assertEqual(self.app.documents.count, 3)

    def test_a_changed_script_is_not_run(self):
        path = self.script('a')
        path.write_text(path.read_text(encoding='utf-8') + '# edited\n', encoding='utf-8')
        self.assertIn('| a | not run |', self.batch())
        self.assertEqual(self.app.documents.made, [])

    def test_doubtful_results_never_match(self):
        self.script('a')
        self.batch()
        good = self.result('a')
        path = self.folder / 'fusion-results' / 'a.result.json'
        failed = [good['steps'][0], dict(good['steps'][1], outcome='failed', reason='no edge')]
        for change in ({'script_id': '0' * 64}, {'steps': good['steps'][:1]},
                       {'steps': good['steps'] * 2}, {'steps': good['steps'][::-1]},
                       {'finished_shape': True}, {'finished_shape': None}, {'steps': failed},
                       {'volume_mm3': 1000.1}, {'center_mm': None}, {'bodies': 2},
                       {'faces': None}, {'error': 'Traceback\nRuntimeError: no'}):
            with self.subTest(change=list(change)):
                path.write_text(json.dumps(dict(good, **change)), encoding='utf-8')
                text, all_match = self.report()
                self.assertFalse(all_match)
                self.assertEqual(self.row('a', text)[7], 'not matching')
        path.write_text(json.dumps(dict(good, steps=failed)), encoding='utf-8')
        row = self.row('a', self.report()[0])
        self.assertEqual(row[1:7], ['no'] + ['-'] * 5)
        self.assertEqual(row[8], 'Round: no edge')

    def test_the_command_prints_the_table(self):
        self.script('a')
        self.batch()
        (self.folder / 'expected.json').write_text(json.dumps({'a': EXPECTED}), encoding='utf-8')
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(CHECK.main([str(self.folder)]), 0)
        self.assertIn('1 of 1 designs match.', out.getvalue())

    def test_shared_file_names_keep_separate_results(self):
        self.script('one.sc/part')
        self.script('two.sc/part')
        self.batch()
        self.assertEqual(self.result('one.sc')['design'], 'one.sc')
        self.assertEqual(self.result('two.sc')['design'], 'two.sc')


class Runtime(unittest.TestCase):
    """The runner with the real runtime files, assembled as the writer assembles them."""

    def test_a_real_script_runs_and_its_id_and_steps_are_read(self):
        fake = load('fusion_fake_adsk', RUNTIME / 'tests' / 'python' / 'fake_adsk.py')
        with mock.patch.dict(sys.modules), tempfile.TemporaryDirectory() as folder:
            fake.install()
            rows = [{'id': 7, 'name': 'Later', 'type': 'not_a_kind'}]
            head = ''.join((RUNTIME / 'src' / 'runtime' / name).read_text(encoding='utf-8') + '\n'
                           for name in ('core.py', 'more.py'))
            design = json.dumps({'name': 'Part', 'rows': rows, 'parameters': [], 'stop': None})
            tail = ('\n\nDESIGN = json.loads(%s)\nFINISHED_STEP = None\nEXPECTED = None\n\n\n'
                    'def run(context):\n'
                    '    run_rebuild(context, DESIGN, FINISHED_STEP, EXPECTED)\n'
                    % json.dumps(design))
            identity = hashlib.sha256((head + tail).encode()).hexdigest()
            content = "%sDUTCHMAN_SCRIPT_ID = '%s'\n%s" % (head, identity, tail)
            path = Path(folder) / 'part.py'
            path.write_text(content, encoding='utf-8', newline='\n')
            app = sys.modules['adsk.core'].Application.get()
            row = BATCH.run_script(app, 'part', str(path), folder)
            self.assertEqual(row[1], 'stopped', row)
            result = BATCH.read_result(BATCH.result_file(folder, 'part'))
            self.assertEqual((result['design'], result['script_id']), ('part', identity))
            self.assertEqual(CHECK.script_steps(content.encode()), ['7'])
            self.assertIn('Later: ', CHECK.judge(content.encode(), result, None)['reason'])


if __name__ == '__main__':
    unittest.main()
