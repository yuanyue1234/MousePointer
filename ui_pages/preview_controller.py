from __future__ import annotations

from collections import OrderedDict
from concurrent.futures import ThreadPoolExecutor
from typing import Callable

from PySide6.QtCore import QObject, QTimer, Signal


class PreviewController(QObject):
    _completed = Signal(object)

    def __init__(self, parent=None, *, workers: int = 2, cache_bytes: int = 64 * 1024 * 1024):
        super().__init__(parent)
        self._executor = ThreadPoolExecutor(max_workers=max(1, workers), thread_name_prefix="cursor-preview")
        self._cache: OrderedDict[tuple, tuple[object, int]] = OrderedDict()
        self._cache_bytes = max(1024 * 1024, int(cache_bytes))
        self._cached_bytes = 0
        self._closed = False
        self._waiters: dict[tuple, list[Callable[[object, Exception | None], None]]] = {}
        self._completed.connect(self._handleCompleted)

    def request(self, key: tuple, work: Callable[[], object], callback: Callable[[object, Exception | None], None]) -> None:
        if self._closed:
            return
        cached = self._cache.get(key)
        if cached is not None:
            self._cache.move_to_end(key)
            QTimer.singleShot(0, lambda value=cached[0]: callback(value, None))
            return
        waiters = self._waiters.setdefault(key, [])
        waiters.append(callback)
        if len(waiters) > 1:
            return
        future = self._executor.submit(work)

        def completed(done) -> None:
            if self._closed:
                return
            try:
                self._completed.emit((key, done.result(), None))
            except Exception as exc:
                self._completed.emit((key, None, exc))

        future.add_done_callback(completed)

    def _handleCompleted(self, item) -> None:
        key, value, error = item
        callbacks = self._waiters.pop(key, [])
        if error is None:
            cost = self._estimateCost(value)
            self._cache[key] = (value, cost)
            self._cache.move_to_end(key)
            self._cached_bytes += cost
            while self._cached_bytes > self._cache_bytes and self._cache:
                _old_key, (_old_value, old_cost) = self._cache.popitem(last=False)
                self._cached_bytes -= old_cost
        for callback in callbacks:
            try:
                callback(value, error)
            except Exception:
                pass

    def invalidatePath(self, path: str) -> None:
        prefix = str(path)
        for key in [item for item in self._cache if item and str(item[0]) == prefix]:
            _value, cost = self._cache.pop(key)
            self._cached_bytes -= cost

    def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        self._executor.shutdown(wait=False, cancel_futures=True)
        self._waiters.clear()
        self._cache.clear()
        self._cached_bytes = 0

    def _estimateCost(self, value) -> int:
        if hasattr(value, "width") and hasattr(value, "height"):
            return max(1, int(value.width) * int(value.height) * 4)
        if isinstance(value, (list, tuple)):
            return sum(self._estimateCost(item) for item in value)
        return 1024
