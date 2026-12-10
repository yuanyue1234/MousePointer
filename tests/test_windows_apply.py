from __future__ import annotations

import json
import tempfile
import threading
import unittest
from contextlib import contextmanager
from pathlib import Path
from unittest import mock

from cursor_core import windows


class _FakeKey:
    def __enter__(self):
        return self

    def __exit__(self, *_args):
        return False


class WindowsCursorApplyTests(unittest.TestCase):
    def test_system_cursor_fallback_covers_every_managed_role(self) -> None:
        self.assertEqual(set(windows.SYSTEM_CURSOR_IDS), {role.reg_name for role in windows.CURSOR_ROLES})

    def test_backup_replaces_a_stale_cursor_path_with_the_windows_default(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            missing = root / "missing.cur"
            default = root / "default.cur"
            default.write_bytes(b"default")
            data = {
                "values": {
                    "Arrow": {"value": str(missing), "type": windows.winreg.REG_EXPAND_SZ},
                },
            }
            with mock.patch.object(windows, "default_cursor_path", return_value=default):
                stable = windows._stable_scheme_data(data)

            self.assertEqual(stable["values"]["Arrow"]["original_value"], str(missing))
            self.assertEqual(stable["values"]["Arrow"]["value"], str(default))

    def test_refresh_falls_back_to_set_system_cursor_when_spi_rejects_reload(self) -> None:
        with (
            mock.patch.object(windows, "_reload_cursors_with_spi", return_value=False),
            mock.patch.object(windows, "_set_system_cursors_from_registry") as fallback,
            mock.patch.object(windows, "broadcast_cursor_change") as broadcast,
            mock.patch.object(windows.ctypes, "windll") as windll,
        ):
            windll.user32.GetForegroundWindow.return_value = 0
            windows.refresh_mouse_parameters()

        fallback.assert_called_once_with()
        broadcast.assert_called_once_with()

    def test_refresh_keeps_native_reload_when_spi_succeeds(self) -> None:
        with (
            mock.patch.object(windows, "_reload_cursors_with_spi", return_value=True),
            mock.patch.object(windows, "_set_system_cursors_from_registry") as fallback,
            mock.patch.object(windows, "broadcast_cursor_change"),
            mock.patch.object(windows.ctypes, "windll") as windll,
        ):
            windll.user32.GetForegroundWindow.return_value = 0
            windows.refresh_mouse_parameters()

        fallback.assert_not_called()

    def test_refresh_resizes_registry_cursors_when_size_is_explicit(self) -> None:
        with (
            mock.patch.object(windows, "_reload_cursors_with_spi", return_value=True),
            mock.patch.object(windows, "_set_system_cursors_from_registry") as reload_sized,
            mock.patch.object(windows, "broadcast_cursor_change"),
            mock.patch.object(windows.ctypes, "windll") as windll,
        ):
            windll.user32.GetForegroundWindow.return_value = 0
            windows.refresh_mouse_parameters(80)

        reload_sized.assert_called_once_with(80)
        windll.user32.LoadImageW.assert_not_called()
        windll.user32.DestroyCursor.assert_not_called()

    def test_live_size_rechecks_scheme_after_waiting_for_system_lock(self) -> None:
        waiting = threading.Event()
        proceed = threading.Event()
        token = ["scheme-a"]
        outcome = []

        @contextmanager
        def delayed_lock():
            waiting.set()
            if not proceed.wait(2):
                raise TimeoutError("test lock was not released")
            yield

        with (
            mock.patch.object(windows, "cursor_apply_lock", delayed_lock),
            mock.patch.object(windows, "cursor_scheme_token", side_effect=lambda: token[0]),
            mock.patch.object(windows, "_apply_cursor_size_live") as apply_size,
            mock.patch.object(windows, "refresh_mouse_parameters") as refresh,
            mock.patch.object(windows, "_update_applied_state_size") as state,
        ):
            worker = threading.Thread(target=lambda: outcome.append(
                windows.set_system_cursor_size(32, expected_token="scheme-a")
            ))
            worker.start()
            try:
                self.assertTrue(waiting.wait(2))
                token[0] = "scheme-b"
            finally:
                proceed.set()
                worker.join(3)
            self.assertFalse(worker.is_alive())

        self.assertEqual(outcome, [False])
        apply_size.assert_not_called()
        refresh.assert_not_called()
        state.assert_not_called()

    def test_live_size_cancelled_while_waiting_never_writes_windows(self) -> None:
        cancel = threading.Event()

        @contextmanager
        def cancelled_lock():
            cancel.set()
            yield

        with (
            mock.patch.object(windows, "cursor_apply_lock", cancelled_lock),
            mock.patch.object(windows, "_apply_cursor_size_live") as apply_size,
            mock.patch.object(windows, "refresh_mouse_parameters") as refresh,
        ):
            self.assertFalse(windows.set_system_cursor_size(80, cancel_event=cancel))
        apply_size.assert_not_called()
        refresh.assert_not_called()

    def test_scheme_token_survives_live_resize_but_not_reapplying_same_scheme(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            state_path = Path(tmp) / "current_applied.json"
            size = [48]
            with (
                mock.patch.object(windows, "APPLIED_STATE_FILE", state_path),
                mock.patch.object(windows, "current_cursor_scheme_data", side_effect=lambda: {
                    "values": {"Arrow": {"value": "arrow.cur"}, "CursorBaseSize": {"value": size[0]}}
                }),
            ):
                windows._write_applied_state("A", {"Arrow": "arrow.cur"}, 48)
                before = windows.cursor_scheme_token()
                size[0] = 80
                windows._update_applied_state_size(80)
                self.assertEqual(windows.cursor_scheme_token(), before)
                windows._write_applied_state("A", {"Arrow": "arrow.cur"}, 80)
                self.assertNotEqual(windows.cursor_scheme_token(), before)

    def test_live_size_update_resizes_current_cursor_handles(self) -> None:
        with (
            mock.patch.object(windows, "cursor_apply_lock", return_value=_FakeKey()),
            mock.patch.object(windows, "get_current_cursor_size", return_value=48),
            mock.patch.object(windows, "_apply_cursor_size_live", return_value=64) as apply_size,
            mock.patch.object(windows, "refresh_mouse_parameters") as refresh,
            mock.patch.object(windows, "_mark_cursor_state_uncertain") as mark_uncertain,
            mock.patch.object(windows, "_update_applied_state_size") as update_state,
        ):
            windows.set_system_cursor_size(70)

        apply_size.assert_called_once_with(70, write_cursor_key=True)
        refresh.assert_called_once_with(64)
        mark_uncertain.assert_called_once_with(False)
        update_state.assert_called_once_with(64)

    def test_live_size_failure_restores_previous_size_and_handles(self) -> None:
        with (
            mock.patch.object(windows, "cursor_apply_lock", return_value=_FakeKey()),
            mock.patch.object(windows, "get_current_cursor_size", return_value=48),
            mock.patch.object(windows, "_apply_cursor_size_live", side_effect=[80, 48]) as apply_size,
            mock.patch.object(
                windows,
                "refresh_mouse_parameters",
                side_effect=[RuntimeError("resize failed"), None],
            ) as refresh,
            mock.patch.object(windows, "_mark_cursor_state_uncertain") as mark_uncertain,
            mock.patch.object(windows, "_update_applied_state_size") as update_state,
        ):
            with self.assertRaisesRegex(RuntimeError, "resize failed"):
                windows.set_system_cursor_size(80)

        self.assertEqual(
            apply_size.call_args_list,
            [mock.call(80, write_cursor_key=True), mock.call(48, write_cursor_key=True)],
        )
        self.assertEqual(refresh.call_args_list, [mock.call(80), mock.call(48)])
        mark_uncertain.assert_called_once_with(False)
        update_state.assert_not_called()

    def test_apply_uses_immutable_files_and_resets_unmapped_roles(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            incoming = root / "incoming.cur"
            previous = root / "previous.cur"
            default = root / "default.cur"
            incoming.write_bytes(b"incoming")
            previous.write_bytes(b"previous")
            default.write_bytes(b"default")
            writes: list[tuple[str, object]] = []
            settings: dict[str, str] = {}
            before = {
                "saved_at": "now",
                "values": {
                    "": {"value": "Old", "type": windows.winreg.REG_SZ},
                    "Arrow": {"value": str(previous), "type": windows.winreg.REG_EXPAND_SZ},
                },
            }

            with (
                mock.patch.object(windows, "APP_DATA", root / "appdata"),
                mock.patch.object(windows, "CURSOR_BACKUP_FILE", root / "appdata" / "cursor_backup.json"),
                mock.patch.object(windows, "APPLIED_CURSOR_ROOT", root / "appdata" / "applied_cursors"),
                mock.patch.object(windows, "APPLIED_STATE_FILE", root / "appdata" / "current_applied.json"),
                mock.patch.object(windows, "current_cursor_scheme_data", return_value=before),
                mock.patch.object(windows, "default_cursor_path", return_value=default),
                mock.patch.object(windows, "get_current_cursor_size", return_value=48),
                mock.patch.object(windows, "refresh_mouse_parameters") as refresh,
                mock.patch.object(windows, "_apply_cursor_size_live", return_value=48) as apply_size,
                mock.patch.object(windows.winreg, "OpenKey", return_value=_FakeKey()),
                mock.patch.object(windows.winreg, "DeleteValue"),
                mock.patch.object(
                    windows.winreg,
                    "SetValueEx",
                    side_effect=lambda _key, name, _reserved, _kind, value: writes.append((name, value)),
                ),
                mock.patch.object(windows, "_update_setting", side_effect=lambda name, value: settings.__setitem__(name, value)),
            ):
                windows.apply_cursor_scheme("New", {"Arrow": str(incoming)})

                applied_arrow = next(value for name, value in writes if name == "Arrow")
                self.assertNotEqual(Path(applied_arrow), incoming)
                self.assertTrue(Path(applied_arrow).is_file())
                self.assertEqual(Path(applied_arrow).read_bytes(), b"incoming")
                incoming.unlink()
                self.assertEqual(Path(applied_arrow).read_bytes(), b"incoming")

                help_value = next(value for name, value in writes if name == "Help")
                self.assertEqual(help_value, str(default))
                self.assertEqual(sum(1 for name, _value in writes if name in windows.ROLE_BY_REG), len(windows.CURSOR_ROLES))
                backup = json.loads(windows.CURSOR_BACKUP_FILE.read_text(encoding="utf-8"))
                stable_previous = Path(backup["values"]["Arrow"]["value"])
                self.assertNotEqual(stable_previous, previous)
                self.assertEqual(stable_previous.read_bytes(), b"previous")
                self.assertEqual(settings["current_scheme"], "New")
                self.assertEqual(settings["cursor_state_uncertain"], "false")
                applied_state = json.loads(windows.APPLIED_STATE_FILE.read_text(encoding="utf-8"))
                self.assertEqual(applied_state["theme"], "New")
                self.assertEqual(Path(applied_state["files"]["Arrow"]).read_bytes(), b"incoming")
                refresh.assert_called_once_with(48)
                apply_size.assert_called_once_with(48, write_cursor_key=True)

    def test_apply_failure_rolls_registry_back_before_reporting_failure(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            incoming = root / "incoming.cur"
            previous = root / "previous.cur"
            default = root / "default.cur"
            incoming.write_bytes(b"incoming")
            previous.write_bytes(b"previous")
            default.write_bytes(b"default")
            writes: list[tuple[str, object]] = []
            settings: dict[str, str] = {}
            before = {
                "saved_at": "now",
                "values": {
                    "": {"value": "Old", "type": windows.winreg.REG_SZ},
                    "Arrow": {"value": str(previous), "type": windows.winreg.REG_EXPAND_SZ},
                },
            }

            with (
                mock.patch.object(windows, "APP_DATA", root / "appdata"),
                mock.patch.object(windows, "CURSOR_BACKUP_FILE", root / "appdata" / "cursor_backup.json"),
                mock.patch.object(windows, "APPLIED_CURSOR_ROOT", root / "appdata" / "applied_cursors"),
                mock.patch.object(windows, "APPLIED_STATE_FILE", root / "appdata" / "current_applied.json"),
                mock.patch.object(windows, "current_cursor_scheme_data", return_value=before),
                mock.patch.object(windows, "default_cursor_path", return_value=default),
                mock.patch.object(windows, "get_current_cursor_size", return_value=48),
                mock.patch.object(windows, "refresh_mouse_parameters", side_effect=[RuntimeError("refresh failed"), None]),
                mock.patch.object(windows, "_apply_cursor_size_live", return_value=48),
                mock.patch.object(windows.winreg, "OpenKey", return_value=_FakeKey()),
                mock.patch.object(windows.winreg, "DeleteValue"),
                mock.patch.object(
                    windows.winreg,
                    "SetValueEx",
                    side_effect=lambda _key, name, _reserved, _kind, value: writes.append((name, value)),
                ),
                mock.patch.object(windows, "_update_setting", side_effect=lambda name, value: settings.__setitem__(name, value)),
            ):
                with self.assertRaisesRegex(RuntimeError, "refresh failed"):
                    windows.apply_cursor_scheme("Broken", {"Arrow": str(incoming)}, backup=False)

            self.assertEqual(writes[-2:], [("", "Old"), ("Arrow", str(previous))])
            self.assertNotIn("current_scheme", settings)
            self.assertEqual(settings["cursor_state_uncertain"], "false")

    def test_apply_marks_state_uncertain_when_refresh_and_rollback_both_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            incoming = root / "incoming.cur"
            default = root / "default.cur"
            incoming.write_bytes(b"incoming")
            default.write_bytes(b"default")
            settings: dict[str, str] = {}
            before = {"saved_at": "now", "values": {"": {"value": "Old", "type": windows.winreg.REG_SZ}}}

            with (
                mock.patch.object(windows, "APP_DATA", root / "appdata"),
                mock.patch.object(windows, "CURSOR_BACKUP_FILE", root / "appdata" / "cursor_backup.json"),
                mock.patch.object(windows, "APPLIED_CURSOR_ROOT", root / "appdata" / "applied_cursors"),
                mock.patch.object(windows, "APPLIED_STATE_FILE", root / "appdata" / "current_applied.json"),
                mock.patch.object(windows, "current_cursor_scheme_data", return_value=before),
                mock.patch.object(windows, "default_cursor_path", return_value=default),
                mock.patch.object(windows, "get_current_cursor_size", return_value=48),
                mock.patch.object(windows, "_apply_cursor_size_live", return_value=48),
                mock.patch.object(
                    windows,
                    "refresh_mouse_parameters",
                    side_effect=[RuntimeError("apply failed"), RuntimeError("rollback failed")],
                ),
                mock.patch.object(windows.winreg, "OpenKey", return_value=_FakeKey()),
                mock.patch.object(windows.winreg, "DeleteValue"),
                mock.patch.object(windows.winreg, "SetValueEx"),
                mock.patch.object(windows, "_update_setting", side_effect=lambda name, value: settings.__setitem__(name, value)),
                mock.patch.object(windows, "_log_error") as log_error,
            ):
                with self.assertRaisesRegex(RuntimeError, "apply failed"):
                    windows.apply_cursor_scheme("Broken", {"Arrow": str(incoming)}, backup=False)

            self.assertEqual(settings["cursor_state_uncertain"], "true")
            self.assertNotIn("current_scheme", settings)
            self.assertTrue(any(call.args[0] == "应用鼠标方案失败且回滚未完成" for call in log_error.call_args_list))

    def test_cursor_size_is_clamped_and_rounded_to_supported_steps(self) -> None:
        self.assertEqual(windows.normalize_cursor_size(None), 48)
        self.assertEqual(windows.normalize_cursor_size(True), 48)
        self.assertEqual(windows.normalize_cursor_size(1), 32)
        self.assertEqual(windows.normalize_cursor_size(70), 64)
        self.assertEqual(windows.normalize_cursor_size(999), 256)
        self.assertEqual(windows.cursor_size_level(64), 3)


if __name__ == "__main__":
    unittest.main()
