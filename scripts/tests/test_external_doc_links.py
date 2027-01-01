"""Keep public documentation links HTTPS, tracking-free, and on reviewed hosts.

This test only parses text; it never imports or invokes the network link checker.
Scan code examples too, including URLs with unresolved path variables.
"""

from html import unescape
from pathlib import Path
import re
import unittest
from urllib.parse import parse_qsl, urlsplit

ROOT = Path(__file__).resolve().parents[2]
# Exact hosts: adding a new public destination requires review here.
ALLOWED_HOSTS = frozenset({
    "github.com", "api.github.com", "raw.githubusercontent.com",
    "dutchmancad.xyz", "fixtures.dutchmancad.xyz", "progress.dutchmancad.xyz",
    "cad.onshape.com", "onshape-public.github.io",
    "wiki.freecad.org", "freecad.github.io", "tscircuit.com",
    "learn.microsoft.com", "support.microsoft.com",
    "brew.sh", "scoop.sh", "semver.org", "modelcontextprotocol.io", "discord.gg",
    "drive.google.com",
})
URL_RE = re.compile(r"(?:[a-zA-Z][a-zA-Z0-9+.-]*:)?//[^\s<>\"'`)\]]+")


def link_errors(text):
    """Yield line-numbered policy failures, without resolving any URL."""
    for number, line in enumerate(text.splitlines(), 1):
        for match in URL_RE.finditer(line):
            url = unescape(match.group()).rstrip(".,;:!?")
            try:
                parts = urlsplit(url)
                host = parts.hostname or ""
            except ValueError:
                yield f"{number}: cannot parse URL: {url}"
                continue
            # Local services and IANA-reserved examples are not external sites.
            example = any(host == domain or host.endswith("." + domain)
                          for domain in ("example.com", "example.net", "example.org"))
            if host in {"localhost", "127.0.0.1", "::1"} or example:
                continue
            if parts.scheme.lower() != "https":
                yield f"{number}: use HTTPS: {url}"
            if host not in ALLOWED_HOSTS:
                yield f"{number}: host needs review in ALLOWED_HOSTS: {url}"
            if parts.username is not None or parts.password is not None:
                yield f"{number}: remove URL credentials: {url}"
            if any(key.lower().startswith("utm_")
                   for key, _ in parse_qsl(parts.query, keep_blank_values=True)):
                yield f"{number}: remove tracking parameters: {url}"


class ExternalDocLinks(unittest.TestCase):
    def test_documentation_links(self):
        files = [ROOT / "README.md", *sorted((ROOT / "docs").rglob("*.md"))]
        failures = [f"{path.relative_to(ROOT)}:{error}"
                    for path in files
                    for error in link_errors(path.read_text(encoding="utf-8"))]
        self.assertEqual(failures, [], "\n" + "\n".join(failures))

    def test_link_syntaxes_and_examples_are_scanned(self):
        for text in (
            "[link](http://github.com/a)", "![image](http://github.com/a)",
            "[ref]: http://github.com/a", '<a href="http://github.com/a">',
            "<http://github.com/a>", "```sh\ncurl http://github.com/$VERSION\n```",
            "//github.com/a", "ftp://github.com/a",
        ):
            with self.subTest(text=text):
                self.assertTrue(list(link_errors(text)))

    def test_tracking_query_keys(self):
        for query in ("utm_source=a", "ok=1&amp;utm_campaign=b", "UTM_MEDIUM=x",
                      "%75tm_source=a", "utm_empty"):
            with self.subTest(query=query):
                self.assertTrue(list(link_errors("https://github.com/a?" + query)))
        self.assertEqual(list(link_errors("https://github.com/a?q=utm_source#utm_medium")), [])

    def test_hosts_are_exact(self):
        for host in ("github.com.evil.test", "notgithub.com", "new.example.dev"):
            with self.subTest(host=host):
                self.assertTrue(list(link_errors("https://" + host)))
        self.assertEqual(list(link_errors("https://GITHUB.COM/a")), [])

    def test_local_and_reserved_examples(self):
        for url in ("http://localhost:11434/v1", "http://127.0.0.1:8080/",
                    "https://cad.example.org", "https://example.com/a"):
            with self.subTest(url=url):
                self.assertEqual(list(link_errors(url)), [])


if __name__ == "__main__":
    unittest.main()
