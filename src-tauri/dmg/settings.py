# dmgbuild settings for the Mac disk image: the app and an Applications
# shortcut side by side on the background picture, so installing is one drag.
# Used by scripts/make-dmg.sh:  -D app=<path to .app> -D here=<this folder>
# dmgbuild writes Finder's layout file itself, so the layout holds on build
# machines where Finder cannot be scripted.
import os.path

here = defines["here"]  # noqa: F821 (dmgbuild provides defines)
app = defines["app"]  # noqa: F821
app_name = os.path.basename(app.rstrip("/"))

format = "UDZO"
filesystem = "HFS+"
# "Open me first" says what macOS shows on the first open and the one
# Terminal line that gets past it, for people who never read the guide.
help_file = os.path.join(here, "Open me first.txt")
files = [app, help_file]
symlinks = {"Applications": "/Applications"}
# No hide_extensions: it writes Finder information onto the app bundle, which
# breaks `codesign --verify --strict` (Finder hides ".app" by itself anyway).

# The disk icon in Finder's sidebar and on the desktop.
icon = os.path.join(here, "..", "icons", "icon.icns")

# background.png plus background@2x.png next to it: dmgbuild joins them so
# Retina screens get the sharp one.
background = os.path.join(here, "background.png")

show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
show_icon_preview = False
show_item_info = False

# Window frame: the 660 x 540 picture plus the title bar.
window_rect = ((200, 100), (660, 568))
default_view = "icon-view"
arrange_by = None
icon_size = 128
text_size = 13
label_pos = "bottom"
icon_locations = {
    app_name: (170, 170),
    "Applications": (490, 170),
    "Open me first.txt": (330, 420),
}
