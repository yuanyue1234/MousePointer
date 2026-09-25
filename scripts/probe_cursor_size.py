"""Inspect actual Windows cursor handles; --exercise temporarily changes size.

Run from the repository with .venv/Scripts/python scripts/probe_cursor_size.py.
The exercise restores size and applied metadata without replacing the user's backup.
"""
from __future__ import annotations

import argparse
import ctypes as C
from ctypes import wintypes as W
import json
import hashlib
import platform
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from cursor_core import windows


class CursorInfo(C.Structure):
    _fields_ = [("cbSize", W.DWORD), ("flags", W.DWORD), ("hCursor", W.HANDLE), ("ptScreenPos", W.POINT)]


class IconInfo(C.Structure):
    _fields_ = [("fIcon", W.BOOL), ("xHotspot", W.DWORD), ("yHotspot", W.DWORD),
                ("hbmMask", W.HBITMAP), ("hbmColor", W.HBITMAP)]


class Bitmap(C.Structure):
    _fields_ = [("bmType", W.LONG), ("bmWidth", W.LONG), ("bmHeight", W.LONG),
                ("bmWidthBytes", W.LONG), ("bmPlanes", W.WORD), ("bmBitsPixel", W.WORD), ("bmBits", W.LPVOID)]


user32 = C.WinDLL("user32", use_last_error=True)
gdi32 = C.WinDLL("gdi32", use_last_error=True)
user32.GetCursorInfo.argtypes = [C.POINTER(CursorInfo)]
user32.GetCursorInfo.restype = W.BOOL
user32.GetIconInfo.argtypes = [W.HANDLE, C.POINTER(IconInfo)]
user32.GetIconInfo.restype = W.BOOL
user32.LoadCursorW.argtypes = [W.HINSTANCE, W.LPCWSTR]
user32.LoadCursorW.restype = W.HANDLE
gdi32.GetObjectW.argtypes = [W.HANDLE, C.c_int, W.LPVOID]
gdi32.GetObjectW.restype = C.c_int
gdi32.DeleteObject.argtypes = [W.HANDLE]
gdi32.DeleteObject.restype = W.BOOL


def dimensions(handle):
    info = IconInfo()
    if not user32.GetIconInfo(handle, C.byref(info)):
        return {"error": C.get_last_error()}
    try:
        bitmap = Bitmap()
        if not gdi32.GetObjectW(info.hbmColor or info.hbmMask, C.sizeof(bitmap), C.byref(bitmap)):
            return {"error": C.get_last_error()}
        return {"canvas": [bitmap.bmWidth, bitmap.bmHeight if info.hbmColor else bitmap.bmHeight // 2],
                "hotspot": [info.xHotspot, info.yHotspot]}
    finally:
        for owned in (info.hbmMask, info.hbmColor):
            if owned:
                gdi32.DeleteObject(owned)


def sample():
    current = CursorInfo(cbSize=C.sizeof(CursorInfo))
    if not user32.GetCursorInfo(C.byref(current)):
        raise C.WinError(C.get_last_error())
    roles = {}
    for role, resource in windows.SYSTEM_CURSOR_IDS.items():
        handle = user32.LoadCursorW(None, C.cast(C.c_void_p(resource), W.LPCWSTR))
        roles[role] = dimensions(handle) if handle else {"error": C.get_last_error()}
    return {"setting": windows.get_current_cursor_size(), "current": dimensions(current.hCursor),
            "visible": bool(current.flags & 1), "position": [current.ptScreenPos.x, current.ptScreenPos.y], "roles": roles}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exercise", action="store_true")
    parser.add_argument("--reload", action="store_true", help="Also measure a Windows SPI reload after each exercise")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    sources = {}
    for role, entry in windows.current_cursor_scheme_data()["values"].items():
        if role not in windows.SYSTEM_CURSOR_IDS:
            continue
        path = Path(str(entry["value"]))
        if path.is_file():
            sources[role] = {"suffix": path.suffix, "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
    report = {"platform": platform.platform(), "sources": sources, "before": sample(), "observations": [], "timings": []}
    original_size = windows.get_current_cursor_size()
    state_file = windows.APPLIED_STATE_FILE
    original_state = state_file.read_bytes() if state_file.exists() else None
    originals = {}
    for name in ("_apply_cursor_size_live", "_reload_cursors_with_spi", "_set_system_cursors_from_registry", "broadcast_cursor_change_for_area"):
        original = getattr(windows, name)
        originals[name] = original
        def timed(*a, _name=name, _original=original, **kw):
            start = time.perf_counter()
            try:
                return _original(*a, **kw)
            finally:
                report["timings"].append({"stage": _name, "seconds": round(time.perf_counter() - start, 4)})
        setattr(windows, name, timed)
    try:
        if args.exercise:
            for size in (32, 48, 80, 48):
                start = time.perf_counter()
                windows.set_system_cursor_size(size)
                elapsed = time.perf_counter() - start
                done = time.perf_counter()
                for delay in (0, .25, 1, 3):
                    time.sleep(max(0, delay - (time.perf_counter() - done)))
                    report["observations"].append({"requested": size, "apply_seconds": round(elapsed, 4), "delay": delay, **sample()})
                if args.reload:
                    reloaded = windows._reload_cursors_with_spi()
                    report["observations"].append({"requested": size, "spi_reload": reloaded, **sample()})
    finally:
        try:
            if args.exercise:
                windows.set_system_cursor_size(original_size)
                if original_state is not None:
                    state_file.write_bytes(original_state)
            report["after"] = sample()
        finally:
            for name, original in originals.items():
                setattr(windows, name, original)
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps({"output": str(args.output), "observations": len(report["observations"]), "restored_size": report["after"]["setting"]}))


if __name__ == "__main__":
    main()
