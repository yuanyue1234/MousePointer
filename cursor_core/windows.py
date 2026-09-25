from __future__ import annotations

import ctypes
import ctypes.wintypes
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from contextlib import contextmanager
from datetime import datetime
from pathlib import Path
from typing import Callable, Iterator

import winreg

from .cursors import CURSOR_ROLES, DEFAULT_CURSOR_FILES, ROLE_BY_REG, CursorRole


APP_DATA = Path(os.environ.get("APPDATA", str(Path.home()))) / "MouseCursorThemeBuilder"
CURSOR_BACKUP_FILE = APP_DATA / "cursor_backup.json"
APPLIED_CURSOR_ROOT = APP_DATA / "applied_cursors"
APPLIED_STATE_FILE = APP_DATA / "current_applied.json"
CUR_FILE_PROG_ID = "MousePointer.CursorFile"
ANI_FILE_PROG_ID = "MousePointer.AnimatedCursorFile"
INF_FILE_PROG_ID = "MousePointer.CursorSchemeInf"
SYSTEM_CURSOR_IDS = {
    "Arrow": 32512,
    "IBeam": 32513,
    "Wait": 32514,
    "Crosshair": 32515,
    "UpArrow": 32516,
    "NWPen": 32631,
    "SizeNWSE": 32642,
    "SizeNESW": 32643,
    "SizeWE": 32644,
    "SizeNS": 32645,
    "SizeAll": 32646,
    "No": 32648,
    "Hand": 32649,
    "AppStarting": 32650,
    "Help": 32651,
    "Pin": 32671,
    "Person": 32672,
}
MIN_CURSOR_SIZE = 32
MAX_CURSOR_SIZE = 256
CURSOR_SIZE_STEP = 16
DEFAULT_CURSOR_SIZE = 48
UNINSTALL_REGISTRY_KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\MouseCursorPointerManager"
APP_PATHS_REGISTRY_ROOT = r"Software\Microsoft\Windows\CurrentVersion\App Paths"
_update_setting: Callable[[str, str], None] | None = None
_log_error: Callable[[str, BaseException | str], None] | None = None
_load_settings: Callable[[], dict] | None = None
_save_settings: Callable[[dict], None] | None = None
_preview_cursor_command: Callable[[Path | None], str] | None = None
_import_inf_command: Callable[[Path | None], str] | None = None


def configure(
    *,
    app_data: Path | None = None,
    cursor_backup_file: Path | None = None,
    update_setting_func: Callable[[str, str], None] | None = None,
    log_error_func: Callable[[str, BaseException | str], None] | None = None,
    load_settings_func: Callable[[], dict] | None = None,
    save_settings_func: Callable[[dict], None] | None = None,
    preview_cursor_command_func: Callable[[Path | None], str] | None = None,
    import_inf_command_func: Callable[[Path | None], str] | None = None,
) -> None:
    global APP_DATA, CURSOR_BACKUP_FILE, APPLIED_CURSOR_ROOT, APPLIED_STATE_FILE
    global _update_setting, _log_error, _load_settings, _save_settings, _preview_cursor_command, _import_inf_command

    if app_data is not None:
        APP_DATA = Path(app_data)
    if cursor_backup_file is not None:
        CURSOR_BACKUP_FILE = Path(cursor_backup_file)
    elif app_data is not None:
        CURSOR_BACKUP_FILE = APP_DATA / "cursor_backup.json"
    if app_data is not None:
        APPLIED_CURSOR_ROOT = APP_DATA / "applied_cursors"
        APPLIED_STATE_FILE = APP_DATA / "current_applied.json"
    if update_setting_func is not None:
        _update_setting = update_setting_func
    if log_error_func is not None:
        _log_error = log_error_func
    if load_settings_func is not None:
        _load_settings = load_settings_func
    if save_settings_func is not None:
        _save_settings = save_settings_func
    if preview_cursor_command_func is not None:
        _preview_cursor_command = preview_cursor_command_func
    if import_inf_command_func is not None:
        _import_inf_command = import_inf_command_func


def default_cursor_path(role_or_reg) -> Path | None:
    role = role_or_reg if isinstance(role_or_reg, CursorRole) else ROLE_BY_REG.get(str(role_or_reg))
    if not role:
        return None
    file_name = DEFAULT_CURSOR_FILES.get(role.reg_name)
    if not file_name:
        return None
    path = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "Cursors" / file_name
    return path if path.exists() else None


