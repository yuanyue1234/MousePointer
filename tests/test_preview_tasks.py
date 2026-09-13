from __future__ import annotations

import os
import threading
import time
import unittest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PIL import Image
from PySide6.QtWidgets import QApplication

from ui_pages.preview_controller import PreviewController


def wait_until(predicate, timeout: float = 3.0) -> None:
    deadline = time.monotonic() + timeout
    while not predicate() and time.monotonic() < deadline:
        QApplication.processEvents()
        time.sleep(0.005)
    QApplication.processEvents()
    if not predicate():
        raise TimeoutError("预览任务未在测试时限内完成")


class PreviewTaskTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.app = QApplication.instance() or QApplication([])

    def test_worker_concurrency_is_bounded_to_two(self) -> None:
        controller = PreviewController(workers=2)
        release = threading.Event()
        lock = threading.Lock()
        active = 0
        peak = 0
        completed = []

        def work(index):
            nonlocal active, peak
            with lock:
                active += 1
                peak = max(peak, active)
            release.wait(2)
            with lock:
                active -= 1
            return index

        try:
            for index in range(6):
                controller.request(("item", index), lambda value=index: work(value), lambda value, error: completed.append((value, error)))
            wait_until(lambda: peak == 2)
            self.assertEqual(peak, 2)
            release.set()
            wait_until(lambda: len(completed) == 6)
            self.assertTrue(all(error is None for _value, error in completed))
        finally:
            release.set()
            controller.close()

    def test_duplicate_inflight_and_cached_requests_share_one_decode(self) -> None:
        controller = PreviewController(workers=2)
        release = threading.Event()
        entered = threading.Event()
        calls = 0
        completed = []

        def work():
            nonlocal calls
            calls += 1
            entered.set()
            release.wait(2)
            return Image.new("RGBA", (16, 16), "red")

        try:
            controller.request(("same",), work, lambda value, error: completed.append((value, error)))
            controller.request(("same",), work, lambda value, error: completed.append((value, error)))
            self.assertTrue(entered.wait(1))
            release.set()
            wait_until(lambda: len(completed) == 2)
            controller.request(("same",), work, lambda value, error: completed.append((value, error)))
            wait_until(lambda: len(completed) == 3)
            self.assertEqual(calls, 1)
            self.assertTrue(all(value.size == (16, 16) and error is None for value, error in completed))
        finally:
            release.set()
            controller.close()


if __name__ == "__main__":
    unittest.main()
