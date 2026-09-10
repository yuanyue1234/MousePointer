from __future__ import annotations

import os
import sys


if sys.platform == "win32" and getattr(sys, "frozen", False):
    system_icu = os.path.join(os.environ.get("SystemRoot", r"C:\Windows"), "System32", "icuuc.dll")
    bundle_root = getattr(sys, "_MEIPASS", "")
    if bundle_root and os.path.exists(system_icu):
        for name in ("icuuc.dll", "icudt78.dll"):
            try:
                os.remove(os.path.join(bundle_root, name))
            except FileNotFoundError:
                pass
            except OSError:
                pass
