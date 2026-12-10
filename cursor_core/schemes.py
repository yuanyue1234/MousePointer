from __future__ import annotations

import copy
import hashlib
import os
import shutil
import tempfile
import time
import uuid
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path, PurePosixPath, PureWindowsPath
from typing import Iterator

from .storage import read_json_dict_strict, write_json_atomic


class SchemeError(RuntimeError):
    pass


class SchemeNotFoundError(SchemeError):
    pass


class SchemeManifestError(SchemeError):
    pass


class SchemeConflictError(SchemeError):
    pass


@dataclass(frozen=True)
class SchemeSnapshot:
    key: str
    name: str
    scheme_dir: Path
    files: dict[str, str]
    extras: tuple[str, ...]
    hotspots: dict[str, tuple[float, float]]
    source_files: dict[str, str]
    revision: int
    manifest: dict


@dataclass(frozen=True)
class DeletedScheme:
    key: str
    display_name: str
    trash_path: Path
    deleted_at: str


def _safe_key(key: str) -> str:
    value = str(key).strip()
    if not value or value in {".", ".."} or Path(value).name != value or "/" in value or "\\" in value:
        raise SchemeManifestError(f"无效方案 key：{key}")
    return value


def _safe_relative_path(root: Path, value: str, *, require_file: bool = True) -> tuple[str, Path]:
    if not isinstance(value, str) or not value.strip():
        raise SchemeManifestError("方案资源路径必须是非空字符串")
    normalized = value.replace("\\", "/").strip()
    posix = PurePosixPath(normalized)
    windows = PureWindowsPath(normalized)
    if posix.is_absolute() or windows.is_absolute() or windows.drive or ".." in posix.parts:
        raise SchemeManifestError(f"方案资源路径越界：{value}")
    relative = Path(*posix.parts)
    target = root / relative
    try:
        resolved_root = root.resolve(strict=False)
        resolved_target = target.resolve(strict=False)
        if os.path.commonpath((str(resolved_root), str(resolved_target))) != str(resolved_root):
            raise SchemeManifestError(f"方案资源路径越界：{value}")
    except ValueError as exc:
        raise SchemeManifestError(f"方案资源路径越界：{value}") from exc
    if require_file and not target.is_file():
        raise SchemeManifestError(f"方案资源不存在：{value}")
    return relative.as_posix(), target


def _revision(manifest: dict) -> int:
    value = manifest.get("revision", 0)
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise SchemeManifestError("方案 revision 必须是非负整数")
    return value


def _load_manifest(path: Path) -> dict:
    try:
        return read_json_dict_strict(path)
    except FileNotFoundError as exc:
        raise SchemeNotFoundError(f"方案清单不存在：{path}") from exc
    except ValueError as exc:
        raise SchemeManifestError(str(exc)) from exc


