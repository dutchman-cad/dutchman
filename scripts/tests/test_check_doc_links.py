import importlib.util
import json
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "check_doc_links", Path(__file__).resolve().parent.parent / "check-doc-links.py"
)
mod = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(mod)

HITS = {}


class Handler(BaseHTTPRequestHandler):
    def _respond(self):
        HITS[self.path] = HITS.get(self.path, 0) + 1
        if self.path == "/ok":
            self.send_response(200)
        elif self.path == "/gone":
            self.send_response(404)
        elif self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/ok")
        elif self.path == "/limited":
            self.send_response(429)
        elif self.path == "/nohead":
            self.send_response(405 if self.command == "HEAD" else 200)
        elif self.path == "/flaky":
            self.send_response(503 if HITS[self.path] == 1 else 200)
        else:
            self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()

    do_HEAD = do_GET = _respond

    def log_message(self, *args):
        pass


class Extract(unittest.TestCase):
    def urls(self, text):
        return [u for u, _ in mod.extract(text)[0]]

    def test_markdown_and_bare(self):
        text = "See [guide](https://github.com/dutchman-cad/dutchman/releases) and\nhttps://dutchmancad.xyz/a, or <https://dutchmancad.xyz/b>."
        self.assertEqual(
            self.urls(text),
            [
                "https://github.com/dutchman-cad/dutchman/releases",
                "https://dutchmancad.xyz/a",
                "https://dutchmancad.xyz/b",
            ],
        )

    def test_line_numbers(self):
        links, _ = mod.extract("a\n\nhttps://dutchmancad.xyz/x\n")
        self.assertEqual(links, [("https://dutchmancad.xyz/x", 3)])

    def test_code_block_curl(self):
        text = "```sh\ncurl -fLO https://github.com/dutchman-cad/dutchman/releases/x.tgz\n```\n"
        self.assertEqual(self.urls(text), ["https://github.com/dutchman-cad/dutchman/releases/x.tgz"])

    def test_variables_expand(self):
        text = (
            "```sh\n"
            "VERSION=1.2.3 TARGET=linux\n"
            "base=https://github.com/dutchman-cad/dutchman/releases/download/v$VERSION\n"
            'curl -fLO "$base/dutchman-$VERSION-${TARGET}.tar.gz"\n'
            "```\n"
        )
        self.assertEqual(
            self.urls(text),
            [
                "https://github.com/dutchman-cad/dutchman/releases/download/v1.2.3/dutchman-1.2.3-linux.tar.gz",
            ],
        )

    def test_unresolved_variable_and_placeholder_skipped(self):
        links, skipped = mod.extract(
            "curl https://dutchmancad.xyz/$UNKNOWN/a\nhttps://dutchmancad.xyz/v<name>\nhttps://dutchmancad.xyz/vX.Y.Z\n"
        )
        self.assertEqual(links, [])
        self.assertEqual(len(skipped), 3)

    def test_variables_reset_between_blocks(self):
        links, skipped = mod.extract("```\nV=1\n```\n```\nhttps://dutchmancad.xyz/$V\n```\n")
        self.assertEqual(links, [])
        self.assertEqual(len(skipped), 1)


class Domains(unittest.TestCase):
    def test_filter(self):
        yes = [
            "https://github.com/dutchman-cad/dutchman/releases",
            "https://dutchmancad.xyz/",
            "https://fixtures.dutchmancad.xyz/booklet.pdf",
        ]
        no = [
            "https://github.com/other/repo",
            "https://example.com/dutchmancad.xyz",
            "https://notdutchmancad.xyz/",
            "https://github.com/dutchman-cadx/x",
        ]
        for url in yes:
            self.assertTrue(mod.is_checked(url), url)
        for url in no:
            self.assertFalse(mod.is_checked(url), url)

    def test_fragment_ignored(self):
        self.assertEqual(mod.strip_fragment("https://dutchmancad.xyz/a#b"), "https://dutchmancad.xyz/a")


class Network(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = HTTPServer(("127.0.0.1", 0), Handler)
        cls.base = f"http://127.0.0.1:{cls.server.server_port}"
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()

    def check(self, path):
        return mod.check_url(self.base + path, timeout=5, backoff=(0.01, 0.01))[0]

    def test_ok(self):
        self.assertEqual(self.check("/ok"), mod.OK)

    def test_404_fails(self):
        self.assertEqual(self.check("/gone"), mod.FAIL)

    def test_redirect_passes(self):
        self.assertEqual(self.check("/redirect"), mod.OK)

    def test_429_warns(self):
        HITS.clear()
        self.assertEqual(self.check("/limited"), mod.WARN)
        self.assertEqual(HITS["/limited"], 3)

    def test_head_refused_falls_back_to_get(self):
        self.assertEqual(self.check("/nohead"), mod.OK)

    def test_5xx_retried_once(self):
        HITS.clear()
        self.assertEqual(self.check("/flaky"), mod.OK)

    def test_network_error_warns(self):
        state, _ = mod.check_url("http://127.0.0.1:1/x", timeout=1)
        self.assertEqual(state, mod.WARN)

    def test_cache_reuse(self):
        HITS.clear()
        cache = {}
        url = self.base + "/ok"
        mod.check_urls([url], cache, now=1000.0)
        self.assertEqual(HITS["/ok"], 1)
        again = mod.check_urls([url], cache, now=1000.0 + 3600)
        self.assertEqual(again[url], (mod.OK, "cached"))
        self.assertEqual(HITS["/ok"], 1)
        mod.check_urls([url], cache, now=1000.0 + 25 * 3600)
        self.assertEqual(HITS["/ok"], 2)

    def test_failures_not_cached(self):
        cache = {}
        mod.check_urls([self.base + "/gone"], cache, now=1.0)
        self.assertEqual(cache, {})

    def test_main_exit_codes_and_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            good = Path(tmp) / "good.md"
            bad = Path(tmp) / "bad.md"
            good.write_text("nothing to check here\n")
            bad.write_text("x\n")
            cache = str(Path(tmp) / "c" / "cache.json")
            self.assertEqual(mod.main(["--cache", cache, "--files", str(good)]), 0)
            self.assertTrue(json.loads(Path(cache).read_text()) == {})


if __name__ == "__main__":
    unittest.main()
