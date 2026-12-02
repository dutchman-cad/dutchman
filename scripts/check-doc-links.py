#!/usr/bin/env python3
"""Check that the links in the docs still resolve.

Scans README.md, docs/**/*.md and skills/**/*.md for Markdown links and bare URLs (code blocks
included, so curl lines are checked too) and requests each unique one. Only links on
github.com/dutchman-cad/* and dutchmancad.xyz (and its subdomains) are checked; others are
ignored. Anchors (#fragment) are ignored.

Shell variables: a line like `VERSION=0.2.6` or `base=https://.../v$VERSION` in the same file
sets a value that later `$VERSION`, `${VERSION}` and `"$base/..."` uses expand to, using the
values the doc itself gives. A URL that still has a variable or a placeholder (`<name>`, `X.Y.Z`) is skipped and listed.

Failures (exit 1): 404, 410 and other 4xx. Warnings (exit 0): 429 after backoff, 5xx and
network errors after one retry. Results that were OK are cached for 24 hours.

Usage: python3 -I scripts/check-doc-links.py [--cache FILE] [--files FILE ...]
"""

import argparse
import concurrent.futures
import json
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

USER_AGENT = "dutchman-doc-links"
TIMEOUT = 10
CACHE_TTL = 24 * 60 * 60
BACKOFF = (2, 5, 10)

URL_RE = re.compile(r"https?://[^\s>\"'`)\]]+")
PLACEHOLDER_RE = re.compile(r"[<{]|X\.Y\.Z|\$")
VAR_RE = re.compile(r"\$(?:\{(\w+)\}|(\w+))")
ASSIGN_RE = re.compile(r"(\w+)=(\"[^\"]*\"|'[^']*'|\S+)")
TRAILING = ".,;:!?*_"

OK, FAIL, WARN = "ok", "fail", "warn"


def doc_files(root):
    root = Path(root)
    files = []
    if (root / "README.md").is_file():
        files.append(root / "README.md")
    for sub in ("docs", "skills"):
        files.extend(sorted((root / sub).rglob("*.md")))
    return files


def expand(text, env):
    return VAR_RE.sub(lambda m: env.get(m.group(1) or m.group(2), m.group(0)), text)


def extract(text):
    """Return (links, skipped): links is a list of (url, line); skipped of (url, line)."""
    links, skipped = [], []
    env = {}
    for number, raw in enumerate(text.splitlines(), 1):
        if raw.lstrip().startswith("```"):
            env = {}
        # Leading `NAME=value` words (also after `export`) set a value for later lines.
        words = re.sub(r"^\s*export\s+", "", raw)
        position = 0
        assignment_only = False
        while True:
            match = ASSIGN_RE.match(words, position)
            if not match:
                break
            value = match.group(2).strip("\"'")
            env[match.group(1)] = expand(value, env)
            position = match.end()
            assignment_only = not words[position:].strip()
            while position < len(words) and words[position] == " ":
                position += 1
        if assignment_only:
            continue  # a prefix such as base=https://.../download, not a page
        for url in URL_RE.findall(expand(raw, env)):
            url = url.rstrip(TRAILING)
            if PLACEHOLDER_RE.search(url):
                skipped.append((url, number))
            else:
                links.append((url, number))
    return links, skipped


def is_checked(url):
    parts = urllib.parse.urlsplit(url)
    host = (parts.hostname or "").lower()
    if host == "github.com":
        return parts.path.lower().startswith("/dutchman-cad/")
    return host == "dutchmancad.xyz" or host.endswith(".dutchmancad.xyz")


def strip_fragment(url):
    return urllib.parse.urldefrag(url)[0]


def request(url, method, timeout):
    headers = {"User-Agent": USER_AGENT}
    if method == "GET":
        headers["Range"] = "bytes=0-0"
    req = urllib.request.Request(url, method=method, headers=headers)
    with urllib.request.urlopen(req, timeout=timeout) as response:
        return response.status


