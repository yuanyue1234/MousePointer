from __future__ import annotations

import os
import threading
import time
import unittest
from unittest import mock

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
from PySide6.QtCore import QObject, QTimer, Signal
from PySide6.QtWidgets import QApplication
from fluent_ui import MousePointerFluentWindow, LightweightTrayApp
import main as backend


class ScheduleHarness(QObject):
    scheduledApplyFinished = Signal(object)
    applyScheduledScheme = MousePointerFluentWindow.applyScheduledScheme
    finishScheduledApply = MousePointerFluentWindow.finishScheduledApply
    checkScheduledSwitch = MousePointerFluentWindow.checkScheduledSwitch

    def __init__(self):
        super().__init__()
        self.backend = mock.Mock()
        self.schemePage = mock.Mock(taskRunning=False)
        self.scheduleStateCache = mock.Mock()
        self.scheduleStateCache.load.return_value = ([{"mode": "timer", "interval_seconds": 1, "scheme": "A"}], {})
        self.backend.pick_scheduled_scheme.return_value = "A"
        self.scheduleTimer = QTimer(self)
        self.scheduleTimer.timeout.connect(self.checkScheduledSwitch)
        self._scheduledApplyRunning = False
        self._scheduledRetryAt = 0.0
        self.lastTimerAt = 0.0
        self.timerScheduleIndex = 0
        self.lastScheduleKey = ""
        self.refreshRuntimeStatus = mock.Mock()
        self.scheduledApplyFinished.connect(self.finishScheduledApply)


class ScheduledApplyTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.app = QApplication.instance() or QApplication([])

    def spin_until(self, predicate, timeout=3):
        deadline = time.monotonic() + timeout
        while not predicate() and time.monotonic() < deadline:
            self.app.processEvents()
            time.sleep(.005)
        self.assertTrue(predicate())

    def test_timer_runs_two_cycles_without_blocking_qt_events(self):
        window = ScheduleHarness()
        entered, release = threading.Event(), threading.Event()
        def apply(_scheme):
            entered.set()
            if not release.wait(2):
                raise TimeoutError("test worker timed out")
        window.backend.apply_library_scheme.side_effect = apply
        heartbeat = []
        pulse = QTimer()
        pulse.setInterval(5)
        pulse.timeout.connect(lambda: heartbeat.append(True))
        pulse.start()
        window.scheduleTimer.start(1)
        try:
            self.spin_until(entered.is_set)
            self.assertEqual(window.timerScheduleIndex, 0)
            self.spin_until(lambda: len(heartbeat) >= 4)
            self.assertTrue(window._scheduledApplyRunning)
            release.set()
            self.spin_until(lambda: window.timerScheduleIndex >= 2, 4)
            self.assertEqual(window.backend.apply_library_scheme.call_count, 2)
            self.assertEqual(window.backend.pick_scheduled_scheme.call_args_list[0].args[2], 0)
            self.assertEqual(window.backend.pick_scheduled_scheme.call_args_list[1].args[2], 1)
        finally:
            release.set()
            window.scheduleTimer.stop()
            pulse.stop()
            self.spin_until(lambda: not window._scheduledApplyRunning)

    def test_failed_apply_does_not_consume_timer_or_schedule_key(self):
        window = ScheduleHarness()
        window.backend.apply_library_scheme.side_effect = RuntimeError("bad file")
        window.applyScheduledScheme("A", last_key="today", timer_applied=True)
        self.spin_until(lambda: not window._scheduledApplyRunning)
        self.assertEqual(window.lastScheduleKey, "")
        self.assertEqual(window.timerScheduleIndex, 0)
        self.assertEqual(window.lastTimerAt, 0)
        window.checkScheduledSwitch()
        self.assertEqual(window.backend.apply_library_scheme.call_count, 1)
        window.schemePage.showWarn.assert_called_once()
        window._scheduledRetryAt = 0
        window.backend.apply_library_scheme.side_effect = None
        window.checkScheduledSwitch()
        self.spin_until(lambda: not window._scheduledApplyRunning)
        self.assertEqual(window.timerScheduleIndex, 1)

    def test_manual_task_defers_automatic_apply(self):
        window = ScheduleHarness()
        window.schemePage.taskRunning = True
        window.checkScheduledSwitch()
        window.applyScheduledScheme("A")
        window.backend.apply_library_scheme.assert_not_called()

    def test_background_timer_retries_failed_sequence_item(self):
        class EndLoop(BaseException):
            pass
        with (
            mock.patch.object(backend, "acquire_background_lock", return_value=object()),
            mock.patch.object(backend.core_switching.ScheduleStateCache, "load", return_value=([
                {"mode": "timer", "interval_seconds": 30, "scheme": "A"}
            ], {})),
            mock.patch.object(backend.time, "monotonic", return_value=100),
            mock.patch.object(backend.time, "sleep", side_effect=[None, EndLoop()]),
            mock.patch.object(backend, "pick_scheduled_scheme", return_value="A") as pick,
            mock.patch.object(backend, "apply_library_scheme", side_effect=[RuntimeError("failed"), None]),
            mock.patch.object(backend, "log_error"),
        ):
            with self.assertRaises(EndLoop):
                backend.run_background()
            self.assertEqual([call.args[2] for call in pick.call_args_list], [0, 0])

    def test_lightweight_tray_preserves_sequence_on_failure(self):
        tray = mock.Mock(lastTimerAt=0.0, timerScheduleIndex=0)
        tray.backend.load_schedule_state.return_value = ([{"mode": "timer", "interval_seconds": 30, "scheme": "A"}], {})
        tray.backend.pick_scheduled_scheme.return_value = "A"
        tray.backend.apply_library_scheme.side_effect = [RuntimeError("failed"), None]
        with mock.patch("fluent_ui.time.monotonic", return_value=100):
            LightweightTrayApp.checkScheduledSwitch(tray)
            self.assertEqual(tray.timerScheduleIndex, 0)
            self.assertEqual(tray.lastTimerAt, 0)
            LightweightTrayApp.checkScheduledSwitch(tray)
        self.assertEqual(tray.timerScheduleIndex, 1)
        self.assertEqual(tray.lastTimerAt, 100)


if __name__ == "__main__":
    unittest.main()
