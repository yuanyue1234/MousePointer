from __future__ import annotations

import json
import os
import socket
import sys
import threading
import time
from datetime import datetime
from pathlib import Path

from PySide6.QtCore import Qt, QEvent, Signal, QObject, QTimer
from PySide6.QtGui import QIcon
from PySide6.QtWidgets import (
    QApplication,
    QMenu,
    QMessageBox,
    QSystemTrayIcon,
)
from qfluentwidgets import (
    FluentIcon as FIF,
    FluentWindow,
    InfoBadge,
    InfoBadgePosition,
    NavigationItemPosition,
    Theme,
    setTheme,
    setThemeColor,
)

from ui_pages.common import DeferredPage, SchemeLibraryEvents, SchemeLibraryWatcher
from ui_pages.i18n import apply_widget_language, set_translated_text, tr_text, ui_english_enabled
from ui_pages.io_helpers import (
    existing_directory,
    open_file_name,
    open_file_names,
    open_path_no_console,
    open_url_no_console,
    resource_filter_reason,
    save_file_name,
)
from ui_pages.popup_style import apply_popup_layer_style, style_popup_menu
from ui_pages.preview_controller import PreviewController
from ui_pages.resource_page import ResourcePage
from ui_pages.scheme_page import SchemePage
from ui_pages.scheme_widgets import (
    CursorPreview,
    CursorPreviewWindow,
    DropArea,
    cursor_kind_badge,
    cursor_kind_summary,
    cursor_kind_summary_text,
    style_summary_chip,
)
from ui_pages.settings_page import SettingsPage
from ui_pages.switch_page import SwitchPage
from ui_pages.time_pages import SchedulePage, TimerPage
from ui_pages.week_page import WeekPage


def close_runtime_mode(has_automation: bool, close_to_tray: bool, hide_taskbar_icon: bool) -> str:
    if not has_automation and not close_to_tray:
        return ""
    if close_to_tray and not hide_taskbar_icon:
        return "tray"
    return "background"


class GuiCommandBridge(QObject):
    showRequested = Signal()
    importInfRequested = Signal(str)
    libraryChanged = Signal(str)