def _snapshot_from_manifest(key: str, scheme_dir: Path, manifest: dict, role_by_reg: dict) -> SchemeSnapshot:
    files_value = manifest.get("files", {})
    if not isinstance(files_value, dict):
        raise SchemeManifestError("方案 files 必须是对象")
    files: dict[str, str] = {}
    for reg_name, value in files_value.items():
        if reg_name not in role_by_reg:
            raise SchemeManifestError(f"方案包含未知鼠标角色：{reg_name}")
        relative, _target = _safe_relative_path(scheme_dir, value)
        files[reg_name] = relative

    extras_value = manifest.get("extras", [])
    if not isinstance(extras_value, list):
        raise SchemeManifestError("方案 extras 必须是数组")
    extras = tuple(_safe_relative_path(scheme_dir, value)[0] for value in extras_value)

    hotspots_value = manifest.get("hotspots", {})
    if not isinstance(hotspots_value, dict):
        raise SchemeManifestError("方案 hotspots 必须是对象")
    hotspots: dict[str, tuple[float, float]] = {}
    for reg_name, value in hotspots_value.items():
        if reg_name not in role_by_reg:
            continue
        if not isinstance(value, (list, tuple)) or len(value) != 2:
            raise SchemeManifestError(f"热点格式无效：{reg_name}")
        try:
            x, y = float(value[0]), float(value[1])
        except (TypeError, ValueError) as exc:
            raise SchemeManifestError(f"热点格式无效：{reg_name}") from exc
        if not (0.0 <= x <= 1.0 and 0.0 <= y <= 1.0):
            raise SchemeManifestError(f"热点坐标越界：{reg_name}")
        hotspots[reg_name] = (x, y)

    source_files_value = manifest.get("source_files", {})
    if not isinstance(source_files_value, dict):
        raise SchemeManifestError("方案 source_files 必须是对象")
    active_resources = set(files.values()) | set(extras)
    source_files: dict[str, str] = {}
    for generated_value, source_value in source_files_value.items():
        generated_relative, _generated = _safe_relative_path(scheme_dir, generated_value)
        source_relative, _source = _safe_relative_path(scheme_dir, source_value)
        if generated_relative not in active_resources:
            raise SchemeManifestError(f"原图关联没有对应的有效资源：{generated_value}")
        source_files[generated_relative] = source_relative

    name_value = manifest.get("name", key)
    if not isinstance(name_value, str) or not name_value.strip():
        raise SchemeManifestError("方案显示名称不能为空")
    if manifest.get("cursor_size_pixels") is not None:
        cursor_size = manifest["cursor_size_pixels"]
        if (
            isinstance(cursor_size, bool)
            or not isinstance(cursor_size, int)
            or not 32 <= cursor_size <= 256
            or (cursor_size - 32) % 16 != 0
        ):
            raise SchemeManifestError("方案 cursor_size_pixels 必须是 32 到 256 之间、步进为 16 的整数")
    revision = _revision(manifest)
    normalized = copy.deepcopy(manifest)
    normalized["files"] = files
    normalized["extras"] = list(extras)
    if hotspots:
        normalized["hotspots"] = {reg: [point[0], point[1]] for reg, point in hotspots.items()}
    elif "hotspots" in normalized:
        normalized["hotspots"] = {}
    normalized["revision"] = revision
    if source_files:
        normalized["source_files"] = source_files
    elif "source_files" in normalized:
        normalized["source_files"] = {}
    return SchemeSnapshot(key, name_value.strip(), scheme_dir, files, extras, hotspots, source_files, revision, normalized)


def load_scheme(library: Path, key: str, role_by_reg: dict) -> SchemeSnapshot:
    key = _safe_key(key)
    scheme_dir = Path(library) / key
    manifest = _load_manifest(scheme_dir / "scheme.json")
    return _snapshot_from_manifest(key, scheme_dir, manifest, role_by_reg)


def create_scheme(
    library: Path,
    key: str,
    name: str,
    role_by_reg: dict,
    *,
    lock_timeout: float = 5.0,
) -> SchemeSnapshot:
    key = _safe_key(key)
    display_name = str(name).strip()
    if not display_name:
        raise SchemeManifestError("方案显示名称不能为空")
    library = Path(library)
    with library_write_lock(library, lock_timeout):
        scheme_dir = library / key
        manifest_path = scheme_dir / "scheme.json"
        if scheme_dir.exists() or manifest_path.exists():
            raise SchemeConflictError(f"方案已存在：{key}")
        scheme_dir.mkdir(parents=True)
        try:
            now = datetime.now().isoformat()
            manifest = {
                "name": display_name,
                "files": {},
                "extras": [],
                "resource_only": True,
                "revision": 1,
                "created_at": now,
                "saved_at": now,
                "order": time.time(),
            }
            write_json_atomic(manifest_path, manifest)
        except Exception:
            try:
                scheme_dir.rmdir()
            except OSError:
                pass
            raise
        return load_scheme(library, key, role_by_reg)


def rename_scheme_display(
    library: Path,
    key: str,
    display_name: str,
    role_by_reg: dict,
    *,
    expected_revision: int | None = None,
    lock_timeout: float = 5.0,
) -> SchemeSnapshot:
    key = _safe_key(key)
    display_name = str(display_name).strip()
    if not display_name:
        raise SchemeManifestError("方案显示名称不能为空")
    library = Path(library)
    with library_write_lock(library, lock_timeout):
        snapshot = load_scheme(library, key, role_by_reg)
        if expected_revision is not None and snapshot.revision != expected_revision:
            raise SchemeConflictError(
                f"方案已被其他操作更新：期望 revision {expected_revision}，当前为 {snapshot.revision}"
            )
        manifest = copy.deepcopy(snapshot.manifest)
        manifest["name"] = display_name
        manifest["revision"] = snapshot.revision + 1
        manifest["saved_at"] = datetime.now().isoformat()
        write_json_atomic(snapshot.scheme_dir / "scheme.json", manifest)
        return load_scheme(library, key, role_by_reg)


