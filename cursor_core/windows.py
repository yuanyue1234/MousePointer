from __future__ import annotations

import ctypes
import ctypes.wintypes
import json
import os
import subprocess
import sys
from datetime import datetime
from pathlib import Path
from typing import Callable

import winreg

from .cursors import CURSOR_ROLES, DEFAULT_CURSOR_FILES, ROLE_BY_REG, CursorRole


APP_DATA = Path(os.environ.get("APPDATA", str(Path.home()))) / "MouseCursorThemeBuilder"
CURSOR_BACKUP_FILE = APP_DATA / "cursor_backup.json"
CUR_FILE_PROG_ID = "MousePointer.CursorFile"
ANI_FILE_PROG_ID = "MousePointer.AnimatedCursorFile"
INF_FILE_PROG_ID = "MousePointer.CursorSchemeInf"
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
    global APP_DATA, CURSOR_BACKUP_FILE
    global _update_setting, _log_error, _load_settings, _save_settings, _preview_cursor_command, _import_inf_command

    if app_data is not None:
        APP_DATA = Path(app_data)
    if cursor_backup_file is not None:
        CURSOR_BACKUP_FILE = Path(cursor_backup_file)
    elif app_data is not None:
        CURSOR_BACKUP_FILE = APP_DATA / "cursor_backup.json"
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


def set_system_cursor_size(pixels: int) -> None:
    pixels = max(1, min(256, int(pixels)))
    try:
        if get_current_cursor_size() == pixels:
            return
    except Exception:
        pass
    if pixels <= 32:
        level = 1
    elif pixels >= 256:
        level = 15
    else:
        level = max(1, min(15, int(round((pixels - 32) / 16.0)) + 1))
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_SET_VALUE) as key:
        winreg.SetValueEx(key, "CursorBaseSize", 0, winreg.REG_DWORD, pixels)
    try:
        with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Accessibility", 0, winreg.KEY_SET_VALUE) as key:
            winreg.SetValueEx(key, "CursorSize", 0, winreg.REG_DWORD, level)
    except Exception:
        pass
    SPI_SETCURSORBASESIZE = 0x2029
    SPIF_UPDATEINIFILE = 0x01
    SPIF_SENDCHANGE = 0x02
    user32 = ctypes.windll.user32
    if not user32.SystemParametersInfoW(SPI_SETCURSORBASESIZE, 0, ctypes.c_void_p(pixels), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE):
        raise ctypes.WinError(ctypes.windll.kernel32.GetLastError())
    broadcast_cursor_change(120)
    broadcast_cursor_change_for_area(r"SOFTWARE\Microsoft\Accessibility", 120)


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
        for name in ["", "Scheme Source", *[role.reg_name for role in CURSOR_ROLES]]:
            try:
                value, value_type = winreg.QueryValueEx(key, name)
                data["values"][name] = {"value": value, "type": value_type}
            except FileNotFoundError:
                continue
    return data


def backup_current_cursor_scheme() -> None:
    try:
        CURSOR_BACKUP_FILE.parent.mkdir(parents=True, exist_ok=True)
        CURSOR_BACKUP_FILE.write_text(json.dumps(current_cursor_scheme_data(), ensure_ascii=False, indent=2), encoding="utf-8")
    except Exception as exc:
        if _log_error:
            _log_error("备份当前鼠标方案失败", exc)


def restore_cursor_backup() -> None:
    if not CURSOR_BACKUP_FILE.exists():
        raise RuntimeError("还没有可恢复的鼠标方案备份。")
    data = json.loads(CURSOR_BACKUP_FILE.read_text(encoding="utf-8"))
    values = data.get("values", {})
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_SET_VALUE) as key:
        for name, item in values.items():
            value = item.get("value", "")
            value_type = int(item.get("type", winreg.REG_EXPAND_SZ))
            winreg.SetValueEx(key, name, 0, value_type, value)
    refresh_mouse_parameters()


def get_current_cursor_size() -> int:
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_QUERY_VALUE) as key:
            size, _ = winreg.QueryValueEx(key, "CursorBaseSize")
            return int(size)
    except Exception:
        return 48


def apply_cursor_scheme(theme_name: str, cursor_files: dict[str, str], backup: bool = True, cursor_size_pixels: int | None = None) -> None:
    if backup:
        backup_current_cursor_scheme()
    size_to_apply = cursor_size_pixels if cursor_size_pixels else get_current_cursor_size()
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_SET_VALUE) as key:
        winreg.SetValueEx(key, "", 0, winreg.REG_SZ, theme_name)
        winreg.SetValueEx(key, "Scheme Source", 0, winreg.REG_DWORD, 2)
        winreg.SetValueEx(key, "CursorBaseSize", 0, winreg.REG_DWORD, size_to_apply)
        for reg_name, file_path in cursor_files.items():
            winreg.SetValueEx(key, reg_name, 0, winreg.REG_EXPAND_SZ, file_path)
    refresh_mouse_parameters()
    if _update_setting:
        _update_setting("current_scheme", theme_name)


def refresh_mouse_parameters() -> None:
    user32 = ctypes.windll.user32
    SPI_SETCURSORS = 0x0057
    SPIF_UPDATEINIFILES = 0x01
    SPIF_SENDWININICHANGE = 0x02
    user32.SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_UPDATEINIFILES | SPIF_SENDWININICHANGE)
    IDC_ARROW = 32512
    IMAGE_CURSOR = 2
    LR_SHARED = 0x8000
    LR_DEFAULTSIZE = 0x0040
    try:
        hcursor = user32.LoadImageW(None, MAKEINTRESOURCE(IDC_ARROW), IMAGE_CURSOR, 0, 0, LR_SHARED | LR_DEFAULTSIZE)
        if hcursor:
            user32.DestroyCursor(hcursor)
    except Exception:
        pass
    broadcast_cursor_change()
    hwnd = user32.GetForegroundWindow()
    if hwnd:
        user32.RedrawWindow(hwnd, None, None, 0x0001 | 0x0100)


def MAKEINTRESOURCE(word: int) -> ctypes.c_void_p:
    return ctypes.c_void_p(word & 0xFFFF)


def reset_to_default_cursor_scheme() -> None:
    defaults = default_cursor_scheme_files()
    if not defaults:
        raise RuntimeError("未找到 Windows 默认鼠标指针文件。")
    apply_cursor_scheme("Windows 默认", defaults, backup=False)


def apply_refreshed_cursor_scheme(theme_name: str, cursor_files: dict[str, str], cursor_size_pixels: int | None = None) -> None:
    if cursor_size_pixels:
        backup_current_cursor_scheme()
        set_system_cursor_size(cursor_size_pixels)
        apply_cursor_scheme(theme_name, cursor_files, backup=False, cursor_size_pixels=cursor_size_pixels)
        return
    apply_cursor_scheme(theme_name, cursor_files, backup=True)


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