class MousePointerFluentWindow(FluentWindow):
    updateInfoReady = Signal(object)
    scheduledApplyFinished = Signal(object)

    def __init__(self, backend, start_hidden: bool = False):
        super().__init__()
        self.backend = backend
        self.exiting = False
        self.forceExitRequested = False
        self.saveCloseStartedAt = 0.0
        self.start_hidden = start_hidden
        self.trayIcon: QSystemTrayIcon | None = None
        self.commandSocket = None
        self.commandStop = threading.Event()
        self.lastScheduleKey = ""
        self.lastTimerAt = 0.0
        self.timerScheduleIndex = 0
        self._scheduledApplyRunning = False
        self._scheduledRetryAt = 0.0
        self.scheduledApplyFinished.connect(self.finishScheduledApply)
        self.availableUpdateInfo: dict | None = None
        self.updateBadge = None
        self.updateCheckStarted = False
        self.updateInfoReady.connect(self.setAvailableUpdate)
        self.setWindowTitle(backend.APP_NAME)
        icon_path = backend.resource_path("icon终.png")
        if icon_path.exists():
            self.setWindowIcon(QIcon(str(icon_path)))
        screen = QApplication.primaryScreen()
        available = screen.availableGeometry() if screen else None
        if available:
            min_w = max(560, min(980, available.width() - 24))
            min_h = max(360, min(640, available.height() - 24))
            self.setMinimumSize(min_w, min_h)
            self.resize(max(min_w, min(1320, int(available.width() * 0.92))), max(min_h, min(820, int(available.height() * 0.88))))
        else:
            self.resize(1180, 760)
            self.setMinimumSize(720, 540)
        setTheme(Theme.LIGHT)
        setThemeColor("#4f8cff")
        app = QApplication.instance()
        if app:
            apply_popup_layer_style(app, force=True)
        try:
            self.setMicaEffectEnabled(True)
        except Exception:
            pass

        self.schemeLibraryEvents = SchemeLibraryEvents(self)
        self.schemeLibraryWatcher = SchemeLibraryWatcher(lambda: backend.SCHEME_LIBRARY, self)
        self.previewController = PreviewController(self)
        app = QApplication.instance()
        if app:
            app.aboutToQuit.connect(self.previewController.close)
        self.schemePage = SchemePage(
            backend,
            self,
            library_events=self.schemeLibraryEvents,
            preview_controller=self.previewController,
            open_path=open_path_no_console,
            open_url=open_url_no_console,
            open_file_name=open_file_name,
            open_file_names=open_file_names,
            existing_directory=existing_directory,
            save_file_name=save_file_name,
            resource_filter_reason=resource_filter_reason,
            ui_english_enabled=ui_english_enabled,
            tr_text=tr_text,
            set_translated_text=set_translated_text,
        )
        self.resourcePage = ResourcePage(
            backend,
            self.schemePage,
            self,
            library_events=self.schemeLibraryEvents,
            preview_controller=self.previewController,
            drop_area_cls=DropArea,
            cursor_preview_cls=CursorPreview,
            open_file_names=open_file_names,
            existing_directory=existing_directory,
            open_url=open_url_no_console,
            cursor_summary_text=cursor_kind_summary_text,
            style_summary_chip=style_summary_chip,
        )
        self.switchPage = DeferredPage(self.buildSwitchPage, self)
        self.settingsPage = DeferredPage(self.buildSettingsPage, self)
        self.schemeLibraryEvents.changed.connect(self.onSchemeLibraryChanged)
        self.schemeLibraryEvents.changed.connect(self.schemeLibraryWatcher.acceptCurrentState)
        self.schemeLibraryWatcher.changed.connect(self.onExternalFilesystemChange)

        self.schemePage.setObjectName("schemePage")
        self.resourcePage.setObjectName("resourcePage")
        self.switchPage.setObjectName("switchPage")
        self.settingsPage.setObjectName("settingsPage")

        english = ui_english_enabled(backend)
        self.addSubInterface(self.schemePage, FIF.BRUSH, tr_text("鼠标方案", english))
        self.addSubInterface(self.resourcePage, FIF.FOLDER, tr_text("资源库", english))
        self.addSubInterface(self.switchPage, FIF.DATE_TIME, tr_text("方案切换", english))
        self.addSubInterface(self.settingsPage, FIF.SETTING, tr_text("设置", english), NavigationItemPosition.BOTTOM)
        self.navigationInterface.setAcrylicEnabled(False)
        nav_width = 132 if self.minimumWidth() < 700 else (156 if self.minimumWidth() < 900 else 188)
        self.navigationInterface.setExpandWidth(nav_width)
        self.applyLanguage()
        self.scheduleStateCache = backend.ScheduleStateCache(
            backend.SCHEDULE_FILE,
            backend.WEEK_SCHEDULE_FILE,
            log_error=backend.log_error,
        )
        self.scheduleTimer = QTimer(self)
        self.scheduleTimer.timeout.connect(self.checkScheduledSwitch)
        self.scheduleTimer.start(10000)
        self.startupLoaded = False

    def buildSwitchPage(self, parent) -> SwitchPage:
        page = SwitchPage(self.backend, self.schemePage, parent)
        apply_widget_language(page, ui_english_enabled(self.backend))
        page.refreshSchemeBoxes()
        return page

    def buildSettingsPage(self, parent) -> SettingsPage:
        page = SettingsPage(
            self.backend,
            parent,
            existing_directory=existing_directory,
            open_path=open_path_no_console,
            open_url=open_url_no_console,
            translate_text=tr_text,
            english_enabled=ui_english_enabled,
        )
        apply_widget_language(page, ui_english_enabled(self.backend))
        if self.availableUpdateInfo:
            page.setUpdateInfo(self.availableUpdateInfo)
        return page

    def syncNavigationForWindowState(self) -> None:
        panel = self.navigationInterface.panel
        should_expand = self.isMaximized() or self.isFullScreen()
        if should_expand and panel.isCollapsed():
            self.navigationInterface.expand(False)
        elif not should_expand and not panel.isCollapsed():
            panel.collapse()

    def showEvent(self, event):
        super().showEvent(event)
        QTimer.singleShot(0, self.syncNavigationForWindowState)

    def changeEvent(self, event):
        super().changeEvent(event)
        if event.type() == QEvent.WindowStateChange:
            QTimer.singleShot(0, self.syncNavigationForWindowState)

    def centerOnScreen(self):
        screen = QApplication.screenAt(self.cursor().pos()) or QApplication.primaryScreen()
        if not screen:
            return
        available = screen.availableGeometry()
        frame = self.frameGeometry()
        frame.moveCenter(available.center())
        x = max(available.left(), min(frame.left(), available.right() - frame.width() + 1))
        y = max(available.top(), min(frame.top(), available.bottom() - frame.height() + 1))
        self.move(x, y)

    def finishStartupLoad(self):
        if self.startupLoaded:
            return
        self.startupLoaded = True
        self.backend.startup_timing_mark("startup.begin_deferred_load")
        self.schemePage.refreshSchemes()
        self.checkScheduledSwitch()
        self.backend.startup_timing_mark("startup.deferred_load_complete")
        self.backend.startup_timing_flush()
        QTimer.singleShot(1600, self.checkForUpdatesInBackground)

    def checkForUpdatesInBackground(self) -> None:
        if self.updateCheckStarted or not self.backend.is_installed_application():
            return
        self.updateCheckStarted = True

        def target():
            try:
                info = self.backend.release_update_info()
                if info.get("available"):
                    self.updateInfoReady.emit(info)
            except Exception as exc:
                self.backend.log_error_once("last_automatic_update_error", "自动检测更新失败", exc)

        threading.Thread(target=target, daemon=True).start()

    def setAvailableUpdate(self, info: dict) -> None:
        if not info or not info.get("available"):
            return
        self.availableUpdateInfo = dict(info)
        item = self.navigationInterface.widget("settingsPage")
        if item and self.updateBadge is None:
            self.updateBadge = InfoBadge.error(
                "!",
                parent=item.parentWidget(),
                target=item,
                position=InfoBadgePosition.NAVIGATION_ITEM,
            )
            item.setToolTip(f"发现新版本 {info.get('tag', '')}")
        self.settingsPage.callIfLoaded("setUpdateInfo", self.availableUpdateInfo)

    def askDesktopShortcutOnFirstLaunch(self):
        data = self.backend.load_settings()
        if data.get("desktop_shortcut_prompted") == "1":
            return
        shortcut = self.backend.desktop_folder() / f"{self.backend.APP_NAME}.lnk"
        if shortcut.exists():
            data["desktop_shortcut_prompted"] = "1"
            self.backend.save_settings(data)
            return
        english = ui_english_enabled(self.backend)
        title = tr_text("创建快捷方式", english)
        text = f"{tr_text('是否在桌面添加快捷方式？', english)}\n\n{tr_text('后续也可以在设置里添加桌面快捷方式。', english)}"
        result = QMessageBox.question(
            self,
            title,
            text,
            QMessageBox.StandardButton.Yes | QMessageBox.StandardButton.No,
            QMessageBox.StandardButton.Yes,
        )
        data["desktop_shortcut_prompted"] = "1"
        self.backend.save_settings(data)
        if result != QMessageBox.StandardButton.Yes:
            return
        try:
            path = self.backend.create_desktop_app_shortcut()
            InfoBar.success(title=title, content=f"{tr_text('快捷方式已创建', english)}：{path}", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self)
        except Exception as exc:
            self.backend.log_error("创建桌面快捷方式失败", exc)
            InfoBar.error(title=title, content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self)

    def applyLanguage(self):
        english = ui_english_enabled(self.backend)
        self.setWindowTitle(tr_text(self.backend.APP_NAME, english))
        apply_widget_language(self, english)
        self.refreshNavigationText(english)
        self.schemePage.updateExtraBox()
        self.schemePage.updateLargePreview(self.schemePage.current_preview)
        self.settingsPage.callIfLoaded("refreshStartupStatus")
        self.schemePage.updateRuntimeInfo()
        self.refreshTrayMenu()

    def refreshNavigationText(self, english: bool):
        for route_key, text in [
            ("schemePage", "鼠标方案"),
            ("resourcePage", "资源库"),
            ("switchPage", "方案切换"),
            ("settingsPage", "设置"),
        ]:
            try:
                item = self.navigationInterface.widget(route_key)
                if item:
                    item.setText(tr_text(text, english))
            except Exception:
                pass

    def syncTrayIconVisibility(self):
        if not self.trayIcon:
            return
        if self.backend.hide_taskbar_icon_enabled():
            self.trayIcon.hide()
        else:
            self.trayIcon.show()

    def refreshRuntimeStatus(self):
        self.refreshTrayMenu()

    def applyScheduledScheme(self, scheme: str, *, last_key: str | None = None, timer_applied: bool = False):
        if not scheme or self._scheduledApplyRunning or self.schemePage.taskRunning:
            return
        self.schemePage.invalidateLiveSizeRequests()
        self._scheduledApplyRunning = True

        def work():
            error = ""
            try:
                self.backend.apply_library_scheme(scheme)
            except Exception as exc:
                error = str(exc)
                self.backend.log_error("Fluent 后台切换失败", exc)
            self.scheduledApplyFinished.emit((error, last_key, timer_applied))

        threading.Thread(target=work, name="scheduled-cursor-apply", daemon=False).start()

    def finishScheduledApply(self, result) -> None:
        error, last_key, timer_applied = result
        self._scheduledApplyRunning = False
        if error:
            self._scheduledRetryAt = time.monotonic() + 5
            self.schemePage.showWarn("自动切换失败", str(error))
        else:
            self._scheduledRetryAt = 0.0
            if last_key is not None:
                self.lastScheduleKey = last_key
            if timer_applied:
                self.lastTimerAt = time.monotonic()
                self.timerScheduleIndex += 1
        self.refreshRuntimeStatus()

    def createTrayIcon(self):
        if self.trayIcon is not None:
            return
        icon = self.windowIcon()
        self.trayIcon = QSystemTrayIcon(icon, self)
        self.refreshTrayMenu()
        self.trayIcon.activated.connect(self.onTrayActivated)
        if not self.backend.hide_taskbar_icon_enabled():
            self.trayIcon.show()

    def refreshTrayMenu(self):
        if not self.trayIcon:
            return
        english = ui_english_enabled(self.backend)
        menu = style_popup_menu(QMenu())
        open_action = menu.addAction("打开")
        open_action.triggered.connect(self.openFromTray)
        menu.addSeparator()
        current_action = menu.addAction(f"当前配置：{self.backend.configured_current_scheme()}")
        current_action.setEnabled(False)
        next_text = self.backend.next_switch_text(*self.backend.load_schedule_state())
        next_action = menu.addAction(f"下次切换：{next_text}")
        next_action.setEnabled(False)
        menu.addSeparator()
        hide_action = menu.addAction("隐藏任务栏")
        hide_action.triggered.connect(self.hideTrayIconNow)
        exit_action = menu.addAction("退出")
        exit_action.triggered.connect(self.exitFromTray)
        for action in menu.actions():
            action.setText(tr_text(action.text(), english))
        self.trayIcon.setContextMenu(menu)

    def onTrayActivated(self, reason):
        if reason in (QSystemTrayIcon.Trigger, QSystemTrayIcon.DoubleClick):
            self.openFromTray()

    def forceWindowVisible(self):
        self.setWindowState(self.windowState() & ~Qt.WindowMinimized)
        self.setVisible(True)
        self.showNormal()
        self.raise_()
        self.activateWindow()

    def openFromTray(self):
        self.centerOnScreen()
        self.forceWindowVisible()

    def importInfPath(self, raw_path: str) -> None:
        path = Path(raw_path).expanduser()
        if not path.exists() or path.suffix.lower() != ".inf":
            InfoBar.error(
                title="无法导入 INF",
                content="INF 文件不存在或格式不正确。",
                orient=Qt.Horizontal,
                position=InfoBarPosition.TOP_RIGHT,
                duration=4000,
                parent=self,
            )
            return
        self.forceWindowVisible()
        self.switchTo(self.schemePage)
        self.schemePage.importPackagesAsync([path.parent], title="正在导入 INF 方案")

    def startCommandServer(self, bridge: GuiCommandBridge):
        token = os.urandom(16).hex()
        listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.bind(("127.0.0.1", 0))
        listener.listen(5)
        listener.settimeout(0.5)
        self.commandSocket = listener
        self.commandStop.clear()
        self.backend.write_gui_command_state(listener.getsockname()[1], token)

        def loop():
            while not self.commandStop.is_set():
                try:
                    conn, _addr = listener.accept()
                except socket.timeout:
                    continue
                except OSError:
                    break
                with conn:
                    try:
                        payload = json.loads(conn.recv(2048).decode("utf-8", "ignore"))
                    except Exception:
                        continue
                    if payload.get("token") != token:
                        continue
                    if payload.get("command") == "show":
                        bridge.showRequested.emit()
                    elif payload.get("command") == "import_inf":
                        bridge.importInfRequested.emit(str(payload.get("path") or ""))
                    elif payload.get("command") == "library_changed":
                        bridge.libraryChanged.emit(str(payload.get("path") or ""))

        threading.Thread(target=loop, daemon=True).start()

    def stopCommandServer(self):
        self.commandStop.set()
        if self.commandSocket:
            try:
                self.commandSocket.close()
            except OSError:
                pass
            self.commandSocket = None
        self.backend.clear_gui_command_state()

    def hideTrayIconNow(self):
        self.backend.set_setting_enabled("hide_taskbar_icon", True)
        if self.trayIcon:
            self.trayIcon.hide()
        self.hide()

    def exitFromTray(self):
        self.forceExitRequested = True
        self.close()

    def checkScheduledSwitch(self):
        if self._scheduledApplyRunning or self.schemePage.taskRunning or time.monotonic() < self._scheduledRetryAt:
            return
        try:
            schedule_items, week_items = self.scheduleStateCache.load()
            if not schedule_items and not week_items:
                if self.scheduleTimer.interval() != 10000:
                    self.scheduleTimer.setInterval(10000)
                return
            now = datetime.now()
            has_fast_mode = any(item.get("mode") in {"input", "timer"} for item in schedule_items)
            target_interval = 250 if any(item.get("mode") == "input" for item in schedule_items) else 1000 if has_fast_mode else 10000
            if self.scheduleTimer.interval() != target_interval:
                self.scheduleTimer.setInterval(target_interval)
            for item in schedule_items:
                if self._scheduledApplyRunning:
                    return
                if item.get("mode") == "input":
                    state = self.backend.current_input_state()
                    scheme = item.get(f"{state}_scheme", "")
                    key = f"input|{state}|{scheme}"
                    if scheme and key != self.lastScheduleKey:
                        picked = self.backend.resolve_input_switch_scheme(item, state)
                        if picked:
                            self.applyScheduledScheme(picked, last_key=key)
                    continue
                if item.get("mode") == "timer":
                    interval = max(1, int(item.get("interval_seconds") or 0))
                    if time.monotonic() - self.lastTimerAt >= interval:
                        scheme = self.backend.pick_scheduled_scheme(item.get("scheme", ""), item.get("order", "顺序"), self.timerScheduleIndex, item.get("selected_schemes"))
                        if scheme:
                            self.applyScheduledScheme(scheme, timer_applied=True)
                    continue
                scheme = item.get("scheme", "")
                key = f"{now:%Y-%m-%d}|{item.get('time')}|{scheme}"
                if scheme and item.get("time") == now.strftime("%H:%M") and key != self.lastScheduleKey:
                    picked = self.backend.pick_scheduled_scheme(scheme, item.get("order", "顺序"), 0)
                    if picked:
                        self.applyScheduledScheme(picked, last_key=key)
                    return
            if self._scheduledApplyRunning:
                return
            scheme = week_items.get(str(now.weekday()))
            key = f"{now:%Y-%m-%d}|week|{scheme}"
            if scheme and key != self.lastScheduleKey:
                picked = self.backend.pick_scheduled_scheme(scheme, "随机", 0) if scheme == self.backend.RANDOM_SCHEME_VALUE else self.backend.pick_scheduled_scheme(scheme)
                if picked:
                    self.applyScheduledScheme(picked, last_key=key)
        except Exception as exc:
            self.backend.log_error("Fluent 后台切换失败", exc)

    def refreshScheduleRuntime(self) -> None:
        self.scheduleStateCache.load(force=True)
        self.checkScheduledSwitch()

    def onSchemeLibraryChanged(self, change) -> None:
        page = self.switchPage.content
        if page is not None:
            page.onLibraryChanged(change)

    def onExternalLibraryChanged(self, key: str) -> None:
        self.schemePage.refreshSchemeIndex()
        self.schemeLibraryEvents.publish("installed", key)

    def onExternalFilesystemChange(self, change) -> None:
        self.schemePage.refreshSchemeIndex()
        self.schemeLibraryEvents.changed.emit(change)

    def closeEvent(self, event):
        if self.exiting:
            event.accept()
            return
        try:
            schedule_items, week_items = self.scheduleStateCache.load(force=True)
            has_automation = bool(schedule_items or week_items)
            close_to_tray = self.backend.close_to_tray_enabled()
            mode = "exit" if getattr(self, "forceExitRequested", False) is True else close_runtime_mode(has_automation, close_to_tray, self.backend.hide_taskbar_icon_enabled())
            if mode == "tray":
                self.createTrayIcon()
                self.hide()
                if self.trayIcon:
                    self.trayIcon.show()
                    self.trayIcon.showMessage(
                        self.backend.APP_NAME,
                        "程序仍在后台运行，单击托盘图标可重新打开。",
                        QSystemTrayIcon.Information,
                        2200,
                    )
                event.ignore()
                return
            if self.schemePage.hasPendingEditorSave():
                self.schemePage.startPendingEditorSave()
                self.schemePage.status.setText("正在完成最后一次保存...")
                if not self.saveCloseStartedAt:
                    self.saveCloseStartedAt = time.monotonic()
                elif time.monotonic() - self.saveCloseStartedAt >= 5.0:
                    message = QMessageBox(self)
                    message.setIcon(QMessageBox.Warning)
                    message.setWindowTitle("仍在保存方案")
                    message.setText("方案保存已超过 5 秒，程序尚未退出。")
                    message.setInformativeText("可以继续等待，或取消本次退出返回程序检查状态。")
                    message.setStandardButtons(QMessageBox.Retry | QMessageBox.Cancel)
                    if message.exec() == QMessageBox.Cancel:
                        self.forceExitRequested = False
                        self.saveCloseStartedAt = 0.0
                        self.show()
                        event.ignore()
                        return
                    self.saveCloseStartedAt = time.monotonic()
                event.ignore()
                QTimer.singleShot(50, self.close)
                return
            if self.schemePage.hasFailedEditorSave():
                message = QMessageBox(self)
                message.setIcon(QMessageBox.Critical)
                message.setWindowTitle("方案修改尚未保存")
                message.setText("至少一个方案保存失败，直接退出会丢失这些未落盘修改。")
                message.setInformativeText("选择“重试”再次保存；选择“取消”返回程序；只有明确选择“放弃”才退出。")
                message.setStandardButtons(QMessageBox.Retry | QMessageBox.Cancel | QMessageBox.Discard)
                choice = message.exec()
                if choice == QMessageBox.Retry:
                    self.schemePage.retryFailedEditorSaves()
                    self.saveCloseStartedAt = time.monotonic()
                    event.ignore()
                    QTimer.singleShot(50, self.close)
                    return
                if choice != QMessageBox.Discard:
                    self.forceExitRequested = False
                    self.saveCloseStartedAt = 0.0
                    self.show()
                    event.ignore()
                    return
            self.scheduleTimer.stop()
            self.schemePage.invalidateLiveSizeRequests()
            if self._scheduledApplyRunning or self.schemePage.taskRunning or self.schemePage.hasPendingCursorSize():
                event.ignore()
                QTimer.singleShot(50, self.close)
                return
            if mode == "background":
                self.backend.start_background_process()
            if self.trayIcon:
                self.trayIcon.hide()
            self.exiting = True
            event.accept()
            QTimer.singleShot(0, QApplication.quit)
            return
        except Exception as exc:
            self.backend.log_error("Fluent 保留后台失败", exc)
        self.exiting = True
        event.accept()
        QTimer.singleShot(0, QApplication.quit)


