from __future__ import annotations

import errno
import json
import os
import shutil
import tempfile
from pathlib import Path
from typing import Callable


APP_DATA = Path(os.environ.get("APPDATA", str(Path.home()))) / "MouseCursorThemeBuilder"
SETTINGS_FILE = APP_DATA / "settings.json"
DEFAULT_STORAGE_ROOT = APP_DATA / "mouse_files"
DEFAULT_OUTPUT_ROOT = APP_DATA / "installers"
SCHEME_LIBRARY = DEFAULT_STORAGE_ROOT / "schemes"
RESOURCE_LIBRARY = DEFAULT_STORAGE_ROOT / "resources"
INSTALLED_LIBRARY = DEFAULT_STORAGE_ROOT / "installed"


def configure_paths(
    *,
    app_data: Path | None = None,
    settings_file: Path | None = None,
    default_storage_root: Path | None = None,
    default_output_root: Path | None = None,
) -> None:
    global APP_DATA, SETTINGS_FILE, DEFAULT_STORAGE_ROOT, DEFAULT_OUTPUT_ROOT
    global SCHEME_LIBRARY, RESOURCE_LIBRARY, INSTALLED_LIBRARY

    if app_data is not None:
        APP_DATA = Path(app_data)
    if settings_file is not None:
        SETTINGS_FILE = Path(settings_file)
    elif app_data is not None:
        SETTINGS_FILE = APP_DATA / "settings.json"
    if default_storage_root is not None:
        DEFAULT_STORAGE_ROOT = Path(default_storage_root)
    if default_output_root is not None:
        DEFAULT_OUTPUT_ROOT = Path(default_output_root)
    SCHEME_LIBRARY = DEFAULT_STORAGE_ROOT / "schemes"
    RESOURCE_LIBRARY = DEFAULT_STORAGE_ROOT / "resources"
    INSTALLED_LIBRARY = DEFAULT_STORAGE_ROOT / "installed"


def write_json_atomic(path: Path, data: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary_name = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=path.parent)
    temporary = Path(temporary_name)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as handle:
            json.dump(data, handle, ensure_ascii=False, indent=2)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    except Exception:
        try:
            temporary.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def replace_directory(staging: Path, target: Path) -> None:
    backup = target.with_name(f".{target.name}.old")
    if backup.exists():
        shutil.rmtree(backup)
    had_target = target.exists()
    if had_target:
        target.replace(backup)
    try:
        try:
            staging.replace(target)
        except OSError as exc:
            if exc.errno != errno.EXDEV and getattr(exc, "winerror", None) != 17:
                raise
            shutil.copytree(staging, target)
            shutil.rmtree(staging)
    except Exception:
        if target.exists():
            shutil.rmtree(target)
        if had_target and backup.exists():
            backup.replace(target)
        raise
    if backup.exists():
        shutil.rmtree(backup)


def read_json_dict(path: Path) -> dict:
    try:
        if path.exists():
            data = json.loads(path.read_text(encoding="utf-8"))
            return data if isinstance(data, dict) else {}
    except Exception:
        return {}
    return {}


def read_json_dict_strict(path: Path) -> dict:
    try:
        data = json.loads(path.read_text(encoding="utf-8-sig"))
    except FileNotFoundError:
        raise
    except Exception as exc:
        raise ValueError(f"无法读取 JSON：{path}") from exc
    if not isinstance(data, dict):
        raise ValueError(f"JSON 顶层必须是对象：{path}")
    return data


def load_settings(
    settings_file: Path | None = None,
    *,
    log_error: Callable[[str, BaseException], None] | None = None,
) -> dict[str, str]:
    target = settings_file or SETTINGS_FILE
    try:
        if target.exists():
            data = json.loads(target.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                return data
    except Exception as exc:
        if log_error:
            log_error("读取设置失败", exc)
    return {}


def save_settings(data: dict[str, str], settings_file: Path | None = None) -> None:
    write_json_atomic(settings_file or SETTINGS_FILE, data)


def update_setting(key: str, value: str, settings_file: Path | None = None) -> None:
    data = load_settings(settings_file)
    data[key] = value
    save_settings(data, settings_file)


def remove_setting(key: str, settings_file: Path | None = None) -> None:
    data = load_settings(settings_file)
    if key in data:
        data.pop(key, None)
        save_settings(data, settings_file)


def setting_enabled(key: str, default: bool = False, settings_file: Path | None = None) -> bool:
    data = load_settings(settings_file)
    return str(data.get(key, "1" if default else "0")) == "1"


def scheme_manifest(
    theme: str,
    scheme_library: Path | None = None,
    role_by_reg: dict | None = None,
) -> tuple[Path, dict[str, str]]:
    library = scheme_library or SCHEME_LIBRARY
    roles = role_by_reg or {}
    scheme_dir = library / theme
    manifest_path = scheme_dir / "scheme.json"
    if not manifest_path.exists():
        return scheme_dir, {}
    manifest = read_json_dict(manifest_path)
    files = manifest.get("files", {}) if isinstance(manifest, dict) else {}
    valid = {
        reg_name: file_name
        for reg_name, file_name in files.items()
        if reg_name in roles and isinstance(file_name, str) and (scheme_dir / file_name).exists()
    }
    return scheme_dir, valid


def scheme_manifest_data(
    theme: str,
    scheme_library: Path | None = None,
    role_by_reg: dict | None = None,
) -> tuple[Path, dict]:
    library = scheme_library or SCHEME_LIBRARY
    roles = role_by_reg or {}
    scheme_dir = library / theme
    manifest_path = scheme_dir / "scheme.json"
    if not manifest_path.exists():
        return scheme_dir, {}
    data = read_json_dict(manifest_path)
    files = data.get("files", {}) if isinstance(data, dict) else {}
    if isinstance(files, dict):
        data["files"] = {
            reg_name: file_name
            for reg_name, file_name in files.items()
            if reg_name in roles and isinstance(file_name, str) and (scheme_dir / file_name).exists()
        }
    else:
        data["files"] = {}
    extras = data.get("extras", [])
    if isinstance(extras, list):
        data["extras"] = [name for name in extras if isinstance(name, str) and (scheme_dir / name).exists()]
    else:
        data["extras"] = []
    return scheme_dir, data


def scheme_is_resource_only(
    theme: str,
    scheme_library: Path | None = None,
    role_by_reg: dict | None = None,
) -> bool:
    _scheme_dir, data = scheme_manifest_data(theme, scheme_library, role_by_reg)
    files = data.get("files", {}) if isinstance(data, dict) else {}
    return bool(data.get("resource_only")) or not bool(files)
