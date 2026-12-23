import os

format = "UDZO"
files = [defines["app"]]
symlinks = {"Applications": "/Applications"}
background = os.path.join(defines["work"], "install.png")
window_rect = ((80, 80), (720, 480))
icon_size = 88
text_size = 13
icon_locations = {"Tanda Libre.app": (158, 76), "Applications": (562, 76)}