class LightweightTrayApp(QObject):
    def __init__(self, backend, lock_fd, parent=None):
        super().__init__(parent)
        self.backend = backend
        self.lock_fd = lock_fd
        self.lastScheduleKey = ""
        self.lastTimerAt = 0.0
        self.timerScheduleIndex = 0
        self.exiting = False
        icon_path = backend.resource_path("icon终.png")
        icon = QIcon(str(icon_path)) if icon_path.exists() else QIcon()
        self.trayIcon = QSystemTrayIcon(icon, self)
        self.refreshMenu()
        self.trayIcon.activated.connect(self.onActivated)
        self.trayIcon.show()
        self.timer = QTimer(self)
        self.timer.timeout.connect(self.checkScheduledSwitch)
        self.timer.start(1000)

    def refreshMenu(self):
        english = ui_english_enabled(self.backend)
        menu = style_popup_menu(QMenu())
        open_action = menu.addAction("打开")
        open_action.triggered.connect(self.openMainWindow)
        menu.addSeparator()
        current_action = menu.addAction(f"当前配置：{self.backend.configured_current_scheme()}")
        current_action.setEnabled(False)
        next_text = self.backend.next_switch_text(*self.backend.load_schedule_state())
        next_action = menu.addAction(f"下次切换：{next_text}")
        next_action.setEnabled(False)
        menu.addSeparator()
        hide_action = menu.addAction("隐藏任务栏")
        hide_action.triggered.connect(self.hideTrayAndKeepBackground)
        exit_action = menu.addAction("退出")
        exit_action.triggered.connect(self.quitTray)
        for action in menu.actions():
            action.setText(tr_text(action.text(), english))
        self.trayIcon.setContextMenu(menu)

    def onActivated(self, reason):
        if reason in (QSystemTrayIcon.Trigger, QSystemTrayIcon.DoubleClick):
            self.openMainWindow()

    def openMainWindow(self):
        if self.exiting:
            return
        self.exiting = True
        self.backend.start_detached_process(self.backend.gui_command())
        self.cleanup()
        QApplication.quit()

    def hideTrayAndKeepBackground(self):
        self.backend.set_setting_enabled("hide_taskbar_icon", True)
        self.backend.start_background_process()
        self.quitTray()

    def quitTray(self):
        self.exiting = True
        self.cleanup()
        QApplication.quit()

    def cleanup(self):
        if self.trayIcon:
            self.trayIcon.hide()
        try:
            os.close(self.lock_fd)
        except Exception:
            pass
        self.backend.remove_pid_file(self.backend.APP_DATA / "tray.pid")

    def checkScheduledSwitch(self):
        try:
            schedule_items, week_items = self.backend.load_schedule_state()
            now = datetime.now()
            has_fast_mode = any(item.get("mode") in {"input", "timer"} for item in schedule_items)
            target_interval = 250 if any(item.get("mode") == "input" for item in schedule_items) else 1000 if has_fast_mode else 10000
            if self.timer.interval() != target_interval:
                self.timer.setInterval(target_interval)
            for item in schedule_items:
                if item.get("mode") == "input":
                    state = self.backend.current_input_state()
                    scheme = item.get(f"{state}_scheme", "")
                    key = f"input|{state}|{scheme}"
                    if scheme and key != self.lastScheduleKey:
                        picked = self.backend.resolve_input_switch_scheme(item, state)
                        if picked:
                            self.backend.apply_library_scheme(picked)
                            self.refreshMenu()
                        self.lastScheduleKey = key
                    continue
                if item.get("mode") == "timer":
                    interval = max(1, int(item.get("interval_seconds") or 0))
                    if time.monotonic() - self.lastTimerAt >= interval:
                        scheme = self.backend.pick_scheduled_scheme(item.get("scheme", ""), item.get("order", "顺序"), self.timerScheduleIndex, item.get("selected_schemes"))
                        if scheme:
                            self.backend.apply_library_scheme(scheme)
                            self.timerScheduleIndex += 1
                            self.lastTimerAt = time.monotonic()
                            self.refreshMenu()
                    continue
                scheme = item.get("scheme", "")
                key = f"{now:%Y-%m-%d}|{item.get('time')}|{scheme}"
                if scheme and item.get("time") == now.strftime("%H:%M") and key != self.lastScheduleKey:
                    picked = self.backend.pick_scheduled_scheme(scheme, item.get("order", "顺序"), 0)
                    if picked:
                        self.backend.apply_library_scheme(picked)
                        self.refreshMenu()
                    self.lastScheduleKey = key
                    return
            scheme = week_items.get(str(now.weekday()))
            key = f"{now:%Y-%m-%d}|week|{scheme}"
            if scheme and key != self.lastScheduleKey:
                picked = self.backend.pick_scheduled_scheme(scheme, "随机", 0) if scheme == self.backend.RANDOM_SCHEME_VALUE else self.backend.pick_scheduled_scheme(scheme)
                if picked:
                    self.backend.apply_library_scheme(picked)
                    self.refreshMenu()
                self.lastScheduleKey = key
        except Exception as exc:
            self.backend.log_error("Fluent 轻量托盘切换失败", exc)