def normalize_cursor_size(pixels: int | None, *, fallback: int = DEFAULT_CURSOR_SIZE) -> int:
    try:
        value = int(pixels) if not isinstance(pixels, bool) else int(fallback)
    except (TypeError, ValueError):
        value = int(fallback)
    value = max(MIN_CURSOR_SIZE, min(MAX_CURSOR_SIZE, value))
    steps = int(round((value - MIN_CURSOR_SIZE) / CURSOR_SIZE_STEP))
    return MIN_CURSOR_SIZE + steps * CURSOR_SIZE_STEP


def cursor_size_level(pixels: int | None) -> int:
    size = normalize_cursor_size(pixels)
    return max(1, min(15, ((size - MIN_CURSOR_SIZE) // CURSOR_SIZE_STEP) + 1))


def _apply_cursor_size_live(pixels: int, *, write_cursor_key: bool) -> int:
    pixels = normalize_cursor_size(pixels)
    if write_cursor_key:
        with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_SET_VALUE) as key:
            winreg.SetValueEx(key, "CursorBaseSize", 0, winreg.REG_DWORD, pixels)
    try:
        with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Accessibility", 0, winreg.KEY_SET_VALUE) as key:
            winreg.SetValueEx(key, "CursorSize", 0, winreg.REG_DWORD, cursor_size_level(pixels))
    except Exception:
        pass
    SPI_SETCURSORBASESIZE = 0x2029
    SPIF_UPDATEINIFILE = 0x01
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    system_parameters_info = user32.SystemParametersInfoW
    system_parameters_info.argtypes = [
        ctypes.wintypes.UINT,
        ctypes.wintypes.UINT,
        ctypes.wintypes.LPVOID,
        ctypes.wintypes.UINT,
    ]
    system_parameters_info.restype = ctypes.wintypes.BOOL
    ctypes.set_last_error(0)
    if not system_parameters_info(
        SPI_SETCURSORBASESIZE,
        0,
        ctypes.c_void_p(pixels),
        SPIF_UPDATEINIFILE,
    ):
        raise ctypes.WinError(ctypes.get_last_error())
    # Notify only after the sized role handles have been installed. Broadcasting
    # here exposes an intermediate state and waits for every top-level window.
    return pixels


def _update_applied_state_size(pixels: int) -> None:
    if not APPLIED_STATE_FILE.is_file():
        return
    try:
        from .storage import read_json_dict, write_json_atomic

        state = read_json_dict(APPLIED_STATE_FILE)
        if not state:
            return
        state["cursor_size_pixels"] = int(pixels)
        state["applied_at"] = datetime.now().isoformat()
        write_json_atomic(APPLIED_STATE_FILE, state)
    except Exception as exc:
        if _log_error:
            _log_error("记录实时鼠标大小失败", exc)


def cursor_scheme_token() -> str:
    values = current_cursor_scheme_data()["values"]
    values.pop("CursorBaseSize", None)
    state = json.loads(APPLIED_STATE_FILE.read_text(encoding="utf-8")) if APPLIED_STATE_FILE.exists() else {}
    # Size-only updates keep this generation; every scheme apply/restore replaces it.
    identity = {"values": values, "generation": state.get("apply_generation", "")}
    return hashlib.sha256(json.dumps(identity, sort_keys=True, ensure_ascii=True).encode("utf-8")).hexdigest()


def set_system_cursor_size(
    pixels: int,
    *,
    expected_token: str | None = None,
    cancel_event: threading.Event | None = None,
) -> bool:
    if cancel_event is not None and cancel_event.is_set():
        return False
    with cursor_apply_lock():
        if expected_token is not None and cursor_scheme_token() != expected_token:
            return False
        if cancel_event is not None and cancel_event.is_set():
            return False
        previous_size = get_current_cursor_size()
        try:
            applied_size = _apply_cursor_size_live(pixels, write_cursor_key=True)
            refresh_mouse_parameters(applied_size)
        except Exception:
            try:
                _apply_cursor_size_live(previous_size, write_cursor_key=True)
                refresh_mouse_parameters(previous_size)
                _mark_cursor_state_uncertain(False)
            except Exception as rollback_error:
                _mark_cursor_state_uncertain(True)
                if _log_error:
                    _log_error("实时调整鼠标大小失败且回滚未完成", rollback_error)
            raise
        _mark_cursor_state_uncertain(False)
        _update_applied_state_size(applied_size)
        return True


def broadcast_cursor_change(timeout_ms: int = 120) -> None:
    broadcast_cursor_change_for_area("Control Panel\\Cursors", timeout_ms)


def broadcast_cursor_change_for_area(area: str, timeout_ms: int = 120) -> None:
    user32 = ctypes.windll.user32
    HWND_BROADCAST = 0xFFFF
    WM_SETTINGCHANGE = 0x001A
    SMTO_ABORTIFHUNG = 0x0002
    message = ctypes.create_unicode_buffer(area)
    result = ctypes.c_size_t()
    try:
        user32.SendMessageTimeoutW(
            ctypes.c_void_p(HWND_BROADCAST),
            WM_SETTINGCHANGE,
            0,
            ctypes.cast(message, ctypes.c_void_p),
            SMTO_ABORTIFHUNG,
            timeout_ms,
            ctypes.byref(result),
        )
    except Exception:
        pass


def default_cursor_scheme_files() -> dict[str, str]:
    files: dict[str, str] = {}
    for role in CURSOR_ROLES:
        path = default_cursor_path(role)
        if path and path.exists():
            files[role.reg_name] = str(path)
    return files


def current_cursor_scheme_data() -> dict:
    data = {"saved_at": datetime.now().isoformat(), "values": {}}
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_QUERY_VALUE) as key:
        for name in ["", "Scheme Source", "CursorBaseSize", *[role.reg_name for role in CURSOR_ROLES]]:
            try:
                value, value_type = winreg.QueryValueEx(key, name)
                data["values"][name] = {"value": value, "type": value_type}
            except FileNotFoundError:
                continue
    return data


@contextmanager
def cursor_apply_lock(timeout: float = 10.0) -> Iterator[None]:
    APP_DATA.mkdir(parents=True, exist_ok=True)
    lock_path = APP_DATA / "cursor-apply.lock"
    handle = lock_path.open("a+b")
    if lock_path.stat().st_size == 0:
        handle.write(b"\0")
        handle.flush()
    deadline = time.monotonic() + max(0.0, timeout)
    locked = False
    try:
        try:
            import msvcrt
        except ImportError:
            msvcrt = None
        if msvcrt is None:
            locked = True
        else:
            while not locked:
                try:
                    handle.seek(0)
                    msvcrt.locking(handle.fileno(), msvcrt.LK_NBLCK, 1)
                    locked = True
                except OSError:
                    if time.monotonic() >= deadline:
                        raise RuntimeError("另一个鼠标方案切换仍在进行，请稍后重试")
                    time.sleep(0.05)
        yield
    finally:
        if locked and msvcrt is not None:
            try:
                handle.seek(0)
                msvcrt.locking(handle.fileno(), msvcrt.LK_UNLCK, 1)
            except OSError:
                pass
        handle.close()


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def _stable_cursor_copy(source: Path) -> Path:
    source = Path(source)
    if not source.is_file():
        raise FileNotFoundError(f"鼠标指针文件不存在：{source}")
    digest = _sha256(source)
    suffix = source.suffix.lower() if source.suffix else ".cur"
    target = APPLIED_CURSOR_ROOT / "files" / f"{digest}{suffix}"
    target.parent.mkdir(parents=True, exist_ok=True)
    if target.exists():
        if target.stat().st_size != source.stat().st_size or _sha256(target) != digest:
            raise RuntimeError(f"稳定鼠标副本校验失败：{target}")
        return target
    descriptor, temporary_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".tmp", dir=target.parent)
    os.close(descriptor)
    temporary = Path(temporary_name)
    try:
        shutil.copy2(source, temporary)
        if _sha256(temporary) != digest:
            raise RuntimeError(f"鼠标指针复制校验失败：{source}")
        os.replace(temporary, target)
    finally:
        temporary.unlink(missing_ok=True)
    return target


