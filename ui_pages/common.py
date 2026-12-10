from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
import hashlib
from pathlib import Path

from PySide6.QtCore import QFileSystemWatcher, QObject, QTimer, Signal
from PySide6.QtWidgets import QSpinBox, QVBoxLayout, QWidget


SPIN_BOX_QSS = """
QSpinBox {
    background: #ffffff;
    color: #0f172a;
    border: 1px solid #dbe4f0;
    border-radius: 6px;
    padding: 2px 6px;
    selection-background-color: #eef6ff;
    selection-color: #0f172a;
}
QSpinBox:focus {
    border-color: #5b9bff;
}
QSpinBox::up-button, QSpinBox::down-button {
    width: 18px;
    border: none;
    background: transparent;
}
QSpinBox QLineEdit {
    background: transparent;
    color: #0f172a;
}
"""


def polish_spin_box(box: QSpinBox) -> None:
    box.setStyleSheet(SPIN_BOX_QSS)
    try:
        box.lineEdit().setStyleSheet(
            "QLineEdit { background: transparent; color: #0f172a; selection-background-color: #eef6ff; selection-color: #0f172a; }"
        )
    except Exception:
        pass


class TaskSignal(QObject):
    finished = Signal(object)
    failed = Signal(str)
    progress = Signal(str, int, int)


@dataclass(frozen=True)
class SchemeLibraryChange:
    action: str
    names: tuple[str, ...]


class SchemeLibraryEvents(QObject):
    changed = Signal(object)

    def publish(self, action: str, *names: str) -> None:
        self.changed.emit(SchemeLibraryChange(action, tuple(name for name in names if name)))


class SchemeLibraryWatcher(QObject):
    changed = Signal(object)

    def __init__(self, root_provider: Callable[[], Path], parent=None):
        super().__init__(parent)
        self.root_provider = root_provider
        self.watcher = QFileSystemWatcher(self)
        self.watcher.directoryChanged.connect(self.scheduleReconcile)
        self.watcher.fileChanged.connect(self.scheduleReconcile)
        self.timer = QTimer(self)
        self.timer.setSingleShot(True)
        self.timer.setInterval(120)
        self.timer.timeout.connect(self.reconcile)
        self.root = Path()
        self.signatures: dict[str, tuple[int, int, str]] = {}
        self.acceptCurrentState()

    def _current_root(self) -> Path:
        return Path(self.root_provider()).resolve(strict=False)

    def _snapshot(self, root: Path) -> dict[str, tuple[int, int, str]]:
        if not root.is_dir():
            return {}
        result = {}
        for manifest in root.glob("*/scheme.json"):
            try:
                stat = manifest.stat()
                digest = hashlib.sha256(manifest.read_bytes()).hexdigest()
                result[manifest.parent.name] = (stat.st_mtime_ns, stat.st_size, digest)
            except OSError:
                continue
        return result

    def _manifest_signature(self, manifest: Path) -> tuple[int, int, str] | None:
        try:
            stat = manifest.stat()
            return stat.st_mtime_ns, stat.st_size, hashlib.sha256(manifest.read_bytes()).hexdigest()
        except OSError:
            return None

    def _sync_paths(self, root: Path, names: tuple[str, ...]) -> None:
        wanted = {str(root)} if root.is_dir() else set()
        wanted.update(str(root / name / "scheme.json") for name in names)
        current = set(self.watcher.directories()) | set(self.watcher.files())
        remove = sorted(current - wanted)
        add = sorted(wanted - current)
        if remove:
            self.watcher.removePaths(remove)
        if add:
            self.watcher.addPaths(add)

    def acceptCurrentState(self, change=None) -> None:
        root = self._current_root()
        names = tuple(getattr(change, "names", ()))
        if root != self.root or not names:
            signatures = self._snapshot(root)
        else:
            signatures = dict(self.signatures)
            for name in names:
                signature = self._manifest_signature(root / name / "scheme.json")
                if signature is None:
                    signatures.pop(name, None)
                else:
                    signatures[name] = signature
        self.root = root
        self.signatures = signatures
        self._sync_paths(root, tuple(signatures))

    def scheduleReconcile(self, _path: str = "") -> None:
        self.timer.start()

    def reconcile(self) -> None:
        root = self._current_root()
        previous = self.signatures if root == self.root else {}
        current = self._snapshot(root)
        changed_names = tuple(sorted(
            name for name in set(previous) | set(current)
            if previous.get(name) != current.get(name)
        ))
        self.root = root
        self.signatures = current
        self._sync_paths(root, tuple(current))
        if changed_names:
            self.changed.emit(SchemeLibraryChange("external", changed_names))


class DeferredPage(QWidget):
    loaded = Signal(object)

    def __init__(self, factory: Callable[[QWidget], QWidget], parent=None):
        super().__init__(parent)
        self._factory = factory
        self._content: QWidget | None = None
        self._building = False
        self._layout = QVBoxLayout(self)
        self._layout.setContentsMargins(0, 0, 0, 0)
        self._layout.setSpacing(0)

    @property
    def content(self) -> QWidget | None:
        return self._content

    def isLoaded(self) -> bool:
        return self._content is not None

    def ensureLoaded(self) -> QWidget | None:
        if self._content is not None or self._building:
            return self._content
        self._building = True
        try:
            self._content = self._factory(self)
            self._layout.addWidget(self._content)
            self.loaded.emit(self._content)
            return self._content
        finally:
            self._building = False

    def callIfLoaded(self, method: str, *args, **kwargs):
        if self._content is None:
            return None
        callback = getattr(self._content, method, None)
        return callback(*args, **kwargs) if callable(callback) else None

    def showEvent(self, event) -> None:
        self.ensureLoaded()
        super().showEvent(event)
