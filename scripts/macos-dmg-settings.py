"""dmgbuild settings; all coordinates are points in the installation window."""
from pathlib import Path

stage = Path(defines["stage"])
# LZMA: the smallest download. Every macOS that runs Dutchman (11 and newer) opens it.
format = "ULMO"
filesystem = "HFS+"
# macos-dmg.sh measures the files: dmgbuild's own estimate can be too small, and it goes on
# when a copy then fails. The finished image is shrunk to what it holds.
size = defines["size"]
files = [str(stage / "Dutchman Convert.app"), str(stage / "Read me first.txt")]
symlinks = {"Applications": "/Applications"}
icon = defines["volume_icon"]
background = defines["background"]
window_rect = ((100, 100), (640, 500))
default_view = "icon-view"
show_toolbar = False
show_sidebar = False
show_status_bar = False
show_tab_view = False
show_pathbar = False
include_icon_view_settings = True
include_list_view_settings = False
arrange_by = None
label_pos = "bottom"
icon_size = 112
text_size = 13
icon_locations = {
    "Dutchman Convert.app": (180, 190),
    "Applications": (460, 190),
    "Read me first.txt": (320, 322),
}