def _stable_scheme_data(data: dict) -> dict:
    stable = json.loads(json.dumps(data, ensure_ascii=False))
    values = stable.get("values", {})
    for role in CURSOR_ROLES:
        item = values.get(role.reg_name)
        if not isinstance(item, dict):
            continue
        value = str(item.get("value", "") or "")
        source = Path(os.path.expandvars(value)) if value else None
        if source and source.is_file():
            item["original_value"] = value
            item["value"] = str(_stable_cursor_copy(source))
        else:
            default = default_cursor_path(role)
            if default:
                item["original_value"] = value
                item["value"] = str(default)
    return stable


def _write_backup(data: dict) -> None:
    from .storage import write_json_atomic

    CURSOR_BACKUP_FILE.parent.mkdir(parents=True, exist_ok=True)
    write_json_atomic(CURSOR_BACKUP_FILE, _stable_scheme_data(data))


def _write_applied_state(theme_name: str, files: dict[str, str], cursor_size_pixels: int, *, restored: bool = False) -> None:
    from .storage import write_json_atomic

    write_json_atomic(APPLIED_STATE_FILE, {
        "theme": str(theme_name),
        "files": dict(files),
        "cursor_size_pixels": int(cursor_size_pixels),
        "applied_at": datetime.now().isoformat(),
        "apply_generation": uuid.uuid4().hex,
        "restored": bool(restored),
    })


