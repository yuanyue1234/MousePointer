from __future__ import annotations

from PySide6.QtCore import QObject, Signal
from PySide6.QtWidgets import QSpinBox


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
