from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class CursorRole:
    label: str
    reg_name: str
    file_stem: str
    hotspot_ratio: tuple[float, float]
    tip: str


CURSOR_SCHEME_ORDER = [
    "Arrow",
    "Help",
    "AppStarting",
    "Wait",
    "Crosshair",
    "IBeam",
    "NWPen",
    "No",
    "SizeNS",
    "SizeWE",
    "SizeNWSE",
    "SizeNESW",
    "SizeAll",
    "UpArrow",
    "Hand",
    "Pin",
    "Person",
]

CURSOR_ROLES: list[CursorRole] = [
    CursorRole("正常选择", "Arrow", "arrow", (0.02, 0.02), "普通箭头"),
    CursorRole("帮助选择", "Help", "help", (0.02, 0.02), "帮助提示"),
    CursorRole("后台运行", "AppStarting", "app_starting", (0.02, 0.02), "后台运行"),
    CursorRole("忙", "Wait", "wait", (0.50, 0.50), "系统忙碌"),
    CursorRole("精确选择", "Crosshair", "crosshair", (0.50, 0.50), "准星"),
    CursorRole("文本选择", "IBeam", "ibeam", (0.50, 0.50), "文本输入"),
    CursorRole("手写", "NWPen", "nw_pen", (0.05, 0.95), "手写笔"),
    CursorRole("不可用", "No", "no", (0.50, 0.50), "禁止"),
    CursorRole("垂直调整大小", "SizeNS", "size_ns", (0.50, 0.50), "上下拖动"),
    CursorRole("水平调整大小", "SizeWE", "size_we", (0.50, 0.50), "左右拖动"),
    CursorRole("沿对角线调整大小 1", "SizeNWSE", "size_nwse", (0.50, 0.50), "左上右下"),
    CursorRole("沿对角线调整大小 2", "SizeNESW", "size_nesw", (0.50, 0.50), "右上左下"),
    CursorRole("移动", "SizeAll", "size_all", (0.50, 0.50), "四向移动"),
    CursorRole("候选", "UpArrow", "up_arrow", (0.50, 0.02), "候选选择"),
    CursorRole("链接选择", "Hand", "hand", (0.25, 0.02), "链接"),
    CursorRole("位置选择", "Pin", "pin", (0.50, 0.50), "位置"),
    CursorRole("个人选择", "Person", "person", (0.50, 0.50), "个人"),
]

ROLE_BY_REG = {role.reg_name: role for role in CURSOR_ROLES}

DEFAULT_CURSOR_FILES = {
    "Arrow": "aero_arrow.cur",
    "Help": "aero_helpsel.cur",
    "AppStarting": "aero_working.ani",
    "Wait": "aero_busy.ani",
    "Crosshair": "cross_r.cur",
    "IBeam": "beam_r.cur",
    "NWPen": "aero_pen.cur",
    "No": "aero_unavail.cur",
    "SizeNS": "aero_ns.cur",
    "SizeWE": "aero_ew.cur",
    "SizeNWSE": "aero_nwse.cur",
    "SizeNESW": "aero_nesw.cur",
    "SizeAll": "aero_move.cur",
    "UpArrow": "aero_up.cur",
    "Hand": "aero_link.cur",
    "Person": "aero_person.cur",
    "Pin": "aero_pin.cur",
}


def cursor_kind(path: Path | None) -> str:
    if not path:
        return ""
    suffix = path.suffix.lower()
    if suffix == ".ani":
        return "动"
    if suffix == ".cur":
        return "静"
    return ""


def cursor_kind_summary(scheme_dir: Path, files: dict[str, str]) -> tuple[int, int]:
    ani_count = 0
    cur_count = 0
    for file_name in files.values():
        suffix = (scheme_dir / file_name).suffix.lower()
        if suffix == ".ani":
            ani_count += 1
        elif suffix == ".cur":
            cur_count += 1
    return ani_count, cur_count


def cursor_kind_summary_text(scheme_dir: Path, files: dict[str, str]) -> str:
    ani_count, cur_count = cursor_kind_summary(scheme_dir, files)
    parts = []
    if ani_count:
        parts.append(f"动 {ani_count}")
    if cur_count:
        parts.append(f"静 {cur_count}")
    return "  ".join(parts)
