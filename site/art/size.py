"""Changes the size of a window of the hidden test app: python size.py <windows.json> <part of the title> <width> <height>"""
import ctypes
import json
import sys

user = ctypes.windll.user32
user.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
NO_MOVE, NO_ORDER, NO_ACTIVATE, NO_OWNER_ORDER = 0x2, 0x4, 0x10, 0x200
path, name, w, h = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
for x in json.load(open(path)):
    if name in x["title"]:
        user.SetWindowPos(ctypes.c_void_p(x["handle"]), None, 0, 0, w, h, NO_MOVE | NO_ORDER | NO_ACTIVATE | NO_OWNER_ORDER)