def backup_current_cursor_scheme() -> None:
    with cursor_apply_lock():
        _write_backup(current_cursor_scheme_data())


def _write_cursor_values(values: dict, *, clear_missing: bool = True) -> None:
    if not isinstance(values, dict):
        raise RuntimeError("鼠标方案备份格式无效")
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_SET_VALUE) as key:
        if clear_missing:
            for name in ["", "Scheme Source", "CursorBaseSize", *[role.reg_name for role in CURSOR_ROLES]]:
                if name in values:
                    continue
                try:
                    winreg.DeleteValue(key, name)
                except FileNotFoundError:
                    pass
        for name, item in values.items():
            if not isinstance(item, dict):
                continue
            value = item.get("value", "")
            value_type = int(item.get("type", winreg.REG_EXPAND_SZ))
            winreg.SetValueEx(key, name, 0, value_type, value)


def _mark_cursor_state_uncertain(uncertain: bool) -> None:
    _update_cursor_state_setting("cursor_state_uncertain", "true" if uncertain else "false")


def _update_cursor_state_setting(name: str, value: str) -> None:
    if not _update_setting:
        return
    try:
        _update_setting(name, value)
    except Exception as exc:
        if _log_error:
            _log_error("记录鼠标应用状态失败", exc)


def restore_cursor_backup() -> None:
    if not CURSOR_BACKUP_FILE.exists():
        raise RuntimeError("还没有可恢复的鼠标方案备份。")
    with cursor_apply_lock():
        data = json.loads(CURSOR_BACKUP_FILE.read_text(encoding="utf-8"))
        before = current_cursor_scheme_data()
        try:
            restored_values = data.get("values", {})
            restored_files = {
                role.reg_name: str(restored_values.get(role.reg_name, {}).get("value", "") or "")
                for role in CURSOR_ROLES
                if restored_values.get(role.reg_name, {}).get("value")
            }
            try:
                restored_size = normalize_cursor_size(
                    restored_values.get("CursorBaseSize", {}).get("value", get_current_cursor_size())
                )
            except (TypeError, ValueError):
                restored_size = get_current_cursor_size()
            _write_cursor_values(restored_values)
            _apply_cursor_size_live(restored_size, write_cursor_key=True)
            refresh_mouse_parameters(restored_size)
            restored_name = str(restored_values.get("", {}).get("value", "") or "")
            _write_applied_state(restored_name, restored_files, restored_size, restored=True)
        except Exception:
            try:
                _write_cursor_values(before.get("values", {}))
                rollback_size = normalize_cursor_size(
                    before.get("values", {}).get("CursorBaseSize", {}).get("value", DEFAULT_CURSOR_SIZE)
                )
                _apply_cursor_size_live(rollback_size, write_cursor_key=True)
                refresh_mouse_parameters(rollback_size)
                _mark_cursor_state_uncertain(False)
            except Exception as rollback_error:
                _mark_cursor_state_uncertain(True)
                if _log_error:
                    _log_error("恢复鼠标方案失败且回滚未完成", rollback_error)
            raise
        _mark_cursor_state_uncertain(False)
        _update_cursor_state_setting("current_scheme", restored_name)


def get_current_cursor_size() -> int:
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_QUERY_VALUE) as key:
            size, _ = winreg.QueryValueEx(key, "CursorBaseSize")
            return normalize_cursor_size(size)
    except Exception:
        return DEFAULT_CURSOR_SIZE


