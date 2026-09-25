from __future__ import annotations

import ctypes
import ctypes.wintypes
import base64
import hashlib
import io
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.error
import urllib.request
import webbrowser
import winreg
import zlib
from datetime import datetime
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont, ImageOps

from cursor_core import importer as core_importer
from cursor_core import cursor_codec as core_cursor_codec
from cursor_core import exporter as core_exporter
from cursor_core import inf as core_inf
from cursor_core import matching as core_matching
from cursor_core import package_installer as core_package_installer
from cursor_core import rendering as core_rendering
from cursor_core import schemes as core_schemes
from cursor_core import storage as core_storage
from cursor_core import switching as core_switching
from cursor_core import windows as core_windows
from cursor_core.cursors import (
    CURSOR_ROLES,
    CURSOR_SCHEME_ORDER,
    DEFAULT_CURSOR_FILES,
    ROLE_BY_REG,
    CursorRole,
)

ScheduleStateCache = core_switching.ScheduleStateCache

try:
    import pystray
except Exception:
    pystray = None


IS_FROZEN = bool(getattr(sys, "frozen", False))
APP_DATA = Path(os.environ.get("APPDATA", str(Path.home()))) / "MouseCursorThemeBuilder"
APP_DIR = Path(sys.executable).resolve().parent if IS_FROZEN else Path(__file__).resolve().parent
APP_RUNTIME = APP_DATA / "runtime"
SETTINGS_FILE = APP_DATA / "settings.json"
DEFAULT_STORAGE_ROOT = APP_DATA / "mouse_files"
DEFAULT_OUTPUT_ROOT = APP_DATA / "installers"
WORK_ROOT = APP_RUNTIME if IS_FROZEN else APP_DIR / "build"
OUTPUT_DIR = DEFAULT_OUTPUT_ROOT if IS_FROZEN else APP_DIR / "dist"
SCHEME_LIBRARY = DEFAULT_STORAGE_ROOT / "schemes"
RESOURCE_LIBRARY = DEFAULT_STORAGE_ROOT / "resources"
INSTALLED_LIBRARY = DEFAULT_STORAGE_ROOT / "installed"
SCHEDULE_FILE = APP_DATA / "schedule.json"
WEEK_SCHEDULE_FILE = APP_DATA / "week_schedule.json"
CURSOR_BACKUP_FILE = APP_DATA / "cursor_backup.json"
ERROR_LOG = (APP_DATA if IS_FROZEN else APP_DIR) / "错误记录.txt"
ERROR_LOG_MAX_BYTES = 2 * 1024 * 1024
ERROR_LOG_MAX_ARCHIVES = 5
ERROR_LOG_KEEP_DAYS = 30
DEFAULT_CURSOR_SIZE = 64
DEFAULT_PREVIEW_SIZE_LEVEL = 3
RUNTIME_BUNDLE_DIRNAME = "runtime-bundles"
PYTHON_RUNTIME_BUNDLE = "python-pyinstaller-win-x64.zip"
SEVENZIP_RUNTIME_BUNDLE = "7zip-win-x64.zip"
PYTHON_RUNTIME_MARKER = APP_RUNTIME / "python" / ".bundle.sha256"
SEVENZIP_RUNTIME_MARKER = APP_RUNTIME / "7zip" / ".bundle.sha256"
MAX_IMPORT_FILES = core_importer.MAX_IMPORT_FILES
MAX_IMPORT_UNPACKED_BYTES = core_importer.MAX_IMPORT_UNPACKED_BYTES
MAX_IMPORT_MEMBER_BYTES = core_importer.MAX_IMPORT_MEMBER_BYTES
RUN_KEY = r"Software\Microsoft\Windows\CurrentVersion\Run"
RESOURCE_URL = "https://yuanyue1234.github.io/MousePointer/resources/"
APP_NAME = "鼠标指针配置管理器"
SOFTWARE_MISSION = "让新手小白也能用，让鼠标指针制作者能方便编辑和生成。"
AUTO_START_VALUE = APP_NAME
LEGACY_AUTO_START_VALUE = "MouseCursorThemeBuilder"
SCHEDULED_TASK_NAME = "MousePointerBackground"
PIXEL_GUIDE_URL = "https://mp.weixin.qq.com/s/DyO-dBMKf7RrMetCqji4jg"
ASUNNY_URL = "https://asunny.top/"
DEFAULT_GITHUB_URL = "https://github.com/yuanyue1234/MousePointer"
APP_VERSION = "2.7.1"
BUILD_COMMIT = "source"
INSTALL_ROOT = Path(os.environ.get("LOCALAPPDATA", str(Path.home()))) / "Programs" / "MouseCursorPointerManager"
APP_PUBLISHER = "MousePointer"
PORTABLE_EXE_NAME = "鼠标指针配置生成器_绿色程序.exe"
INSTALLER_EXE_NAME = "鼠标指针配置生成器_安装程序.exe"
PORTABLE_RELEASE_ASSET_NAME = "MousePointer_Portable.exe"
INSTALLER_RELEASE_ASSET_NAME = "MousePointer_Installer.exe"
CURSOR_FILE_ASSOCIATION_KEY = "cursor_file_association_enabled"
INF_FILE_ASSOCIATION_KEY = "inf_file_association_enabled"
CLOSE_TO_TRAY_KEY = "close_to_tray"
CUR_FILE_PROG_ID = "MousePointer.CursorFile"
ANI_FILE_PROG_ID = "MousePointer.AnimatedCursorFile"
INF_FILE_PROG_ID = "MousePointer.CursorSchemeInf"
_STARTUP_TIMING: dict[str, float] = {}
DEFAULT_SCHEME_NAMES = ["01方案", "02方案"]
DEFAULT_ARCHIVE_KEYWORDS = ["小垚", "鼠鼠"]
RANDOM_SCHEME_VALUE = "__random__"
SUPPORTED_TYPES = (
    ("图片和光标", "*.png *.jpg *.jpeg *.bmp *.gif *.webp *.ico *.cur *.ani"),
    ("图片", "*.png *.jpg *.jpeg *.bmp *.gif *.webp *.ico"),
    ("Windows 光标", "*.cur *.ani"),
    ("所有文件", "*.*"),
)


def rotate_error_log() -> None:
    try:
        if not ERROR_LOG.exists() or ERROR_LOG.stat().st_size < ERROR_LOG_MAX_BYTES:
            return
        archive = ERROR_LOG.with_name(f"错误记录_{datetime.now():%Y%m%d_%H%M%S}.txt")
        ERROR_LOG.replace(archive)
        archives = sorted(ERROR_LOG.parent.glob("错误记录_*.txt"), key=lambda path: path.stat().st_mtime, reverse=True)
        cutoff = time.time() - ERROR_LOG_KEEP_DAYS * 24 * 60 * 60
        for index, path in enumerate(archives):
            try:
                if index >= ERROR_LOG_MAX_ARCHIVES or path.stat().st_mtime < cutoff:
                    path.unlink()
            except OSError:
                pass
    except Exception:
        pass


def log_error(title: str, exc: BaseException | str) -> None:
    ERROR_LOG.parent.mkdir(parents=True, exist_ok=True)
    rotate_error_log()
    if isinstance(exc, BaseException):
        detail = "".join(traceback.format_exception(type(exc), exc, exc.__traceback__))
    else:
        detail = str(exc)
    with ERROR_LOG.open("a", encoding="utf-8") as handle:
        handle.write(f"\n## {datetime.now():%Y-%m-%d %H:%M:%S} {title}\n\n```text\n{detail}\n```\n")


def startup_timing_reset() -> None:
    _STARTUP_TIMING.clear()
    _STARTUP_TIMING["_start"] = time.perf_counter()


def startup_timing_mark(name: str) -> None:
    if "_start" not in _STARTUP_TIMING:
        startup_timing_reset()
    _STARTUP_TIMING[name] = time.perf_counter() - _STARTUP_TIMING["_start"]


def startup_timing_flush() -> None:
    if "_start" not in _STARTUP_TIMING:
        return
    if os.environ.get("MOUSEPOINTER_STARTUP_DIAGNOSTICS", "").strip().lower() not in {"1", "true", "yes", "on"}:
        return
    startup_timing_mark("startup.total")
    diagnostics_log = APP_DATA / "startup-diagnostics.md"
    diagnostics_log.parent.mkdir(parents=True, exist_ok=True)
    with diagnostics_log.open("a", encoding="utf-8") as handle:
        handle.write(f"\n## {datetime.now():%Y-%m-%d %H:%M:%S} startup.diagnostics\n\n```text\n")
        for key, value in sorted(((k, v) for k, v in _STARTUP_TIMING.items() if k != "_start"), key=lambda item: item[1]):
            handle.write(f"{key}={value:.3f}s\n")
        handle.write("```\n")


def resource_path(relative: str) -> Path:
    base = getattr(sys, "_MEIPASS", None)
    if base:
        return Path(base) / relative
    return APP_DIR / relative


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def safe_extract_runtime_bundle(bundle_name: str, target: Path, marker: Path) -> Path:
    bundle = resource_path(f"{RUNTIME_BUNDLE_DIRNAME}/{bundle_name}")
    if not bundle.exists():
        raise RuntimeError(f"当前绿色版缺少内置运行时：{bundle_name}")
    digest = file_sha256(bundle)
    if target.exists() and marker.exists():
        try:
            if marker.read_text(encoding="ascii").strip() == digest:
                return target
        except Exception:
            pass
    staging = target.with_name(f".{target.name}.extracting")
    if staging.exists():
        shutil.rmtree(staging)
    staging.mkdir(parents=True, exist_ok=True)
    safe_extract_zip(bundle, staging, enforce_import_limits=False)
    if target.exists():
        shutil.rmtree(target)
    staging.replace(target)
    marker.parent.mkdir(parents=True, exist_ok=True)
    marker.write_text(digest, encoding="ascii")
    return target


def ensure_python_runtime() -> Path:
    return safe_extract_runtime_bundle(PYTHON_RUNTIME_BUNDLE, APP_RUNTIME / "python", PYTHON_RUNTIME_MARKER)


def ensure_7zip_runtime() -> Path:
    return safe_extract_runtime_bundle(SEVENZIP_RUNTIME_BUNDLE, APP_RUNTIME / "7zip", SEVENZIP_RUNTIME_MARKER)


def bundled_archives() -> list[Path]:
    archives = list(APP_DIR.glob("*.zip"))
    base = getattr(sys, "_MEIPASS", None)
    if base:
        archives.extend(Path(base).glob("*.zip"))
    return list(dict.fromkeys(archives))


def _sync_storage_core() -> None:
    core_storage.configure_paths(
        app_data=APP_DATA,
        settings_file=SETTINGS_FILE,
        default_storage_root=SCHEME_LIBRARY.parent,
        default_output_root=DEFAULT_OUTPUT_ROOT,
    )


def load_settings() -> dict[str, str]:
    _sync_storage_core()
    return core_storage.load_settings(log_error=log_error)


