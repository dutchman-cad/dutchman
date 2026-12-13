#!/usr/bin/env python3
"""Compare per-feature outcomes without printing source identities or names."""
from collections import Counter, defaultdict
import json
from pathlib import Path
import sys

KINDS = frozenset(('sketch', 'spatial_sketch', 'extrude', 'revolve', 'fillet',
                   'chamfer', 'loft', 'sweep', 'hole', 'pattern', 'base_feature',
                   'datum_plane', 'combine', 'thread'))
STATUSES = frozenset(('mapped', 'blocked', 'left_out', 'not_needed'))


def rows(report):
    history = report.get('history', {})
    features = history.get('features')
    if not isinstance(features, list):
        raise ValueError('history features unavailable')
    return features


def compare(before, after):
    old, new = rows(before), rows(after)
    keyed = [defaultdict(list), defaultdict(list)]
    for side, (table, features) in enumerate(zip(keyed, (old, new))):
        for slot, row in enumerate(features):
            identity = row.get('source_id')
            key = ('identity', identity, json.dumps(row.get('variant'), sort_keys=True)) if identity else (
                'ordinal', row.get('ordinal'), json.dumps(row.get('variant'), sort_keys=True))
            # Missing ordinals cannot be matched by array position after projection changes.
            if not identity and row.get('ordinal') is None:
                key = ('unmatched', side, slot)
            table[key].append((slot, row))
    lost = []
    gained = 0
    ambiguous = 0
    for key in keyed[0].keys() | keyed[1].keys():
        left, right = keyed[0].get(key, []), keyed[1].get(key, [])
        if len(left) > 1 or len(right) > 1:
            ambiguous += 1
            continue
        if not left or not right:
            continue
        old_slot, old_row = left[0]
        new_slot, new_row = right[0]
        if old_row.get('status') == 'mapped' and new_row.get('status') != 'mapped':
            kind = old_row.get('kind')
            status = new_row.get('status')
            lost.append({'old_slot': old_slot, 'new_slot': new_slot,
                         'kind': kind if kind in KINDS else 'other',
                         'before': 'mapped', 'after': status if status in STATUSES else 'unknown'})
        gained += old_row.get('status') != 'mapped' and new_row.get('status') == 'mapped'
    return {'before_counts': dict(Counter(row.get('status') if row.get('status') in STATUSES else 'unknown' for row in old)),
            'after_counts': dict(Counter(row.get('status') if row.get('status') in STATUSES else 'unknown' for row in new)),
            'lost': sorted(lost, key=lambda row: row['old_slot']), 'gained': gained,
            'ambiguous_keys': ambiguous,
            'unmatched_before': sum(len(value) for key, value in keyed[0].items() if key not in keyed[1]),
            'unmatched_after': sum(len(value) for key, value in keyed[1].items() if key not in keyed[0])}


def main():
    if sys.argv[1:] in (['--help'], ['-h']):
        print('Usage: profile-comparison.py BEFORE_REPORT AFTER_REPORT')
        return 0
    if len(sys.argv) != 3:
        print('pass exactly two conversion reports; input details withheld', file=sys.stderr)
        return 2
    try:
        reports = []
        for name in sys.argv[1:]:
            path = Path(name)
            if path.stat().st_size > 64 * 1024 * 1024:
                raise ValueError('report exceeds the size limit')
            with path.open() as stream:
                reports.append(json.load(stream))
        result = compare(*reports)
        output = Path(__file__).resolve().parent.parent / '.lane/out/profile-regressions.counts.txt'
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(json.dumps(result, indent=2) + '\n')
        print(json.dumps(result))
    except (OSError, ValueError, TypeError, KeyError, AttributeError, RecursionError):
        print('comparison unavailable; input details withheld', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
