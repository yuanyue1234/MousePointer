from __future__ import annotations

import os
import io
import json
import struct
import sys
import tempfile
import threading
import time
import unittest
import zipfile
from unittest import mock
from datetime import datetime
from pathlib import Path

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from cursor_core import switching as core_switching
from cursor_core import windows as core_windows
from cursor_core.cursor_codec import parse_ani as parse_ani_bytes, parse_cur_entries
from cursor_core.cursors import cursor_kind_summary_text as core_cursor_kind_summary_text
from cursor_core.exporter import write_cursor_inf as core_write_cursor_inf
from cursor_core.exporter import write_zip_from_directory as core_write_zip_from_directory
from cursor_core.inf import parse_inf_mapping as core_parse_inf_mapping
from cursor_core.matching import map_files_to_roles as core_map_files_to_roles
from cursor_core.preview import fit_alpha_to_canvas

DEPENDENCY_SKIP_REASON = ""
try:
    from PIL import Image
    import main as backend
    from PySide6.QtCore import QPoint
    from PySide6.QtGui import QPixmap
    from PySide6.QtWidgets import QApplication, QGridLayout, QListView, QWidget
    from fluent_ui import MousePointerFluentWindow, SchemePage, close_runtime_mode, cursor_kind_badge, cursor_kind_summary, cursor_kind_summary_text, resource_filter_reason
    from cursor_preview_light import cursor_kind as light_cursor_kind
    from cursor_preview_light import file_cache_key
    from ui_pages.common import DeferredPage, SchemeLibraryWatcher
    from ui_pages.resource_page import ResourcePage
    from ui_pages.scheme_widgets import CursorPreview, DropArea, PreviewPane
    from ui_pages.switch_page import SwitchPage
except ModuleNotFoundError as exc:
    if exc.name not in {"PIL", "PySide6", "qfluentwidgets"}:
        raise
    DEPENDENCY_SKIP_REASON = f"应用 UI 依赖未安装：{exc.name}"
    cursor_kind_badge = cursor_kind_summary = cursor_kind_summary_text = light_cursor_kind = file_cache_key = None


def wait_for_editor_save(page, timeout: float = 5.0) -> None:
    page.startPendingEditorSave()
    deadline = time.monotonic() + timeout
    while page.hasPendingEditorSave() and time.monotonic() < deadline:
        QApplication.processEvents()
        time.sleep(0.01)
    QApplication.processEvents()
    if page.hasPendingEditorSave():
        raise TimeoutError("编辑器保存队列未在测试时限内完成")


