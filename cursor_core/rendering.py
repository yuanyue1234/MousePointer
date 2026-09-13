from __future__ import annotations

import ctypes
from ctypes import wintypes
from pathlib import Path

from PIL import Image


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD),
        ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG),
        ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD),
        ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD),
        ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG),
        ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD),
    ]


class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", wintypes.DWORD * 3)]


def _configure_api(user32, gdi32) -> None:
    handle = ctypes.c_void_p
    user32.LoadImageW.argtypes = [handle, wintypes.LPCWSTR, wintypes.UINT, ctypes.c_int, ctypes.c_int, wintypes.UINT]
    user32.LoadImageW.restype = handle
    user32.GetDC.argtypes = [handle]
    user32.GetDC.restype = handle
    user32.ReleaseDC.argtypes = [handle, handle]
    user32.ReleaseDC.restype = ctypes.c_int
    user32.FillRect.argtypes = [handle, ctypes.POINTER(wintypes.RECT), handle]
    user32.FillRect.restype = ctypes.c_int
    user32.DrawIconEx.argtypes = [handle, ctypes.c_int, ctypes.c_int, handle, ctypes.c_int, ctypes.c_int, wintypes.UINT, handle, wintypes.UINT]
    user32.DrawIconEx.restype = wintypes.BOOL
    user32.DestroyCursor.argtypes = [handle]
    user32.DestroyCursor.restype = wintypes.BOOL
    gdi32.CreateCompatibleDC.argtypes = [handle]
    gdi32.CreateCompatibleDC.restype = handle
    gdi32.CreateCompatibleBitmap.argtypes = [handle, ctypes.c_int, ctypes.c_int]
    gdi32.CreateCompatibleBitmap.restype = handle
    gdi32.SelectObject.argtypes = [handle, handle]
    gdi32.SelectObject.restype = handle
    gdi32.CreateSolidBrush.argtypes = [wintypes.COLORREF]
    gdi32.CreateSolidBrush.restype = handle
    gdi32.GetDIBits.argtypes = [handle, handle, wintypes.UINT, wintypes.UINT, handle, ctypes.POINTER(BITMAPINFO), wintypes.UINT]
    gdi32.GetDIBits.restype = ctypes.c_int
    gdi32.DeleteObject.argtypes = [handle]
    gdi32.DeleteObject.restype = wintypes.BOOL
    gdi32.DeleteDC.argtypes = [handle]
    gdi32.DeleteDC.restype = wintypes.BOOL


def _draw_rgb(user32, gdi32, hcursor, screen_dc, size: int, color: int) -> bytes:
    memory_dc = bitmap = brush = old_bitmap = None
    try:
        memory_dc = gdi32.CreateCompatibleDC(screen_dc)
        if not memory_dc:
            raise ctypes.WinError()
        bitmap = gdi32.CreateCompatibleBitmap(screen_dc, size, size)
        if not bitmap:
            raise ctypes.WinError()
        old_bitmap = gdi32.SelectObject(memory_dc, bitmap)
        if not old_bitmap:
            raise ctypes.WinError()
        brush = gdi32.CreateSolidBrush(color)
        if not brush:
            raise ctypes.WinError()
        rect = wintypes.RECT(0, 0, size, size)
        if not user32.FillRect(memory_dc, ctypes.byref(rect), brush):
            raise ctypes.WinError()
        if not user32.DrawIconEx(memory_dc, 0, 0, hcursor, size, size, 0, None, 0x0003):
            raise ctypes.WinError()
        gdi32.SelectObject(memory_dc, old_bitmap)
        old_bitmap = None
        raw = ctypes.create_string_buffer(size * size * 4)
        info = BITMAPINFO()
        info.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
        info.bmiHeader.biWidth = size
        info.bmiHeader.biHeight = -size
        info.bmiHeader.biPlanes = 1
        info.bmiHeader.biBitCount = 32
        lines = gdi32.GetDIBits(memory_dc, bitmap, 0, size, raw, ctypes.byref(info), 0)
        if lines != size:
            raise ctypes.WinError()
        return raw.raw
    finally:
        if old_bitmap and memory_dc:
            gdi32.SelectObject(memory_dc, old_bitmap)
        if brush:
            gdi32.DeleteObject(brush)
        if bitmap:
            gdi32.DeleteObject(bitmap)
        if memory_dc:
            gdi32.DeleteDC(memory_dc)


def _black_white_to_rgba(black: bytes, white: bytes, size: int) -> Image.Image:
    output = bytearray(size * size * 4)
    for offset in range(0, len(output), 4):
        black_bgr = black[offset:offset + 3]
        white_bgr = white[offset:offset + 3]
        signed = [white_bgr[index] - black_bgr[index] for index in range(3)]
        if min(signed) < 0:
            alpha = 255
        else:
            alpha = max(0, min(255, 255 - max(signed)))
        if alpha:
            blue, green, red = [max(0, min(255, round(channel * 255 / alpha))) for channel in black_bgr]
        else:
            red = green = blue = 0
        output[offset:offset + 4] = bytes((red, green, blue, alpha))
    return Image.frombytes("RGBA", (size, size), bytes(output))


def render_cursor_with_windows(path: Path, size: int) -> Image.Image | None:
    if not hasattr(ctypes, "windll"):
        return None
    size = max(1, min(256, int(size)))
    user32 = ctypes.windll.user32
    gdi32 = ctypes.windll.gdi32
    _configure_api(user32, gdi32)
    hcursor = screen_dc = None
    try:
        hcursor = user32.LoadImageW(None, str(Path(path)), 2, size, size, 0x0010)
        if not hcursor:
            return None
        screen_dc = user32.GetDC(None)
        if not screen_dc:
            raise ctypes.WinError()
        black = _draw_rgb(user32, gdi32, hcursor, screen_dc, size, 0x000000)
        white = _draw_rgb(user32, gdi32, hcursor, screen_dc, size, 0xFFFFFF)
        return _black_white_to_rgba(black, white, size)
    finally:
        if screen_dc:
            user32.ReleaseDC(None, screen_dc)
        if hcursor:
            user32.DestroyCursor(hcursor)
