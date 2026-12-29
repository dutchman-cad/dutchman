"""dmgbuild settings; all coordinates are points in the installation window."""
from pathlib import Path

stage = Path(defines["stage"])
format = "UDZO"
filesystem = "HFS+"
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
    "Read me first.txt": (320, 332),
}