def apply_cursor_scheme(theme_name: str, cursor_files: dict[str, str], backup: bool = True, cursor_size_pixels: int | None = None) -> None:
    unknown = sorted(set(cursor_files) - set(ROLE_BY_REG))
    if unknown:
        raise RuntimeError(f"鼠标方案包含未知角色：{', '.join(unknown)}")
    with cursor_apply_lock():
        stable_files = {
            reg_name: str(_stable_cursor_copy(Path(file_path)))
            for reg_name, file_path in cursor_files.items()
        }
        before = current_cursor_scheme_data()
        if backup or not CURSOR_BACKUP_FILE.exists():
            _write_backup(before)
        size_to_apply = normalize_cursor_size(
            cursor_size_pixels if cursor_size_pixels is not None else get_current_cursor_size()
        )
        effective_files: dict[str, str] = {}
        for role in CURSOR_ROLES:
            target = stable_files.get(role.reg_name)
            if target is None:
                default = default_cursor_path(role)
                target = str(default) if default else ""
            effective_files[role.reg_name] = target
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_SET_VALUE) as key:
                winreg.SetValueEx(key, "", 0, winreg.REG_SZ, theme_name)
                winreg.SetValueEx(key, "Scheme Source", 0, winreg.REG_DWORD, 2)
                winreg.SetValueEx(key, "CursorBaseSize", 0, winreg.REG_DWORD, size_to_apply)
                for role in CURSOR_ROLES:
                    winreg.SetValueEx(key, role.reg_name, 0, winreg.REG_EXPAND_SZ, effective_files[role.reg_name])
            _apply_cursor_size_live(size_to_apply, write_cursor_key=True)
            refresh_mouse_parameters(size_to_apply)
            _write_applied_state(theme_name, effective_files, size_to_apply)
        except Exception:
            try:
                _write_cursor_values(before.get("values", {}))
                rollback_size = normalize_cursor_size(
                    before.get("values", {}).get("CursorBaseSize", {}).get("value", DEFAULT_CURSOR_SIZE)
                )
                _apply_cursor_size_live(rollback_size, write_cursor_key=True)
                refresh_mouse_parameters(rollback_size)
                _mark_cursor_state_uncertain(False)
            except Exception as rollback_error:
                _mark_cursor_state_uncertain(True)
                if _log_error:
                    _log_error("应用鼠标方案失败且回滚未完成", rollback_error)
            raise
        _mark_cursor_state_uncertain(False)
        _update_cursor_state_setting("current_scheme", theme_name)
        _update_cursor_state_setting("current_applied_root", str(APPLIED_CURSOR_ROOT / "files"))


def _reload_cursors_with_spi() -> bool:
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    SPI_SETCURSORS = 0x0057
    SPIF_UPDATEINIFILES = 0x01
    SPIF_SENDWININICHANGE = 0x02
    system_parameters_info = user32.SystemParametersInfoW
    system_parameters_info.argtypes = [
        ctypes.wintypes.UINT,
        ctypes.wintypes.UINT,
        ctypes.wintypes.LPVOID,
        ctypes.wintypes.UINT,
    ]
    system_parameters_info.restype = ctypes.wintypes.BOOL
    ctypes.set_last_error(0)
    return bool(system_parameters_info(SPI_SETCURSORS, 0, None, SPIF_UPDATEINIFILES | SPIF_SENDWININICHANGE))


