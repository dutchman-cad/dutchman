"""Structural checks on rendered pages, using only Python's offline HTML parser."""
import json
import sys
from html.parser import HTMLParser


class Page(HTMLParser):
    def __init__(self, html):
        super().__init__(convert_charrefs=True)
        self.stack = []
        self.nodes = []
        self.feed(html)
        assert not self.stack, self.stack

    def handle_starttag(self, tag, attrs):
        node = {"tag": tag, "attrs": dict(attrs), "children": [], "text": ""}
        if self.stack:
            self.stack[-1]["children"].append(node)
        self.nodes.append(node)
        if tag not in {"area", "base", "br", "col", "embed", "hr", "img", "input",
                       "link", "meta", "param", "source", "track", "wbr"}:
            self.stack.append(node)

    def handle_endtag(self, tag):
        assert self.stack and self.stack[-1]["tag"] == tag, tag
        self.stack.pop()

    def handle_data(self, data):
        for node in self.stack:
            node["text"] += data

    def tags(self, tag):
        return [node for node in self.nodes if node["tag"] == tag]

    def check(self, language):
        assert self.tags("html")[0]["attrs"].get("lang") == language
        previous = 0
        headings = [node for node in self.nodes
                    if node["tag"] in {"h1", "h2", "h3", "h4", "h5", "h6"}]
        assert len(self.tags("h1")) == 1
        for node in headings:
            level = int(node["tag"][1])
            assert level <= previous + 1, node
            assert node["text"].strip(), node
            previous = level
        for node in self.tags("details"):
            assert node["children"][0]["tag"] == "summary", node
            assert node["children"][0]["text"].strip(), node
        for node in self.tags("th"):
            assert node["attrs"].get("scope") in {"row", "col", "rowgroup", "colgroup"}
        for node in self.tags("tr"):
            assert any(child["tag"] == "th" for child in node["children"]), node
        for node in self.tags("img"):
            assert "alt" in node["attrs"], node
        for node in self.tags("svg"):
            assert node["attrs"].get("aria-hidden") == "true", node


results, index, problem = [Page(html) for html in json.load(sys.stdin)]
# The server's visible UI is English, independently of the desktop UI's locale.
for page in (results, index, problem):
    page.check("en")
assert len(results.tags("h2")) == 3
assert results.tags("h3"), "Exercise the failed-conversion instructions"
assert "partial <part>.f3d" in results.tags("h2")[0]["text"]
assert "Incomplete" in results.tags("section")[0]["text"]
assert len(results.tags("details")) == 3
assert any("Developer details" in node["text"] for node in results.tags("summary"))
assert all("open" not in node["attrs"] for node in results.tags("details"))
assert index.tags("table") and index.tags("th"), "Exercise table semantics"