def check_url(url, timeout=TIMEOUT, backoff=BACKOFF):
    """Return (state, detail) for one URL."""
    method = "HEAD"
    retried = False
    delays = list(backoff)
    while True:
        try:
            request(url, method, timeout)
            return OK, "ok"
        except urllib.error.HTTPError as error:
            code = error.code
            error.close()
            if method == "HEAD" and code in (400, 403, 405, 501):
                method = "GET"
                continue
            if code == 429:
                if delays:
                    time.sleep(delays.pop(0))
                    continue
                return WARN, "HTTP 429 (rate limited)"
            if code >= 500:
                if not retried:
                    retried = True
                    continue
                return WARN, f"HTTP {code}"
            if 200 <= code < 400:
                return OK, "ok"
            return FAIL, f"HTTP {code}"
        except (urllib.error.URLError, OSError, ValueError) as error:
            if not retried:
                retried = True
                continue
            return WARN, f"network error: {getattr(error, 'reason', error)}"


def load_cache(path):
    try:
        data = json.loads(Path(path).read_text())
        return data if isinstance(data, dict) else {}
    except (OSError, ValueError):
        return {}


def save_cache(path, cache):
    try:
        path = Path(path)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(cache, indent=1, sort_keys=True))
    except OSError as error:
        print(f"note: could not write cache: {error}", file=sys.stderr)


def check_urls(urls, cache, now=None, workers=8, timeout=TIMEOUT, backoff=BACKOFF):
    """Check each URL, reusing cached OKs younger than 24 h. Returns {url: (state, detail)}."""
    now = time.time() if now is None else now
    results, todo = {}, []
    for url in urls:
        entry = cache.get(url)
        if entry and entry.get("state") == OK and now - entry.get("time", 0) < CACHE_TTL:
            results[url] = (OK, "cached")
        else:
            todo.append(url)
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
        futures = {pool.submit(check_url, url, timeout, backoff): url for url in todo}
        for future in concurrent.futures.as_completed(futures):
            url = futures[future]
            results[url] = future.result()
            if results[url][0] == OK:
                cache[url] = {"state": OK, "time": now}
            else:
                cache.pop(url, None)
    return results


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--cache", default=".cache/doc-links.json")
    parser.add_argument("--files", nargs="+", help="check only these files")
    parser.add_argument("--root", default=".", help="repository root (default: .)")
    args = parser.parse_args(argv)

    files = [Path(f) for f in args.files] if args.files else doc_files(args.root)
    where = {}  # url -> [(file, line)]
    skipped = []
    for path in files:
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            print(f"error: cannot read {path}: {error}", file=sys.stderr)
            return 1
        links, skip = extract(text)
        skipped.extend((path, line, url) for url, line in skip)
        for url, line in links:
            url = strip_fragment(url)
            if is_checked(url):
                where.setdefault(url, []).append((path, line))

    cache = load_cache(args.cache)
    results = check_urls(sorted(where), cache)
    save_cache(args.cache, cache)

    for path, line, url in skipped:
        print(f"skipped (placeholder or unresolved variable): {path}:{line}: {url}")
    warnings = [(u, r[1]) for u, r in sorted(results.items()) if r[0] == WARN]
    failures = [(u, r[1]) for u, r in sorted(results.items()) if r[0] == FAIL]
    for url, detail in warnings:
        first = where[url][0]
        print(f"warning: {first[0]}:{first[1]}: {url}: {detail}")
    if failures:
        print(f"\n{'location':<36} {'status':<10} url")
        for url, detail in failures:
            for path, line in where[url]:
                print(f"{f'{path}:{line}':<36} {detail:<10} {url}")
    print(
        f"\nChecked {len(where)} links in {len(files)} files: "
        f"{len(failures)} broken, {len(warnings)} warnings, {len(skipped)} skipped."
    )
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