def _set_system_cursors_from_registry(cursor_size_pixels: int | None = None) -> None:
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    load_image = user32.LoadImageW
    load_image.argtypes = [
        ctypes.wintypes.HINSTANCE,
        ctypes.wintypes.LPCWSTR,
        ctypes.wintypes.UINT,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.wintypes.UINT,
    ]
    load_image.restype = ctypes.wintypes.HANDLE
    set_system_cursor = user32.SetSystemCursor
    set_system_cursor.argtypes = [ctypes.wintypes.HANDLE, ctypes.wintypes.DWORD]
    set_system_cursor.restype = ctypes.wintypes.BOOL
    destroy_cursor = user32.DestroyCursor
    destroy_cursor.argtypes = [ctypes.wintypes.HANDLE]
    destroy_cursor.restype = ctypes.wintypes.BOOL
    IMAGE_CURSOR = 2
    LR_LOADFROMFILE = 0x0010
    target_size = normalize_cursor_size(cursor_size_pixels) if cursor_size_pixels is not None else 0
    loaded: list[tuple[str, int, int]] = []
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_QUERY_VALUE) as key:
        for role in CURSOR_ROLES:
            try:
                raw_path, _kind = winreg.QueryValueEx(key, role.reg_name)
            except FileNotFoundError:
                default = default_cursor_path(role)
                raw_path = str(default) if default else ""
            path = Path(os.path.expandvars(str(raw_path or "")))
            if not path.is_file():
                default = default_cursor_path(role)
                path = default if default else path
            if not path.is_file():
                for _reg_name, handle, _cursor_id in loaded:
                    destroy_cursor(handle)
                raise FileNotFoundError(f"无法刷新鼠标指针，文件不存在：{path}")
            ctypes.set_last_error(0)
            handle = load_image(None, str(path), IMAGE_CURSOR, target_size, target_size, LR_LOADFROMFILE)
            if not handle:
                error = ctypes.get_last_error()
                for _reg_name, loaded_handle, _cursor_id in loaded:
                    destroy_cursor(loaded_handle)
                raise OSError(error, f"Windows 无法载入鼠标指针：{path}")
            loaded.append((role.reg_name, int(handle), SYSTEM_CURSOR_IDS[role.reg_name]))

    for index, (reg_name, handle, cursor_id) in enumerate(loaded):
        ctypes.set_last_error(0)
        if set_system_cursor(handle, cursor_id):
            continue
        error = ctypes.get_last_error()
        for _remaining_name, remaining_handle, _remaining_id in loaded[index:]:
            destroy_cursor(remaining_handle)
        raise OSError(error, f"Windows 无法替换系统鼠标角色：{reg_name}")


def refresh_mouse_parameters(cursor_size_pixels: int | None = None) -> None:
    spi_reloaded = _reload_cursors_with_spi()
    if cursor_size_pixels is not None:
        _set_system_cursors_from_registry(cursor_size_pixels)
    elif not spi_reloaded:
        _set_system_cursors_from_registry()
    broadcast_cursor_change()
    if cursor_size_pixels is not None:
        broadcast_cursor_change_for_area(r"SOFTWARE\Microsoft\Accessibility", 120)


def MAKEINTRESOURCE(word: int) -> ctypes.c_void_p:
    return ctypes.c_void_p(word & 0xFFFF)


def reset_to_default_cursor_scheme() -> None:
    defaults = default_cursor_scheme_files()
    if not defaults:
        raise RuntimeError("未找到 Windows 默认鼠标指针文件。")
    apply_cursor_scheme("Windows 默认", defaults, backup=False)


def apply_refreshed_cursor_scheme(
    theme_name: str,
    cursor_files: dict[str, str],
    cursor_size_pixels: int | None = None,
    *,
    backup: bool = True,
) -> None:
    apply_cursor_scheme(theme_name, cursor_files, backup=backup, cursor_size_pixels=cursor_size_pixels)


def preview_cursor_command(exe_path: Path | None = None) -> str:
    if _preview_cursor_command:
        return _preview_cursor_command(exe_path)
    target = exe_path or Path(sys.executable)
    return f'{subprocess.list2cmdline([str(target), "--preview-cursor"])} "%1"'


def import_inf_command(exe_path: Path | None = None) -> str:
    if _import_inf_command:
        return _import_inf_command(exe_path)
    target = exe_path or Path(sys.executable)
    return f'{subprocess.list2cmdline([str(target), "--import-inf"])} "%1"'


def _classes_key(path: str, access: int = winreg.KEY_READ):
    return winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, f"Software\\Classes\\{path}", 0, access)


def read_hkcu_class_value(path: str, value_name: str = "") -> str:
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, f"Software\\Classes\\{path}", 0, winreg.KEY_READ) as key:
            value, _kind = winreg.QueryValueEx(key, value_name)
            return str(value)
    except FileNotFoundError:
        return ""
    except OSError:
        return ""


def read_class_value(path: str, value_name: str = "") -> str:
    for root, subkey in (
        (winreg.HKEY_CURRENT_USER, f"Software\\Classes\\{path}"),
        (winreg.HKEY_CLASSES_ROOT, path),
    ):
        try:
            with winreg.OpenKey(root, subkey, 0, winreg.KEY_READ) as key:
                value, _kind = winreg.QueryValueEx(key, value_name)
                return str(value)
        except (FileNotFoundError, OSError):
            continue
    return ""


def read_machine_class_value(path: str, value_name: str = "") -> str:
    try:
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, f"Software\\Classes\\{path}", 0, winreg.KEY_READ) as key:
            value, _kind = winreg.QueryValueEx(key, value_name)
            return str(value)
    except (FileNotFoundError, OSError):
        return ""