def save_settings(data: dict[str, str]) -> None:
    _sync_storage_core()
    core_storage.save_settings(data)


def update_setting(key: str, value: str) -> None:
    data = load_settings()
    data[key] = value
    save_settings(data)


def remove_setting(key: str) -> None:
    data = load_settings()
    if key in data:
        data.pop(key, None)
        save_settings(data)


def setting_enabled(key: str, default: bool = False) -> bool:
    value = str(load_settings().get(key, "1" if default else "0")).strip().lower()
    return value in {"1", "true", "yes", "on", "是", "开启"}


def file_association_enabled() -> bool:
    return setting_enabled(CURSOR_FILE_ASSOCIATION_KEY, default=False)


def inf_file_association_enabled() -> bool:
    return setting_enabled(INF_FILE_ASSOCIATION_KEY, default=False)


def english_ui_enabled() -> bool:
    return setting_enabled("english_enabled", False)


def tray_text(text: str) -> str:
    if not english_ui_enabled():
        return text
    mapping = {
        "打开": "Open",
        "隐藏任务栏": "Hide tray",
        "退出": "Exit",
    }
    if text in mapping:
        return mapping[text]
    if text.startswith("当前配置："):
        return text.replace("当前配置：", "Current: ", 1)
    if text.startswith("下次切换："):
        return text.replace("下次切换：", "Next: ", 1)
    return text


def set_setting_enabled(key: str, enabled: bool) -> None:
    update_setting(key, "1" if enabled else "0")


def log_error_once(setting_key: str, title: str, exc: BaseException | str) -> None:
    detail = str(exc)
    data = load_settings()
    if data.get(setting_key) == detail:
        return
    log_error(title, exc)
    data[setting_key] = detail
    save_settings(data)


def is_installer_executable(name: str) -> bool:
    stem = Path(name).stem
    return "安装" in stem or "installer" in stem.lower()


def is_uninstaller_executable(name: str) -> bool:
    stem = Path(name).stem
    return "卸载" in stem or "uninstall" in stem.lower()


def is_installed_application(exe_path: Path | None = None) -> bool:
    if exe_path is None and not IS_FROZEN:
        return False
    target = Path(exe_path or sys.executable).resolve()
    return target == installed_main_exe().resolve()


def configured_current_scheme() -> str:
    value = load_settings().get("current_scheme", "").strip()
    if value:
        return value
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Control Panel\Cursors", 0, winreg.KEY_QUERY_VALUE) as key:
            current, _type = winreg.QueryValueEx(key, "")
            return str(current).strip() or "Windows 默认"
    except Exception:
        return "未知"


def apply_storage_root(path: Path) -> None:
    global SCHEME_LIBRARY, RESOURCE_LIBRARY, INSTALLED_LIBRARY
    root = path.expanduser().resolve()
    root.mkdir(parents=True, exist_ok=True)
    SCHEME_LIBRARY = root / "schemes"
    RESOURCE_LIBRARY = root / "resources"
    INSTALLED_LIBRARY = root / "installed"
    SCHEME_LIBRARY.mkdir(parents=True, exist_ok=True)
    RESOURCE_LIBRARY.mkdir(parents=True, exist_ok=True)
    INSTALLED_LIBRARY.mkdir(parents=True, exist_ok=True)


def configured_storage_root() -> Path:
    value = load_settings().get("storage_root", "")
    return Path(value) if value else DEFAULT_STORAGE_ROOT


def configured_output_root() -> Path:
    value = load_settings().get("output_root", "")
    return Path(value) if value else DEFAULT_OUTPUT_ROOT


def configured_github_url() -> str:
    return load_settings().get("github_url", DEFAULT_GITHUB_URL).strip()


def preview_cursor_command(exe_path: Path | None = None) -> str:
    target = exe_path or Path(sys.executable if IS_FROZEN else Path(__file__).resolve())
    return f'{subprocess.list2cmdline([str(target), "--preview-cursor"])} "%1"'


def import_inf_command(exe_path: Path | None = None) -> str:
    target = exe_path or Path(sys.executable if IS_FROZEN else Path(__file__).resolve())
    return f'{subprocess.list2cmdline([str(target), "--import-inf"])} "%1"'


def scheme_order_value(path: Path) -> float:
    manifest = path / "scheme.json"
    if manifest.exists():
        try:
            data = json.loads(manifest.read_text(encoding="utf-8"))
            for key in ("order", "created_at", "saved_at"):
                value = data.get(key)
                if isinstance(value, (int, float)):
                    return float(value)
                if isinstance(value, str) and value:
                    try:
                        return datetime.fromisoformat(value).timestamp()
                    except ValueError:
                        pass
        except Exception:
            pass
    try:
        return path.stat().st_ctime
    except OSError:
        return 0


apply_storage_root(configured_storage_root())


def sanitize_name(name: str) -> str:
    cleaned = re.sub(r'[<>:"/\\|?*\x00-\x1f]+', "_", name).strip(" ._")
    return cleaned or "我的鼠标样式"


def current_build_commit() -> str:
    if not IS_FROZEN:
        try:
            result = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=APP_DIR, text=True, capture_output=True, check=False)
            if result.returncode == 0:
                return result.stdout.strip()
        except Exception:
            pass
    return BUILD_COMMIT


def github_repo_api_url(repo_url: str) -> str:
    match = re.search(r"github\.com[:/](?P<owner>[^/\s]+)/(?P<repo>[^/\s#?]+)", repo_url.strip())
    if not match:
        raise RuntimeError("GitHub 源地址格式不正确。")
    owner = match.group("owner")
    repo = match.group("repo").removesuffix(".git")
    return f"https://api.github.com/repos/{owner}/{repo}/commits?per_page=1"


def latest_commit_from_git(repo_url: str) -> dict[str, str]:
    clean_url = repo_url.strip().split("#", 1)[0].split("?", 1)[0].rstrip("/")
    candidates = [clean_url, clean_url.removesuffix(".git") + ".git"]
    last_error = ""
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    for candidate in dict.fromkeys(candidates):
        result = subprocess.run(["git", "ls-remote", candidate, "HEAD"], text=True, capture_output=True, check=False, creationflags=creationflags)
        if result.returncode == 0 and result.stdout.strip():
            sha = result.stdout.split()[0]
            return {
                "sha": sha,
                "short": sha[:7],
                "message": "远端 HEAD",
                "date": "",
                "url": clean_url,
            }
        last_error = result.stderr or result.stdout
    raise RuntimeError((last_error or "无法读取远端提交").strip())


def fetch_latest_github_commit(repo_url: str) -> dict[str, str]:
    if not repo_url:
        raise RuntimeError("还没有设置 GitHub 源地址。")
    request = urllib.request.Request(github_repo_api_url(repo_url), headers={"User-Agent": "MousePointer"})
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            data = json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as exc:
        if exc.code == 404:
            return latest_commit_from_git(repo_url)
        raise RuntimeError(f"GitHub 请求失败：HTTP {exc.code}") from exc
    if isinstance(data, list):
        if not data:
            raise RuntimeError("GitHub 仓库没有提交记录。")
        data = data[0]
    sha = str(data.get("sha", ""))
    commit = data.get("commit", {})
    return {
        "sha": sha,
        "short": sha[:7],
        "message": str(commit.get("message", "")).splitlines()[0] if commit else "",
        "date": str(commit.get("committer", {}).get("date", "")) if commit else "",
        "url": str(data.get("html_url", repo_url)),
    }


def github_repo_parts(repo_url: str) -> tuple[str, str]:
    match = re.search(r"github\.com[:/](?P<owner>[^/\s]+)/(?P<repo>[^/\s#?]+)", repo_url.strip())
    if not match:
        raise RuntimeError("GitHub 源地址格式不正确。")
    return match.group("owner"), match.group("repo").removesuffix(".git")


