from __future__ import annotations

import os
import shutil
import tempfile
from dataclasses import dataclass, replace
from pathlib import Path
from typing import Callable

from .cursors import CursorRole
from .importer import resource_filter_reason
from .schemes import SchemeSnapshot, commit_prepared_scheme


@dataclass(frozen=True)
class EditorSaveRequest:
    key: str
    generation: int
    expected_revision: int
    library: Path
    work_root: Path
    selected: tuple[tuple[str, Path], ...]
    extras: tuple[Path, ...]
    hotspots: tuple[tuple[str, tuple[float, float]], ...]
    resource_sources: tuple[tuple[str, Path], ...]
    cursor_size: int
    notify: bool = False
    task_id: str = ""
    persist_cursor_size: bool = True

    def with_revision(self, revision: int) -> EditorSaveRequest:
        return replace(self, expected_revision=revision)

    def with_task_id(self, task_id: str) -> EditorSaveRequest:
        return replace(self, task_id=task_id)


@dataclass(frozen=True)
class EditorSaveResult:
    request: EditorSaveRequest
    snapshot: SchemeSnapshot


def resource_key(path: Path) -> str:
    try:
        return os.path.normcase(str(path.resolve(strict=False)))
    except OSError:
        return os.path.normcase(str(path.absolute()))


def _copy_source(source: Path, folder: Path, stem: str) -> Path:
    if not source.is_file():
        raise RuntimeError(f"原始素材不存在：{source}")
    folder.mkdir(parents=True, exist_ok=True)
    target = folder / f"{stem}{source.suffix.lower()}"
    shutil.copy2(source, target)
    return target


def persist_editor_save(
    request: EditorSaveRequest,
    role_by_reg: dict[str, CursorRole],
    convert_to_cursor: Callable[[Path, Path, CursorRole, int, tuple[float, float] | None], None],
) -> EditorSaveResult:
    request.work_root.mkdir(parents=True, exist_ok=True)
    temporary_root = Path(tempfile.mkdtemp(prefix="editor_save_", dir=request.work_root))
    prepared = temporary_root / "scheme"
    prepared.mkdir()
    sources_dir = prepared / "sources"
    source_by_resource = dict(request.resource_sources)
    hotspots = dict(request.hotspots)
    files: dict[str, str] = {}
    extras: list[str] = []
    source_files: dict[str, str] = {}
    try:
        for reg_name, resource in request.selected:
            role = role_by_reg.get(reg_name)
            if role is None:
                raise RuntimeError(f"未知鼠标角色：{reg_name}")
            explicit_source = source_by_resource.get(resource_key(resource))
            source = explicit_source or resource
            before = source.stat()
            signature = (before.st_size, before.st_mtime_ns)
            suffix = source.suffix.lower()
            output_name = f"{role.file_stem}{suffix if suffix in {'.cur', '.ani'} else '.cur'}"
            output = prepared / output_name
            convert_to_cursor(source, output, role, request.cursor_size, hotspots.get(reg_name))
            after = source.stat()
            if signature != (after.st_size, after.st_mtime_ns):
                raise RuntimeError(f"源文件在保存期间发生变化，请重试：{source}")
            files[reg_name] = output_name
            if explicit_source is not None or suffix not in {".cur", ".ani"}:
                staged_source = _copy_source(source, sources_dir, f"role_{reg_name.lower()}")
                source_files[output_name] = staged_source.relative_to(prepared).as_posix()

        for index, resource in enumerate(request.extras, start=1):
            reason = resource_filter_reason(resource)
            if reason:
                continue
            target = prepared / "extras" / f"extra_{index}{resource.suffix.lower()}"
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(resource, target)
            relative = target.relative_to(prepared).as_posix()
            extras.append(relative)
            explicit_source = source_by_resource.get(resource_key(resource))
            if explicit_source is not None or resource.suffix.lower() not in {".cur", ".ani"}:
                source = explicit_source or resource
                staged_source = _copy_source(source, sources_dir, f"extra_{index}")
                source_files[relative] = staged_source.relative_to(prepared).as_posix()

        manifest = {
            "name": request.key,
            "files": files,
            "extras": extras,
            "hotspots": {reg: [point[0], point[1]] for reg, point in request.hotspots},
            "source_files": source_files,
        }
        if request.persist_cursor_size:
            manifest["cursor_size_pixels"] = int(request.cursor_size)
        snapshot = commit_prepared_scheme(
            request.library,
            request.key,
            prepared,
            manifest,
            role_by_reg,
            expected_revision=request.expected_revision,
        )
        return EditorSaveResult(request, snapshot)
    finally:
        shutil.rmtree(temporary_root, ignore_errors=True)
