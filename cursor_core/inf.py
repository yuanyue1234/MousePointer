from __future__ import annotations

import re
from pathlib import Path

from .cursors import CURSOR_SCHEME_ORDER, ROLE_BY_REG
from .matching import MAPPABLE_CURSOR_EXTS, map_files_to_roles


def _strip_inf_comment(line: str) -> str:
    in_quote = False
    for index, char in enumerate(line):
        if char == '"':
            in_quote = not in_quote
        elif char == ";" and not in_quote:
            return line[:index]
    return line


def _decode_inf_text(path: Path) -> str:
    raw = path.read_bytes()
    if raw.startswith((b"\xff\xfe", b"\xfe\xff")):
        return raw.decode("utf-16")
    if raw.startswith(b"\xef\xbb\xbf"):
        return raw.decode("utf-8-sig")
    if raw.count(b"\x00") > max(2, len(raw) // 8):
        for encoding in ("utf-16-le", "utf-16-be"):
            try:
                return raw.decode(encoding)
            except UnicodeDecodeError:
                continue
    for encoding in ("utf-8", "gb18030", "cp1252", "latin1"):
        try:
            return raw.decode(encoding)
        except UnicodeDecodeError:
            continue
    return raw.decode("latin1", errors="ignore")


def _split_inf_fields(value: str) -> list[str]:
    fields: list[str] = []
    buffer: list[str] = []
    in_quote = False
    for char in value:
        if char == '"':
            in_quote = not in_quote
            continue
        if char == "," and not in_quote:
            fields.append("".join(buffer).strip())
            buffer = []
            continue
        buffer.append(char)
    fields.append("".join(buffer).strip())
    return fields


def _parse_inf_sections(text: str) -> dict[str, list[str]]:
    sections: dict[str, list[str]] = {"": []}
    current = ""
    logical_lines: list[str] = []
    pending = ""
    for raw_line in text.splitlines():
        stripped = raw_line.rstrip()
        if stripped.endswith("\\"):
            pending += stripped[:-1].rstrip() + " "
            continue
        logical_lines.append(pending + raw_line)
        pending = ""
    if pending:
        logical_lines.append(pending.rstrip())

    for raw_line in logical_lines:
        line = _strip_inf_comment(raw_line).strip()
        if not line:
            continue
        if line.startswith("[") and "]" in line:
            current = line[1:line.index("]")].strip().lower()
            sections.setdefault(current, [])
            continue
        sections.setdefault(current, []).append(line)
    return sections


def _inf_strings(sections: dict[str, list[str]]) -> dict[str, str]:
    strings: dict[str, str] = {}
    string_sections = [
        lines
        for name, lines in sections.items()
        if name == "strings" or name.startswith("strings.")
    ]
    for lines in string_sections:
        for line in lines:
            if "=" not in line:
                continue
            key, value = line.split("=", 1)
            key = key.strip().strip("%").lower()
            parts = _split_inf_fields(value)
            strings[key] = (parts[0] if parts else value).strip().strip('"')
    return strings


def _expand_inf_vars(value: str, strings: dict[str, str], depth: int = 0) -> str:
    if depth > 8:
        return value

    def replace(match: re.Match[str]) -> str:
        key = match.group(1).strip().lower()
        if key.isdigit():
            return ""
        replacement = strings.get(key)
        if replacement is None:
            return match.group(0)
        return _expand_inf_vars(replacement, strings, depth + 1)

    return re.sub(r"%([^%]+)%", replace, value)


def _normalize_inf_alias(value: str) -> str:
    return re.sub(r"[^0-9a-z\u4e00-\u9fff]+", "", value.strip().strip("%").strip('"').lower())


def _inf_alias_to_reg() -> dict[str, str]:
    aliases: dict[str, list[str]] = {
        "Arrow": ["arrow", "normal", "default", "left_ptr", "leftptr", "pointer", "cursor", "normal_select", "normalselect", "normalcursor", "正常选择"],
        "Help": ["help", "helpsel", "help_select", "helpselect", "question", "帮助选择"],
        "AppStarting": ["work", "working", "appstarting", "app_starting", "background", "busy_wait", "后台运行"],
        "Wait": ["busy", "wait", "waiting", "等待"],
        "Crosshair": ["cross", "crosshair", "precision", "precision_select", "precisionselect", "精确选择"],
        "IBeam": ["text", "ibeam", "beam", "text_select", "textselect", "文本选择"],
        "NWPen": ["pen", "nwpen", "handwriting", "hand_write", "write", "ink", "手写"],
        "No": ["unavailable", "unavailiable", "forbidden", "blocked", "no", "不可用"],
        "SizeNS": ["vert", "vertical", "sizens", "size_ns", "ns", "上下"],
        "SizeWE": ["horz", "horiz", "horizontal", "sizewe", "size_we", "we", "左右"],
        "SizeNWSE": ["dgn1", "nwse", "size_nwse", "对角线1"],
        "SizeNESW": ["dgn2", "nesw", "size_nesw", "对角线2"],
        "SizeAll": ["move", "all", "sizeall", "size_all", "移动"],
        "UpArrow": ["alternate", "up", "uparrow", "up_arrow", "候选"],
        "Hand": ["hand", "link", "pointerhand", "pointer_hand", "pointinghand", "handcursor", "链接选择"],
        "Pin": ["pin", "location", "locate", "position", "geo", "place", "位置选择", "位置"],
        "Person": ["person", "people", "user", "contact", "individual", "个人选择", "个人"],
    }
    result: dict[str, str] = {}
    for reg in ROLE_BY_REG:
        result[_normalize_inf_alias(reg)] = reg
    for reg, names in aliases.items():
        for name in names:
            result[_normalize_inf_alias(name)] = reg
    return result


def _inf_copy_aliases(
    sections: dict[str, list[str]],
    by_name: dict[str, Path],
    strings: dict[str, str],
) -> dict[str, Path]:
    aliases: dict[str, Path] = {}
    ignored_sections = {"version", "destinationdirs", "sourcedisksnames", "sourcedisksfiles"}
    for section_name, lines in sections.items():
        if section_name in ignored_sections or section_name.startswith("strings"):
            continue
        for line in lines:
            if "=" in line:
                continue
            fields = _split_inf_fields(line)
            if not fields:
                continue
            destination = _expand_inf_vars(fields[0], strings).strip().lstrip("@").replace("\\", "/")
            destination_name = Path(destination).name.lower()
            if Path(destination_name).suffix.lower() not in MAPPABLE_CURSOR_EXTS:
                continue
            source = destination
            if len(fields) > 1 and fields[1].strip():
                source = _expand_inf_vars(fields[1], strings).strip().replace("\\", "/")
            source_path = by_name.get(Path(source).name.lower())
            if source_path:
                aliases[destination_name] = source_path
    return aliases


def _cursor_path_from_inf_value(
    value: str,
    root: Path,
    by_name: dict[str, Path],
    by_relative: dict[str, Path],
    strings: dict[str, str],
) -> Path | None:
    expanded = _expand_inf_vars(value.strip().strip('"'), strings)
    if not expanded:
        return None
    candidates = _split_inf_fields(expanded)
    candidates.append(expanded)
    for candidate in candidates:
        cleaned = candidate.strip().strip('"').replace("\\", "/")
        if not cleaned:
            continue
        relative_key = cleaned.lstrip("/").lower()
        if relative_key in by_relative:
            return by_relative[relative_key]
        name = Path(cleaned).name.lower()
        if name in by_name:
            return by_name[name]
        if cleaned.lower().endswith((".cur", ".ani")):
            maybe_path = (root / cleaned).resolve()
            try:
                if maybe_path.exists():
                    return maybe_path
            except OSError:
                pass
    return None


def _apply_inf_scheme_list(
    value: str,
    root: Path,
    by_name: dict[str, Path],
    by_relative: dict[str, Path],
    strings: dict[str, str],
    mapping: dict[str, Path],
) -> None:
    expanded = _expand_inf_vars(value.strip().strip('"'), strings)
    entries = _split_inf_fields(expanded)
    for index, role_name in enumerate(CURSOR_SCHEME_ORDER):
        if index >= len(entries):
            break
        path = _cursor_path_from_inf_value(entries[index], root, by_name, by_relative, strings)
        if path:
            mapping[role_name] = path


def parse_inf_mapping(root: Path, *, use_filename_fallback: bool = True) -> dict[str, Path]:
    infs = sorted(p for p in root.rglob("*") if p.is_file() and p.suffix.lower() == ".inf")
    files = [p for p in root.rglob("*") if p.is_file() and p.suffix.lower() in MAPPABLE_CURSOR_EXTS]
    if not infs:
        return map_files_to_roles(files) if use_filename_fallback else {}
    mapping: dict[str, Path] = {}
    by_name = {p.name.lower(): p for p in files}
    by_relative = {
        str(p.relative_to(root)).replace("\\", "/").lower(): p
        for p in files
    }
    alias_to_reg = _inf_alias_to_reg()
    for inf in infs:
        sections = _parse_inf_sections(_decode_inf_text(inf))
        strings = _inf_strings(sections)
        inf_by_name = dict(by_name)
        inf_by_name.update(_inf_copy_aliases(sections, by_name, strings))
        for lines in sections.values():
            for line in lines:
                fields = _split_inf_fields(line)
                normalized_fields = [field.replace("/", "\\").lower() for field in fields]
                for index, field in enumerate(normalized_fields):
                    if "control panel\\cursors\\schemes" in field:
                        value_parts = [part for part in fields[index + 3:] if part]
                        if len(value_parts) > 1 and not re.search(r"\.(cur|ani)\b|%", value_parts[0], re.I):
                            value_parts = value_parts[1:]
                        if value_parts:
                            _apply_inf_scheme_list(",".join(value_parts), root, inf_by_name, by_relative, strings, mapping)
                        continue
                    if "control panel\\cursors" not in field:
                        continue
                    if index + 1 >= len(fields):
                        continue
                    reg = alias_to_reg.get(_normalize_inf_alias(_expand_inf_vars(fields[index + 1], strings)))
                    if not reg:
                        continue
                    for candidate in reversed(fields[index + 2:]):
                        path = _cursor_path_from_inf_value(candidate, root, inf_by_name, by_relative, strings)
                        if path:
                            mapping[reg] = path
                            break
                if "=" not in line:
                    continue
                key, value = line.split("=", 1)
                reg = alias_to_reg.get(_normalize_inf_alias(_expand_inf_vars(key, strings)))
                if not reg:
                    continue
                path = _cursor_path_from_inf_value(value, root, inf_by_name, by_relative, strings)
                if path:
                    mapping[reg] = path
    if use_filename_fallback:
        for reg_name, path in map_files_to_roles(files).items():
            mapping.setdefault(reg_name, path)
    return mapping
