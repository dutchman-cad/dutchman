#!/usr/bin/env python3
"""Copy the GUI unit-test executable from Cargo's JSON compiler messages."""
import json
from pathlib import Path
import shutil
import sys


def collect(messages, destination):
    executables = [message['executable'] for message in messages
                   if message.get('reason') == 'compiler-artifact'
                   and message.get('target', {}).get('name') == 'dutchman_gui'
                   and message.get('profile', {}).get('test')
                   and message.get('executable')]
    if len(executables) != 1:
        raise ValueError(f'Expected one GUI test executable, found {len(executables)}')
    shutil.copyfile(executables[0], destination)


if __name__ == '__main__':
    with Path(sys.argv[1]).open(encoding='utf-8') as source:
        collect([json.loads(line) for line in source if line.strip()], sys.argv[2])
