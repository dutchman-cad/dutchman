"""Capture stderr through a Linux PTY, leaving stdout piped independently."""

import errno
import json
import os
import pty
import subprocess
import sys
import termios
import threading

master, slave = pty.openpty()
# Preserve the program's exact newlines rather than the terminal's CRLF mapping.
attributes = termios.tcgetattr(slave)
attributes[1] &= ~termios.OPOST
termios.tcsetattr(slave, termios.TCSANOW, attributes)
chunks = []


def drain():
    while True:
        try:
            chunk = os.read(master, 65536)
        except OSError as error:
            if error.errno == errno.EIO:
                return
            raise
        if not chunk:
            return
        chunks.append(chunk)


reader = threading.Thread(target=drain)
reader.start()
try:
    child = subprocess.Popen(
        sys.argv[1:], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=slave
    )
    os.close(slave)
    try:
        stdout, _ = child.communicate(timeout=60)
    except subprocess.TimeoutExpired:
        child.kill()
        child.communicate()
        raise
    reader.join(timeout=5)
    assert not reader.is_alive(), "stderr PTY did not close"
    print(json.dumps({
        "code": child.returncode,
        "stdout": stdout.decode(),
        "stderr": b"".join(chunks).decode(),
    }))
finally:
    os.close(master)
