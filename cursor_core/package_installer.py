from __future__ import annotations

import hashlib
import json
import os
import re
import socket
from dataclasses import dataclass
from pathlib import Path, PurePosixPath, PureWindowsPath

from .cursors import ROLE_BY_REG
from .exporter import CURSOR_PACKAGE_FORMAT, CURSOR_PACKAGE_MANIFEST, CURSOR_PACKAGE_VERSION
from .schemes import SchemeConflictError, SchemeSnapshot, commit_prepared_scheme, library_write_lock, load_scheme
from .storage import read_json_dict, write_json_atomic
from . import windows


@dataclass(frozen=True)
class PackageInstallResult:
    snapshot: SchemeSnapshot
    package_id: str
    reused: bool


class PackageApplyError(RuntimeError):
    def __init__(self, result: PackageInstallResult, cause: BaseException):
        super().__init__(f"方案已加入资源库，但应用到 Windows 失败：{cause}")
        self.result = result
        self.cause = cause


def _safe_relative(root: Path, value: str) -> Path:
    normalized = str(value).replace("\\", "/").strip()
    posix = PurePosixPath(normalized)
    windows_path = PureWindowsPath(normalized)
    if not normalized or posix.is_absolute() or windows_path.is_absolute() or windows_path.drive or ".." in posix.parts:
        raise RuntimeError(f"方案包路径越界：{value}")
    target = root.joinpath(*posix.parts)
    try:
        if os.path.commonpath((str(root.resolve()), str(target.resolve()))) != str(root.resolve()):
            raise RuntimeError(f"方案包路径越界：{value}")
    except ValueError as exc:
        raise RuntimeError(f"方案包路径越界：{value}") from exc
    return target


def _package_identity(manifest: dict) -> dict:
    return {
        "format": manifest.get("format"),
        "version": manifest.get("version"),
        "key": manifest.get("key"),
        "name": manifest.get("name"),
        "files": manifest.get("files"),
        "extras": manifest.get("extras"),
        "hotspots": manifest.get("hotspots"),
        "source_files": manifest.get("source_files"),
        "cursor_size_pixels": manifest.get("cursor_size_pixels"),
        "fingerprints": manifest.get("fingerprints"),
    }


