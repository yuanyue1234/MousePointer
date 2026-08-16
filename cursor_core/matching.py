from __future__ import annotations

import re
from pathlib import Path

from .cursors import CURSOR_ROLES


MAPPABLE_CURSOR_EXTS = {".cur", ".ani", ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".ico"}


def _cursor_name_parts(path: Path) -> tuple[set[str], str]:
    stem = path.stem.lower()
    tokens = {token for token in re.split(r"[^a-z0-9\u4e00-\u9fff]+", stem) if token}
    compact = "".join(tokens)
    return tokens, compact


def _cursor_name_matches(path: Path, keywords: list[str]) -> bool:
    tokens, compact = _cursor_name_parts(path)
    for keyword in keywords:
        normalized = "".join(re.split(r"[^a-z0-9\u4e00-\u9fff]+", keyword.lower()))
        if not normalized:
            continue
        if normalized in tokens or normalized == compact:
            return True
        if len(normalized) >= 4 and normalized in compact:
            return True
    return False


def map_files_to_roles(files: list[Path]) -> dict[str, Path]:
    mapping: dict[str, Path] = {}
    candidates = sorted(
        (p for p in files if p.suffix.lower() in MAPPABLE_CURSOR_EXTS),
        key=lambda path: (path.name.lower(), str(path).lower()),
    )
    rules = [
        ("Hand", ["hand", "link", "pointer_hand", "pointerhand", "pointing_hand", "pointinghand", "手指", "链接", "链接选择"]),
        ("NWPen", ["pen", "nwpen", "handwriting", "ink", "hand_write", "手写"]),
        ("Crosshair", ["cross", "crosshair", "precision", "precise", "precision_select", "precisionselect", "十字", "精确选择"]),
        ("Pin", ["pin", "location", "locate", "position", "geo", "地图", "位置", "位置选择"]),
        ("Person", ["person", "people", "user", "contact", "individual", "个人", "个人选择"]),
        ("Arrow", ["arrow", "normal", "default", "left_ptr", "leftptr", "pointer_default", "正常选择"]),
        ("Help", ["help", "question", "help_select", "helpsel", "帮助选择"]),
        ("AppStarting", ["appstarting", "app_starting", "working", "starting", "后台运行"]),
        ("Wait", ["busy", "wait", "waiting", "忙", "等待"]),
        ("IBeam", ["beam", "ibeam", "text", "text_select", "textselect", "文本", "文本选择"]),
        ("No", ["no", "unavailable", "forbidden", "blocked", "禁用", "不可用"]),
        ("SizeNS", ["sizens", "size_ns", "vert", "vertical", "上下"]),
        ("SizeWE", ["sizewe", "size_we", "horiz", "horizontal", "左右"]),
        ("SizeNWSE", ["nwse", "size_nwse"]),
        ("SizeNESW", ["nesw", "size_nesw"]),
        ("SizeAll", ["all", "move", "sizeall", "move_cursor", "移动"]),
        ("UpArrow", ["up", "uparrow", "alternate", "up_arrow", "向上"]),
    ]
    for reg, keys in rules:
        for path in candidates:
            if path in mapping.values():
                continue
            if _cursor_name_matches(path, keys):
                mapping[reg] = path
                break
    numbered: dict[int, Path] = {}
    for path in candidates:
        match = re.match(r"^0*(\d{1,2})(?:[^0-9].*)?$", path.stem)
        if match:
            numbered.setdefault(int(match.group(1)), path)
    for index, role in enumerate(CURSOR_ROLES, start=1):
        if role.reg_name not in mapping and index in numbered and numbered[index] not in mapping.values():
            mapping[role.reg_name] = numbered[index]
    return mapping