def fetch_latest_release(repo_url: str) -> dict:
    if not repo_url:
        raise RuntimeError("还没有设置 GitHub 源地址。")
    owner, repo = github_repo_parts(repo_url)
    request = urllib.request.Request(
        f"https://api.github.com/repos/{owner}/{repo}/releases/latest",
        headers={"User-Agent": "MousePointer", "Accept": "application/vnd.github+json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=15) as response:
            return json.loads(response.read().decode("utf-8"))
    except urllib.error.HTTPError as exc:
        if exc.code == 404:
            raise RuntimeError("仓库目前没有可用的 GitHub Release。自动更新需要先在 GitHub Releases 发布带 EXE 资产的版本。") from exc
        raise RuntimeError(f"GitHub Release 请求失败：HTTP {exc.code}") from exc


def version_tuple(value: str) -> tuple[int, ...]:
    value = value.strip().lstrip("vV")
    parts = re.findall(r"\d+", value)
    return tuple(int(part) for part in parts) if parts else (0,)


def is_newer_version(latest_tag: str, current_version: str) -> bool:
    return version_tuple(latest_tag) > version_tuple(current_version)


def release_notes_text(release: dict, limit: int = 1200) -> str:
    body = str(release.get("body", "") or "").replace("\r\n", "\n").strip()
    if not body:
        body = "此版本包含功能改进和问题修复。"
    lines = [line.strip() for line in body.splitlines()]
    body = "\n".join(line for index, line in enumerate(lines) if line or (index and lines[index - 1]))
    if len(body) > limit:
        body = body[: max(0, limit - 1)].rstrip() + "…"
    return body


def release_update_info(repo_url: str | None = None) -> dict:
    release = fetch_latest_release(repo_url or configured_github_url())
    tag = str(release.get("tag_name", "") or "")
    available = is_newer_version(tag, APP_VERSION)
    info = {
        "available": available,
        "tag": tag,
        "title": str(release.get("name", "") or tag or "新版本"),
        "notes": release_notes_text(release),
        "page_url": str(release.get("html_url", "") or configured_github_url()),
    }
    if available:
        asset = release_asset_for_current_app(release)
        checksum = release_asset_checksum(release, asset)
        info["asset"] = {
            "name": str(asset.get("name", "")),
            "browser_download_url": str(asset.get("browser_download_url", "")),
            "size": int(asset.get("size") or 0),
            "sha256": checksum,
        }
    return info


def release_asset_for_current_app(release: dict) -> dict:
    current_name = Path(sys.executable).name if IS_FROZEN else PORTABLE_EXE_NAME
    installed = is_installed_application()
    preferred_names = (
        (INSTALLER_RELEASE_ASSET_NAME, INSTALLER_EXE_NAME)
        if installed or is_installer_executable(current_name)
        else (PORTABLE_RELEASE_ASSET_NAME, PORTABLE_EXE_NAME)
    )
    assets = release.get("assets", [])
    for name in preferred_names:
        for asset in assets:
            if asset.get("name") == name:
                return asset
    expected = "安装器" if installed else "绿色版程序"
    raise RuntimeError(f"Release 中没有找到可下载的{expected}。")


def release_asset_checksum(release: dict, asset: dict) -> str:
    digest = str(asset.get("digest", "") or "").strip().lower()
    if digest.startswith("sha256:") and re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
        return digest.split(":", 1)[1]
    checksum_asset = next(
        (item for item in release.get("assets", []) if item.get("name") == "SHA256SUMS.txt"),
        None,
    )
    if not checksum_asset or not checksum_asset.get("browser_download_url"):
        raise RuntimeError("Release 缺少可验证的 SHA256SUMS.txt，已停止自动更新。")
    request = urllib.request.Request(
        str(checksum_asset["browser_download_url"]),
        headers={"User-Agent": "MousePointer"},
    )
    with urllib.request.urlopen(request, timeout=15) as response:
        payload = response.read(256 * 1024 + 1)
    if len(payload) > 256 * 1024:
        raise RuntimeError("Release 校验清单异常过大，已停止自动更新。")
    expected_name = str(asset.get("name", ""))
    for line in payload.decode("utf-8-sig").splitlines():
        match = re.fullmatch(r"([0-9A-Fa-f]{64})\s+\*?(.+)", line.strip())
        if match and match.group(2).strip() == expected_name:
            return match.group(1).lower()
    raise RuntimeError(f"SHA256SUMS.txt 未包含更新资产：{expected_name}")


def download_release_asset(asset: dict) -> Path:
    url = asset.get("browser_download_url")
    name = str(asset.get("name") or PORTABLE_EXE_NAME)
    if not url:
        raise RuntimeError("Release 资产缺少下载地址。")
    if Path(name).name != name or not name.lower().endswith(".exe"):
        raise RuntimeError("Release 更新资产名称无效。")
    expected_size = int(asset.get("size") or 0)
    expected_hash = str(asset.get("sha256") or "").strip().lower()
    if expected_size <= 0 or not re.fullmatch(r"[0-9a-f]{64}", expected_hash):
        raise RuntimeError("Release 更新资产缺少大小或 SHA-256，已停止下载。")
    target = APP_DATA / "updates" / name
    partial = target.with_name(f"{target.name}.part")
    target.parent.mkdir(parents=True, exist_ok=True)
    partial.unlink(missing_ok=True)
    request = urllib.request.Request(url, headers={"User-Agent": "MousePointer"})
    digest = hashlib.sha256()
    received = 0
    try:
        with urllib.request.urlopen(request, timeout=60) as response, partial.open("wb") as handle:
            while True:
                block = response.read(1024 * 1024)
                if not block:
                    break
                received += len(block)
                if received > expected_size:
                    raise RuntimeError("下载内容超过 Release 标注大小，已停止更新。")
                digest.update(block)
                handle.write(block)
            handle.flush()
            os.fsync(handle.fileno())
        if received != expected_size:
            raise RuntimeError(f"更新下载不完整：应为 {expected_size} 字节，实际 {received} 字节。")
        if digest.hexdigest().lower() != expected_hash:
            raise RuntimeError("更新文件 SHA-256 校验失败，未执行安装。")
        os.replace(partial, target)
        return target
    finally:
        partial.unlink(missing_ok=True)


def launch_update_replacer(downloaded: Path) -> None:
    if not IS_FROZEN:
        raise RuntimeError("源码运行模式不能自动替换程序，请使用打包后的 EXE。")
    if is_installed_application():
        subprocess.Popen(
            [str(downloaded), "/SILENT", "/CLOSEAPPLICATIONS", "/RESTARTAPPLICATIONS"],
            cwd=str(downloaded.parent),
        )
        return
    current = Path(sys.executable).resolve()
    script = "\n".join([
        "Start-Sleep -Seconds 2",
        f"Copy-Item -LiteralPath {ps_quote(str(downloaded))} -Destination {ps_quote(str(current))} -Force",
        f"Start-Process -FilePath {ps_quote(str(current))}",
        f"Remove-Item -LiteralPath {ps_quote(str(downloaded))} -Force -ErrorAction SilentlyContinue",
    ])
    encoded = base64.b64encode(script.encode("utf-16le")).decode("ascii")
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    subprocess.Popen(
        ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", encoded],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        stdin=subprocess.DEVNULL,
        creationflags=creationflags,
    )


def image_from_path(path: Path) -> Image.Image:
    if path.suffix.lower() == ".svg":
        raise RuntimeError("SVG 只作为参考图使用。请先导出 PNG 后再作为鼠标素材。")
    return Image.open(path).convert("RGBA")


def centered_rgba(image: Image.Image, size: int) -> Image.Image:
    image = ImageOps.contain(image, (size, size), Image.Resampling.LANCZOS)
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    canvas.alpha_composite(image, ((size - image.width) // 2, (size - image.height) // 2))
    return canvas


def preview_placeholder_image(path: Path, box: tuple[int, int], animated: bool = False) -> Image.Image:
    width, height = box
    image = Image.new("RGBA", box, (248, 250, 252, 255))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle((6, 6, width - 6, height - 6), radius=12, outline=(203, 213, 225, 255), width=2, fill=(255, 255, 255, 255))
    draw.rounded_rectangle((14, 14, min(width - 14, 88), 42), radius=10, fill=(37, 99, 235, 230) if animated else (71, 85, 105, 230))
    font = ImageFont.load_default()
    badge = "ANI" if animated else (path.suffix.lstrip(".").upper() or "FILE")
    draw.text((24, 23), badge, fill=(255, 255, 255, 255), font=font, anchor="lm")
    name = path.stem.strip() or path.name
    if len(name) > 20:
        name = f"{name[:17]}..."
    draw.text((width // 2, max(56, height // 2)), name, fill=(15, 23, 42, 255), font=font, anchor="mm")
    tip = "animated cursor preview unavailable" if animated else "preview unavailable"
    draw.text((width // 2, min(height - 22, max(76, height // 2 + 20))), tip, fill=(100, 116, 139, 255), font=font, anchor="mm")
    return image


def hotspot_for(role: CursorRole, size: int) -> tuple[int, int]:
    x = int(round(role.hotspot_ratio[0] * (size - 1)))
    y = int(round(role.hotspot_ratio[1] * (size - 1)))
    return max(0, min(size - 1, x)), max(0, min(size - 1, y))


def hotspot_from_ratio(role: CursorRole, size: int, hotspot_ratio: tuple[float, float] | None = None) -> tuple[int, int]:
    ratio = hotspot_ratio or role.hotspot_ratio
    x = int(round(ratio[0] * (size - 1)))
    y = int(round(ratio[1] * (size - 1)))
    return max(0, min(size - 1, x)), max(0, min(size - 1, y))


def write_png_cursor(image: Image.Image, output_path: Path, role: CursorRole, size: int, hotspot_ratio: tuple[float, float] | None = None) -> None:
    cursor = centered_rgba(image, size)
    png = io.BytesIO()
    cursor.save(png, format="PNG")
    data = png.getvalue()
    hot_x, hot_y = hotspot_from_ratio(role, size, hotspot_ratio)
    header = struct.pack("<HHH", 0, 2, 1)
    width_byte = size if size < 256 else 0
    directory = struct.pack("<BBBBHHII", width_byte, width_byte, 0, 0, hot_x, hot_y, len(data), 22)
    output_path.write_bytes(header + directory + data)


def rewrite_cur_hotspot(source: Path, output_path: Path, hotspot_ratio: tuple[float, float]) -> None:
    output_path.write_bytes(core_cursor_codec.rewrite_cur_hotspot_bytes(source.read_bytes(), hotspot_ratio))


def rewrite_ani_hotspot(source: Path, output_path: Path, hotspot_ratio: tuple[float, float]) -> None:
    output_path.write_bytes(core_cursor_codec.rewrite_ani_hotspot_bytes(source.read_bytes(), hotspot_ratio))


def cursor_hotspot_ratio(path: Path) -> tuple[float, float] | None:
    return core_cursor_codec.path_hotspot_ratio(path)


def cursor_is_animated(path: Path) -> bool:
    with Path(path).open("rb") as handle:
        return core_cursor_codec.is_ani_data(handle.read(12))


def convert_to_cursor(source: Path, output_path: Path, role: CursorRole, size: int, hotspot_ratio: tuple[float, float] | None = None) -> None:
    output_path.parent.mkdir(parents=True, exist_ok=True)
    if source.suffix.lower() in {".cur", ".ani"}:
        data = source.read_bytes()
        if hotspot_ratio and core_cursor_codec.is_ani_data(data):
            output_path.write_bytes(core_cursor_codec.rewrite_ani_hotspot_bytes(data, hotspot_ratio))
        elif hotspot_ratio and core_cursor_codec.is_cur_data(data):
            output_path.write_bytes(core_cursor_codec.rewrite_cur_hotspot_bytes(data, hotspot_ratio))
        else:
            shutil.copy2(source, output_path)
        return
    write_png_cursor(image_from_path(source), output_path, role, size, hotspot_ratio)


def installer_source(
    theme_name: str,
    files: dict[str, str],
    cursor_size_pixels: int | None = None,
    inf_file_name: str = "install.inf",
) -> str:
    return f'''import ctypes
import os
import sys
import traceback
from datetime import datetime
from pathlib import Path

from cursor_core.package_installer import PackageApplyError, install_cursor_package

THEME_NAME = {json.dumps(theme_name, ensure_ascii=False)}
CURSOR_SIZE_PIXELS = {json.dumps(cursor_size_pixels)}
INF_FILE_NAME = {json.dumps(inf_file_name, ensure_ascii=False)}
PACKAGE_MANIFEST = "mousepointer-package.json"


def resource_path(relative):
    base = getattr(sys, "_MEIPASS", None)
    if base:
        return Path(base) / relative
    return Path(__file__).resolve().parent / relative


def log_error(exc):
    root = Path(os.environ.get("APPDATA", str(Path.home()))) / "MouseCursorThemeBuilder"
    root.mkdir(parents=True, exist_ok=True)
    log = root / "错误记录.txt"
    with log.open("a", encoding="utf-8") as handle:
        handle.write(f"\\n## {{datetime.now():%Y-%m-%d %H:%M:%S}} 方案安装失败\\n\\n```text\\n{{''.join(traceback.format_exception(type(exc), exc, exc.__traceback__))}}\\n```\\n")


def show_message(title, text, flags=0):
    ctypes.windll.user32.MessageBoxW(0, str(text), title, flags)


def main():
    register_only = "--register-only" in sys.argv
    quiet = "--quiet" in sys.argv
    try:
        result = install_cursor_package(
            resource_path("."),
            apply_scheme=not register_only,
            notify_manager=True,
        )
    except PackageApplyError as exc:
        log_error(exc)
        if not quiet:
            show_message(
                "鼠标样式已入库，应用失败",
                f"已加入资源库：{{exc.result.snapshot.name}}\\n位置：{{exc.result.snapshot.scheme_dir}}\\n\\n应用失败：{{exc.cause}}",
                0x30,
            )
        raise SystemExit(2)
    except Exception as exc:
        log_error(exc)
        if not quiet:
            show_message("鼠标样式安装失败", str(exc), 0x10)
        raise SystemExit(1)
    else:
        action = "已存在，已复用" if result.reused else "已加入资源库"
        if quiet:
            return
        verb = "注册" if register_only else "应用"
        show_message(
            "鼠标样式安装完成",
            f"{{action}}并{{verb}}：{{result.snapshot.name}}\\n位置：{{result.snapshot.scheme_dir}}",
            0x40,
        )


if __name__ == "__main__":
    main()
'''
def find_python_with_pyinstaller() -> str:
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    if not IS_FROZEN:
        return sys.executable
    try:
        runtime = ensure_python_runtime()
    except Exception as exc:
        raise RuntimeError("当前单文件绿色版未内置安装包生成运行时，请重新构建完整绿色版。") from exc
    candidates = [
        runtime / "Scripts" / "python.exe",
        runtime / "python.exe",
    ]
    for candidate in candidates:
        if not candidate:
            continue
        path = Path(candidate)
        if not path.exists():
            continue
        result = subprocess.run(
            [str(path), "-c", "import PyInstaller"],
            text=True,
            capture_output=True,
            check=False,
            creationflags=creationflags,
        )
        if result.returncode == 0:
            return str(path)
    raise RuntimeError("当前单文件绿色版内置 Python 无法加载 PyInstaller，请重新构建完整绿色版。")


def find_winrar() -> Path | None:
    for command in ("WinRAR.exe", "Rar.exe", "rar.exe"):
        found = shutil.which(command)
        if found:
            return Path(found)
    for path in (
        Path(os.environ.get("ProgramFiles", "")) / "WinRAR" / "WinRAR.exe",
        Path(os.environ.get("ProgramFiles(x86)", "")) / "WinRAR" / "WinRAR.exe",
    ):
        if path.exists():
            return path
    return None


def find_bundled_7zip() -> Path | None:
    if IS_FROZEN:
        try:
            runtime = ensure_7zip_runtime()
            for name in ("7z.exe", "7za.exe", "7zz.exe"):
                candidate = runtime / name
                if candidate.exists():
                    return candidate
        except Exception as exc:
            log_error("内置 7-Zip 运行时不可用", exc)
            return None
    for relative in ("runtime/7zip/7z.exe", "runtime/7zip/7za.exe", "runtime/7zip/7zz.exe"):
        candidate = resource_path(relative)
        if candidate.exists():
            return candidate
    return None


def parse_drop_paths(data: str, tk_root: Tk) -> list[Path]:
    return [Path(item) for item in tk_root.tk.splitlist(data)]


def cursor_preview_image(path: Path, box: tuple[int, int] = (180, 140)) -> Image.Image:
    return cursor_preview_image_sized(path, box)


def cursor_preview_image_sized(path: Path, box: tuple[int, int] = (180, 140), cursor_size: int | None = None) -> Image.Image:
    margin = 8
    if path.suffix.lower() in {".cur", ".ani"}:
        size = cursor_size or max(24, min(box) - margin * 2)
        rendered = render_cursor_with_windows(path, size)
        if rendered:
            bg = Image.new("RGBA", box, (248, 250, 252, 255))
            bg.alpha_composite(rendered, ((box[0] - rendered.width) // 2, (box[1] - rendered.height) // 2))
            return bg
    try:
        image = centered_rgba(image_from_path(path), cursor_size or max(16, min(box) - margin * 2))
    except Exception:
        return preview_placeholder_image(path, box, animated=path.suffix.lower() == ".ani")
    bg = Image.new("RGBA", box, (248, 250, 252, 255))
    bg.alpha_composite(image, ((box[0] - image.width) // 2, (box[1] - image.height) // 2))
    return bg


def size_level_to_pixels(level: int) -> int:
    return max(1, min(15, int(level))) * 16 + 16


def pixels_to_size_level(pixels: int) -> int:
    return max(1, min(15, int(round((max(1, min(256, int(pixels))) - 16) / 16.0))))


def render_cursor_with_windows(path: Path, size: int) -> Image.Image | None:
    return core_rendering.render_cursor_with_windows(path, size)


def normalize_cursor_bitmap_alpha(image: Image.Image) -> Image.Image:
    """Keep GDI-rendered cursors visible when GetDIBits omits alpha."""
    rgba = image.convert("RGBA")
    if rgba.getchannel("A").getbbox() is None:
        rgba.putalpha(255)
    return rgba


def startup_folder() -> Path:
    startup = Path(os.environ.get("APPDATA", str(Path.home()))) / "Microsoft" / "Windows" / "Start Menu" / "Programs" / "Startup"
    startup.mkdir(parents=True, exist_ok=True)
    return startup


def startup_script_path() -> Path:
    return startup_folder() / f"{APP_NAME}后台.lnk"


def ps_quote(value: str) -> str:
    return "'" + value.replace("'", "''") + "'"


def run_hidden_powershell(script: str) -> subprocess.CompletedProcess:
    encoded = base64.b64encode(script.encode("utf-16le")).decode("ascii")
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    return subprocess.run(
        ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", encoded],
        text=True,
        capture_output=True,
        check=False,
        creationflags=creationflags,
    )


def create_shortcut(link_path: Path, target: Path, arguments: str = "", working_dir: Path | None = None, icon: Path | None = None) -> None:
    link_path.parent.mkdir(parents=True, exist_ok=True)
    working_dir = working_dir or target.parent
    icon = icon or target
    script = "\n".join([
        "$shell = New-Object -ComObject WScript.Shell",
        f"$shortcut = $shell.CreateShortcut({ps_quote(str(link_path))})",
        f"$shortcut.TargetPath = {ps_quote(str(target))}",
        f"$shortcut.Arguments = {ps_quote(arguments)}",
        f"$shortcut.WorkingDirectory = {ps_quote(str(working_dir))}",
        "$shortcut.WindowStyle = 7",
        f"$shortcut.IconLocation = {ps_quote(str(icon) + ',0')}",
        "$shortcut.Save()",
    ])
    result = run_hidden_powershell(script)
    if result.returncode != 0:
        raise RuntimeError((result.stderr or result.stdout or "创建快捷方式失败").strip())


def create_desktop_app_shortcut() -> Path:
    command = gui_command()
    target = Path(command[0])
    arguments = subprocess.list2cmdline(command[1:])
    link_path = desktop_folder() / f"{APP_NAME}.lnk"
    create_shortcut(link_path, target, arguments, APP_DIR, target)
    return link_path


def write_startup_script(_command: str) -> None:
    command = startup_command()
    target = Path(command[0])
    arguments = subprocess.list2cmdline(command[1:])
    create_shortcut(startup_script_path(), target, arguments, APP_DIR, target)


def scheduled_task_command() -> str:
    return subprocess.list2cmdline(startup_command())


def scheduled_task_exists() -> bool:
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    result = subprocess.run(
        ["schtasks.exe", "/Query", "/TN", SCHEDULED_TASK_NAME],
        text=True,
        capture_output=True,
        check=False,
        creationflags=creationflags,
    )
    return result.returncode == 0


def run_auto_start_exists() -> bool:
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN_KEY, 0, winreg.KEY_READ) as key:
            for value_name in (AUTO_START_VALUE, LEGACY_AUTO_START_VALUE):
                try:
                    value, _ = winreg.QueryValueEx(key, value_name)
                except FileNotFoundError:
                    continue
                if value:
                    return True
    except FileNotFoundError:
        return False
    return False


def auto_start_enabled() -> bool:
    return run_auto_start_exists() or startup_script_path().exists() or scheduled_task_exists()


def startup_status_text() -> str:
    run_item = run_auto_start_exists()
    startup_link = startup_script_path().exists()
    task = scheduled_task_exists()
    if not (run_item or startup_link or task):
        return "自启动状态：未开启"
    parts = []
    if run_item:
        parts.append("注册表")
    if startup_link:
        parts.append("启动文件夹")
    if task:
        parts.append("任务计划")
    status = "自启动状态：正常（" + "、".join(parts) + "）"
    if startup_task_blocked() and not task:
        status += "；任务计划受限，已使用普通自启动方式"
    return status


def startup_task_blocked() -> bool:
    return load_settings().get("startup_task_blocked") == "1"


def access_denied_error(exc: BaseException | str) -> bool:
    text = str(exc).lower()
    return "拒绝访问" in text or "access is denied" in text or "access denied" in text


def set_startup_task(enabled: bool) -> None:
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    if enabled:
        command = [
            "schtasks.exe",
            "/Create",
            "/TN",
            SCHEDULED_TASK_NAME,
            "/SC",
            "ONLOGON",
            "/TR",
            scheduled_task_command(),
            "/RL",
            "LIMITED",
            "/F",
        ]
    else:
        command = ["schtasks.exe", "/Delete", "/TN", SCHEDULED_TASK_NAME, "/F"]
    result = subprocess.run(command, text=True, capture_output=True, check=False, creationflags=creationflags)
    if enabled and result.returncode != 0:
        raise RuntimeError((result.stderr or result.stdout or "创建任务计划失败").strip())


def try_enable_startup_task() -> None:
    if startup_task_blocked():
        return
    try:
        set_startup_task(True)
        remove_setting("startup_task_error")
        remove_setting("startup_task_blocked")
    except Exception as exc:
        if access_denied_error(exc):
            update_setting("startup_task_blocked", "1")
        log_error_once("startup_task_error", "创建任务计划自启动失败，已使用注册表和启动文件夹自启动", exc)


def remove_startup_script() -> None:
    for name in (
        f"{APP_NAME}后台.lnk",
        f"{APP_NAME}后台.vbs",
        f"{APP_NAME}后台.cmd",
        "MouseCursorThemeBuilder.lnk",
        "MouseCursorThemeBuilder.vbs",
        "MouseCursorThemeBuilder.cmd",
    ):
        path = startup_folder() / name
        try:
            path.unlink()
        except FileNotFoundError:
            pass


def set_auto_start(enabled: bool) -> None:
    command = subprocess.list2cmdline(startup_command())
    with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, RUN_KEY, 0, winreg.KEY_SET_VALUE) as key:
        if enabled:
            winreg.SetValueEx(key, AUTO_START_VALUE, 0, winreg.REG_SZ, command)
            try:
                winreg.DeleteValue(key, LEGACY_AUTO_START_VALUE)
            except FileNotFoundError:
                pass
        else:
            for value_name in (AUTO_START_VALUE, LEGACY_AUTO_START_VALUE):
                try:
                    winreg.DeleteValue(key, value_name)
                except FileNotFoundError:
                    pass
    if enabled:
        try:
            write_startup_script(command)
        except Exception as exc:
            log_error_once("startup_shortcut_error", "创建启动文件夹快捷方式失败，已保留注册表自启动", exc)
        try_enable_startup_task()
    else:
        remove_startup_script()
        if scheduled_task_exists():
            try:
                set_startup_task(False)
            except Exception as exc:
                log_error_once("startup_task_delete_error", "删除任务计划自启动失败", exc)


def app_command(argument: str) -> list[str]:
    if IS_FROZEN:
        return [str(Path(sys.executable).resolve()), argument]
    return [str(Path(sys.executable).resolve()), str(Path(__file__).resolve()), argument]


def hide_taskbar_icon_enabled() -> bool:
    return setting_enabled("hide_taskbar_icon", False)


def close_to_tray_enabled() -> bool:
    return setting_enabled(CLOSE_TO_TRAY_KEY, True)


def startup_command() -> list[str]:
    return background_command() if hide_taskbar_icon_enabled() else tray_command()


def tray_command() -> list[str]:
    return app_command("--tray")


def background_command() -> list[str]:
    return app_command("--background")


def gui_command() -> list[str]:
    if IS_FROZEN:
        return [str(Path(sys.executable).resolve())]
    return [str(Path(sys.executable).resolve()), str(Path(__file__).resolve())]


def acquire_process_lock(pid_file: Path):
    APP_DATA.mkdir(parents=True, exist_ok=True)
    while True:
        try:
            fd = os.open(pid_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
            payload = {
                "pid": os.getpid(),
                "exe": str(Path(sys.executable).resolve()),
                "started_at": datetime.now().isoformat(timespec="seconds"),
            }
            os.write(fd, json.dumps(payload, ensure_ascii=False).encode("utf-8"))
            return fd
        except FileExistsError:
            pid, exe = read_background_pid_file(pid_file)
            if not pid:
                remove_pid_file(pid_file)
                continue
            if pid and background_process_alive(pid, exe):
                return None
            remove_pid_file(pid_file)
        except Exception:
            return None


def start_detached_process(command: list[str]) -> None:
    creationflags = 0
    if hasattr(subprocess, "CREATE_NO_WINDOW"):
        creationflags |= subprocess.CREATE_NO_WINDOW
    if hasattr(subprocess, "DETACHED_PROCESS"):
        creationflags |= subprocess.DETACHED_PROCESS
    env = os.environ.copy()
    if IS_FROZEN:
        env["PYINSTALLER_RESET_ENVIRONMENT"] = "1"
    subprocess.Popen(
        command,
        cwd=str(APP_DIR),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        stdin=subprocess.DEVNULL,
        creationflags=creationflags,
        env=env,
    )


def start_background_process() -> None:
    APP_DATA.mkdir(parents=True, exist_ok=True)
    pid, exe = read_background_pid_file(APP_DATA / "background.pid")
    if pid and background_process_alive(pid, exe):
        return
    start_detached_process(background_command())


def start_tray_process() -> None:
    APP_DATA.mkdir(parents=True, exist_ok=True)
    pid_file = APP_DATA / "tray.pid"
    pid, exe = read_background_pid_file(pid_file)
    if pid and background_process_alive(pid, exe):
        return
    remove_pid_file(pid_file)
    start_detached_process(tray_command())


def acquire_background_lock():
    return acquire_process_lock(APP_DATA / "background.pid")


def acquire_tray_lock():
    return acquire_process_lock(APP_DATA / "tray.pid")


def acquire_gui_lock():
    return acquire_process_lock(APP_DATA / "gui.pid")


def gui_command_state_path() -> Path:
    return APP_DATA / "gui_command.json"


def write_gui_command_state(port: int, token: str) -> None:
    APP_DATA.mkdir(parents=True, exist_ok=True)
    payload = {
        "pid": os.getpid(),
        "exe": str(Path(sys.executable).resolve()),
        "port": int(port),
        "token": token,
        "started_at": datetime.now().isoformat(timespec="seconds"),
    }
    gui_command_state_path().write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")


def clear_gui_command_state() -> None:
    try:
        gui_command_state_path().unlink()
    except FileNotFoundError:
        pass
    except OSError:
        pass


def notify_existing_gui(command: str = "show", path: Path | None = None) -> bool:
    try:
        state = json.loads(gui_command_state_path().read_text(encoding="utf-8"))
        pid = int(state.get("pid") or 0)
        port = int(state.get("port") or 0)
        token = str(state.get("token") or "")
        exe = str(state.get("exe") or "")
        if not pid or not port or not token or not background_process_alive(pid, exe):
            clear_gui_command_state()
            remove_pid_file(APP_DATA / "gui.pid")
            return False
        payload = json.dumps(
            {"token": token, "command": command, "path": str(path) if path else ""},
            ensure_ascii=False,
        ).encode("utf-8")
        with socket.create_connection(("127.0.0.1", port), timeout=0.5) as client:
            client.sendall(payload)
        return True
    except FileNotFoundError:
        return False
    except Exception:
        clear_gui_command_state()
        return False


def remove_pid_file(pid_file: Path) -> None:
    for _ in range(5):
        try:
            pid_file.unlink()
            return
        except FileNotFoundError:
            return
        except PermissionError:
            time.sleep(0.1)


def read_background_pid_file(pid_file: Path) -> tuple[int, str]:
    try:
        text = pid_file.read_text(encoding="utf-8").strip()
        if not text:
            return 0, ""
        if text.startswith("{"):
            data = json.loads(text)
            return int(data.get("pid") or 0), str(data.get("exe") or "")
        return int(text), ""
    except Exception:
        return 0, ""


def process_image_path(pid: int) -> str:
    process_query_limited_information = 0x1000
    handle = ctypes.windll.kernel32.OpenProcess(process_query_limited_information, False, pid)
    if not handle:
        return ""
    try:
        size = ctypes.wintypes.DWORD(32768)
        buffer = ctypes.create_unicode_buffer(size.value)
        if ctypes.windll.kernel32.QueryFullProcessImageNameW(handle, 0, buffer, ctypes.byref(size)):
            return buffer.value
        return ""
    finally:
        ctypes.windll.kernel32.CloseHandle(handle)


def same_windows_path(left: str | Path, right: str | Path) -> bool:
    try:
        return str(Path(left).resolve()).casefold() == str(Path(right).resolve()).casefold()
    except Exception:
        return str(left).casefold() == str(right).casefold()


def process_exists(pid: int) -> bool:
    handle = ctypes.windll.kernel32.OpenProcess(0x1000, False, pid)
    if handle:
        ctypes.windll.kernel32.CloseHandle(handle)
        return True
    return False


def background_process_alive(pid: int, recorded_exe: str = "") -> bool:
    if not process_exists(pid):
        return False
    current_exe = str(Path(sys.executable).resolve())
    image = process_image_path(pid)
    if image:
        if recorded_exe:
            return same_windows_path(image, recorded_exe)
        if not IS_FROZEN and same_windows_path(image, current_exe):
            return True
        return same_windows_path(image, current_exe)
    if recorded_exe:
        return same_windows_path(recorded_exe, current_exe)
    return False


def terminate_background_process() -> None:
    pid_file = APP_DATA / "background.pid"
    pid, exe = read_background_pid_file(pid_file)
    if not pid or not background_process_alive(pid, exe):
        remove_pid_file(pid_file)
        return
    handle = ctypes.windll.kernel32.OpenProcess(0x0001, False, pid)
    if handle:
        try:
            ctypes.windll.kernel32.TerminateProcess(handle, 0)
        finally:
            ctypes.windll.kernel32.CloseHandle(handle)
    remove_pid_file(pid_file)


def terminate_tray_process() -> None:
    pid_file = APP_DATA / "tray.pid"
    pid, exe = read_background_pid_file(pid_file)
    if not pid or not background_process_alive(pid, exe):
        remove_pid_file(pid_file)
        return
    handle = ctypes.windll.kernel32.OpenProcess(0x0001, False, pid)
    if handle:
        try:
            ctypes.windll.kernel32.TerminateProcess(handle, 0)
        finally:
            ctypes.windll.kernel32.CloseHandle(handle)
    remove_pid_file(pid_file)


def extract_pyinstaller_assets(source: Path, target: Path) -> bool:
    data = source.read_bytes()
    magic = b"MEI\014\013\012\013\016"
    cookie_offset = data.rfind(magic)
    if cookie_offset < 0:
        return False
    cookie_format = "!8sIIII64s"
    cookie_size = struct.calcsize(cookie_format)
    if cookie_offset + cookie_size > len(data):
        return False
    _, archive_length, toc_offset, toc_length, _pyvers, _pylib = struct.unpack(cookie_format, data[cookie_offset:cookie_offset + cookie_size])
    archive_start = cookie_offset + cookie_size - archive_length
    toc_start = archive_start + toc_offset
    toc_end = toc_start + toc_length
    if archive_start < 0 or toc_start < 0 or toc_end > len(data):
        return False
    entry_format = "!IIIIBc"
    entry_size = struct.calcsize(entry_format)
    pos = toc_start
    extracted = 0
    while pos < toc_end:
        entry_length, entry_offset, data_length, _uncompressed_length, compression_flag, _typecode = struct.unpack(entry_format, data[pos:pos + entry_size])
        pos += entry_size
        name_length = entry_length - entry_size
        name = data[pos:pos + name_length].rstrip(b"\0").decode("utf-8", errors="replace")
        pos += name_length
        normalized = name.replace("\\", "/")
        if normalized.startswith("assets/") and Path(normalized).suffix.lower() in {".cur", ".ani", ".png", ".ico"}:
            payload = data[archive_start + entry_offset:archive_start + entry_offset + data_length]
            if compression_flag:
                payload = zlib.decompress(payload)
            output = target / normalized
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_bytes(payload)
            extracted += 1
    return extracted > 0



def runtime_check_text() -> str:
    lines = [
        f"app_version={APP_VERSION}",
        f"frozen={IS_FROZEN}",
        f"app_dir={APP_DIR}",
        f"app_data={APP_DATA}",
        f"app_runtime={APP_RUNTIME}",
        f"python_bundle={resource_path(f'{RUNTIME_BUNDLE_DIRNAME}/{PYTHON_RUNTIME_BUNDLE}')}",
        f"7zip_bundle={resource_path(f'{RUNTIME_BUNDLE_DIRNAME}/{SEVENZIP_RUNTIME_BUNDLE}')}",
    ]
    try:
        python = find_python_with_pyinstaller()
        lines.append(f"python_with_pyinstaller=OK {python}")
    except Exception as exc:
        lines.append(f"python_with_pyinstaller=FAIL {exc}")
    try:
        sevenzip = find_bundled_7zip()
        lines.append(f"7zip=OK {sevenzip}" if sevenzip else "7zip=FAIL not found")
    except Exception as exc:
        lines.append(f"7zip=FAIL {exc}")
    try:
        APP_RUNTIME.mkdir(parents=True, exist_ok=True)
        probe = APP_RUNTIME / ".runtime-write-test"
        probe.write_text("ok", encoding="ascii")
        probe.unlink(missing_ok=True)
        lines.append("runtime_write=OK")
    except Exception as exc:
        lines.append(f"runtime_write=FAIL {exc}")
    return "\n".join(lines)


def run_runtime_check() -> None:
    text = runtime_check_text()
    APP_DATA.mkdir(parents=True, exist_ok=True)
    report = APP_DATA / "runtime_check.txt"
    report.write_text(text, encoding="utf-8")
    print(text)
    print(f"runtime_check_report={report}")


def validate_time(at: str) -> None:
    datetime.strptime(at, "%H:%M")


def command_path(flag: str) -> Path | None:
    try:
        index = sys.argv.index(flag)
    except ValueError:
        return None
    if index + 1 >= len(sys.argv):
        return None
    path = Path(sys.argv[index + 1]).expanduser()
    return path if path.exists() else None


def command_int(flag: str) -> int | None:
    try:
        index = sys.argv.index(flag)
        value = int(sys.argv[index + 1])
        return value if value > 0 else None
    except (ValueError, IndexError):
        return None


def wait_for_process_exit(pid: int, timeout_ms: int = 60000) -> bool:
    SYNCHRONIZE = 0x00100000
    handle = ctypes.windll.kernel32.OpenProcess(SYNCHRONIZE, False, int(pid))
    if not handle:
        return True
    try:
        return ctypes.windll.kernel32.WaitForSingleObject(handle, max(0, int(timeout_ms))) == 0
    finally:
        ctypes.windll.kernel32.CloseHandle(handle)


def main() -> None:
    startup_timing_reset()
    startup_timing_mark("startup.args")
    if "--runtime-check" in sys.argv:
        run_runtime_check()
        return
    if "--prepare-uninstall" in sys.argv:
        try:
            prepare_application_uninstall()
        except Exception as exc:
            log_error("卸载前清理失败", exc)
        return
    if "--installed-first-run" in sys.argv:
        set_setting_enabled(CLOSE_TO_TRAY_KEY, True)
        set_setting_enabled("hide_taskbar_icon", False)
    if "--preview-cursor" in sys.argv:
        try:
            index = sys.argv.index("--preview-cursor")
            raw_target = sys.argv[index + 1] if index + 1 < len(sys.argv) else ""
            target = Path(raw_target).expanduser()
            if raw_target and not target.exists() and index + 2 < len(sys.argv):
                joined = " ".join(sys.argv[index + 1 :])
                joined_target = Path(joined).expanduser()
                if joined_target.exists():
                    target = joined_target
        except Exception:
            target = Path("")
        try:
            import cursor_preview_light
            startup_timing_mark("startup.preview_imports")
            cursor_preview_light.run_cursor_preview_app(sys.modules[__name__], target)
            return
        except Exception as exc:
            log_error("启动光标预览失败", exc)
            try:
                ctypes.windll.user32.MessageBoxW(0, str(exc), APP_NAME, 0x10)
            except Exception:
                pass
            raise SystemExit(1)
    if "--background" in sys.argv:
        run_background()
        return
    if "--tray" in sys.argv:
        try:
            if pystray:
                run_pystray_tray()
                return
        except Exception as exc:
            log_error("启动轻量托盘失败，尝试 Qt 托盘", exc)
        try:
            import fluent_ui

            fluent_ui.run_tray_app(sys.modules[__name__])
            return
        except Exception as exc:
            log_error("启动托盘后台失败", exc)
            run_background()
            return
    exe_name = Path(sys.executable).name if IS_FROZEN else ""
    if "--install" in sys.argv or (IS_FROZEN and is_installer_executable(exe_name)):
        wait_pid = command_int("--wait-pid")
        if wait_pid and not wait_for_process_exit(wait_pid):
            native_message("安装失败", "旧版本程序仍在运行，请关闭后重试。", 0x10)
            return
        install_application()
        return
    if "--uninstall" in sys.argv or (IS_FROZEN and is_uninstaller_executable(exe_name)):
        uninstall_application()
        return
    inf_target = command_path("--import-inf")
    try:
        if file_association_enabled():
            apply_cursor_file_association_setting(True)
        if inf_file_association_enabled():
            apply_inf_file_association_setting(True)
        startup_timing_mark("startup.settings")
        command = "import_inf" if inf_target else "show"
        if notify_existing_gui(command, inf_target):
            return
        startup_timing_mark("startup.single_instance")
        terminate_background_process()
        terminate_tray_process()
        startup_timing_mark("startup.stop_background")
        import fluent_ui
        startup_timing_mark("startup.imports")
        fluent_ui.run_app(sys.modules[__name__], import_inf_path=inf_target)
        return
    except Exception as exc:
        log_error("启动 Fluent 界面失败", exc)
        try:
            ctypes.windll.user32.MessageBoxW(0, str(exc), APP_NAME, 0x10)
        except Exception:
            pass
        raise SystemExit(1)


def run_pystray_tray() -> None:
    lock = acquire_tray_lock()
    if lock is None:
        return
    stop_event = threading.Event()
    state = {"last_key": "", "last_timer_at": 0.0, "timer_index": 0}
    schedule_cache = core_switching.ScheduleStateCache(SCHEDULE_FILE, WEEK_SCHEDULE_FILE, log_error=log_error)

    def icon_image() -> Image.Image:
        for path in (resource_path("icon终.png"), resource_path("icon.png")):
            if path.exists():
                return Image.open(path).convert("RGBA")
        return Image.new("RGBA", (64, 64), "#4f8cff")

    def cleanup() -> None:
        stop_event.set()
        try:
            os.close(lock)
        except Exception:
            pass
        remove_pid_file(APP_DATA / "tray.pid")

    def open_app(icon, _item=None) -> None:
        start_detached_process(gui_command())
        cleanup()
        icon.stop()

    def hide_tray(icon, _item=None) -> None:
        set_setting_enabled("hide_taskbar_icon", True)
        start_background_process()
        cleanup()
        icon.stop()

    def exit_app(icon, _item=None) -> None:
        cleanup()
        icon.stop()

    def apply_scheduled_once(schedule_items, week_items) -> None:
        now = datetime.now()
        for item in schedule_items:
            if item.get("mode") == "input":
                state_name = current_input_state()
                scheme = item.get(f"{state_name}_scheme", "")
                key = f"input|{state_name}|{scheme}"
                if scheme and key != state["last_key"]:
                    picked = resolve_input_switch_scheme(item, state_name)
                    if picked:
                        apply_library_scheme(picked)
                    state["last_key"] = key
                continue
            if item.get("mode") == "timer":
                interval = max(1, int(item.get("interval_seconds") or 0))
                if time.monotonic() - state["last_timer_at"] >= interval:
                    scheme = pick_scheduled_scheme(item.get("scheme", ""), item.get("order", "顺序"), state["timer_index"], item.get("selected_schemes"))
                    if scheme:
                        apply_library_scheme(scheme)
                        state["timer_index"] += 1
                        state["last_timer_at"] = time.monotonic()
                continue
            scheme = item.get("scheme", "")
            key = f"{now:%Y-%m-%d}|{item.get('time')}|{scheme}"
            if scheme and item.get("time") == now.strftime("%H:%M") and key != state["last_key"]:
                picked = pick_scheduled_scheme(scheme, item.get("order", "顺序"), 0)
                if picked:
                    apply_library_scheme(picked)
                state["last_key"] = key
                return
        scheme = week_items.get(str(now.weekday()))
        key = f"{now:%Y-%m-%d}|week|{scheme}"
        if scheme and key != state["last_key"]:
            picked = pick_scheduled_scheme(scheme, "随机", 0) if scheme == RANDOM_SCHEME_VALUE else pick_scheduled_scheme(scheme)
            if picked:
                apply_library_scheme(picked)
            state["last_key"] = key

    def schedule_loop() -> None:
        while not stop_event.is_set():
            try:
                schedule_items, week_items = schedule_cache.load()
                apply_scheduled_once(schedule_items, week_items)
                if any(item.get("mode") == "input" for item in schedule_items):
                    delay = 0.12
                elif any(item.get("mode") == "timer" for item in schedule_items):
                    delay = 0.5
                else:
                    delay = 10.0
            except Exception as exc:
                log_error("轻量托盘后台切换失败", exc)
                delay = 10.0
            stop_event.wait(delay)

    threading.Thread(target=schedule_loop, daemon=True).start()
    menu = pystray.Menu(
        pystray.MenuItem(lambda _item: tray_text("打开"), open_app, default=True),
        pystray.MenuItem(lambda _item: tray_text(f"当前配置：{configured_current_scheme()}"), None, enabled=False),
        pystray.MenuItem(lambda _item: tray_text(f"下次切换：{next_switch_text(*schedule_cache.load(force=True))}"), None, enabled=False),
        pystray.MenuItem(lambda _item: tray_text("隐藏任务栏"), hide_tray),
        pystray.MenuItem(lambda _item: tray_text("退出"), exit_app),
    )
    icon = pystray.Icon(APP_NAME, icon_image(), APP_NAME, menu=menu)
    try:
        icon.run()
    finally:
        cleanup()


def run_background() -> None:
    lock = acquire_background_lock()
    if lock is None:
        return
    last_key = ""
    last_timer_at = 0.0
    timer_index = 0
    fast_schedule = False
    input_schedule = False
    timer_schedule = False
    schedule_cache = core_switching.ScheduleStateCache(SCHEDULE_FILE, WEEK_SCHEDULE_FILE, log_error=log_error)
    while True:
        try:
            items, week_items = schedule_cache.load()
            now = datetime.now()
            input_schedule = any(item.get("mode") == "input" for item in items)
            timer_schedule = any(item.get("mode") == "timer" for item in items)
            fast_schedule = input_schedule or timer_schedule
            for item in items:
                if item.get("mode") == "input":
                    state = current_input_state()
                    scheme = item.get(f"{state}_scheme", "")
                    key = f"input|{state}|{scheme}"
                    if scheme and key != last_key:
                        picked = resolve_input_switch_scheme(item, state)
                        if picked:
                            apply_library_scheme(picked)
                        last_key = key
                    continue
                if item.get("mode") == "timer":
                    interval = max(1, int(item.get("interval_seconds") or 0))
                    if time.monotonic() - last_timer_at >= interval:
                        scheme = pick_scheduled_scheme(item.get("scheme", ""), item.get("order", "顺序"), timer_index, item.get("selected_schemes"))
                        if scheme:
                            apply_library_scheme(scheme)
                            timer_index += 1
                            last_timer_at = time.monotonic()
                    continue
                key = f"{now:%Y-%m-%d}|{item.get('time')}|{item.get('scheme')}"
                if item.get("time") == now.strftime("%H:%M") and key != last_key:
                    scheme = pick_scheduled_scheme(item.get("scheme", ""), item.get("order", "顺序"), 0)
                    if scheme:
                        apply_library_scheme(scheme)
                    last_key = key
            scheme = week_items.get(str(now.weekday()))
            key = f"{now:%Y-%m-%d}|week|{scheme}"
            if scheme and key != last_key:
                picked = pick_scheduled_scheme(scheme, "随机", 0) if scheme == RANDOM_SCHEME_VALUE else pick_scheduled_scheme(scheme)
                if picked:
                    apply_library_scheme(picked)
                last_key = key
        except Exception as exc:
            log_error("后台切换失败", exc)
        time.sleep(0.12 if input_schedule else (0.25 if timer_schedule else 30))


def available_scheme_names() -> list[str]:
    return core_switching.available_scheme_names(SCHEME_LIBRARY, scheme_order_value)


def pick_scheduled_scheme(value: str, order: str = "顺序", index: int = 0, selected_schemes: list[str] | None = None) -> str:
    return core_switching.pick_scheduled_scheme(
        value,
        all_names=available_scheme_names(),
        schedule_file=SCHEDULE_FILE,
        random_scheme_value=RANDOM_SCHEME_VALUE,
        order=order,
        index=index,
        selected_schemes=selected_schemes,
    )


def resolve_input_switch_scheme(item: dict, state: str) -> str:
    return core_switching.resolve_input_switch_scheme(
        item,
        state,
        all_names=available_scheme_names(),
        random_scheme_value=RANDOM_SCHEME_VALUE,
    )


def focused_window_handle() -> int:
    user32 = ctypes.windll.user32
    user32.GetForegroundWindow.restype = ctypes.wintypes.HWND
    user32.GetWindowThreadProcessId.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    user32.GetWindowThreadProcessId.restype = ctypes.wintypes.DWORD
    user32.GetGUIThreadInfo.argtypes = [ctypes.wintypes.DWORD, ctypes.c_void_p]
    user32.GetGUIThreadInfo.restype = ctypes.wintypes.BOOL
    hwnd = user32.GetForegroundWindow()
    if not hwnd:
        return 0
    thread_id = user32.GetWindowThreadProcessId(hwnd, None)
    size = 72 if ctypes.sizeof(ctypes.c_void_p) == 8 else 48
    buf = ctypes.create_string_buffer(size)
    struct.pack_into("<I", buf, 0, size)
    if user32.GetGUIThreadInfo(thread_id, ctypes.byref(buf)):
        focus_offset = 16 if ctypes.sizeof(ctypes.c_void_p) == 8 else 12
        focused = struct.unpack_from("<Q" if ctypes.sizeof(ctypes.c_void_p) == 8 else "<I", buf, focus_offset)[0]
        if focused:
            return focused
    return hwnd


def ime_status_values(hwnd: int, timeout_ms: int = 15) -> tuple[int, int]:
    user32 = ctypes.windll.user32
    imm32 = ctypes.windll.imm32
    imm32.ImmGetDefaultIMEWnd.argtypes = [ctypes.c_void_p]
    imm32.ImmGetDefaultIMEWnd.restype = ctypes.wintypes.HWND
    user32.SendMessageTimeoutW.argtypes = [
        ctypes.c_void_p,
        ctypes.wintypes.UINT,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.wintypes.UINT,
        ctypes.wintypes.UINT,
        ctypes.POINTER(ctypes.c_size_t),
    ]
    user32.SendMessageTimeoutW.restype = ctypes.wintypes.LPARAM
    ime_hwnd = imm32.ImmGetDefaultIMEWnd(hwnd)
    if not ime_hwnd:
        return 0, 0
    WM_IME_CONTROL = 0x0283
    IMC_GETCONVERSIONMODE = 0x0001
    IMC_GETOPENSTATUS = 0x0005
    SMTO_ABORTIFHUNG = 0x0002

    def send(command: int) -> int:
        result = ctypes.c_size_t()
        ok = user32.SendMessageTimeoutW(ime_hwnd, WM_IME_CONTROL, command, None, SMTO_ABORTIFHUNG, timeout_ms, ctypes.byref(result))
        return int(result.value) if ok else 0

    return send(IMC_GETOPENSTATUS), send(IMC_GETCONVERSIONMODE)


def current_input_state(timeout_ms: int = 15) -> str:
    user32 = ctypes.windll.user32
    caps_on = bool(user32.GetKeyState(0x14) & 1)
    if caps_on:
        return "upper"
    hwnd = focused_window_handle()
    open_status, conversion_mode = ime_status_values(hwnd, timeout_ms)
    return "zh" if open_status and (conversion_mode & 1) else "en"


def apply_library_scheme(theme: str, *, backup: bool = False) -> None:
    snapshot = load_scheme_snapshot(theme)
    cursor_size = snapshot.manifest.get("cursor_size_pixels")
    options = {"backup": backup}
    if cursor_size is not None:
        options["cursor_size_pixels"] = cursor_size
    apply_refreshed_cursor_scheme(
        snapshot.name,
        {reg_name: str(snapshot.scheme_dir / name) for reg_name, name in snapshot.files.items()},
        **options,
    )


def next_switch_text(schedule_items: list[dict[str, str]], week_items: dict[str, str]) -> str:
    return core_switching.next_switch_text(schedule_items, week_items)


def load_schedule_state() -> tuple[list[dict[str, str]], dict[str, str]]:
    return core_switching.load_schedule_state(SCHEDULE_FILE, WEEK_SCHEDULE_FILE, log_error=log_error)


def desktop_folder() -> Path:
    fallback = Path(os.environ.get("USERPROFILE", str(Path.home()))) / "Desktop"
    try:
        with winreg.OpenKey(
            winreg.HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
        ) as key:
            raw, _ = winreg.QueryValueEx(key, "Desktop")
        resolved = Path(os.path.expandvars(str(raw)))
        return resolved if str(resolved).strip() else fallback
    except OSError:
        return fallback


def start_menu_folder() -> Path:
    folder = Path(os.environ.get("APPDATA", str(Path.home()))) / "Microsoft" / "Windows" / "Start Menu" / "Programs" / APP_NAME
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def installed_main_exe() -> Path:
    return INSTALL_ROOT / f"{APP_NAME}.exe"


def installed_uninstaller_exe() -> Path:
    return INSTALL_ROOT / f"卸载{APP_NAME}.exe"


def remove_app_shortcuts() -> None:
    for path in [
        desktop_folder() / f"{APP_NAME}.lnk",
        desktop_folder() / "打开鼠标指针文件夹.lnk",
        start_menu_folder() / f"{APP_NAME}.lnk",
        start_menu_folder() / f"卸载{APP_NAME}.lnk",
    ]:
        try:
            path.unlink()
        except FileNotFoundError:
            pass
    try:
        start_menu_folder().rmdir()
    except OSError:
        pass


def create_open_folder_shortcut(folder: Path) -> None:
    explorer = Path(os.environ.get("WINDIR", r"C:\Windows")) / "explorer.exe"
    create_shortcut(desktop_folder() / "打开鼠标指针文件夹.lnk", explorer, str(folder), folder, explorer)


def native_message(title: str, text: str, flags: int = 0x40) -> int:
    try:
        return int(ctypes.windll.user32.MessageBoxW(0, text, title, flags))
    except Exception:
        return 0


def install_application() -> None:
    if not IS_FROZEN:
        raise RuntimeError("安装模式需要先打包成 EXE。")
    source = Path(sys.executable).resolve()
    INSTALL_ROOT.mkdir(parents=True, exist_ok=True)
    main_exe = installed_main_exe()
    uninstaller_exe = installed_uninstaller_exe()
    if source != main_exe:
        shutil.copy2(source, main_exe)
    shutil.copy2(source, uninstaller_exe)
    core_windows.register_installed_application(
        app_name=APP_NAME,
        app_version=APP_VERSION,
        install_root=INSTALL_ROOT,
        main_exe=main_exe,
        uninstaller_exe=uninstaller_exe,
        publisher=APP_PUBLISHER,
        info_url=configured_github_url(),
        estimated_size_bytes=main_exe.stat().st_size + uninstaller_exe.stat().st_size,
    )
    create_shortcut(desktop_folder() / f"{APP_NAME}.lnk", main_exe, "", INSTALL_ROOT, main_exe)
    create_shortcut(start_menu_folder() / f"{APP_NAME}.lnk", main_exe, "", INSTALL_ROOT, main_exe)
    create_shortcut(start_menu_folder() / f"卸载{APP_NAME}.lnk", uninstaller_exe, "", INSTALL_ROOT, uninstaller_exe)
    try:
        create_open_folder_shortcut(configured_storage_root())
    except Exception as exc:
        log_error("创建鼠标文件夹快捷方式失败", exc)
    if file_association_enabled():
        try:
            register_cursor_file_associations(main_exe)
        except Exception as exc:
            log_error("写入文件关联失败", exc)
    if inf_file_association_enabled():
        try:
            register_inf_file_association(main_exe)
        except Exception as exc:
            log_error("写入 INF 文件关联失败", exc)
    if auto_start_enabled():
        try:
            set_auto_start(True)
        except Exception as exc:
            log_error("刷新安装版自启动失败", exc)
    set_setting_enabled(CLOSE_TO_TRAY_KEY, True)
    set_setting_enabled("hide_taskbar_icon", False)
    native_message("安装完成", f"{APP_NAME} {APP_VERSION} 已安装到：\n{INSTALL_ROOT}\n\nWindows 已登记此应用，桌面和开始菜单快捷方式已创建。")
    subprocess.Popen([str(main_exe)], cwd=str(INSTALL_ROOT))


def ask_uninstall_choice() -> str:
    result = native_message(
        "卸载",
        "卸载后是否保留鼠标指针文件？\n\n"
        f"鼠标文件夹：{configured_storage_root()}\n\n"
        "是：保留并打开文件夹\n否：保留\n取消：不保留",
        0x00000003 | 0x00000020,
    )
    if result == 6:
        return "keep_open"
    if result == 2:
        return "delete"
    return "keep"


def schedule_install_dir_cleanup() -> None:
    script = "\n".join([
        "Start-Sleep -Seconds 2",
        "for ($i = 0; $i -lt 45; $i++) {",
        f"  Remove-Item -LiteralPath {ps_quote(str(INSTALL_ROOT))} -Recurse -Force -ErrorAction SilentlyContinue",
        f"  if (-not (Test-Path -LiteralPath {ps_quote(str(INSTALL_ROOT))})) {{ break }}",
        "  Start-Sleep -Seconds 1",
        "}",
    ])
    encoded = base64.b64encode(script.encode("utf-16le")).decode("ascii")
    creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
    subprocess.Popen(
        ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", encoded],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        stdin=subprocess.DEVNULL,
        creationflags=creationflags,
    )


def uninstall_application() -> None:
    choice = ask_uninstall_choice()
    try:
        unregister_cursor_file_associations()
        unregister_inf_file_association()
        core_windows.unregister_installed_application(installed_main_exe().name)
        set_auto_start(False)
        terminate_background_process()
        remove_app_shortcuts()
        if choice == "delete":
            shutil.rmtree(configured_storage_root(), ignore_errors=True)
        else:
            configured_storage_root().mkdir(parents=True, exist_ok=True)
            try:
                create_open_folder_shortcut(configured_storage_root())
            except Exception as exc:
                log_error("创建保留文件夹快捷方式失败", exc)
        schedule_install_dir_cleanup()
        if choice == "keep_open":
            os.startfile(configured_storage_root())
        native_message("卸载完成", "卸载已完成。")
    except Exception as exc:
        log_error("卸载失败", exc)
        native_message("卸载失败", str(exc), 0x10)


def prepare_application_uninstall() -> None:
    """Release runtime state before the standard installer removes program files."""
    unregister_cursor_file_associations()
    unregister_inf_file_association()
    core_windows.unregister_installed_application(installed_main_exe().name)
    set_auto_start(False)
    terminate_background_process()
    terminate_tray_process()
    remove_app_shortcuts()


def ani_frame_paths(path: Path) -> list[Path]:
    data = path.read_bytes()
    metadata = core_cursor_codec.parse_ani(data)
    frames: list[Path] = []
    stat = path.stat()
    source_key = hashlib.sha256(
        f"{path.resolve()}|{stat.st_size}|{stat.st_mtime_ns}".encode("utf-8", "surrogatepass")
    ).hexdigest()[:16]
    cache_dir = WORK_ROOT / "ani_frames" / f"{sanitize_name(path.stem)}_{source_key}"
    cache_dir.mkdir(parents=True, exist_ok=True)
    for index, payload in enumerate(metadata.frames):
        if payload:
            suffix = ".cur" if core_cursor_codec.is_cur_data(payload) else ".ico"
            frame_path = cache_dir / f"frame_{index:03d}{suffix}"
            if not frame_path.exists() or frame_path.read_bytes() != payload:
                frame_path.write_bytes(payload)
            frames.append(frame_path)
    return frames


def ani_playback_steps(path: Path) -> list[tuple[Path, int]]:
    metadata = core_cursor_codec.parse_ani(Path(path).read_bytes())
    frames = ani_frame_paths(path)
    sequence = metadata.sequence or tuple(range(len(frames)))
    steps: list[tuple[Path, int]] = []
    for index, frame_index in enumerate(sequence):
        if frame_index >= len(frames):
            continue
        rate = metadata.rates[index] if index < len(metadata.rates) else metadata.default_rate
        steps.append((frames[frame_index], max(1, round(max(1, rate) * 1000 / 60))))
    return steps


def _sync_windows_core() -> None:
    core_windows.configure(
        app_data=APP_DATA,
        cursor_backup_file=CURSOR_BACKUP_FILE,
        update_setting_func=update_setting,
        log_error_func=log_error,
        load_settings_func=load_settings,
        save_settings_func=save_settings,
        preview_cursor_command_func=preview_cursor_command,
        import_inf_command_func=import_inf_command,
    )


def path_is_safe_relative(name: str) -> bool:
    return core_importer.path_is_safe_relative(name)


def safe_extract_zip(zip_path: Path, target: Path, *, cancel_event=None, progress=None, enforce_import_limits: bool = True) -> None:
    core_importer.safe_extract_zip(zip_path, target, cancel_event=cancel_event, progress=progress, enforce_import_limits=enforce_import_limits)


def write_json_atomic(path: Path, data: dict) -> None:
    core_storage.write_json_atomic(path, data)


def replace_directory(staging: Path, target: Path) -> None:
    core_storage.replace_directory(staging, target)


def read_json_dict(path: Path) -> dict:
    return core_storage.read_json_dict(path)


def load_scheme_snapshot(theme: str) -> core_schemes.SchemeSnapshot:
    return core_schemes.load_scheme(SCHEME_LIBRARY, theme, ROLE_BY_REG)


def commit_prepared_scheme(
    theme: str,
    prepared_dir: Path,
    manifest: dict,
    expected_revision: int | None = None,
) -> core_schemes.SchemeSnapshot:
    return core_schemes.commit_prepared_scheme(
        SCHEME_LIBRARY,
        theme,
        prepared_dir,
        manifest,
        ROLE_BY_REG,
        expected_revision=expected_revision,
    )


def create_scheme(theme: str) -> core_schemes.SchemeSnapshot:
    return core_schemes.create_scheme(SCHEME_LIBRARY, theme, theme, ROLE_BY_REG)


def register_cursor_package(package_root: Path) -> core_package_installer.PackageInstallResult:
    return core_package_installer.register_cursor_package(package_root, SCHEME_LIBRARY, ROLE_BY_REG)


def rename_scheme_display(
    theme: str,
    display_name: str,
    expected_revision: int | None = None,
) -> core_schemes.SchemeSnapshot:
    return core_schemes.rename_scheme_display(
        SCHEME_LIBRARY,
        theme,
        display_name,
        ROLE_BY_REG,
        expected_revision=expected_revision,
    )


def delete_scheme_to_trash(theme: str) -> core_schemes.DeletedScheme:
    return core_schemes.delete_scheme_to_trash(SCHEME_LIBRARY, theme, ROLE_BY_REG)


def restore_deleted_scheme(deleted: core_schemes.DeletedScheme | Path) -> core_schemes.SchemeSnapshot:
    return core_schemes.restore_deleted_scheme(SCHEME_LIBRARY, deleted, ROLE_BY_REG)


def map_files_to_roles(files: list[Path]) -> dict[str, Path]:
    return core_matching.map_files_to_roles(files)


def parse_inf_mapping(root: Path, *, use_filename_fallback: bool = True) -> dict[str, Path]:
    return core_inf.parse_inf_mapping(root, use_filename_fallback=use_filename_fallback)


def write_cursor_inf(
    path: Path,
    theme_name: str,
    files: dict[str, str],
    cursor_size_pixels: int | None = None,
    *,
    source_subdir: str = "assets",
) -> Path:
    return core_exporter.write_cursor_inf(
        path,
        theme_name,
        files,
        cursor_size_pixels,
        source_subdir=source_subdir,
    )


def write_zip_from_directory(source_dir: Path, target_zip: Path) -> Path:
    return core_exporter.write_zip_from_directory(source_dir, target_zip)


def validate_archive_members(members: list[tuple[str, int, bool]]) -> None:
    core_importer.validate_archive_members(members)


def scan_7z_archive(source: Path) -> list[tuple[str, int, bool]]:
    return core_importer.scan_7z_archive(source)


def scan_archive_with_7zip(source: Path, executable: Path) -> list[tuple[str, int, bool]]:
    return core_importer.scan_archive_with_7zip(source, executable)


def run_archive_tool(command: list[str]) -> subprocess.CompletedProcess:
    return core_importer.run_archive_tool(command)


def extract_rar_with_7zip(source: Path, target: Path, executable: Path) -> None:
    core_importer.extract_rar_with_7zip(source, target, executable)


def extract_rar_with_winrar(source: Path, target: Path, executable: Path) -> None:
    core_importer.extract_rar_with_winrar(source, target, executable)


def classify_rar_error(messages: list[str]) -> str:
    return core_importer.classify_rar_error(messages)


def extract_import_package(source: Path, *, progress=None, cancel_event=None) -> Path:
    return core_importer.extract_import_package(
        source,
        work_root=WORK_ROOT,
        sanitize_name=sanitize_name,
        find_bundled_7zip=find_bundled_7zip,
        find_winrar=find_winrar,
        extract_pyinstaller_assets=extract_pyinstaller_assets,
        is_frozen=IS_FROZEN,
        progress=progress,
        cancel_event=cancel_event,
    )


def default_cursor_path(role_or_reg) -> Path | None:
    _sync_windows_core()
    return core_windows.default_cursor_path(role_or_reg)


def cursor_scheme_token() -> str:
    _sync_windows_core()
    return core_windows.cursor_scheme_token()


def set_system_cursor_size(pixels: int, *, expected_token: str | None = None, cancel_event=None) -> bool:
    _sync_windows_core()
    return core_windows.set_system_cursor_size(pixels, expected_token=expected_token, cancel_event=cancel_event)


def broadcast_cursor_change(timeout_ms: int = 120) -> None:
    _sync_windows_core()
    core_windows.broadcast_cursor_change(timeout_ms)


def broadcast_cursor_change_for_area(area: str, timeout_ms: int = 120) -> None:
    _sync_windows_core()
    core_windows.broadcast_cursor_change_for_area(area, timeout_ms)


def default_cursor_scheme_files() -> dict[str, str]:
    _sync_windows_core()
    return core_windows.default_cursor_scheme_files()


def current_cursor_scheme_data() -> dict:
    _sync_windows_core()
    return core_windows.current_cursor_scheme_data()


def backup_current_cursor_scheme() -> None:
    _sync_windows_core()
    core_windows.backup_current_cursor_scheme()


def restore_cursor_backup() -> None:
    _sync_windows_core()
    core_windows.restore_cursor_backup()


def get_current_cursor_size() -> int:
    _sync_windows_core()
    return core_windows.get_current_cursor_size()


def apply_cursor_scheme(theme_name: str, cursor_files: dict[str, str], backup: bool = True, cursor_size_pixels: int | None = None) -> None:
    _sync_windows_core()
    core_windows.apply_cursor_scheme(theme_name, cursor_files, backup=backup, cursor_size_pixels=cursor_size_pixels)


def refresh_mouse_parameters(cursor_size_pixels: int | None = None) -> None:
    _sync_windows_core()
    core_windows.refresh_mouse_parameters(cursor_size_pixels)


def MAKEINTRESOURCE(word: int) -> ctypes.c_void_p:
    return core_windows.MAKEINTRESOURCE(word)


def reset_to_default_cursor_scheme() -> None:
    _sync_windows_core()
    core_windows.reset_to_default_cursor_scheme()


def apply_refreshed_cursor_scheme(
    theme_name: str,
    cursor_files: dict[str, str],
    cursor_size_pixels: int | None = None,
    *,
    backup: bool = True,
) -> None:
    _sync_windows_core()
    core_windows.apply_refreshed_cursor_scheme(
        theme_name,
        cursor_files,
        cursor_size_pixels,
        backup=backup,
    )


def register_cursor_file_associations(exe_path: Path | None = None) -> None:
    _sync_windows_core()
    core_windows.register_cursor_file_associations(exe_path)


def unregister_cursor_file_associations() -> None:
    _sync_windows_core()
    core_windows.unregister_cursor_file_associations()


def apply_cursor_file_association_setting(enabled: bool, exe_path: Path | None = None) -> None:
    _sync_windows_core()
    core_windows.apply_cursor_file_association_setting(enabled, exe_path)


def register_inf_file_association(exe_path: Path | None = None) -> None:
    _sync_windows_core()
    core_windows.register_inf_file_association(exe_path)


def unregister_inf_file_association() -> None:
    _sync_windows_core()
    core_windows.unregister_inf_file_association()


def apply_inf_file_association_setting(enabled: bool, exe_path: Path | None = None) -> None:
    _sync_windows_core()
    core_windows.apply_inf_file_association_setting(enabled, exe_path)


def scheme_manifest(theme: str) -> tuple[Path, dict[str, str]]:
    _sync_storage_core()
    return core_storage.scheme_manifest(theme, SCHEME_LIBRARY, ROLE_BY_REG)


def scheme_manifest_data(theme: str) -> tuple[Path, dict]:
    _sync_storage_core()
    return core_storage.scheme_manifest_data(theme, SCHEME_LIBRARY, ROLE_BY_REG)


def scheme_is_resource_only(theme: str) -> bool:
    _sync_storage_core()
    return core_storage.scheme_is_resource_only(theme, SCHEME_LIBRARY, ROLE_BY_REG)



if __name__ == "__main__":
    main()