def delete_scheme_to_trash(
    library: Path,
    key: str,
    role_by_reg: dict,
    *,
    trash_root: Path | None = None,
    lock_timeout: float = 5.0,
) -> DeletedScheme:
    key = _safe_key(key)
    library = Path(library)
    trash_root = Path(trash_root) if trash_root is not None else library.parent / "scheme_trash"
    with library_write_lock(library, lock_timeout):
        snapshot = load_scheme(library, key, role_by_reg)
        trash_root.mkdir(parents=True, exist_ok=True)
        deleted_at = datetime.now().isoformat()
        target = trash_root / f"{key}--{int(time.time() * 1000)}--{uuid.uuid4().hex[:8]}"
        os.replace(snapshot.scheme_dir, target)
        try:
            write_json_atomic(target / ".deleted.json", {
                "key": key,
                "display_name": snapshot.name,
                "deleted_at": deleted_at,
            })
        except Exception:
            os.replace(target, snapshot.scheme_dir)
            raise
        return DeletedScheme(key, snapshot.name, target, deleted_at)


def restore_deleted_scheme(
    library: Path,
    deleted: DeletedScheme | Path,
    role_by_reg: dict,
    *,
    lock_timeout: float = 5.0,
) -> SchemeSnapshot:
    library = Path(library)
    trash_path = deleted.trash_path if isinstance(deleted, DeletedScheme) else Path(deleted)
    metadata = _load_manifest(trash_path / ".deleted.json")
    key = _safe_key(metadata.get("key", ""))
    with library_write_lock(library, lock_timeout):
        if not trash_path.is_dir():
            raise SchemeNotFoundError(f"回收区中没有找到方案：{key}")
        _snapshot_from_manifest(key, trash_path, _load_manifest(trash_path / "scheme.json"), role_by_reg)
        target = library / key
        if target.exists():
            raise SchemeConflictError(f"无法恢复，方案 key 已存在：{key}")
        os.replace(trash_path, target)
        (target / ".deleted.json").unlink(missing_ok=True)
        return load_scheme(library, key, role_by_reg)


@contextmanager
def library_write_lock(
    library: Path,
    timeout: float = 5.0,
    *,
    lock_name: str = ".scheme-library.lock",
) -> Iterator[None]:
    library = Path(library)
    library.mkdir(parents=True, exist_ok=True)
    lock_path = library / lock_name
    try:
        descriptor = os.open(lock_path, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
    except FileExistsError:
        pass
    else:
        try:
            os.write(descriptor, b"\0")
        finally:
            os.close(descriptor)
    handle = lock_path.open("r+b")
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
                        raise SchemeConflictError("方案库正被其他进程写入，请稍后重试")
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


def _copy_content_addressed(source: Path, target_root: Path, category: str) -> str:
    if not source.is_file():
        raise SchemeManifestError(f"待提交资源不存在：{source}")
    digest = _sha256(source)
    suffix = source.suffix.lower()
    relative = Path(category) / f"{digest}{suffix}"
    target = target_root / relative
    target.parent.mkdir(parents=True, exist_ok=True)
    if target.exists():
        if target.stat().st_size != source.stat().st_size or _sha256(target) != digest:
            raise SchemeManifestError(f"内容寻址资源冲突：{relative.as_posix()}")
        return relative.as_posix()
    descriptor, temporary_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".tmp", dir=target.parent)
    os.close(descriptor)
    temporary = Path(temporary_name)
    try:
        shutil.copy2(source, temporary)
        if _sha256(temporary) != digest:
            raise SchemeManifestError(f"复制后资源校验失败：{source}")
        os.replace(temporary, target)
    finally:
        temporary.unlink(missing_ok=True)
    return relative.as_posix()


