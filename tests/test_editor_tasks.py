from __future__ import annotations

import os
import tempfile
import threading
import time
import unittest
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtWidgets import QApplication

from cursor_core.editor_save import EditorSaveRequest, EditorSaveResult
from cursor_core.schemes import SchemeSnapshot
from ui_pages.editor_controller import EditorSaveController


def request(root: Path, key: str, generation: int, revision: int = 0) -> EditorSaveRequest:
    return EditorSaveRequest(
        key=key,
        generation=generation,
        expected_revision=revision,
        library=root / "schemes",
        work_root=root / "work",
        selected=(),
        extras=(),
        hotspots=(),
        resource_sources=(),
        cursor_size=32,
    )


def result_for(item: EditorSaveRequest) -> EditorSaveResult:
    revision = item.expected_revision + 1
    snapshot = SchemeSnapshot(
        item.key,
        item.key,
        item.library / item.key,
        {},
        (),
        {},
        {},
        revision,
        {"name": item.key, "files": {}, "extras": [], "revision": revision},
    )
    return EditorSaveResult(item, snapshot)


def wait_until(predicate, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    while not predicate() and time.monotonic() < deadline:
        QApplication.processEvents()
        time.sleep(0.005)
    QApplication.processEvents()
    if not predicate():
        raise TimeoutError("受控后台任务未在时限内完成")


class EditorTaskTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.app = QApplication.instance() or QApplication([])

    def test_rapid_edits_for_one_scheme_collapse_to_latest_snapshot(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            calls: list[EditorSaveRequest] = []

            def persist(item):
                calls.append(item)
                return result_for(item)

            controller = EditorSaveController(persist, debounce_ms=1000, maximum_wait_ms=1000)
            root = Path(tmp)
            controller.submit(request(root, "A", 1))
            controller.submit(request(root, "A", 2))
            controller.startNext()
            wait_until(lambda: not controller.hasWork())

            self.assertEqual([item.generation for item in calls], [2])

    def test_pending_snapshots_for_different_schemes_are_both_saved(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            calls: list[str] = []

            def persist(item):
                calls.append(item.key)
                return result_for(item)

            controller = EditorSaveController(persist, debounce_ms=1000, maximum_wait_ms=1000)
            root = Path(tmp)
            controller.submit(request(root, "A", 1))
            controller.submit(request(root, "B", 2))
            controller.startNext()
            wait_until(lambda: not controller.hasWork())

            self.assertEqual(calls, ["A", "B"])

    def test_edits_during_save_keep_only_latest_and_advance_own_revision(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            entered = threading.Event()
            release = threading.Event()
            calls: list[EditorSaveRequest] = []

            def persist(item):
                calls.append(item)
                if len(calls) == 1:
                    entered.set()
                    release.wait(2)
                return result_for(item)

            controller = EditorSaveController(persist, debounce_ms=1000, maximum_wait_ms=1000)
            root = Path(tmp)
            controller.submit(request(root, "A", 1), immediate=True)
            self.assertTrue(entered.wait(1))
            controller.submit(request(root, "A", 2))
            controller.submit(request(root, "A", 3))
            release.set()
            wait_until(lambda: not controller.hasWork())

            self.assertEqual([item.generation for item in calls], [1, 3])
            self.assertEqual([item.expected_revision for item in calls], [0, 1])

    def test_failure_retains_latest_draft_without_retry_loop(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            entered = threading.Event()
            release = threading.Event()
            calls: list[int] = []

            def persist(item):
                calls.append(item.generation)
                entered.set()
                release.wait(2)
                raise OSError("disk full")

            controller = EditorSaveController(persist, debounce_ms=1000, maximum_wait_ms=1000)
            root = Path(tmp)
            controller.submit(request(root, "A", 1), immediate=True)
            self.assertTrue(entered.wait(1))
            controller.submit(request(root, "A", 2))
            release.set()
            wait_until(lambda: not controller.hasWork())

            self.assertEqual(calls, [1])
            self.assertEqual(controller.failedDraft("A").generation, 2)

    def test_protected_action_snapshot_is_not_replaced_by_later_edit(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            entered = threading.Event()
            release = threading.Event()
            calls: list[EditorSaveRequest] = []

            def persist(item):
                calls.append(item)
                if len(calls) == 1:
                    entered.set()
                    release.wait(2)
                return result_for(item)

            controller = EditorSaveController(persist, debounce_ms=1000, maximum_wait_ms=1000)
            root = Path(tmp)
            controller.submit(request(root, "A", 1), immediate=True)
            self.assertTrue(entered.wait(1))
            controller.submit(request(root, "A", 2))
            controller.submit(request(root, "A", 3), immediate=True, protected=True)
            controller.submit(request(root, "A", 4))
            release.set()
            wait_until(lambda: not controller.hasWork())

            self.assertEqual([item.generation for item in calls], [1, 3, 4])
            self.assertEqual([item.expected_revision for item in calls], [0, 1, 2])


if __name__ == "__main__":
    unittest.main()
