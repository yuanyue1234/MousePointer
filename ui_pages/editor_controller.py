from __future__ import annotations

import threading
import time
import uuid
from collections import OrderedDict
from collections import deque
from dataclasses import dataclass
from typing import Callable

from PySide6.QtCore import QObject, QTimer, Signal

from cursor_core.editor_save import EditorSaveRequest, EditorSaveResult


@dataclass(frozen=True)
class EditorSaveFailure:
    request: EditorSaveRequest
    message: str


class EditorSaveController(QObject):
    saveStarted = Signal(object)
    saved = Signal(object)
    failed = Signal(object)
    idle = Signal()
    _workerFinished = Signal(object)
    _workerFailed = Signal(object)

    def __init__(
        self,
        persist: Callable[[EditorSaveRequest], EditorSaveResult],
        parent=None,
        *,
        debounce_ms: int = 200,
        maximum_wait_ms: int = 1000,
    ):
        super().__init__(parent)
        self._persist = persist
        self._revisions: dict[str, int] = {}
        self._latest_generations: dict[str, int] = {}
        self._pending: OrderedDict[str, EditorSaveRequest] = OrderedDict()
        self._protected = deque()
        self._pending_since: dict[str, float] = {}
        self._failed_drafts: dict[str, EditorSaveRequest] = {}
        self._in_flight: EditorSaveRequest | None = None
        self._debounce_ms = max(0, int(debounce_ms))
        self._maximum_wait_ms = max(self._debounce_ms, int(maximum_wait_ms))
        self._timer = QTimer(self)
        self._timer.setSingleShot(True)
        self._timer.timeout.connect(self.startNext)
        self._workerFinished.connect(self._handleFinished)
        self._workerFailed.connect(self._handleFailed)

    def seedRevision(self, key: str, revision: int) -> None:
        self._revisions[key] = max(0, int(revision))

    def submit(
        self,
        request: EditorSaveRequest,
        *,
        immediate: bool = False,
        protected: bool = False,
    ) -> EditorSaveRequest:
        if not request.task_id:
            request = request.with_task_id(uuid.uuid4().hex)
        self._latest_generations[request.key] = request.generation
        if protected:
            self._pending.pop(request.key, None)
            self._pending_since.pop(request.key, None)
            self._protected.append(request)
        else:
            if request.key not in self._pending:
                self._pending_since[request.key] = time.monotonic()
            self._pending[request.key] = request
        self._failed_drafts.pop(request.key, None)
        if immediate:
            self._timer.stop()
            self.startNext()
        elif self._in_flight is None:
            if self._pending_since:
                oldest = min(self._pending_since.values())
                elapsed_ms = int((time.monotonic() - oldest) * 1000)
                self._timer.start(max(0, min(self._debounce_ms, self._maximum_wait_ms - elapsed_ms)))
            else:
                self._timer.start(self._debounce_ms)
        return request

    def startNext(self) -> None:
        if self._in_flight is not None or (not self._protected and not self._pending):
            return
        if self._protected:
            request = self._protected.popleft()
            key = request.key
        else:
            key, request = self._pending.popitem(last=False)
            self._pending_since.pop(key, None)
        request = request.with_revision(self._revisions.get(key, request.expected_revision))
        self._in_flight = request
        self.saveStarted.emit(request)
        persist = self._persist
        finished = self._workerFinished.emit
        failed = self._workerFailed.emit

        def target() -> None:
            try:
                finished(persist(request))
            except Exception as exc:
                failed(EditorSaveFailure(request, str(exc)))

        threading.Thread(target=target, name=f"scheme-save-{request.task_id[:8]}", daemon=False).start()

    def _handleFinished(self, result: EditorSaveResult) -> None:
        current = self._in_flight
        if current is None or result.request.task_id != current.task_id:
            return
        self._in_flight = None
        self._revisions[result.snapshot.key] = result.snapshot.revision
        self.saved.emit(result)
        self._continueOrIdle()

    def _handleFailed(self, failure: EditorSaveFailure) -> None:
        current = self._in_flight
        if current is None or failure.request.task_id != current.task_id:
            return
        self._in_flight = None
        self._failed_drafts[failure.request.key] = self._pending.pop(failure.request.key, failure.request)
        self._pending_since.pop(failure.request.key, None)
        self.failed.emit(failure)
        self._continueOrIdle()

    def _continueOrIdle(self) -> None:
        if self._protected or self._pending:
            QTimer.singleShot(0, self.startNext)
        else:
            self.idle.emit()

    def hasWork(self) -> bool:
        return self._in_flight is not None or bool(self._protected) or bool(self._pending)

    def hasWorkFor(self, key: str) -> bool:
        return (
            (self._in_flight is not None and self._in_flight.key == key)
            or key in self._pending
            or any(request.key == key for request in self._protected)
        )

    def hasFailedDrafts(self) -> bool:
        return bool(self._failed_drafts)

    def retryAllFailed(self) -> bool:
        requests = list(self._failed_drafts.values())
        self._failed_drafts.clear()
        for request in requests:
            self.submit(request.with_task_id(""), immediate=False)
        if requests:
            self.startNext()
        return bool(requests)

    def isLatest(self, request: EditorSaveRequest) -> bool:
        return self._latest_generations.get(request.key) == request.generation

    def retryFailed(self, key: str) -> bool:
        request = self._failed_drafts.pop(key, None)
        if request is None:
            return False
        self.submit(request.with_task_id(""), immediate=True)
        return True

    def failedDraft(self, key: str) -> EditorSaveRequest | None:
        return self._failed_drafts.get(key)
