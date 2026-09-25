from __future__ import annotations

import os
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtWidgets import QApplication
from PySide6.QtCore import Qt, QPoint
from PySide6.QtTest import QTest

import main as backend
from ui_pages.scheme_page import SchemePage
from ui_pages.scheme_widgets import SegmentedSizeBar


class CursorSizeRequestTests(unittest.TestCase):
    def test_size_bar_accepts_click_and_keyboard_without_programmatic_requests(self):
        app = QApplication.instance() or QApplication([])
        bar = SegmentedSizeBar()
        bar.resize(300, 20)
        values = []
        bar.valueChanged.connect(values.append)
        bar.setValue(8)
        self.assertEqual(values, [])
        QTest.mouseClick(bar, Qt.LeftButton, pos=QPoint(1, 10))
        QTest.keyClick(bar, Qt.Key_End)
        QTest.keyClick(bar, Qt.Key_Right)
        QTest.keyClick(bar, Qt.Key_Left)
        self.assertEqual(values, [1, 15, 14])
        bar.deleteLater()
        app.processEvents()

    def page_harness(self):
        class Harness:
            invalidateLiveSizeRequests = SchemePage.invalidateLiveSizeRequests

        page = Harness()
        page.backend = mock.Mock()
        page.backend.cursor_scheme_token.return_value = "applied-a"
        page.sizeApplyTimer = mock.Mock()
        page._sizeApplyLock = threading.Lock()
        page._sizeApplyGeneration = 0
        page._sizeApplyCancel = None
        page._pendingCursorSize = None
        page._sizeApplyWorkerRunning = False
        page.liveSizeSwitch = mock.Mock()
        page.liveSizeSwitch.isChecked.return_value = True
        page.showWarn = mock.Mock()
        page.cursorSizeFinished = mock.Mock()
        return page

    def test_arming_switch_does_not_apply_editor_size_to_another_system_scheme(self):
        page = self.page_harness()
        SchemePage.onLiveSizeChanged(page, True)
        page.sizeApplyTimer.start.assert_not_called()
        page.backend.set_system_cursor_size.assert_not_called()

    def test_disable_cancels_already_dequeued_request_and_ignores_its_result(self):
        page = self.page_harness()
        SchemePage.queueLiveCursorSize(page, 80)
        generation, pixels, token, cancel = page._pendingCursorSize
        page._pendingCursorSize = None

        SchemePage.onLiveSizeChanged(page, False)

        self.assertTrue(cancel.is_set())
        self.assertIsNone(page._pendingCursorSize)
        SchemePage.finishCursorSize(page, (generation, pixels, False, "late error"))
        page.showWarn.assert_not_called()

    def test_latest_request_replaces_pending_and_captures_scheme_before_timer(self):
        page = self.page_harness()
        SchemePage.queueLiveCursorSize(page, 32)
        first = page._pendingCursorSize
        SchemePage.queueLiveCursorSize(page, 80)
        latest = page._pendingCursorSize
        page.backend.cursor_scheme_token.return_value = "applied-b"

        self.assertTrue(first[3].is_set())
        self.assertEqual(latest[1:3], (80, "applied-a"))
        self.assertFalse(latest[3].is_set())
        self.assertGreater(latest[0], first[0])

    def test_current_failure_is_visible_without_changing_editor_draft(self):
        page = self.page_harness()
        page.sizeLevel = 4
        SchemePage.queueLiveCursorSize(page, 80)
        SchemePage.finishCursorSize(page, (page._sizeApplyGeneration, 80, False, "reload failed"))
        page.showWarn.assert_called_once_with("实时大小未更新", "reload failed")
        self.assertEqual(page.sizeLevel, 4)

    def test_native_failure_is_delivered_by_worker(self):
        page = self.page_harness()
        done = threading.Event()
        page.backend.set_system_cursor_size.side_effect = RuntimeError("reload failed")
        page.cursorSizeFinished.emit.side_effect = lambda _result: done.set()
        SchemePage.queueLiveCursorSize(page, 80)
        generation = page._sizeApplyGeneration
        SchemePage.applyCurrentCursorSize(page)
        self.assertTrue(done.wait(2))
        page.cursorSizeFinished.emit.assert_called_once_with((generation, 80, False, "reload failed"))

    def test_loading_legacy_scheme_resolves_size_and_cancels_previous_timer(self):
        app = QApplication.instance() or QApplication([])
        with tempfile.TemporaryDirectory() as tmp:
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "library")
            for name, size in (("large", 256), ("legacy", None)):
                folder = backend.SCHEME_LIBRARY / name
                folder.mkdir()
                manifest = {"name": name, "files": {}, "extras": []}
                if size is not None:
                    manifest["cursor_size_pixels"] = size
                backend.write_json_atomic(folder / "scheme.json", manifest)
            page = None
            try:
                with (
                    mock.patch.object(backend, "get_current_cursor_size", return_value=48),
                    mock.patch.object(backend, "cursor_scheme_token", return_value="system-a"),
                    mock.patch.object(backend, "set_system_cursor_size") as set_size,
                ):
                    page = SchemePage(backend)
                    page.refreshSchemes()
                    page.schemeBox.setCurrentText("large")
                    page.loadScheme("large")
                    self.assertEqual(page.sizeLevel, 15)
                    page.liveSizeSwitch.setChecked(True)
                    page.queueLiveCursorSize(256)
                    cancel = page._pendingCursorSize[3]
                    page.schemeBox.setCurrentText("legacy")
                    page.loadScheme("legacy")

                    self.assertEqual(page.sizeLevel, 2)
                    self.assertTrue(cancel.is_set())
                    self.assertIsNone(page._pendingCursorSize)
                    self.assertFalse(page.sizeApplyTimer.isActive())
                    request = page.captureEditorSave()
                    self.assertEqual(request.cursor_size, 48)
                    self.assertFalse(request.persist_cursor_size)
                    set_size.assert_not_called()
            finally:
                if page is not None:
                    page.invalidateLiveSizeRequests()
                    page.previewController.close()
                    page.deleteLater()
                app.processEvents()
                backend.apply_storage_root(old_root)


if __name__ == "__main__":
    unittest.main()
