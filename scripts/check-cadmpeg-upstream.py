#!/usr/bin/env python3
"""Every commit the pinned cadmpeg fork carries beyond cadmpeg's own main should be on its way upstream.

    scripts/check-cadmpeg-upstream.py [--pin SHA] [--repo DIR] [--upstream-ref REF] [--strict] [--override REASON]

Fork-only commits are the `+` lines of `git cherry -v <upstream main> <pin>` (compared by patch, so a squash merge
still counts as missing). Each passes when its message has `Upstream: cadmpeg/cadmpeg#NNNN` naming an open or merged
pull request, or `Upstream: none: <reason>`. A commit marked `(cherry picked from commit X)` also passes on X's line.

Without --strict the failing commits are listed as a warning and the exit status is 0. With --strict the exit status is
1, unless --override gives a reason; the line to put in the pin tag's message is then printed. Without --repo a
temporary clone of both repositories is made. --pin defaults to the rev in Cargo.toml.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

UPSTREAM = "https://github.com/cadmpeg/cadmpeg"
FORK = "https://github.com/raykholo/cadmpeg"
PR_LINE = re.compile(r"^Upstream:[ \t]*cadmpeg/cadmpeg#(\d+)[ \t]*$", re.M)
NONE_LINE = re.compile(r"^Upstream:[ \t]*none:[ \t]*(\S.*)$", re.M)
PICKED = re.compile(r"\(cherry picked from commit ([0-9a-f]{7,40})\)")


def git(repo, *args):
    return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True, errors="replace").stdout


def message(repo, sha):
    try:
        return git(repo, "log", "-1", "--format=%B", sha, "--")
    except subprocess.CalledProcessError:
        return ""


def pr_state(number):
    """'open', 'merged', 'closed' or None when GitHub could not be asked."""
    result = subprocess.run(["gh", "api", f"repos/cadmpeg/cadmpeg/pulls/{number}"], capture_output=True, text=True)
    if result.returncode != 0:
        return None
    pull = json.loads(result.stdout)
    return "merged" if pull.get("merged_at") else pull.get("state")


def fork_only(repo, upstream_ref, pin):
    for line in git(repo, "cherry", "-v", upstream_ref, pin).splitlines():
        mark, sha, *subject = line.split(" ", 2)
        if mark == "+":
            yield sha, subject[0] if subject else ""


def problem(repo, sha, state=pr_state):
    """None when the commit says where it stands upstream, else what is wrong with it."""
    seen, queue, closed = set(), [sha], []
    while queue:
        current = queue.pop(0)
        if current in seen:
            continue
        seen.add(current)
        text = message(repo, current)
        if NONE_LINE.search(text):
            return None
        for number in PR_LINE.findall(text):
            found = state(int(number))
            if found in ("open", "merged"):
                return None
            closed.append(f"#{number} is {found or 'unverified (GitHub did not answer)'}")
        queue += PICKED.findall(text)
    return ", ".join(closed) if closed else "no Upstream line"


def check(repo, upstream_ref, pin, state=pr_state):
    total, failing = 0, []
    for sha, subject in fork_only(repo, upstream_ref, pin):
        total += 1
        why = problem(repo, sha, state)
        if why:
            failing.append((sha, subject, why))
    return total, failing


def pinned_rev(cargo_toml):
    revs = set(re.findall(r'^cadmpeg[\w-]*\s*=.*raykholo/cadmpeg.*rev\s*=\s*"([0-9a-f]{40})"', cargo_toml, re.M))
    if len(revs) > 1:
        raise SystemExit(f"Cargo.toml pins more than one cadmpeg rev: {', '.join(sorted(revs))}")
    return revs.pop() if revs else None


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pin")
    parser.add_argument("--repo")
    parser.add_argument("--upstream-ref", default="origin/main")
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--override", metavar="REASON")
    options = parser.parse_args(argv)
    pin = options.pin or pinned_rev((Path(__file__).resolve().parent.parent / "Cargo.toml").read_text())
    if not pin:
        print("Cargo.toml does not pin the cadmpeg fork: nothing to check.")
        return 0
    with tempfile.TemporaryDirectory() as scratch:
        repo = options.repo
        if not repo:
            repo = scratch
            subprocess.run(["git", "init", "-q", "--bare", repo], check=True)
            git(repo, "fetch", "-q", "--no-tags", UPSTREAM, "+refs/heads/main:refs/remotes/origin/main")
            git(repo, "fetch", "-q", "--no-tags", FORK, pin)
        total, failing = check(repo, options.upstream_ref, pin)
    print(f"cadmpeg {pin[:10]}: {total} fork-only commits, {len(failing)} without a place upstream.")
    for sha, subject, why in failing:
        print(f"  {sha[:10]} {subject}  ({why})")
    if not failing:
        return 0
    print('Add "Upstream: cadmpeg/cadmpeg#NNNN" or "Upstream: none: <reason>" to each commit message.')
    if options.override:
        print(f"Override. Put this line in the pin tag's message:\nUpstream-check override: {len(failing)} commits; {options.override}")
        return 0
    if options.strict:
        return 1
    if os.environ.get("GITHUB_ACTIONS"):
        print(f"::warning title=cadmpeg pin::{len(failing)} of {total} fork-only commits have no upstream pull request or reason")
    return 0


if __name__ == "__main__":
    sys.exit(main())
