"""Keep watch event documentation aligned with the unchanged stdout emitter."""
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]


class WatchJsonDocsTests(unittest.TestCase):
    def test_watch_events_and_fields_have_examples(self):
        source = (ROOT / 'crates/dutchman/src/watch.rs').read_text()
        docs = (ROOT / 'docs/json.md').read_text()
        section = docs.split('## Watch events:', 1)[1].split('Watcher events and state contain paths;', 1)[0]
        schema = re.search(r'pub const SCHEMA: &str = "([^"]+)";', source)[1]

        # Inspect the actual emit calls and the publication outcome branches, rather
        # than keeping a second hand-maintained event list in this test.
        calls = re.findall(r'\bemit\(\s*command,\s*([^,]+),', source)
        self.assertTrue(calls, 'No watch emit calls found')
        kinds = set()
        for argument in calls:
            argument = argument.strip()
            if argument == 'outcome':
                branches = source.split('let outcome = ', 1)[1].split('let relative = ', 1)[0]
                branches = re.sub(r'with_extension\(if .*?\}\)', '', branches, flags=re.S)
                values = re.findall(r'^ *"([^"]+)"\n *\}(?: else \{|;)?$', branches, re.M)
                self.assertTrue(values, 'No publication outcomes found')
                kinds.update(values)
            else:
                self.assertRegex(argument, r'^"[^"]+"$', 'Handle new event expressions here')
                kinds.add(json.loads(argument))

        emitter = source.split('pub(crate) fn write_event(', 1)[1]
        payload = re.search(r'let event = json!\(\{(.*?)\}\);', emitter, re.S)[1]
        fields = set(re.findall(r'"([^"]+)"\s*:', payload))
        self.assertTrue(fields, 'No emitted fields found')
        documented_fields = set(re.findall(r'^\| `([^`]+)` \|', section, re.M))
        self.assertEqual(fields, documented_fields)
        event_row = next(line for line in section.splitlines() if line.startswith('| `event` |'))
        self.assertEqual(kinds, set(re.findall(r'`"([^"]+)"`', event_row)))

        examples = []
        for block in re.findall(r'```jsonl?\n(.*?)\n```', section, re.S):
            for line in block.splitlines():
                example = json.loads(line)
                self.assertEqual(example['schema'], schema)
                self.assertEqual(set(example), fields)
                self.assertIsInstance(example['path'], str)
                self.assertIsInstance(example['elapsed_ms'], int)
                self.assertGreaterEqual(example['elapsed_ms'], 0)
                self.assertIsInstance(example['message'], str)
                self.assertTrue(example['report'] is None or isinstance(example['report'], dict))
                examples.append(example)
        self.assertEqual(kinds, {example['event'] for example in examples})


if __name__ == '__main__':
    unittest.main()
