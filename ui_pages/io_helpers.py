from __future__ import annotations

import ctypes
import sys
import webbrowser
from pathlib import Path

from PySide6.QtWidgets import QDialog, QFileDialog, QWidget

from cursor_core import importer as core_importer


def open_path_no_console(target) -> bool:
    try:
        if sys.platform.startswith("win"):
            result = ctypes.windll.shell32.ShellExecuteW(None, "open", str(target), None, None, 1)
            return int(result) > 32
        return bool(webbrowser.open(str(target)))
    except Exception:
        return False


def open_url_no_console(url: str) -> bool:
    return open_path_no_console(url)


def resource_filter_reason(path: Path) -> str:
    return core_importer.resource_filter_reason(path)


def create_file_dialog(
    parent: QWidget | None,
    title: str,
    directory: str,
    name_filter: str = "",
    *,
    file_mode: QFileDialog.FileMode = QFileDialog.FileMode.ExistingFile,
    accept_mode: QFileDialog.AcceptMode = QFileDialog.AcceptMode.AcceptOpen,
) -> QFileDialog:
    dialog = QFileDialog(parent)
    dialog.setWindowTitle(title)
    if directory:
        dialog.setDirectory(directory)
    if name_filter:
        dialog.setNameFilter(name_filter)
    dialog.setFileMode(file_mode)
    dialog.setAcceptMode(accept_mode)
    return dialog


def open_file_name(parent: QWidget | None, title: str, directory: str, name_filter: str) -> str:
    dialog = create_file_dialog(parent, title, directory, name_filter)
    return dialog.selectedFiles()[0] if dialog.exec() == QDialog.Accepted and dialog.selectedFiles() else ""


def open_file_names(parent: QWidget | None, title: str, directory: str, name_filter: str) -> list[str]:
    dialog = create_file_dialog(parent, title, directory, name_filter, file_mode=QFileDialog.FileMode.ExistingFiles)
    return dialog.selectedFiles() if dialog.exec() == QDialog.Accepted else []


def existing_directory(parent: QWidget | None, title: str, directory: str) -> str:
    dialog = create_file_dialog(parent, title, directory, file_mode=QFileDialog.FileMode.Directory)
    dialog.setOption(QFileDialog.Option.ShowDirsOnly, True)
    return dialog.selectedFiles()[0] if dialog.exec() == QDialog.Accepted and dialog.selectedFiles() else ""


def save_file_name(parent: QWidget | None, title: str, path: str, name_filter: str) -> str:
    dialog = create_file_dialog(
        parent,
        title,
        str(Path(path).parent) if path else "",
        name_filter,
        file_mode=QFileDialog.FileMode.AnyFile,
        accept_mode=QFileDialog.AcceptMode.AcceptSave,
    )
    if path:
        dialog.selectFile(str(Path(path).name))
    return dialog.selectedFiles()[0] if dialog.exec() == QDialog.Accepted and dialog.selectedFiles() else ""