def load_cursor_package(package_root: Path) -> dict:
    package_root = Path(package_root)
    manifest_path = package_root / CURSOR_PACKAGE_MANIFEST
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise RuntimeError(f"方案包缺少 {CURSOR_PACKAGE_MANIFEST}") from exc
    except (OSError, ValueError) as exc:
        raise RuntimeError(f"方案包清单无法读取：{exc}") from exc
    if not isinstance(manifest, dict):
        raise RuntimeError("方案包清单必须是对象")
    if manifest.get("format") != CURSOR_PACKAGE_FORMAT or manifest.get("version") != CURSOR_PACKAGE_VERSION:
        raise RuntimeError("方案包格式或版本不受支持")
    package_id = str(manifest.get("package_id", ""))
    expected = hashlib.sha256(
        json.dumps(_package_identity(manifest), ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
    ).hexdigest()
    if package_id != expected:
        raise RuntimeError("方案包身份校验失败")
    fingerprints = manifest.get("fingerprints", {})
    if not isinstance(fingerprints, dict):
        raise RuntimeError("方案包资源指纹格式无效")
    files = manifest.get("files", {})
    extras = manifest.get("extras", [])
    source_files = manifest.get("source_files", {})
    if not isinstance(files, dict) or not isinstance(extras, list) or not isinstance(source_files, dict):
        raise RuntimeError("方案包资源列表格式无效")
    references = list(files.values()) + extras + list(source_files.values())
    if any(not isinstance(value, str) or not value.strip() for value in references):
        raise RuntimeError("方案包包含无效资源路径")
    missing_fingerprints = [value for value in references if value not in fingerprints]
    if missing_fingerprints:
        raise RuntimeError(f"方案包资源缺少指纹：{missing_fingerprints[0]}")
    for relative, expected_hash in fingerprints.items():
        if not isinstance(relative, str) or not isinstance(expected_hash, str) or len(expected_hash) != 64:
            raise RuntimeError("方案包资源指纹格式无效")
        path = _safe_relative(package_root, relative)
        if not path.is_file():
            raise RuntimeError(f"方案包资源不存在：{relative}")
        actual = hashlib.sha256(path.read_bytes()).hexdigest()
        if actual != expected_hash:
            raise RuntimeError(f"方案包资源校验失败：{relative}")
    return manifest


def _safe_key(value: str) -> str:
    cleaned = re.sub(r'[<>:"/\\|?*\x00-\x1f]+', "_", str(value)).strip(" ._")
    return cleaned or "我的鼠标样式"


def _file_hash(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _snapshot_matches_package(snapshot: SchemeSnapshot, package: dict) -> bool:
    try:
        fingerprints = package.get("fingerprints", {})
        package_files = package.get("files", {})
        if set(snapshot.files) != set(package_files):
            return False
        for reg_name, package_relative in package_files.items():
            if _file_hash(snapshot.scheme_dir / snapshot.files[reg_name]) != fingerprints.get(package_relative):
                return False
        package_extra_hashes = sorted(fingerprints[relative] for relative in package.get("extras", []))
        snapshot_extra_hashes = sorted(_file_hash(snapshot.scheme_dir / relative) for relative in snapshot.extras)
        if package_extra_hashes != snapshot_extra_hashes:
            return False
        package_source_hashes = sorted(fingerprints[relative] for relative in package.get("source_files", {}).values())
        snapshot_source_hashes = sorted(_file_hash(snapshot.scheme_dir / relative) for relative in snapshot.source_files.values())
        if package_source_hashes != snapshot_source_hashes:
            return False
        expected_hotspots = {
            reg_name: (float(value[0]), float(value[1]))
            for reg_name, value in (package.get("hotspots") or {}).items()
        }
        if snapshot.hotspots != expected_hotspots:
            return False
        return snapshot.manifest.get("cursor_size_pixels") == package.get("cursor_size_pixels")
    except (KeyError, OSError, TypeError, ValueError):
        return False


def _register_cursor_package_unlocked(
    package_root: Path,
    scheme_library: Path,
    role_by_reg: dict,
    manifest: dict,
) -> PackageInstallResult:
    package_root = Path(package_root)
    scheme_library = Path(scheme_library)
    package_id = str(manifest["package_id"])
    base_key = _safe_key(str(manifest.get("key") or manifest.get("name") or "我的鼠标样式"))
    prepared_manifest = {
        "name": str(manifest.get("name") or "").strip() or base_key,
        "files": dict(manifest.get("files") or {}),
        "extras": list(manifest.get("extras") or []),
        "hotspots": dict(manifest.get("hotspots") or {}),
        "source_files": dict(manifest.get("source_files") or {}),
        "package_id": package_id,
        "cursor_size_pixels": manifest.get("cursor_size_pixels"),
        "import_note": "由 MousePointer 方案安装包安装。",
    }
    scheme_library.mkdir(parents=True, exist_ok=True)
    for _attempt in range(8):
        for path in scheme_library.iterdir():
            if not path.is_dir() or not (path / "scheme.json").exists():
                continue
            try:
                existing = load_scheme(scheme_library, path.name, role_by_reg)
            except Exception:
                continue
            if existing.manifest.get("package_id") == package_id and _snapshot_matches_package(existing, manifest):
                return PackageInstallResult(existing, package_id, True)

        key = base_key
        suffix = 2
        while (scheme_library / key).exists():
            key = f"{base_key}_{suffix}"
            suffix += 1
        try:
            snapshot = commit_prepared_scheme(
                scheme_library,
                key,
                package_root,
                prepared_manifest,
                role_by_reg,
                expected_revision=0,
            )
        except SchemeConflictError:
            continue
        return PackageInstallResult(snapshot, package_id, False)
    raise RuntimeError("方案库正被频繁修改，请稍后重试安装。")


def register_cursor_package(
    package_root: Path,
    scheme_library: Path,
    role_by_reg: dict = ROLE_BY_REG,
) -> PackageInstallResult:
    package_root = Path(package_root)
    scheme_library = Path(scheme_library)
    manifest = load_cursor_package(package_root)
    # Package registration has a wider critical section than a normal scheme save:
    # duplicate detection and key allocation must be atomic across processes.
    with library_write_lock(scheme_library, lock_name=".package-installer.lock"):
        return _register_cursor_package_unlocked(package_root, scheme_library, role_by_reg, manifest)


def configured_storage_root(app_data: Path) -> Path:
    app_data = Path(app_data)
    settings = read_json_dict(app_data / "settings.json")
    configured = str(settings.get("storage_root", "") or "").strip()
    root = Path(os.path.expandvars(configured)).expanduser() if configured else app_data / "mouse_files"
    root = root.resolve()
    root.mkdir(parents=True, exist_ok=True)
    return root


def _update_setting(app_data: Path, key: str, value: str) -> None:
    settings_path = Path(app_data) / "settings.json"
    settings = read_json_dict(settings_path)
    settings[key] = value
    write_json_atomic(settings_path, settings)


def notify_running_manager(app_data: Path, key: str) -> bool:
    try:
        state = json.loads((Path(app_data) / "gui_command.json").read_text(encoding="utf-8"))
        port = int(state.get("port") or 0)
        token = str(state.get("token") or "")
        if not port or not token:
            return False
        payload = json.dumps(
            {"token": token, "command": "library_changed", "path": key},
            ensure_ascii=False,
        ).encode("utf-8")
        with socket.create_connection(("127.0.0.1", port), timeout=0.5) as client:
            client.sendall(payload)
        return True
    except Exception:
        return False


def install_cursor_package(
    package_root: Path,
    *,
    app_data: Path | None = None,
    scheme_library: Path | None = None,
    apply_scheme: bool = True,
    notify_manager: bool = True,
) -> PackageInstallResult:
    app_data = Path(app_data) if app_data is not None else Path(os.environ.get("APPDATA", str(Path.home()))) / "MouseCursorThemeBuilder"
    library = Path(scheme_library) if scheme_library is not None else configured_storage_root(app_data) / "schemes"
    result = register_cursor_package(package_root, library, ROLE_BY_REG)
    if notify_manager:
        notify_running_manager(app_data, result.snapshot.key)
    if not apply_scheme:
        return result
    windows.configure(
        app_data=app_data,
        update_setting_func=lambda key, value: _update_setting(app_data, key, value),
    )
    files = {
        reg_name: str(result.snapshot.scheme_dir / relative)
        for reg_name, relative in result.snapshot.files.items()
    }
    package = load_cursor_package(package_root)
    try:
        windows.apply_refreshed_cursor_scheme(
            result.snapshot.name,
            files,
            package.get("cursor_size_pixels"),
            backup=True,
        )
    except Exception as exc:
        raise PackageApplyError(result, exc) from exc
    return result