def commit_prepared_scheme(
    library: Path,
    key: str,
    prepared_dir: Path,
    manifest: dict,
    role_by_reg: dict,
    *,
    expected_revision: int | None = None,
    lock_timeout: float = 5.0,
) -> SchemeSnapshot:
    key = _safe_key(key)
    library = Path(library)
    prepared_dir = Path(prepared_dir)
    if not isinstance(manifest, dict):
        raise SchemeManifestError("待提交 manifest 必须是对象")

    prepared_files = manifest.get("files", {})
    prepared_extras = manifest.get("extras", [])
    if not isinstance(prepared_files, dict) or not isinstance(prepared_extras, list):
        raise SchemeManifestError("待提交 files/extras 格式无效")
    if any(reg_name not in role_by_reg for reg_name in prepared_files):
        raise SchemeManifestError("待提交方案包含未知鼠标角色")
    prepared_file_refs = {
        reg_name: _safe_relative_path(prepared_dir, value)
        for reg_name, value in prepared_files.items()
    }
    prepared_extra_refs = [_safe_relative_path(prepared_dir, value) for value in prepared_extras]
    source_files_value = manifest.get("source_files", {})
    if not isinstance(source_files_value, dict):
        raise SchemeManifestError("待提交 source_files 格式无效")
    active_prepared = {relative for relative, _path in prepared_file_refs.values()}
    active_prepared.update(relative for relative, _path in prepared_extra_refs)
    prepared_sources: dict[str, Path] = {}
    for generated_value, source_value in source_files_value.items():
        generated_relative, _generated_path = _safe_relative_path(prepared_dir, generated_value)
        _source_relative, source_path = _safe_relative_path(prepared_dir, source_value)
        if generated_relative not in active_prepared:
            raise SchemeManifestError(f"待提交原图关联没有对应资源：{generated_value}")
        prepared_sources[generated_relative] = source_path

    with library_write_lock(library, lock_timeout):
        scheme_dir = library / key
        old_path = scheme_dir / "scheme.json"
        if old_path.exists():
            old_manifest = _load_manifest(old_path)
            _snapshot_from_manifest(key, scheme_dir, old_manifest, role_by_reg)
        else:
            old_manifest = {}
        old_revision = _revision(old_manifest)
        if expected_revision is not None and expected_revision != old_revision:
            raise SchemeConflictError(
                f"方案已被其他操作更新：期望 revision {expected_revision}，当前为 {old_revision}"
            )

        scheme_dir.mkdir(parents=True, exist_ok=True)
        committed_files = {
            reg_name: _copy_content_addressed(source, scheme_dir, "assets")
            for reg_name, (_relative, source) in prepared_file_refs.items()
        }
        committed_extras = [
            _copy_content_addressed(source, scheme_dir, "extras")
            for _relative, source in prepared_extra_refs
        ]
        committed_by_prepared = {
            relative: committed_files[reg_name]
            for reg_name, (relative, _source) in prepared_file_refs.items()
        }
        committed_by_prepared.update({
            relative: committed
            for (relative, _source), committed in zip(prepared_extra_refs, committed_extras)
        })
        committed_sources = {
            committed_by_prepared[generated]: _copy_content_addressed(source, scheme_dir, "sources")
            for generated, source in prepared_sources.items()
        }

        merged = copy.deepcopy(old_manifest)
        for field in ("name", "hotspots", "resource_only", "import_note", "source_files", "package_id", "cursor_size_pixels"):
            if field in manifest:
                merged[field] = copy.deepcopy(manifest[field])
            elif field in {"hotspots", "resource_only", "import_note", "source_files", "package_id", "cursor_size_pixels"}:
                merged.pop(field, None)
        merged["name"] = str(manifest.get("name", merged.get("name", key))).strip() or key
        merged["files"] = committed_files
        merged["extras"] = committed_extras
        if committed_sources:
            merged["source_files"] = committed_sources
        else:
            merged.pop("source_files", None)
        merged["revision"] = old_revision + 1
        merged["saved_at"] = datetime.now().isoformat()
        if "order" not in merged:
            merged["order"] = manifest.get("order", time.time())
        if "created_at" not in merged and not old_manifest:
            merged["created_at"] = merged["saved_at"]
        if not committed_files:
            merged["resource_only"] = True
        elif not manifest.get("resource_only"):
            merged.pop("resource_only", None)
        if not manifest.get("hotspots"):
            merged.pop("hotspots", None)

        candidate = _snapshot_from_manifest(key, scheme_dir, merged, role_by_reg)
        write_json_atomic(old_path, candidate.manifest)
        return load_scheme(library, key, role_by_reg)
