"""Run dmgbuild with its own arguments, but without a Finder bookmark to the background picture.

dmgbuild records the picture twice: as an alias, which every Finder follows, and as a bookmark
(`pBBk`). A Finder that can't resolve that bookmark shows a plain window and ignores the alias.
"""
from dmgbuild import core
from dmgbuild.__main__ import main


class NoBookmark:
    @staticmethod
    def for_file(_path):
        return None


core.Bookmark = NoBookmark

if __name__ == "__main__":
    main()