def run_tray_app(backend) -> None:
    lock = backend.acquire_tray_lock()
    if lock is None:
        return
    QApplication.setHighDpiScaleFactorRoundingPolicy(Qt.HighDpiScaleFactorRoundingPolicy.PassThrough)
    app = QApplication.instance() or QApplication(sys.argv)
    apply_popup_layer_style(app)
    app.setQuitOnLastWindowClosed(False)
    tray = LightweightTrayApp(backend, lock)
    app.aboutToQuit.connect(tray.cleanup)
    app.exec()


def run_cursor_preview_app(backend, path: Path) -> None:
    QApplication.setHighDpiScaleFactorRoundingPolicy(Qt.HighDpiScaleFactorRoundingPolicy.PassThrough)
    app = QApplication.instance() or QApplication(sys.argv)
    apply_popup_layer_style(app)
    backend.startup_timing_mark("startup.preview_qt_ready")
    window = CursorPreviewWindow(backend, path)
    window.show()
    backend.startup_timing_mark("startup.preview_first_window_visible")
    backend.startup_timing_flush()
    app.exec()


def run_app(backend, start_hidden: bool = False, import_inf_path: Path | None = None) -> None:
    QApplication.setHighDpiScaleFactorRoundingPolicy(Qt.HighDpiScaleFactorRoundingPolicy.PassThrough)
    backend.startup_timing_mark("startup.qt_ready")
    app = QApplication.instance() or QApplication(sys.argv)
    apply_popup_layer_style(app)
    app.setQuitOnLastWindowClosed(False)
    lock = backend.acquire_gui_lock()
    if lock is None:
        if backend.notify_existing_gui("show"):
            return
        backend.clear_gui_command_state()
        backend.remove_pid_file(backend.APP_DATA / "gui.pid")
        lock = backend.acquire_gui_lock()
        if lock is None:
            return
    window = MousePointerFluentWindow(backend, start_hidden=start_hidden)
    backend.startup_timing_mark("startup.build_ui")
    bridge = GuiCommandBridge()
    window.commandBridge = bridge
    bridge.showRequested.connect(window.openFromTray)
    bridge.importInfRequested.connect(window.importInfPath)
    bridge.libraryChanged.connect(window.onExternalLibraryChanged)
    window.startCommandServer(bridge)

    def cleanup():
        window.stopCommandServer()
        try:
            os.close(lock)
        except OSError:
            pass
        backend.remove_pid_file(backend.APP_DATA / "gui.pid")

    app.aboutToQuit.connect(cleanup)
    if start_hidden:
        window.createTrayIcon()
        if window.trayIcon and not backend.hide_taskbar_icon_enabled():
            window.trayIcon.show()
            window.trayIcon.showMessage(backend.APP_NAME, "已在后台运行。", QSystemTrayIcon.Information, 1800)
    else:
        window.centerOnScreen()
        window.show()
        window.raise_()
        window.activateWindow()
        backend.startup_timing_mark("startup.first_window_visible")
        backend.startup_timing_flush()
        QTimer.singleShot(0, window.finishStartupLoad)
        if import_inf_path:
            QTimer.singleShot(120, lambda path=str(import_inf_path): window.importInfPath(path))
        QTimer.singleShot(1200, window.createTrayIcon)
    app.exec()
