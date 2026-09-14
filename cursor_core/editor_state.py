from __future__ import annotations

import hashlib
import os
from dataclasses import dataclass
from pathlib import Path


Hotspot = tuple[float, float]


@dataclass(frozen=True)
class EditorMutation:
    selected: dict[str, Path]
    extras: tuple[Path, ...]
    hotspots: dict[str, Hotspot]
    changed: bool
    displaced: Path | None = None


@dataclass(frozen=True)
class EditorDraftSnapshot:
    selected: tuple[tuple[str, Path], ...]
    extras: tuple[Path, ...]
    hotspots: tuple[tuple[str, Hotspot], ...]
    resource_sources: tuple[tuple[str, Path], ...]


def capture_draft_snapshot(
    selected: dict[str, Path],
    extras: list[Path] | tuple[Path, ...],
    hotspots: dict[str, Hotspot],
    resource_sources: dict[str, Path],
) -> EditorDraftSnapshot:
    return EditorDraftSnapshot(
        tuple((key, Path(value)) for key, value in selected.items()),
        tuple(Path(value) for value in extras),
        tuple((key, (float(value[0]), float(value[1]))) for key, value in hotspots.items()),
        tuple((key, Path(value)) for key, value in resource_sources.items()),
    )


def _canonical_path(path: Path) -> str:
    try:
        resolved = path.resolve(strict=False)
    except OSError:
        resolved = path.absolute()
    return os.path.normcase(str(resolved))


def _content_identity(path: Path) -> tuple[str, int, str] | None:
    try:
        if not path.is_file():
            return None
        size = path.stat().st_size
        digest = hashlib.sha256()
        with path.open("rb") as source:
            for block in iter(lambda: source.read(1024 * 1024), b""):
                digest.update(block)
        return path.suffix.lower(), size, digest.hexdigest()
    except OSError:
        return None


def same_resource(first: Path, second: Path) -> bool:
    """Compare managed resources by path first and content when both are readable."""
    first = Path(first)
    second = Path(second)
    if _canonical_path(first) == _canonical_path(second):
        return True
    try:
        if first.suffix.lower() != second.suffix.lower():
            return False
        if first.stat().st_size != second.stat().st_size:
            return False
    except OSError:
        return False
    first_identity = _content_identity(first)
    return first_identity is not None and first_identity == _content_identity(second)


def append_unique_resource(extras: list[Path] | tuple[Path, ...], resource: Path) -> tuple[Path, ...]:
    resource = Path(resource)
    result = list(extras)
    if any(same_resource(existing, resource) for existing in result):
        return tuple(result)
    result.append(resource)
    return tuple(result)


def remove_resource(extras: list[Path] | tuple[Path, ...], resource: Path) -> tuple[Path, ...]:
    resource = Path(resource)
    return tuple(existing for existing in extras if not same_resource(existing, resource))


def replace_role(
    selected: dict[str, Path],
    extras: list[Path] | tuple[Path, ...],
    hotspots: dict[str, Hotspot],
    reg_name: str,
    incoming: Path,
) -> EditorMutation:
    """Return a new editor state while preserving any displaced cursor resource."""
    incoming = Path(incoming)
    new_selected = dict(selected)
    new_extras = tuple(extras)
    new_hotspots = dict(hotspots)
    current = new_selected.get(reg_name)

    if current is not None and same_resource(current, incoming):
        return EditorMutation(new_selected, new_extras, new_hotspots, False)

    new_extras = remove_resource(new_extras, incoming)
    displaced = None
    if current is not None and current.exists():
        new_extras = append_unique_resource(new_extras, current)
        displaced = current

    new_selected[reg_name] = incoming
    new_hotspots.pop(reg_name, None)
    return EditorMutation(new_selected, new_extras, new_hotspots, True, displaced)


def unassign_role(
    selected: dict[str, Path],
    extras: list[Path] | tuple[Path, ...],
    hotspots: dict[str, Hotspot],
    reg_name: str,
) -> EditorMutation:
    """Move one assigned resource back to the replacement pool."""
    new_selected = dict(selected)
    new_extras = tuple(extras)
    new_hotspots = dict(hotspots)
    current = new_selected.pop(reg_name, None)
    if current is None:
        return EditorMutation(new_selected, new_extras, new_hotspots, False)
    if current.exists():
        new_extras = append_unique_resource(new_extras, current)
    new_hotspots.pop(reg_name, None)
    return EditorMutation(new_selected, new_extras, new_hotspots, True, current)
