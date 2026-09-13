from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass

from PySide6.QtCore import QObject, Signal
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
