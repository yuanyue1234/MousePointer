from __future__ import annotations

import json
import random
import re
from datetime import datetime, timedelta
from pathlib import Path
from typing import Callable


RANDOM_SCHEME_VALUE = "__random__"


def available_scheme_names(scheme_library: Path, scheme_order_value: Callable[[Path], float]) -> list[str]:
    if not scheme_library.exists():
        return []
    names = []
    for path in scheme_library.iterdir():
        if path.is_dir() and (path / "scheme.json").exists():
            names.append(path.name)
    return sorted(names, key=lambda name: scheme_order_value(scheme_library / name))


def pick_scheduled_scheme(
    value: str,
    *,
    all_names: list[str],
    schedule_file: Path,
    random_scheme_value: str = RANDOM_SCHEME_VALUE,
    order: str = "顺序",
    index: int = 0,
    selected_schemes: list[str] | None = None,
) -> str:
    selected = [name for name in (selected_schemes or []) if name in all_names]
    names = selected or all_names
    if not names:
        return ""
    if value == random_scheme_value or order == "随机":
        return random.choice(names)
    if value == "顺序":
        if selected:
            return names[index % len(names)]
        try:
            current = schedule_file.exists() and json.loads(schedule_file.read_text(encoding="utf-8"))
        except Exception:
            current = None
        seq_index = 0
        if isinstance(current, list):
            for item in current:
                if item.get("mode") == "timer":
                    seq_index = int(item.get("sequential_index", 0) or 0)
                    break
        seq_index = (seq_index + 1) % len(names)
        if isinstance(current, list):
            for item in current:
                if item.get("mode") == "timer":
                    item["sequential_index"] = seq_index
                    break
            try:
                schedule_file.write_text(json.dumps(current, ensure_ascii=False, indent=2), encoding="utf-8")
            except Exception:
                pass
        return names[seq_index]
    return value


def resolve_input_switch_scheme(
    item: dict,
    state: str,
    *,
    all_names: list[str],
    random_scheme_value: str = RANDOM_SCHEME_VALUE,
) -> str:
    scheme = str(item.get(f"{state}_scheme", "") or "").strip()
    if not scheme or scheme == random_scheme_value:
        return ""
    return scheme if scheme in all_names else ""


def next_switch_text(
    schedule_items: list[dict[str, str]],
    week_items: dict[str, str],
    *,
    now: datetime | None = None,
) -> str:
    current = now or datetime.now()
    candidates = []
    for item in schedule_items:
        if item.get("mode") == "timer":
            interval = int(item.get("interval_seconds") or 0)
            if interval > 0:
                selected = item.get("selected_schemes")
                if isinstance(selected, list) and selected:
                    scheme = f"{item.get('order', '顺序')} {len(selected)} 个方案"
                else:
                    scheme = item.get("scheme", "")
                candidates.append((current + timedelta(seconds=interval), scheme))
            continue
        at = item.get("time", "")
        scheme = item.get("scheme", "")
        if re.fullmatch(r"\d{2}:\d{2}", at) and scheme:
            hour, minute = map(int, at.split(":"))
            target = current.replace(hour=hour, minute=minute, second=0, microsecond=0)
            if target < current:
                target = target.replace(day=target.day) + timedelta(days=1)
            candidates.append((target, scheme))
    for offset in range(7):
        day = (current.weekday() + offset) % 7
        scheme = week_items.get(str(day))
        if not scheme:
            continue
        target = (current + timedelta(days=offset)).replace(hour=0, minute=0, second=0, microsecond=0)
        if target <= current:
            target = target + timedelta(days=7)
        candidates.append((target, scheme))
    if not candidates:
        return ""
    target, scheme = min(candidates, key=lambda item: item[0])
    return f"{target:%m-%d %H:%M} {scheme}"


def load_schedule_state(
    schedule_file: Path,
    week_schedule_file: Path,
    *,
    log_error: Callable[[str, BaseException], None] | None = None,
) -> tuple[list[dict[str, str]], dict[str, str]]:
    items: list[dict[str, str]] = []
    week_items: dict[str, str] = {}
    try:
        if schedule_file.exists():
            data = json.loads(schedule_file.read_text(encoding="utf-8"))
            items = data if isinstance(data, list) else []
    except Exception as exc:
        if log_error:
            log_error("读取时间切换配置失败", exc)
    try:
        if week_schedule_file.exists():
            data = json.loads(week_schedule_file.read_text(encoding="utf-8"))
            week_items = data if isinstance(data, dict) else {}
    except Exception as exc:
        if log_error:
            log_error("读取星期切换配置失败", exc)
    return items, week_items