def default_icon_for_cursor_extension(ext: str, current_prog_id: str = "") -> str:
    for prog_id in (current_prog_id, read_machine_class_value(ext), read_class_value(ext)):
        if not prog_id or prog_id in {CUR_FILE_PROG_ID, ANI_FILE_PROG_ID, INF_FILE_PROG_ID}:
            continue
        icon_value = read_class_value(f"{prog_id}\\DefaultIcon") or read_machine_class_value(f"{prog_id}\\DefaultIcon")
        if icon_value:
            return icon_value
    return ""


def write_hkcu_class_value(path: str, value: str, value_name: str = "") -> None:
    with _classes_key(path, winreg.KEY_SET_VALUE) as key:
        winreg.SetValueEx(key, value_name, 0, winreg.REG_SZ, value)


def delete_hkcu_class_tree(path: str) -> None:
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, f"Software\\Classes\\{path}", 0, winreg.KEY_READ | winreg.KEY_WRITE) as key:
            while True:
                try:
                    child = winreg.EnumKey(key, 0)
                except OSError:
                    break
                delete_hkcu_class_tree(f"{path}\\{child}")
    except FileNotFoundError:
        return
    except OSError:
        return
    try:
        winreg.DeleteKey(winreg.HKEY_CURRENT_USER, f"Software\\Classes\\{path}")
    except FileNotFoundError:
        pass
    except OSError:
        pass


def _delete_hkcu_tree(path: str) -> None:
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path, 0, winreg.KEY_READ | winreg.KEY_WRITE) as key:
            children = []
            index = 0
            while True:
                try:
                    children.append(winreg.EnumKey(key, index))
                    index += 1
                except OSError:
                    break
        for child in children:
            _delete_hkcu_tree(f"{path}\\{child}")
        winreg.DeleteKey(winreg.HKEY_CURRENT_USER, path)
    except FileNotFoundError:
        return
    except OSError:
        return