class CursorCorePureTests(unittest.TestCase):
    def test_switching_excludes_resource_only_and_stale_scheme_references(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mapped = root / "Mapped"
            mapped.mkdir()
            (mapped / "arrow.cur").write_bytes(b"cursor")
            (mapped / "scheme.json").write_text(
                json.dumps({"name": "Mapped", "files": {"Arrow": "arrow.cur"}}),
                encoding="utf-8",
            )
            resource_only = root / "Resources"
            resource_only.mkdir()
            (resource_only / "extra.cur").write_bytes(b"cursor")
            (resource_only / "scheme.json").write_text(
                json.dumps({"name": "Resources", "files": {}, "extras": ["extra.cur"], "resource_only": True}),
                encoding="utf-8",
            )

            names = core_switching.available_scheme_names(root, lambda _path: 0)
            self.assertEqual(names, ["Mapped"])
            self.assertEqual(
                core_switching.pick_scheduled_scheme(
                    "Deleted",
                    all_names=names,
                    schedule_file=root / "schedule.json",
                ),
                "",
            )

    def test_installed_application_registration_writes_windows_uninstall_and_app_paths(self) -> None:
        created: list[str] = []

        class FakeKey:
            def __enter__(self):
                return self

            def __exit__(self, *_args):
                return False

        def create_key(_root, path, _reserved, _access):
            created.append(path)
            return FakeKey()

        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(core_windows.winreg, "CreateKeyEx", side_effect=create_key),
            mock.patch.object(core_windows.winreg, "SetValueEx") as set_value,
        ):
            root = Path(tmp)
            core_windows.register_installed_application(
                app_name="Mouse Pointer",
                app_version="2.5.0",
                install_root=root,
                main_exe=root / "Mouse.exe",
                uninstaller_exe=root / "Uninstall.exe",
                publisher="MousePointer",
                info_url="https://example.com/repo",
                estimated_size_bytes=4096,
            )

        self.assertIn(core_windows.UNINSTALL_REGISTRY_KEY, created)
        self.assertTrue(any(path.endswith(r"App Paths\Mouse.exe") for path in created))
        values = {call.args[1]: call.args[4] for call in set_value.call_args_list if call.args[1]}
        self.assertEqual(values["DisplayVersion"], "2.5.0")
        self.assertIn("--uninstall", values["UninstallString"])
        self.assertEqual(values["EstimatedSize"], 4)

        with mock.patch.object(core_windows, "_delete_hkcu_tree") as delete_tree:
            core_windows.unregister_installed_application("Mouse.exe")
        delete_tree.assert_any_call(core_windows.UNINSTALL_REGISTRY_KEY)
        delete_tree.assert_any_call(f"{core_windows.APP_PATHS_REGISTRY_ROOT}\\Mouse.exe")

    def test_inf_file_association_command_opens_import_mode(self) -> None:
        command = core_windows.import_inf_command(Path(r"C:\Tools\Mouse.exe"))
        self.assertIn("--import-inf", command)
        self.assertIn('"%1"', command)

    def test_inf_file_association_preserves_and_restores_previous_handler(self) -> None:
        settings: dict[str, str] = {}
        writes: list[tuple[str, str]] = []
        deleted: list[str] = []
        core_windows.configure(
            load_settings_func=lambda: settings,
            save_settings_func=lambda data: settings.update(data),
            import_inf_command_func=lambda _path: '"Mouse.exe" --import-inf "%1"',
        )
        with (
            mock.patch.object(core_windows, "read_hkcu_class_value", return_value="inffile"),
            mock.patch.object(core_windows, "default_icon_for_cursor_extension", return_value="shell32.dll,1"),
            mock.patch.object(core_windows, "write_hkcu_class_value", side_effect=lambda path, value, value_name="": writes.append((path, value))),
            mock.patch.object(core_windows, "delete_hkcu_class_tree", side_effect=deleted.append),
        ):
            core_windows.register_inf_file_association(Path("Mouse.exe"))
        self.assertEqual(settings["file_assoc_backup_inf"], "inffile")
        self.assertEqual(settings["inf_file_association_enabled"], "1")
        self.assertIn((".inf", core_windows.INF_FILE_PROG_ID), writes)
        self.assertTrue(any(path.endswith(r"shell\open\command") and "--import-inf" in value for path, value in writes))

        with (
            mock.patch.object(core_windows, "read_hkcu_class_value", return_value=core_windows.INF_FILE_PROG_ID),
            mock.patch.object(core_windows, "write_hkcu_class_value", side_effect=lambda path, value, value_name="": writes.append((path, value))),
            mock.patch.object(core_windows, "delete_hkcu_class_tree", side_effect=deleted.append),
        ):
            core_windows.unregister_inf_file_association()
        self.assertEqual(settings["inf_file_association_enabled"], "0")
        self.assertIn(core_windows.INF_FILE_PROG_ID, deleted)

    def test_core_matching_covers_ambiguous_english_and_chinese_roles(self) -> None:
        cases = {
            "hand.cur": "Hand",
            "link.cur": "Hand",
            "pointer_hand.cur": "Hand",
            "pen.cur": "NWPen",
            "手写.cur": "NWPen",
            "cross.cur": "Crosshair",
            "精确选择.cur": "Crosshair",
            "pin.cur": "Pin",
            "位置选择.cur": "Pin",
            "person.cur": "Person",
            "个人选择.cur": "Person",
        }
        for name, expected in cases.items():
            with self.subTest(name=name):
                mapping = core_map_files_to_roles([Path(name)])
                self.assertEqual(mapping.get(expected), Path(name))

    def test_core_inf_mapping_uses_strings_and_scheme_order(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cursor_dir = root / "Cursors"
            cursor_dir.mkdir()
            names = [
                "arrow.cur", "help.cur", "work.ani", "wait.ani", "cross.cur", "beam.cur",
                "pen.cur", "no.cur", "ns.cur", "we.cur", "nwse.cur", "nesw.cur",
                "all.cur", "up.cur", "hand.cur", "pin.cur", "person.cur",
            ]
            for name in names:
                (cursor_dir / name).write_bytes(b"")
            scheme_value = ",".join(f"%10%\\Cursors\\{name}" for name in names)
            (root / "theme.inf").write_text(
                f"""
[Strings]
SchemeName = "My Scheme"

[DefaultInstall]
AddReg = Scheme.Reg

[Scheme.Reg]
HKCU,"Control Panel\\Cursors\\Schemes","%SchemeName%",,"{scheme_value}"
""",
                encoding="utf-8",
            )

            mapping = core_parse_inf_mapping(root, use_filename_fallback=False)
            self.assertEqual(mapping["Arrow"].name, "arrow.cur")
            self.assertEqual(mapping["NWPen"].name, "pen.cur")
            self.assertEqual(mapping["Hand"].name, "hand.cur")
            self.assertEqual(mapping["Pin"].name, "pin.cur")
            self.assertEqual(mapping["Person"].name, "person.cur")

    def test_core_inf_decodes_ansi_and_localized_strings(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "normal.cur").write_bytes(b"")
            text = """
[Strings.0409]
NormalCursor = "normal.cur"

[Install]
HKCU,"Control Panel\\Cursors",Arrow,0x00020000,"%10%\\Cursors\\%NormalCursor%"
"""
            payload = text.encode("cp1252")
            if len(payload) % 2:
                payload += b" "
            (root / "theme.inf").write_bytes(payload)

            mapping = core_parse_inf_mapping(root, use_filename_fallback=False)
            self.assertEqual(mapping["Arrow"].name, "normal.cur")

    def test_core_inf_fallback_fills_missing_roles_and_images(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "arrow.cur").write_bytes(b"")
            (root / "wait.png").write_bytes(b"png")
            (root / "theme.inf").write_text(
                'HKCU,"Control Panel\\Cursors",Arrow,0x00020000,"arrow.cur"',
                encoding="utf-8",
            )

            mapping = core_parse_inf_mapping(root)
            self.assertEqual(mapping["Arrow"].name, "arrow.cur")
            self.assertEqual(mapping["Wait"].name, "wait.png")

    def test_core_inf_resolves_copyfiles_renamed_sources(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "source.cur").write_bytes(b"")
            (root / "theme.inf").write_text(
                """
[DefaultInstall]
CopyFiles=Scheme.Cursors
AddReg=Scheme.Registry

[Scheme.Cursors]
installed.cur,source.cur

[Scheme.Registry]
HKCU,"Control Panel\\Cursors",Arrow,0x00020000,"%10%\\Cursors\\installed.cur"
""",
                encoding="utf-8",
            )

            mapping = core_parse_inf_mapping(root, use_filename_fallback=False)
            self.assertEqual(mapping["Arrow"].name, "source.cur")

    def test_core_generated_inf_roundtrips_and_zip_contains_assets(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "package"
            assets = root / "assets"
            assets.mkdir(parents=True)
            (assets / "arrow.cur").write_bytes(b"arrow")
            (assets / "wait.ani").write_bytes(b"wait")
            files = {"Arrow": "arrow.cur", "Wait": "wait.ani"}
            core_write_cursor_inf(root / "install.inf", "测试方案", files, 64)
            inf_bytes = (root / "install.inf").read_bytes()
            self.assertTrue(inf_bytes.startswith(b"\xff\xfe"))
            self.assertNotIn(b"\r\x00\r\x00\n\x00", inf_bytes)

            mapping = core_parse_inf_mapping(root, use_filename_fallback=False)
            self.assertEqual(mapping["Arrow"].name, "arrow.cur")
            self.assertEqual(mapping["Wait"].name, "wait.ani")

            target = Path(tmp) / "scheme.zip"
            core_write_zip_from_directory(root, target)
            with zipfile.ZipFile(target) as archive:
                self.assertEqual(
                    set(archive.namelist()),
                    {"install.inf", "assets/arrow.cur", "assets/wait.ani"},
                )

    def test_core_matching_recognizes_images_and_numeric_names(self) -> None:
        mapping = core_map_files_to_roles([Path("normal.png"), Path("02-resource.webp")])
        self.assertEqual(mapping["Arrow"], Path("normal.png"))
        self.assertEqual(mapping["Help"], Path("02-resource.webp"))

    def test_core_switching_resolves_existing_input_scheme_only(self) -> None:
        names = ["Mouse Scheme 1", "Mouse Scheme 2"]
        item = {
            "zh_scheme": "Mouse Scheme 1",
            "en_scheme": "Not Existing",
            "upper_scheme": core_switching.RANDOM_SCHEME_VALUE,
        }
        self.assertEqual(core_switching.resolve_input_switch_scheme(item, "zh", all_names=names), "Mouse Scheme 1")
        self.assertEqual(core_switching.resolve_input_switch_scheme(item, "en", all_names=names), "")
        self.assertEqual(core_switching.resolve_input_switch_scheme(item, "upper", all_names=names), "")

    def test_core_switching_sequence_updates_timer_index(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            schedule_file = Path(tmp) / "schedule.json"
            schedule_file.write_text(json.dumps([{"mode": "timer", "sequential_index": 0}], ensure_ascii=False), encoding="utf-8")

            picked = core_switching.pick_scheduled_scheme(
                "顺序",
                all_names=["A", "B", "C"],
                schedule_file=schedule_file,
            )
            saved = json.loads(schedule_file.read_text(encoding="utf-8"))

            self.assertEqual(picked, "B")
            self.assertEqual(saved[0]["sequential_index"], 1)

    def test_core_switching_next_text_uses_nearest_candidate(self) -> None:
        text = core_switching.next_switch_text(
            [
                {"mode": "timer", "interval_seconds": "3600", "scheme": "Timer Scheme"},
                {"mode": "time", "time": "09:30", "scheme": "Morning Scheme"},
            ],
            {"1": "Tuesday Scheme"},
            now=datetime(2026, 7, 7, 9, 0),
        )
        self.assertEqual(text, "07-07 09:30 Morning Scheme")

    def test_schedule_state_cache_skips_unchanged_poll_reads(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            schedule_file = root / "schedule.json"
            week_file = root / "week.json"
            schedule_file.write_text('[]', encoding="utf-8")
            week_file.write_text('{}', encoding="utf-8")
            now = [10.0]
            cache = core_switching.ScheduleStateCache(
                schedule_file,
                week_file,
                min_check_interval=1.0,
                clock=lambda: now[0],
            )
            with mock.patch.object(core_switching, "load_schedule_state", wraps=core_switching.load_schedule_state) as load:
                self.assertEqual(cache.load(), ([], {}))
                now[0] = 10.5
                self.assertEqual(cache.load(), ([], {}))
                now[0] = 11.5
                self.assertEqual(cache.load(), ([], {}))
                self.assertEqual(load.call_count, 1)
                schedule_file.write_text('[{"mode":"timer"}]', encoding="utf-8")
                now[0] = 12.6
                self.assertEqual(cache.load()[0][0]["mode"], "timer")
                self.assertEqual(load.call_count, 2)

    def test_core_cursor_kind_summary_text_counts_cur_and_ani(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ["arrow.cur", "busy.ani", "preview.png"]:
                (root / name).write_bytes(b"")
            self.assertEqual(
                core_cursor_kind_summary_text(root, {"Arrow": "arrow.cur", "Wait": "busy.ani", "Preview": "preview.png"}),
                "动 1  静 1",
            )

    def test_static_cursor_preview_fills_canvas_without_distortion(self) -> None:
        image = Image.new("RGBA", (200, 200), (0, 0, 0, 0))
        image.paste((20, 40, 60, 255), (10, 20, 30, 60))
        fitted = fit_alpha_to_canvas(image, 200, 20)
        bounds = fitted.getchannel("A").getbbox()
        self.assertEqual(bounds, (60, 20, 140, 180))

        opaque = Image.new("RGBA", (200, 200), (248, 251, 255, 255))
        opaque.paste((20, 40, 60, 255), (10, 20, 30, 60))
        fitted_opaque = fit_alpha_to_canvas(opaque, 200, 20)
        self.assertEqual(fitted_opaque.getchannel("A").getbbox(), (60, 20, 140, 180))


@unittest.skipIf(bool(DEPENDENCY_SKIP_REASON), DEPENDENCY_SKIP_REASON)
class CursorMetadataTests(unittest.TestCase):
    def test_fresh_profile_does_not_claim_cursor_file_associations(self) -> None:
        with mock.patch.object(backend, "load_settings", return_value={}):
            self.assertFalse(backend.file_association_enabled())
            self.assertFalse(backend.inf_file_association_enabled())
        with mock.patch.object(backend, "load_settings", return_value={backend.CURSOR_FILE_ASSOCIATION_KEY: "1"}):
            self.assertTrue(backend.file_association_enabled())

    def test_startup_diagnostics_are_opt_in_and_never_use_the_error_log(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app_data = Path(tmp)
            diagnostics = app_data / "startup-diagnostics.md"
            error_log = app_data / "errors.md"
            with (
                mock.patch.object(backend, "APP_DATA", app_data),
                mock.patch.object(backend, "ERROR_LOG", error_log),
                mock.patch.dict(os.environ, {}, clear=False),
            ):
                os.environ.pop("MOUSEPOINTER_STARTUP_DIAGNOSTICS", None)
                backend.startup_timing_reset()
                backend.startup_timing_mark("startup.test")
                backend.startup_timing_flush()
                self.assertFalse(diagnostics.exists())
                self.assertFalse(error_log.exists())

                os.environ["MOUSEPOINTER_STARTUP_DIAGNOSTICS"] = "1"
                backend.startup_timing_flush()

            self.assertIn("startup.test", diagnostics.read_text(encoding="utf-8"))
            self.assertFalse(error_log.exists())

    def test_library_watcher_reconnects_after_atomic_manifest_replacement(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app = QApplication.instance() or QApplication([])
            library = Path(tmp) / "schemes"
            scheme = library / "watched"
            scheme.mkdir(parents=True)
            manifest = scheme / "scheme.json"
            manifest.write_text(json.dumps({"name": "One", "files": {}}), encoding="utf-8")
            watcher = SchemeLibraryWatcher(lambda: library)
            changes = []
            watcher.changed.connect(changes.append)

            def wait_for_count(count: int) -> None:
                deadline = time.monotonic() + 3.0
                while len(changes) < count and time.monotonic() < deadline:
                    app.processEvents()
                    time.sleep(0.01)
                self.assertGreaterEqual(len(changes), count)

            backend.write_json_atomic(manifest, {"name": "Two", "files": {}})
            wait_for_count(1)
            self.assertEqual(changes[-1].names, ("watched",))

            backend.write_json_atomic(manifest, {"name": "Three", "files": {}})
            wait_for_count(2)
            self.assertEqual(changes[-1].names, ("watched",))
            watcher.deleteLater()

    def test_external_package_notification_refreshes_index_without_loading_editor(self) -> None:
        window = mock.Mock()

        MousePointerFluentWindow.onExternalLibraryChanged(window, "installed-key")

        window.schemePage.refreshSchemeIndex.assert_called_once_with()
        window.schemePage.loadScheme.assert_not_called()
        window.schemeLibraryEvents.publish.assert_called_once_with("installed", "installed-key")

    def test_legacy_import_scan_skips_existing_content_before_confirmation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            root = Path(tmp)
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(root / "storage")
            existing = backend.SCHEME_LIBRARY / "existing"
            existing.mkdir(parents=True)
            (existing / "arrow.cur").write_bytes(b"same cursor")
            backend.write_json_atomic(existing / "scheme.json", {
                "name": "Existing",
                "files": {"Arrow": "arrow.cur"},
            })
            legacy = root / "MouseCursorThemes"
            duplicate = legacy / "duplicate"
            unique = legacy / "unique"
            duplicate.mkdir(parents=True)
            unique.mkdir(parents=True)
            (duplicate / "renamed.cur").write_bytes(b"same cursor")
            (unique / "arrow.cur").write_bytes(b"new cursor")
            page = SchemePage(backend)
            try:
                candidates, duplicates = page.legacyImportCandidates(legacy)
                self.assertEqual(candidates, [unique])
                self.assertEqual(duplicates, [duplicate])
            finally:
                page.previewController.close()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_automatic_apply_does_not_replace_the_scheme_being_edited(self) -> None:
        window = mock.Mock()
        window._scheduledApplyRunning = False
        window.schemePage.taskRunning = False
        started = threading.Event()
        release = threading.Event()
        finished = threading.Event()
        caller = threading.get_ident()
        workers = []

        def apply(_scheme):
            workers.append(threading.get_ident())
            started.set()
            release.wait(2)

        window.backend.apply_library_scheme.side_effect = apply
        window.scheduledApplyFinished.emit.side_effect = lambda _error: finished.set()

        MousePointerFluentWindow.applyScheduledScheme(window, "Scheduled")
        try:
            self.assertTrue(started.wait(2))
            self.assertTrue(window._scheduledApplyRunning)
            window.refreshRuntimeStatus.assert_not_called()
            MousePointerFluentWindow.applyScheduledScheme(window, "Duplicate")
        finally:
            release.set()
            self.assertTrue(finished.wait(3))
        MousePointerFluentWindow.finishScheduledApply(window, ("", None, False))

        self.assertNotEqual(workers, [caller])
        window.backend.apply_library_scheme.assert_called_once_with("Scheduled")
        window.schemePage.invalidateLiveSizeRequests.assert_called_once_with()
        window.schemePage.schemeBox.setCurrentText.assert_not_called()
        window.schemePage.loadScheme.assert_not_called()
        window.refreshRuntimeStatus.assert_called_once_with()

    def test_library_apply_uses_display_name_and_preserves_existing_restore_point(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            scheme_dir = backend.SCHEME_LIBRARY / "stable-key"
            scheme_dir.mkdir(parents=True)
            cursor = scheme_dir / "arrow.cur"
            cursor.write_bytes(b"cursor")
            backend.write_json_atomic(scheme_dir / "scheme.json", {
                "name": "用户可见名称",
                "files": {"Arrow": "arrow.cur"},
            })
            try:
                with mock.patch.object(backend, "apply_refreshed_cursor_scheme") as apply:
                    backend.apply_library_scheme("stable-key")
                apply.assert_called_once_with(
                    "用户可见名称",
                    {"Arrow": str(cursor)},
                    backup=False,
                )
            finally:
                backend.apply_storage_root(old_root)

    def test_library_apply_passes_the_saved_cursor_size_to_automatic_switches(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            scheme_dir = backend.SCHEME_LIBRARY / "sized-scheme"
            scheme_dir.mkdir(parents=True)
            cursor = scheme_dir / "arrow.cur"
            cursor.write_bytes(b"cursor")
            backend.write_json_atomic(scheme_dir / "scheme.json", {
                "name": "带尺寸方案",
                "files": {"Arrow": "arrow.cur"},
                "cursor_size_pixels": 80,
            })
            try:
                with mock.patch.object(backend, "apply_refreshed_cursor_scheme") as apply:
                    backend.apply_library_scheme("sized-scheme")
                apply.assert_called_once_with(
                    "带尺寸方案",
                    {"Arrow": str(cursor)},
                    cursor_size_pixels=80,
                    backup=False,
                )
            finally:
                backend.apply_storage_root(old_root)

    def test_live_cursor_size_updates_coalesce_and_finish_with_latest_value(self) -> None:
        first_started = threading.Event()
        release_first = threading.Event()

        class FakeBackend:
            def __init__(self):
                self.calls = []

            @staticmethod
            def size_level_to_pixels(level):
                return level * 16 + 16

            def set_system_cursor_size(self, pixels, **_options):
                self.calls.append(pixels)
                if len(self.calls) == 1:
                    first_started.set()
                    release_first.wait(2)
                return True

            @staticmethod
            def cursor_scheme_token():
                return "scheme-a"

            @staticmethod
            def log_error(_title, _error):
                raise AssertionError("unexpected size update failure")

        class Harness:
            invalidateLiveSizeRequests = SchemePage.invalidateLiveSizeRequests

        page = Harness()
        page.backend = FakeBackend()
        page.sizeLevel = 1
        page._sizeApplyLock = threading.Lock()
        page._pendingCursorSize = None
        page._sizeApplyWorkerRunning = False
        page._sizeApplyGeneration = 0
        page._sizeApplyCancel = None
        page.sizeApplyTimer = mock.Mock()
        page.cursorSizeFinished = mock.Mock()
        page.liveSizeSwitch = mock.Mock()

        SchemePage.queueLiveCursorSize(page, 32)
        SchemePage.applyCurrentCursorSize(page)
        self.assertTrue(first_started.wait(2))
        page.sizeLevel = 15
        SchemePage.queueLiveCursorSize(page, 256)
        SchemePage.applyCurrentCursorSize(page)
        release_first.set()
        deadline = time.monotonic() + 2
        while page._sizeApplyWorkerRunning and time.monotonic() < deadline:
            time.sleep(0.01)

        self.assertFalse(page._sizeApplyWorkerRunning)
        self.assertEqual(page.backend.calls, [32, 256])

    def test_scheme_rename_keeps_storage_key_and_updates_display_name(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            backend.create_scheme("stable-key")
            page = SchemePage(backend)
            try:
                page.refreshSchemes()
                with mock.patch("ui_pages.scheme_page.QInputDialog.getText", return_value=("新的显示名称", True)):
                    page.renameScheme()

                snapshot = backend.load_scheme_snapshot("stable-key")
                self.assertEqual(snapshot.name, "新的显示名称")
                self.assertEqual(snapshot.key, "stable-key")
                self.assertTrue((backend.SCHEME_LIBRARY / "stable-key").is_dir())
                self.assertFalse((backend.SCHEME_LIBRARY / "新的显示名称").exists())
                self.assertEqual(page.currentSchemeName.text(), "新的显示名称")
            finally:
                page.previewController.close()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_scheme_delete_moves_to_trash_and_undo_restores_both_pages(self) -> None:
        class FakeInfoBar:
            def __init__(self):
                self.widget = None
                self.closed = False

            def addWidget(self, widget):
                self.widget = widget

            def close(self):
                self.closed = True

        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            backend.create_scheme("recoverable")
            page = SchemePage(backend)
            info = FakeInfoBar()
            try:
                page.refreshSchemes()
                with mock.patch("ui_pages.scheme_page.InfoBar.success", return_value=info):
                    self.assertTrue(page.deleteSchemeKey("recoverable"))
                self.assertFalse((backend.SCHEME_LIBRARY / "recoverable").exists())
                self.assertIsNotNone(info.widget)

                with mock.patch.object(page, "showInfo"):
                    page.restoreDeletedScheme("recoverable", info)
                self.assertTrue((backend.SCHEME_LIBRARY / "recoverable").is_dir())
                self.assertEqual(page.schemeBox.currentText(), "recoverable")
                self.assertTrue(info.closed)
            finally:
                page.previewController.close()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_scheme_role_preview_changes_only_after_explicit_selection(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            page = SchemePage(backend)
            try:
                with mock.patch.object(page, "updateLargePreview") as update_preview:
                    page.rows["Help"].hovered.emit("Help")
                    update_preview.assert_not_called()

                    page.rows["Help"].selected.emit("Help")
                    update_preview.assert_called_once_with("Help")

                self.assertEqual(page.current_preview, "Help")
                self.assertTrue(page.rows["Help"]._selected)
                self.assertFalse(page.rows["Arrow"]._selected)
            finally:
                page.previewController.close()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_scheme_compact_tabs_keep_selected_role_across_layout_changes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            page = SchemePage(backend)
            try:
                page.resize(1200, 800)
                page.show()
                app.processEvents()
                self.assertFalse(page._compactMode)

                page.resize(800, 600)
                app.processEvents()
                app.processEvents()
                self.assertTrue(page._compactMode)
                self.assertTrue(page.leftPane.isVisible())
                self.assertFalse(page.rightPane.isVisible())

                page.selectRole("Help")
                page.compactTabs.items["preview"].click()
                app.processEvents()
                self.assertFalse(page.leftPane.isVisible())
                self.assertTrue(page.rightPane.isVisible())
                self.assertEqual(page.current_preview, "Help")

                page.rows["Arrow"].hovered.emit("Arrow")
                self.assertEqual(page.current_preview, "Help")
                page.resize(1200, 800)
                app.processEvents()
                app.processEvents()
                self.assertFalse(page._compactMode)
                self.assertTrue(page.leftPane.isVisible())
                self.assertTrue(page.rightPane.isVisible())
                self.assertGreater(page.splitter.sizes()[0], 0)
                self.assertGreater(page.splitter.sizes()[1], 0)
                self.assertTrue(page.rows["Help"]._selected)
            finally:
                page.previewController.close()
                page.hide()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_replacement_pool_expands_and_uses_count_only_title(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            page = SchemePage(backend)
            try:
                page.emptyGuide.hide()
                page.dropArea.hide()
                page.resize(1200, 800)
                page.show()
                app.processEvents()
                page.setReplacementExpanded(False)
                normal_height = page.leftWorkSplitter.sizes()[1]
                page.setReplacementExpanded(True)
                expanded_height = page.leftWorkSplitter.sizes()[1]
                self.assertGreater(expanded_height, normal_height)
                self.assertEqual(page.extraExpandButton.toolTip(), "还原替换区")

                first = Path(tmp) / "one.cur"
                second = Path(tmp) / "two.cur"
                backend.write_png_cursor(Image.new("RGBA", (16, 16), "red"), first, backend.ROLE_BY_REG["Arrow"], 16)
                backend.write_png_cursor(Image.new("RGBA", (16, 16), "blue"), second, backend.ROLE_BY_REG["Help"], 16)
                page.extraFiles = [first, second]
                page.currentSchemeName.setText("这是一个很长但不应出现在替换区标题里的方案名称")
                page.updateExtraBox()
                self.assertEqual(page.extraTitle.text(), "替换鼠标指针  2")
            finally:
                page.previewController.close()
                page.hide()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_installed_release_uses_installer_asset_and_exposes_release_notes(self) -> None:
        release = {
            "tag_name": "v2.8.0",
            "name": "Version 2.8",
            "body": "New installer support.\n\n- Fixed updates",
            "html_url": "https://example.com/releases/v2.8.0",
            "assets": [
                {"name": backend.PORTABLE_RELEASE_ASSET_NAME, "browser_download_url": "https://example.com/portable.exe", "size": 4, "digest": "sha256:" + "1" * 64},
                {"name": backend.INSTALLER_RELEASE_ASSET_NAME, "browser_download_url": "https://example.com/installer.exe", "size": 4, "digest": "sha256:" + "2" * 64},
            ],
        }
        with mock.patch.object(backend, "is_installed_application", return_value=True):
            self.assertEqual(
                backend.release_asset_for_current_app(release)["name"],
                backend.INSTALLER_RELEASE_ASSET_NAME,
            )
            with mock.patch.object(backend, "fetch_latest_release", return_value=release):
                info = backend.release_update_info("https://example.com/repo")
        self.assertTrue(info["available"])
        self.assertEqual(info["asset"]["name"], backend.INSTALLER_RELEASE_ASSET_NAME)
        self.assertEqual(info["asset"]["sha256"], "2" * 64)
        self.assertIn("Fixed updates", info["notes"])

    def test_update_download_is_verified_before_atomic_publish(self) -> None:
        class Response(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *_args):
                self.close()

        payload = b"verified executable"
        import hashlib

        with tempfile.TemporaryDirectory() as tmp:
            old_app_data = backend.APP_DATA
            backend.APP_DATA = Path(tmp)
            try:
                asset = {
                    "name": backend.INSTALLER_RELEASE_ASSET_NAME,
                    "browser_download_url": "https://example.com/update.exe",
                    "size": len(payload),
                    "sha256": hashlib.sha256(payload).hexdigest(),
                }
                with mock.patch.object(backend.urllib.request, "urlopen", return_value=Response(payload)):
                    downloaded = backend.download_release_asset(asset)
                self.assertEqual(downloaded.read_bytes(), payload)
                self.assertFalse(downloaded.with_name(downloaded.name + ".part").exists())
            finally:
                backend.APP_DATA = old_app_data

    def test_bad_update_keeps_previous_file_and_removes_partial(self) -> None:
        class Response(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *_args):
                self.close()

        with tempfile.TemporaryDirectory() as tmp:
            old_app_data = backend.APP_DATA
            backend.APP_DATA = Path(tmp)
            target = backend.APP_DATA / "updates" / backend.INSTALLER_RELEASE_ASSET_NAME
            target.parent.mkdir(parents=True)
            target.write_bytes(b"previous complete file")
            try:
                asset = {
                    "name": backend.INSTALLER_RELEASE_ASSET_NAME,
                    "browser_download_url": "https://example.com/update.exe",
                    "size": 8,
                    "sha256": "0" * 64,
                }
                with mock.patch.object(backend.urllib.request, "urlopen", return_value=Response(b"short")):
                    with self.assertRaisesRegex(RuntimeError, "下载不完整"):
                        backend.download_release_asset(asset)
                self.assertEqual(target.read_bytes(), b"previous complete file")
                self.assertFalse(target.with_name(target.name + ".part").exists())
            finally:
                backend.APP_DATA = old_app_data

    def test_installed_application_path_and_installer_build_contract(self) -> None:
        self.assertTrue(backend.is_installed_application(backend.installed_main_exe()))
        self.assertFalse(backend.is_installed_application(Path(tempfile.gettempdir()) / "Mouse.exe"))
        build_script = (Path(__file__).parents[1] / "scripts" / "build_portable.ps1").read_text(encoding="utf-8-sig")
        workflow = (Path(__file__).parents[1] / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        runtime_hook = (Path(__file__).parents[1] / "scripts" / "pyi_rth_windows_icu.py").read_text(encoding="utf-8")
        installer_script = (Path(__file__).parents[1] / "scripts" / "installer.iss").read_text(encoding="utf-8")
        self.assertIn("$installerFile", build_script)
        self.assertIn("prepare_inno_setup.ps1", build_script)
        self.assertIn("--runtime-hook", build_script)
        self.assertIn("icuuc.dll", build_script)
        self.assertIn("icudt78.dll", runtime_hook)
        self.assertIn("Compression=lzma2/max", installer_script)
        self.assertIn("{autodesktop}", installer_script)
        self.assertIn('Name: "{autodesktop}\\卸载 {#AppName}"', installer_script)
        self.assertIn("--prepare-uninstall", installer_script)
        self.assertIn("postinstall nowait skipifsilent", installer_script)
        self.assertNotIn("Check: WizardSilent", installer_script)
        self.assertIn('Type: dirifempty; Name: "{app}"', installer_script)
        self.assertIn("-PackageMode Both", workflow)
        self.assertIn("MousePointer_Installer.exe", workflow)
        self.assertIn('"draft": True', workflow)
        self.assertIn("Uploaded asset verification failed", workflow)
        self.assertNotIn('request("DELETE",', workflow)
        self.assertIn('PublicName = "MousePointer_Portable.exe"', build_script)
        self.assertIn('PublicName = "MousePointer_Installer.exe"', build_script)

    def test_installed_update_launches_installer_after_current_process_exits(self) -> None:
        old_frozen = backend.IS_FROZEN
        try:
            backend.IS_FROZEN = True
            installer = Path(tempfile.gettempdir()) / backend.INSTALLER_RELEASE_ASSET_NAME
            with (
                mock.patch.object(backend, "is_installed_application", return_value=True),
                mock.patch.object(backend.subprocess, "Popen") as popen,
            ):
                backend.launch_update_replacer(installer)
            command = popen.call_args.args[0]
            self.assertEqual(command[0], str(installer))
            self.assertIn("/SILENT", command)
            self.assertIn("/CLOSEAPPLICATIONS", command)
            self.assertIn("/RESTARTAPPLICATIONS", command)
        finally:
            backend.IS_FROZEN = old_frozen

    def test_close_to_tray_is_enabled_by_default(self) -> None:
        with mock.patch.object(backend, "load_settings", return_value={}):
            self.assertTrue(backend.close_to_tray_enabled())

    def test_desktop_folder_uses_windows_redirected_location(self) -> None:
        class FakeKey:
            def __enter__(self):
                return self

            def __exit__(self, *_args):
                return False

        redirected = str(Path(tempfile.gettempdir()) / "OneDrive" / "Desktop")
        with (
            mock.patch.object(backend.winreg, "OpenKey", return_value=FakeKey()),
            mock.patch.object(backend.winreg, "QueryValueEx", return_value=(redirected, 2)),
        ):
            self.assertEqual(backend.desktop_folder(), Path(redirected))

    def test_scheme_page_opens_newest_scheme_with_quick_picker(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            backend.apply_storage_root(storage)
            for name, order in [("Older", 10), ("Newest", 20)]:
                folder = backend.SCHEME_LIBRARY / name
                folder.mkdir(parents=True)
                Image.new("RGBA", (8, 8), (20, 40, 60, 255)).save(folder / "arrow.png")
                backend.write_json_atomic(folder / "scheme.json", {
                    "name": name,
                    "order": order,
                    "files": {"Arrow": "arrow.png"},
                })
            page = SchemePage(backend)
            try:
                page.refreshSchemes()
                self.assertEqual(page.schemeBox.currentText(), "Newest")
                self.assertEqual(list(page.schemeButtons), ["Newest", "Older"])
                self.assertTrue(all(not button.text() for button in page.schemeButtons.values()))
                self.assertGreaterEqual(page.schemeScroll.height(), 70)
                self.assertGreaterEqual(page.rightPane.minimumWidth(), 400)
                self.assertTrue(page.schemeBox.isHidden())
                self.assertEqual(page.currentSchemeName.text(), "Newest")
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_scheme_page_loading_placeholder_never_loads_as_a_scheme(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            try:
                with mock.patch.object(backend, "load_scheme_snapshot") as load_snapshot:
                    page = SchemePage(backend)
                    try:
                        load_snapshot.assert_not_called()
                        self.assertIsNone(page.currentSchemeDir())
                        self.assertEqual(page.buildDisabledReason(), "请先导入或新建一个可应用方案。")
                    finally:
                        page.previewController.close()
                        page.deleteLater()
            finally:
                backend.apply_storage_root(old_root)

    def test_resource_page_is_grid_only_and_switch_page_has_no_save_status(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            old_schedule = backend.SCHEDULE_FILE
            old_week = backend.WEEK_SCHEDULE_FILE
            storage = Path(tmp) / "storage"
            backend.apply_storage_root(storage)
            backend.SCHEDULE_FILE = storage / "schedule.json"
            backend.WEEK_SCHEDULE_FILE = storage / "week.json"
            backend.SCHEDULE_FILE.write_text("[]", encoding="utf-8")
            backend.WEEK_SCHEDULE_FILE.write_text("{}", encoding="utf-8")
            folder = backend.SCHEME_LIBRARY / "Grid Scheme"
            folder.mkdir(parents=True)
            files = {}
            for role in backend.CURSOR_ROLES:
                file_name = f"{role.file_stem}.png"
                Image.new("RGBA", (8, 8), (20, 40, 60, 255)).save(folder / file_name)
                files[role.reg_name] = file_name
            backend.write_json_atomic(folder / "scheme.json", {
                "name": "Grid Scheme",
                "files": files,
            })
            page = SchemePage(backend)
            resource = None
            switch = None
            try:
                page.refreshSchemes()
                resource = ResourcePage(
                    backend,
                    page,
                    drop_area_cls=DropArea,
                    cursor_preview_cls=CursorPreview,
                    open_file_names=lambda *_args: [],
                    existing_directory=lambda *_args: "",
                    open_url=lambda *_args: True,
                    cursor_summary_text=cursor_kind_summary_text,
                    style_summary_chip=lambda *_args: None,
                )
                resource.resize(1100, 720)
                resource.show()
                resource.render()
                deadline = time.monotonic() + 2.0
                while resource.cardModel.rowCount() < 1 and time.monotonic() < deadline:
                    QApplication.processEvents()
                self.assertIsInstance(resource.cardView, QListView)
                self.assertEqual(resource.cardModel.rowCount(), 1)
                self.assertFalse(hasattr(resource, "gridButton"))
                self.assertFalse(hasattr(resource, "cards"))
                self.assertEqual(len(resource.cardModel.records[0].paths), len(backend.CURSOR_ROLES))
                self.assertGreaterEqual(resource.resourceCardHeight(), 280)
                self.assertTrue(hasattr(resource, "previewSizeSlider"))
                switch = SwitchPage(backend, page)
                self.assertFalse(hasattr(switch, "saveStatus"))
                self.assertGreaterEqual(switch.modeSelector.height(), 48)
                self.assertGreaterEqual(switch.lightScheme.minimumHeight(), 42)
            finally:
                if switch:
                    switch.deleteLater()
                if resource:
                    resource.deleteLater()
                page.deleteLater()
                backend.SCHEDULE_FILE = old_schedule
                backend.WEEK_SCHEDULE_FILE = old_week
                backend.apply_storage_root(old_root)

    def test_deferred_page_builds_content_once(self) -> None:
        _app = QApplication.instance() or QApplication([])
        builds = []
        page = DeferredPage(lambda parent: builds.append(parent) or QWidget(parent))
        try:
            self.assertFalse(page.isLoaded())
            first = page.ensureLoaded()
            self.assertIs(first, page.ensureLoaded())
            self.assertEqual(builds, [page])
        finally:
            page.deleteLater()

    def test_import_inf_argument_path(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "theme.inf"
            path.write_text("[Version]", encoding="ascii")
            with mock.patch.object(sys, "argv", ["main.py", "--import-inf", str(path)]):
                self.assertEqual(backend.command_path("--import-inf"), path)

    def test_close_runtime_mode_exits_when_no_background_work_exists(self) -> None:
        self.assertEqual(close_runtime_mode(False, False, False), "")
        self.assertEqual(close_runtime_mode(True, False, False), "background")
        self.assertEqual(close_runtime_mode(False, True, False), "tray")
        self.assertEqual(close_runtime_mode(False, True, True), "background")

    def test_close_to_tray_hides_current_window_without_spawning_replacement(self) -> None:
        class FakeEvent:
            ignored = False

            def ignore(self):
                self.ignored = True

        tray = mock.Mock()
        window = mock.Mock()
        window.exiting = False
        window.backend.close_to_tray_enabled.return_value = True
        window.backend.hide_taskbar_icon_enabled.return_value = False
        window.scheduleStateCache.load.return_value = ([], {})
        window.trayIcon = tray
        event = FakeEvent()

        MousePointerFluentWindow.closeEvent(window, event)

        self.assertTrue(event.ignored)
        window.hide.assert_called_once_with()
        tray.show.assert_called_once_with()
        tray.showMessage.assert_called_once()
        window.backend.start_tray_process.assert_not_called()

    def test_cursor_kind_badge_only_marks_cur_and_ani(self) -> None:
        self.assertEqual(cursor_kind_badge(Path("busy.ani")), "动")
        self.assertEqual(cursor_kind_badge(Path("arrow.cur")), "静")
        self.assertEqual(cursor_kind_badge(Path("preview.png")), "")
        self.assertEqual(cursor_kind_badge(None), "")
        self.assertEqual(light_cursor_kind(Path("busy.ani")), "动")
        self.assertEqual(light_cursor_kind(Path("arrow.cur")), "静")

    def test_cursor_kind_summary_counts_scheme_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = {
                "Arrow": "arrow.cur",
                "Wait": "busy.ani",
                "Help": "help.cur",
                "Preview": "preview.png",
            }
            for file_name in files.values():
                (root / file_name).write_bytes(b"")

            self.assertEqual(cursor_kind_summary(root, files), (1, 2))
            self.assertEqual(cursor_kind_summary_text(root, files), "动 1  静 2")

    def test_preview_cache_key_changes_when_file_changes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "arrow.cur"
            path.write_bytes(b"one")
            first = file_cache_key(path, 200)
            path.write_bytes(b"three")
            second = file_cache_key(path, 200)
            self.assertNotEqual(first, second)

    def test_zero_alpha_windows_cursor_bitmap_is_made_visible(self) -> None:
        image = Image.new("RGBA", (2, 2), (10, 20, 30, 0))
        normalized = backend.normalize_cursor_bitmap_alpha(image)
        self.assertEqual(normalized.getchannel("A").getextrema(), (255, 255))
        self.assertEqual(normalized.getpixel((0, 0))[:3], (10, 20, 30))

    @unittest.skipUnless(sys.platform.startswith("win"), "Windows GDI cursor renderer")
    def test_windows_cursor_renderer_returns_nonblank_transparent_bitmap(self) -> None:
        path = backend.default_cursor_path(backend.ROLE_BY_REG["Arrow"])
        if path is None or not path.exists():
            self.skipTest("系统默认箭头文件不可用")
        image = backend.render_cursor_with_windows(path, 64)
        self.assertIsNotNone(image)
        alpha = image.getchannel("A")
        self.assertIsNotNone(alpha.getbbox())
        self.assertNotEqual(alpha.getbbox(), (0, 0, 64, 64))

    def test_live_preview_places_pointer_at_effective_hotspot_without_edge_clamping(self) -> None:
        _app = QApplication.instance() or QApplication([])
        pane = PreviewPane()
        pane.setPreview(QPixmap(100, 50), (1.0, 0.5))
        try:
            self.assertEqual(pane.previewTopLeft(QPoint(200, 100)), QPoint(101, 76))
            self.assertEqual(pane.previewTopLeft(QPoint(0, 0)), QPoint(-99, -24))
        finally:
            pane.deleteLater()

    def test_ani_frame_cache_isolated_for_same_named_sources(self) -> None:
        image = b"frame-data"
        payload = struct.pack("<HHH", 0, 2, 1) + struct.pack("<BBBBHHII", 16, 16, 0, 0, 1, 2, len(image), 22) + image
        icon = b"icon" + len(payload).to_bytes(4, "little") + payload + (b"\x00" if len(payload) % 2 else b"")
        fram = b"fram" + icon
        chunks = b"anih" + (36).to_bytes(4, "little") + struct.pack("<9I", 36, 1, 1, 0, 0, 0, 0, 6, 1)
        chunks += b"LIST" + len(fram).to_bytes(4, "little") + fram + (b"\x00" if len(fram) % 2 else b"")
        data = b"RIFF" + (len(chunks) + 4).to_bytes(4, "little") + b"ACON" + chunks
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first = root / "one" / "arrow.ani"
            second = root / "two" / "arrow.ani"
            first.parent.mkdir()
            second.parent.mkdir()
            first.write_bytes(data)
            second.write_bytes(data)
            old_work_root = backend.WORK_ROOT
            try:
                backend.WORK_ROOT = root / "cache"
                first_frames = backend.ani_frame_paths(first)
                second_frames = backend.ani_frame_paths(second)
            finally:
                backend.WORK_ROOT = old_work_root
            self.assertEqual(len(first_frames), 1)
            self.assertEqual(len(second_frames), 1)
            self.assertNotEqual(first_frames[0].parent, second_frames[0].parent)

    def test_convert_to_cursor_rewrites_every_ani_frame_hotspot(self) -> None:
        image = b"frame-data"
        frame = struct.pack("<HHH", 0, 2, 1) + struct.pack("<BBBBHHII", 32, 32, 0, 0, 1, 2, len(image), 22) + image
        icon = b"icon" + len(frame).to_bytes(4, "little") + frame + (b"\x00" if len(frame) % 2 else b"")
        fram = b"fram" + icon
        chunks = b"anih" + (36).to_bytes(4, "little") + struct.pack("<9I", 36, 1, 1, 0, 0, 0, 0, 6, 1)
        chunks += b"LIST" + len(fram).to_bytes(4, "little") + fram + (b"\x00" if len(fram) % 2 else b"")
        data = b"RIFF" + (len(chunks) + 4).to_bytes(4, "little") + b"ACON" + chunks
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "busy.ani"
            output = Path(tmp) / "saved.ani"
            source.write_bytes(data)

            backend.convert_to_cursor(source, output, backend.ROLE_BY_REG["Wait"], 32, (0.75, 0.25))

            entry = parse_cur_entries(parse_ani_bytes(output.read_bytes()).frames[0])[0]
            self.assertEqual((entry.hotspot_x, entry.hotspot_y), (23, 8))
            self.assertEqual(source.read_bytes(), data)

    def test_navigation_expands_only_for_maximized_or_fullscreen_window(self) -> None:
        class Panel:
            def __init__(self):
                self.collapsed = True

            def isCollapsed(self):
                return self.collapsed

            def collapse(self):
                self.collapsed = True

        class Navigation:
            def __init__(self):
                self.panel = Panel()

            def expand(self, _use_animation):
                self.panel.collapsed = False

        class Window:
            navigationInterface = Navigation()
            maximized = False
            fullscreen = False

            def isMaximized(self):
                return self.maximized

            def isFullScreen(self):
                return self.fullscreen

        window = Window()
        MousePointerFluentWindow.syncNavigationForWindowState(window)
        self.assertTrue(window.navigationInterface.panel.collapsed)
        window.maximized = True
        MousePointerFluentWindow.syncNavigationForWindowState(window)
        self.assertFalse(window.navigationInterface.panel.collapsed)
        window.maximized = False
        MousePointerFluentWindow.syncNavigationForWindowState(window)
        self.assertTrue(window.navigationInterface.panel.collapsed)

    def test_inf_mapping_uses_installer_role_values(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cursor_dir = root / "Cursors"
            cursor_dir.mkdir()
            for name in ["normal.cur", "write.ani", "place.cur"]:
                (cursor_dir / name).write_bytes(b"")
            (root / "theme.inf").write_text(
                """
[Strings]
NormalCursor = "normal.cur"
PenCursor = "write.ani"

[Install]
HKCU,"Control Panel\\Cursors",Arrow,0x00020000,"%10%\\Cursors\\%NormalCursor%"
HKCU,"Control Panel\\Cursors",NWPen,0x00020000,"%10%\\Cursors\\%PenCursor%"
""",
                encoding="utf-8",
            )
            (root / "extra.inf").write_text(
                """
[Install]
location = "Cursors\\place.cur"
""",
                encoding="utf-8",
            )

            mapping = backend.parse_inf_mapping(root)
            self.assertEqual(mapping["Arrow"].name, "normal.cur")
            self.assertEqual(mapping["NWPen"].name, "write.ani")
            self.assertEqual(mapping["Pin"].name, "place.cur")

    def test_inf_mapping_supports_scheme_list_order(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cursor_dir = root / "Cursors"
            cursor_dir.mkdir()
            names = [
                "arrow.cur", "help.cur", "work.ani", "wait.ani", "cross.cur", "beam.cur",
                "pen.cur", "no.cur", "ns.cur", "we.cur", "nwse.cur", "nesw.cur",
                "all.cur", "up.cur", "hand.cur", "pin.cur", "person.cur",
            ]
            for name in names:
                (cursor_dir / name).write_bytes(b"")
            scheme_value = ",".join(f"%10%\\Cursors\\{name}" for name in names)
            (root / "theme.inf").write_text(
                f"""
[DefaultInstall]
AddReg = Scheme.Reg

[Scheme.Reg]
HKCU,"Control Panel\\Cursors\\Schemes","My Scheme",,"{scheme_value}"
""",
                encoding="utf-8",
            )

            mapping = backend.parse_inf_mapping(root, use_filename_fallback=False)
            self.assertEqual(mapping["Arrow"].name, "arrow.cur")
            self.assertEqual(mapping["NWPen"].name, "pen.cur")
            self.assertEqual(mapping["Pin"].name, "pin.cur")
            self.assertEqual(mapping["Person"].name, "person.cur")

    def test_inf_mapping_can_disable_filename_fallback(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "arrow.cur").write_bytes(b"")
            self.assertEqual(backend.parse_inf_mapping(root, use_filename_fallback=False), {})

    def test_resource_filter_excludes_documents_and_large_images(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pdf = root / "readme.pdf"
            png = root / "large.png"
            cur = root / "large.cur"
            pdf.write_bytes(b"%PDF")
            png.write_bytes(b"0" * (1024 * 1024 + 1))
            cur.write_bytes(b"0" * (1024 * 1024 + 1))

            self.assertIn("文档", resource_filter_reason(pdf))
            self.assertIn("1MB", resource_filter_reason(png))
            self.assertEqual(resource_filter_reason(cur), "")

    def test_no_inf_import_uses_filename_mapping_and_keeps_unmatched_resources(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            package = Path(tmp) / "package"
            package.mkdir()
            (package / "preview.png").write_bytes(b"png")
            (package / "arrow.cur").write_bytes(b"cur")
            (package / "manual.pdf").write_bytes(b"%PDF")
            backend.apply_storage_root(storage)
            page = SchemePage(backend)
            try:
                page.beginImportBatch()
                name = page.importRootAsScheme(package, "Loose Assets", package, duplicate_policy="copy")
                scheme_dir, data = backend.scheme_manifest_data(name)
                self.assertFalse(data.get("resource_only", False))
                self.assertTrue(data.get("files", {}).get("Arrow", "").startswith("assets/"))
                self.assertEqual((scheme_dir / data["files"]["Arrow"]).read_bytes(), b"cur")
                self.assertEqual(len(data.get("extras", [])), 1)
                self.assertTrue(data["extras"][0].startswith("extras/"))
                self.assertEqual((scheme_dir / data["extras"][0]).read_bytes(), b"png")
                self.assertNotIn("extras/arrow.cur", data.get("extras", []))
                self.assertTrue(any("manual.pdf" in item for item in page.importFiltered))
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_multi_scheme_import_keeps_sibling_resources_separate(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            package = Path(tmp) / "package"
            first = package / "First"
            second = package / "Second"
            first.mkdir(parents=True)
            second.mkdir(parents=True)
            (first / "arrow.cur").write_bytes(b"cur")
            (first / "preview-first.png").write_bytes(b"png")
            (second / "help.cur").write_bytes(b"cur")
            (second / "preview-second.png").write_bytes(b"png")
            backend.apply_storage_root(storage)
            page = SchemePage(backend)
            try:
                page.beginImportBatch()
                self.assertEqual(set(page.importPackagePath(package, notify=False)), {"First", "Second"})
                first_dir, first_data = backend.scheme_manifest_data("First")
                second_dir, second_data = backend.scheme_manifest_data("Second")
                self.assertEqual(len(first_data.get("extras", [])), 1)
                self.assertEqual(len(second_data.get("extras", [])), 1)
                self.assertEqual((first_dir / first_data["extras"][0]).read_bytes(), b"png")
                self.assertEqual((second_dir / second_data["extras"][0]).read_bytes(), b"png")
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_input_switch_only_resolves_configured_existing_scheme(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            old_library = backend.SCHEME_LIBRARY
            backend.SCHEME_LIBRARY = Path(tmp)
            for name in ["Mouse Scheme 1", "Mouse Scheme 2"]:
                scheme_dir = backend.SCHEME_LIBRARY / name
                scheme_dir.mkdir(parents=True)
                (scheme_dir / "arrow.cur").write_bytes(b"cursor")
                (scheme_dir / "scheme.json").write_text(
                    json.dumps({"name": name, "files": {"Arrow": "arrow.cur"}}),
                    encoding="utf-8",
                )
            try:
                item = {
                    "mode": "input",
                    "zh_scheme": "Mouse Scheme 1",
                    "en_scheme": "Not Existing",
                    "upper_scheme": backend.RANDOM_SCHEME_VALUE,
                }
                self.assertEqual(backend.resolve_input_switch_scheme(item, "zh"), "Mouse Scheme 1")
                self.assertEqual(backend.resolve_input_switch_scheme(item, "en"), "")
                self.assertEqual(backend.resolve_input_switch_scheme(item, "upper"), "")
            finally:
                backend.SCHEME_LIBRARY = old_library

    def test_archive_validation_rejects_unsafe_members(self) -> None:
        with self.assertRaises(RuntimeError):
            backend.validate_archive_members([("../evil.cur", 1, False)])
        with self.assertRaises(RuntimeError):
            backend.validate_archive_members([("secret.cur", 1, True)])

    def test_resource_only_schemes_are_visible_in_editor_but_not_switch_lists(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            backend.apply_storage_root(storage)
            scheme = backend.SCHEME_LIBRARY / "Resource Only"
            extras = scheme / "extras"
            extras.mkdir(parents=True)
            backend.write_png_cursor(Image.new("RGBA", (16, 16), "blue"), extras / "arrow.cur", backend.ROLE_BY_REG["Arrow"], 16)
            backend.write_json_atomic(scheme / "scheme.json", {
                "name": "Resource Only",
                "files": {},
                "extras": ["extras/arrow.cur"],
                "resource_only": True,
            })
            page = SchemePage(backend)
            try:
                self.assertNotIn("Resource Only", page.schemeNames())
                self.assertIn("Resource Only", page.schemeNames(include_resource_only=True))
                page.refreshSchemes()
                self.assertGreaterEqual(page.schemeBox.findText("Resource Only"), 0)
                page.schemeBox.setCurrentText("Resource Only")
                page.loadScheme("Resource Only")
                self.assertEqual([path.name for path in page.extraFiles], ["arrow.cur"])
                page.applyFileToRole("Arrow", page.extraFiles[0])
                wait_for_editor_save(page)
                _scheme_dir, manifest = backend.scheme_manifest_data("Resource Only")
                self.assertTrue(manifest["files"]["Arrow"].startswith("assets/"))
                self.assertTrue(manifest["files"]["Arrow"].endswith(".cur"))
                self.assertFalse(manifest.get("resource_only", False))
                self.assertIn("Resource Only", page.schemeNames())
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_scheme_picker_replacement_preserves_displaced_cursor(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            source_dir = Path(tmp) / "source"
            source_dir.mkdir()
            old_cursor = source_dir / "old.cur"
            incoming = source_dir / "incoming.cur"
            old_cursor.write_bytes(b"old cursor")
            backend.write_png_cursor(Image.new("RGBA", (16, 16), "red"), incoming, backend.ROLE_BY_REG["Arrow"], 16)
            backend.apply_storage_root(storage)
            page = SchemePage(backend, open_file_name=lambda *_args: str(incoming))
            try:
                page.selected = {"Arrow": old_cursor}
                page.extraFiles = [incoming]
                page.hotspots = {"Arrow": (0.8, 0.9)}
                with (
                    mock.patch.object(page.rows["Arrow"], "setPath") as set_path,
                    mock.patch.object(page, "updateExtraBox"),
                    mock.patch.object(page, "updateLargePreview"),
                    mock.patch.object(page, "autoSaveCurrentScheme") as auto_save,
                ):
                    page.pickFileForRole("Arrow")

                self.assertEqual(page.selected["Arrow"], incoming)
                self.assertEqual(page.extraFiles, [old_cursor])
                self.assertNotIn("Arrow", page.hotspots)
                set_path.assert_called_once_with(incoming)
                auto_save.assert_called_once_with()
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_editor_undo_redo_restores_role_pool_and_hotspot_together(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            old_cursor = Path(tmp) / "old.cur"
            incoming = Path(tmp) / "incoming.cur"
            backend.write_png_cursor(Image.new("RGBA", (16, 16), "red"), old_cursor, backend.ROLE_BY_REG["Arrow"], 16)
            backend.write_png_cursor(Image.new("RGBA", (16, 16), "blue"), incoming, backend.ROLE_BY_REG["Arrow"], 16)
            page = SchemePage(backend)
            try:
                page.selected = {"Arrow": old_cursor}
                page.extraFiles = [incoming]
                page.hotspots = {"Arrow": (0.75, 0.25)}
                page.rows["Arrow"].setPath(old_cursor)
                with mock.patch.object(page, "autoSaveCurrentScheme") as auto_save:
                    self.assertTrue(page.applyFileToRole("Arrow", incoming))
                    self.assertEqual(page.selected["Arrow"], incoming)
                    self.assertEqual(page.extraFiles, [old_cursor])
                    self.assertNotIn("Arrow", page.hotspots)
                    self.assertTrue(page.undoButton.isEnabled())

                    page.undoEditorChange()
                    self.assertEqual(page.selected["Arrow"], old_cursor)
                    self.assertEqual(page.extraFiles, [incoming])
                    self.assertEqual(page.hotspots["Arrow"], (0.75, 0.25))
                    self.assertTrue(page.redoButton.isEnabled())

                    page.redoEditorChange()
                    self.assertEqual(page.selected["Arrow"], incoming)
                    self.assertEqual(page.extraFiles, [old_cursor])
                    self.assertNotIn("Arrow", page.hotspots)
                    self.assertEqual(auto_save.call_count, 3)
            finally:
                page.previewController.close()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_clear_replacement_pool_can_be_undone(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            backend.apply_storage_root(Path(tmp) / "storage")
            first = Path(tmp) / "first.cur"
            second = Path(tmp) / "second.cur"
            first.write_bytes(b"first")
            second.write_bytes(b"second")
            page = SchemePage(backend)
            try:
                page.extraFiles = [first, second]
                with mock.patch.object(page, "autoSaveCurrentScheme"):
                    page.clearExtraResources()
                    self.assertEqual(page.extraFiles, [])
                    page.undoEditorChange()
                self.assertEqual(page.extraFiles, [first, second])
            finally:
                page.previewController.close()
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_scheme_replacement_rejects_filtered_file_without_mutation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            old_cursor = Path(tmp) / "old.cur"
            invalid = Path(tmp) / "notes.pdf"
            old_cursor.write_bytes(b"old cursor")
            invalid.write_bytes(b"not a cursor")
            backend.apply_storage_root(storage)
            page = SchemePage(backend)
            try:
                page.selected = {"Arrow": old_cursor}
                page.extraFiles = []
                page.hotspots = {"Arrow": (0.2, 0.3)}
                with mock.patch.object(page, "autoSaveCurrentScheme") as auto_save:
                    page.applyFileToRole("Arrow", invalid)

                self.assertEqual(page.selected, {"Arrow": old_cursor})
                self.assertEqual(page.extraFiles, [])
                self.assertEqual(page.hotspots, {"Arrow": (0.2, 0.3)})
                self.assertIn("文档", page.status.text())
                auto_save.assert_not_called()
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_scheme_replacement_persists_old_cursor_as_extra_without_touching_sources(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            source_dir = Path(tmp) / "source"
            source_dir.mkdir()
            incoming = source_dir / "incoming.cur"
            backend.write_png_cursor(Image.new("RGBA", (16, 16), "green"), incoming, backend.ROLE_BY_REG["Arrow"], 16)
            incoming_bytes = incoming.read_bytes()
            backend.apply_storage_root(storage)
            scheme_dir = backend.SCHEME_LIBRARY / "Replacement Test"
            scheme_dir.mkdir(parents=True)
            old_cursor = scheme_dir / "old.cur"
            old_bytes = b"old cursor bytes"
            old_cursor.write_bytes(old_bytes)
            backend.write_json_atomic(scheme_dir / "scheme.json", {
                "name": "Replacement Test",
                "files": {"Arrow": "old.cur"},
                "hotspots": {"Arrow": [0.8, 0.9]},
            })
            page = SchemePage(backend)
            try:
                page.refreshSchemes()
                self.assertEqual(page.schemeBox.currentText(), "Replacement Test")
                with (
                    mock.patch.object(page, "updateExtraBox"),
                    mock.patch.object(page, "updateLargePreview"),
                    mock.patch.object(page, "updateFirstRunState"),
                    mock.patch.object(page, "syncSchemePicker"),
                ):
                    page.applyFileToRole("Arrow", incoming)
                    wait_for_editor_save(page)

                self.assertEqual(page.selected["Arrow"].read_bytes(), incoming_bytes, page.status.text())
                self.assertNotIn("失败", page.status.text(), page.status.text())
                self.assertEqual(page.selected["Arrow"].parent, scheme_dir / "assets")
                saved_dir, manifest = backend.scheme_manifest_data("Replacement Test")
                self.assertEqual((saved_dir / manifest["files"]["Arrow"]).read_bytes(), incoming_bytes)
                self.assertEqual(len(manifest.get("extras", [])), 1)
                self.assertEqual((saved_dir / manifest["extras"][0]).read_bytes(), old_bytes)
                self.assertNotIn("Arrow", manifest.get("hotspots", {}))
                self.assertEqual(incoming.read_bytes(), incoming_bytes)
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_image_source_is_preserved_and_reused_for_later_size_changes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            _app = QApplication.instance() or QApplication([])
            old_root = backend.SCHEME_LIBRARY.parent
            storage = Path(tmp) / "storage"
            source = Path(tmp) / "arrow.png"
            Image.new("RGBA", (23, 31), (10, 120, 230, 255)).save(source)
            source_bytes = source.read_bytes()
            backend.apply_storage_root(storage)
            scheme_dir = backend.SCHEME_LIBRARY / "Image Source"
            scheme_dir.mkdir(parents=True)
            backend.write_json_atomic(scheme_dir / "scheme.json", {
                "name": "Image Source",
                "files": {},
                "extras": [],
                "resource_only": True,
            })
            page = SchemePage(backend)
            try:
                page.refreshSchemes()
                with (
                    mock.patch.object(page, "updateExtraBox"),
                    mock.patch.object(page, "updateLargePreview"),
                    mock.patch.object(page, "updateFirstRunState"),
                    mock.patch.object(page, "syncSchemePicker"),
                ):
                    page.applyFileToRole("Arrow", source)
                    wait_for_editor_save(page)
                    first_snapshot = backend.load_scheme_snapshot("Image Source")
                    first_generated = first_snapshot.files["Arrow"]
                    first_source = first_snapshot.source_files[first_generated]
                    page.sizeLevel = 7
                    page.autoSaveCurrentScheme()
                    wait_for_editor_save(page)

                second_snapshot = backend.load_scheme_snapshot("Image Source")
                second_generated = second_snapshot.files["Arrow"]
                self.assertNotEqual(first_generated, second_generated)
                self.assertEqual(
                    (second_snapshot.scheme_dir / second_snapshot.source_files[second_generated]).read_bytes(),
                    source_bytes,
                )
                self.assertEqual((first_snapshot.scheme_dir / first_source).read_bytes(), source_bytes)
                self.assertEqual(source.read_bytes(), source_bytes)
                self.assertEqual(second_snapshot.revision, 2)
            finally:
                page.deleteLater()
                backend.apply_storage_root(old_root)

    def test_frozen_pyinstaller_lookup_uses_extracted_runtime_only(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            runtime = Path(tmp) / "python"
            runtime.mkdir()
            python = runtime / "python.exe"
            python.write_bytes(b"")
            old_frozen = backend.IS_FROZEN
            try:
                backend.IS_FROZEN = True
                completed = subprocess_result = type("Result", (), {"returncode": 0})()
                with mock.patch.object(backend, "ensure_python_runtime", return_value=runtime), \
                    mock.patch.object(backend.subprocess, "run", return_value=completed) as run:
                    self.assertEqual(backend.find_python_with_pyinstaller(), str(python))
                    self.assertEqual(Path(run.call_args.args[0][0]), python)
            finally:
                backend.IS_FROZEN = old_frozen

    def test_generated_installer_embeds_inf_without_tkinter_dependency(self) -> None:
        source = backend.installer_source("Test Scheme", {"Arrow": "arrow.cur"}, 64, "install.inf")
        self.assertIn('INF_FILE_NAME = "install.inf"', source)
        self.assertIn("from cursor_core.package_installer import PackageApplyError, install_cursor_package", source)
        self.assertIn('register_only = "--register-only" in sys.argv', source)
        self.assertIn("apply_scheme=not register_only", source)
        self.assertNotIn("MouseCursorThemes", source)
        self.assertNotIn("winreg", source)
        self.assertNotIn("tkinter", source)


if __name__ == "__main__":
    unittest.main()