def register_installed_application(
    *,
    app_name: str,
    app_version: str,
    install_root: Path,
    main_exe: Path,
    uninstaller_exe: Path,
    publisher: str,
    info_url: str,
    estimated_size_bytes: int,
) -> None:
    install_root = Path(install_root).resolve()
    main_exe = Path(main_exe).resolve()
    uninstaller_exe = Path(uninstaller_exe).resolve()
    uninstall_command = subprocess.list2cmdline([str(uninstaller_exe), "--uninstall"])
    values = {
        "DisplayName": app_name,
        "DisplayVersion": app_version,
        "DisplayIcon": str(main_exe),
        "Publisher": publisher,
        "InstallLocation": str(install_root),
        "UninstallString": uninstall_command,
        "URLInfoAbout": info_url,
        "InstallDate": datetime.now().strftime("%Y%m%d"),
    }
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, UNINSTALL_REGISTRY_KEY, 0, winreg.KEY_SET_VALUE) as key:
        for name, value in values.items():
            winreg.SetValueEx(key, name, 0, winreg.REG_SZ, value)
        winreg.SetValueEx(key, "NoModify", 0, winreg.REG_DWORD, 1)
        winreg.SetValueEx(key, "NoRepair", 0, winreg.REG_DWORD, 1)
        winreg.SetValueEx(key, "EstimatedSize", 0, winreg.REG_DWORD, max(1, int(estimated_size_bytes) // 1024))

    app_path_key = f"{APP_PATHS_REGISTRY_ROOT}\\{main_exe.name}"
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, app_path_key, 0, winreg.KEY_SET_VALUE) as key:
        winreg.SetValueEx(key, "", 0, winreg.REG_SZ, str(main_exe))
        winreg.SetValueEx(key, "Path", 0, winreg.REG_SZ, str(install_root))


def unregister_installed_application(main_exe_name: str) -> None:
    _delete_hkcu_tree(UNINSTALL_REGISTRY_KEY)
    _delete_hkcu_tree(f"{APP_PATHS_REGISTRY_ROOT}\\{main_exe_name}")


def _settings() -> dict:
    return _load_settings() if _load_settings else {}


def _save(data: dict) -> None:
    if _save_settings:
        _save_settings(data)


def _restore_extension_association(ext: str, prog_id: str, backup_key: str) -> None:
    current = read_hkcu_class_value(ext)
    saved = _settings().get(backup_key, "")
    if current == prog_id:
        if saved:
            write_hkcu_class_value(ext, saved)
        else:
            delete_hkcu_class_tree(ext)


def register_cursor_file_associations(exe_path: Path | None = None) -> None:
    command = preview_cursor_command(exe_path)
    data = _settings()
    for ext, prog_id, label, backup_key, icon_backup_key in (
        (".cur", CUR_FILE_PROG_ID, "Mouse Pointer Cursor File", "file_assoc_backup_cur", "file_assoc_backup_cur_icon"),
        (".ani", ANI_FILE_PROG_ID, "Mouse Pointer Animated Cursor File", "file_assoc_backup_ani", "file_assoc_backup_ani_icon"),
    ):
        current = read_hkcu_class_value(ext)
        if current != prog_id and backup_key not in data:
            data[backup_key] = current
        if current != prog_id and icon_backup_key not in data:
            data[icon_backup_key] = default_icon_for_cursor_extension(ext, current)
        write_hkcu_class_value(ext, prog_id)
        write_hkcu_class_value(prog_id, label)
        icon_value = str(data.get(icon_backup_key, "") or default_icon_for_cursor_extension(ext, current) or "")
        if icon_value:
            write_hkcu_class_value(f"{prog_id}\\DefaultIcon", icon_value)
        else:
            delete_hkcu_class_tree(f"{prog_id}\\DefaultIcon")
        write_hkcu_class_value(f"{prog_id}\\shell\\open\\command", command)
    data["cursor_file_association_enabled"] = "1"
    _save(data)
    try:
        ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    except Exception:
        pass


def unregister_cursor_file_associations() -> None:
    _restore_extension_association(".cur", CUR_FILE_PROG_ID, "file_assoc_backup_cur")
    _restore_extension_association(".ani", ANI_FILE_PROG_ID, "file_assoc_backup_ani")
    delete_hkcu_class_tree(CUR_FILE_PROG_ID)
    delete_hkcu_class_tree(ANI_FILE_PROG_ID)
    data = _settings()
    data["cursor_file_association_enabled"] = "0"
    data.pop("file_assoc_backup_cur", None)
    data.pop("file_assoc_backup_ani", None)
    data.pop("file_assoc_backup_cur_icon", None)
    data.pop("file_assoc_backup_ani_icon", None)
    _save(data)
    try:
        ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    except Exception:
        pass


def apply_cursor_file_association_setting(enabled: bool, exe_path: Path | None = None) -> None:
    if enabled:
        register_cursor_file_associations(exe_path)
    else:
        unregister_cursor_file_associations()


def register_inf_file_association(exe_path: Path | None = None) -> None:
    data = _settings()
    current = read_hkcu_class_value(".inf")
    if current != INF_FILE_PROG_ID and "file_assoc_backup_inf" not in data:
        data["file_assoc_backup_inf"] = current
    if current != INF_FILE_PROG_ID and "file_assoc_backup_inf_icon" not in data:
        data["file_assoc_backup_inf_icon"] = default_icon_for_cursor_extension(".inf", current)
    write_hkcu_class_value(".inf", INF_FILE_PROG_ID)
    write_hkcu_class_value(INF_FILE_PROG_ID, "Mouse Pointer Scheme INF File")
    icon_value = str(data.get("file_assoc_backup_inf_icon", "") or default_icon_for_cursor_extension(".inf", current) or "")
    if icon_value:
        write_hkcu_class_value(f"{INF_FILE_PROG_ID}\\DefaultIcon", icon_value)
    write_hkcu_class_value(f"{INF_FILE_PROG_ID}\\shell\\open\\command", import_inf_command(exe_path))
    data["inf_file_association_enabled"] = "1"
    _save(data)
    try:
        ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    except Exception:
        pass


def unregister_inf_file_association() -> None:
    _restore_extension_association(".inf", INF_FILE_PROG_ID, "file_assoc_backup_inf")
    delete_hkcu_class_tree(INF_FILE_PROG_ID)
    data = _settings()
    data["inf_file_association_enabled"] = "0"
    data.pop("file_assoc_backup_inf", None)
    data.pop("file_assoc_backup_inf_icon", None)
    _save(data)
    try:
        ctypes.windll.shell32.SHChangeNotify(0x08000000, 0x0000, None, None)
    except Exception:
        pass


def apply_inf_file_association_setting(enabled: bool, exe_path: Path | None = None) -> None:
    if enabled:
        register_inf_file_association(exe_path)
    else:
        unregister_inf_file_association()
