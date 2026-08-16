from __future__ import annotations

import subprocess
import threading
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication, QHBoxLayout, QVBoxLayout, QWidget
from qfluentwidgets import (
    CaptionLabel,
    CardWidget,
    FluentIcon as FIF,
    InfoBar,
    InfoBarPosition,
    LineEdit,
    PrimaryPushButton,
    PushButton,
    StrongBodyLabel,
    SubtitleLabel,
    SwitchButton,
)

from .common import TaskSignal


class SettingsPage(QWidget):
    def __init__(
        self,
        backend,
        parent=None,
        *,
        existing_directory,
        open_path,
        open_url,
        translate_text,
        english_enabled,
    ):
        super().__init__(parent)
        self.backend = backend
        self.existing_directory = existing_directory
        self.open_path = open_path
        self.open_url = open_url
        self.translate_text = translate_text
        self.english_enabled = english_enabled

        layout = QVBoxLayout(self)
        layout.setContentsMargins(22, 18, 22, 18)
        layout.setSpacing(16)
        layout.addWidget(SubtitleLabel("设置"))
        mission = CaptionLabel(self.backend.SOFTWARE_MISSION)
        mission.setTextColor("#64748b", "#94a3b8")
        layout.addWidget(mission)
        version = CaptionLabel(f"版本：{self.backend.APP_VERSION}    当前提交：{self.backend.current_build_commit()}")
        version.setTextColor("#64748b", "#94a3b8")
        layout.addWidget(version)

        self.storage = LineEdit()
        self.storage.setText(str(self.backend.configured_storage_root()))
        storage_card = CardWidget()
        row = QHBoxLayout(storage_card)
        row.setContentsMargins(16, 14, 16, 14)
        row.setSpacing(10)
        row.addWidget(StrongBodyLabel("鼠标文件存放位置"))
        row.addWidget(self.storage, 1)
        pick = PushButton("选择")
        pick.clicked.connect(self.pickStorage)
        row.addWidget(pick)
        open_storage = PushButton("打开文件夹")
        open_storage.clicked.connect(self.openStorageFolder)
        row.addWidget(open_storage)
        layout.addWidget(storage_card)

        switch_card = CardWidget()
        switch_layout = QVBoxLayout(switch_card)
        switch_layout.setContentsMargins(16, 14, 16, 14)
        switch_layout.setSpacing(12)
        autostart_row = QHBoxLayout()
        autostart_row.addWidget(StrongBodyLabel("自启动后台"))
        self.autostart = SwitchButton()
        self.autostart.setChecked(self.backend.auto_start_enabled())
        autostart_row.addWidget(self.autostart)
        autostart_row.addStretch(1)
        self.repairStartupButton = PushButton("修复自启动")
        self.repairStartupButton.setIcon(FIF.SYNC)
        autostart_row.addWidget(self.repairStartupButton)
        self.autostartStatus = CaptionLabel("")
        self.autostartStatus.setWordWrap(True)
        self.autostartStatus.setTextColor("#64748b", "#94a3b8")

        hide_row = QHBoxLayout()
        hide_row.addWidget(StrongBodyLabel("隐藏任务栏"))
        self.hideTaskbarIcon = SwitchButton()
        self.hideTaskbarIcon.setChecked(self.backend.hide_taskbar_icon_enabled())
        hide_row.addWidget(self.hideTaskbarIcon)
        hide_row.addStretch(1)
        hide_tip = CaptionLabel("开启后开机只保留后台进程；关闭窗口也不会显示托盘图标。")
        hide_tip.setWordWrap(True)
        hide_tip.setTextColor("#64748b", "#94a3b8")

        close_tray_row = QHBoxLayout()
        close_tray_row.addWidget(StrongBodyLabel("关闭后驻留托盘"))
        self.closeToTray = SwitchButton()
        self.closeToTray.setChecked(self.backend.close_to_tray_enabled())
        close_tray_row.addWidget(self.closeToTray)
        close_tray_row.addStretch(1)

        assoc_row = QHBoxLayout()
        assoc_row.addWidget(StrongBodyLabel("关联 .cur / .ani 打开方式"))
        self.fileAssociation = SwitchButton()
        self.fileAssociation.setChecked(self.backend.file_association_enabled())
        assoc_row.addWidget(self.fileAssociation)
        assoc_row.addStretch(1)
        assoc_tip = CaptionLabel("开启后双击 .cur / .ani 会进入轻量预览窗口，而不是完整主界面。")
        assoc_tip.setWordWrap(True)
        assoc_tip.setTextColor("#64748b", "#94a3b8")

        english_row = QHBoxLayout()
        english_row.addWidget(StrongBodyLabel("语言：英文"))
        self.englishSwitch = SwitchButton()
        self.englishSwitch.setChecked(self.backend.load_settings().get("english_enabled", "false").lower() == "true")
        english_row.addWidget(self.englishSwitch)
        english_row.addStretch(1)
        switch_layout.addLayout(autostart_row)
        switch_layout.addWidget(self.autostartStatus)
        switch_layout.addLayout(hide_row)
        switch_layout.addWidget(hide_tip)
        switch_layout.addLayout(close_tray_row)
        switch_layout.addLayout(assoc_row)
        switch_layout.addWidget(assoc_tip)
        switch_layout.addLayout(english_row)

        save = PrimaryPushButton("保存设置")
        save.clicked.connect(self.save)
        tools = QHBoxLayout()
        tools.setSpacing(10)
        self.updateButton = PrimaryPushButton("检测更新")
        self.updateButton.setIcon(FIF.UPDATE)
        self.shortcutButton = PushButton("添加桌面快捷方式")
        self.shortcutButton.setIcon(FIF.LINK)
        for button in [save, self.updateButton, self.shortcutButton]:
            button.setMinimumWidth(120)
            tools.addWidget(button)
        tools.addStretch(1)

        link_row = QHBoxLayout()
        for text, url, icon in [
            ("GitHub 源地址", self.backend.configured_github_url(), FIF.GITHUB),
        ]:
            btn = PushButton(text)
            btn.setIcon(icon)
            btn.clicked.connect(lambda _checked=False, u=url: self.open_url(u))
            link_row.addWidget(btn)
        link_row.addStretch(1)
        layout.addWidget(switch_card)
        layout.addLayout(tools)
        layout.addLayout(link_row)
        layout.addStretch(1)

        self.updateButton.clicked.connect(self.checkUpdates)
        self.shortcutButton.clicked.connect(self.createDesktopShortcut)
        self.repairStartupButton.clicked.connect(self.repairStartup)
        self.refreshStartupStatus()

    def showEvent(self, event):
        super().showEvent(event)
        self.refreshStartupStatus()

    def isEnglishEnabled(self) -> bool:
        return bool(self.english_enabled(self.backend))

    def tr(self, text: str) -> str:
        return self.translate_text(text, self.isEnglishEnabled())

    def pickStorage(self):
        folder = self.existing_directory(self, "选择鼠标文件存放位置", self.storage.text())
        if folder:
            self.storage.setText(folder)

    def openStorageFolder(self):
        folder = Path(self.storage.text()).expanduser()
        folder.mkdir(parents=True, exist_ok=True)
        self.open_path(folder)

    def createDesktopShortcut(self):
        title = self.tr("创建快捷方式")
        try:
            path = self.backend.create_desktop_app_shortcut()
            InfoBar.success(title=title, content=f"{self.tr('快捷方式已创建')}：{path}", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
        except Exception as exc:
            self.backend.log_error("创建桌面快捷方式失败", exc)
            InfoBar.error(title=title, content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())

    def refreshStartupStatus(self):
        try:
            self.autostartStatus.setText(self.translate_text(self.backend.startup_status_text(), self.isEnglishEnabled()))
        except Exception as exc:
            self.autostartStatus.setText(f"自启动状态：检测失败（{exc}）")

    def repairStartup(self):
        try:
            self.backend.set_auto_start(True)
            self.autostart.setChecked(True)
            self.refreshStartupStatus()
            InfoBar.success(title="自启动后台", content="已重新写入自启动配置", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
        except Exception as exc:
            self.backend.log_error("修复自启动失败", exc)
            self.refreshStartupStatus()
            InfoBar.error(title="修复自启动", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())

    def save(self):
        try:
            self.backend.apply_storage_root(Path(self.storage.text()))
            data = self.backend.load_settings()
            data["storage_root"] = str(Path(self.storage.text()).resolve())
            data["hide_taskbar_icon"] = "1" if self.hideTaskbarIcon.isChecked() else "0"
            data[self.backend.CLOSE_TO_TRAY_KEY] = "1" if self.closeToTray.isChecked() else "0"
            data["english_enabled"] = "true" if self.englishSwitch.isChecked() else "false"
            data[self.backend.CURSOR_FILE_ASSOCIATION_KEY] = "1" if self.fileAssociation.isChecked() else "0"
            data.pop("close_tip_enabled", None)
            self.backend.save_settings(data)
            self.backend.apply_cursor_file_association_setting(self.fileAssociation.isChecked())
            self.backend.set_auto_start(self.autostart.isChecked())
            if hasattr(self.window(), "applyLanguage"):
                self.window().applyLanguage()
            if hasattr(self.window(), "syncTrayIconVisibility"):
                self.window().syncTrayIconVisibility()
            self.refreshStartupStatus()
            InfoBar.success(title="已保存", content="设置已应用", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
        except Exception as exc:
            self.backend.log_error("Fluent 设置保存失败", exc)
            InfoBar.error(title="保存失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())

    def runTask(self, title: str, func, done=None):
        signal = TaskSignal(self)
        signal.finished.connect(lambda value: self.finishTask(title, value, done))
        signal.failed.connect(lambda msg: InfoBar.error(title=title, content=msg, orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5500, parent=self.window()))

        def target():
            try:
                signal.finished.emit(func())
            except Exception as exc:
                self.backend.log_error(title, exc)
                signal.failed.emit(str(exc))

        threading.Thread(target=target, daemon=True).start()

    def finishTask(self, title: str, value, done):
        if done:
            done(value)
        else:
            InfoBar.success(title=title, content="完成", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())

    def checkUpdates(self):
        url = self.backend.configured_github_url()

        def work():
            try:
                release = self.backend.fetch_latest_release(url)
            except RuntimeError as exc:
                if "没有可用的 GitHub Release" in str(exc):
                    commit = self.backend.fetch_latest_github_commit(url)
                    return {"updated": False, "release_missing": True, "commit": commit}
                raise
            tag = str(release.get("tag_name", ""))
            if not self.backend.is_newer_version(tag, self.backend.APP_VERSION):
                return {"updated": False, "tag": tag}
            asset = self.backend.release_asset_for_current_app(release)
            downloaded = self.backend.download_release_asset(asset)
            return {"updated": True, "tag": tag, "path": downloaded}

        def done(info):
            if info.get("release_missing"):
                commit = info.get("commit", {})
                InfoBar.warning(
                    title="检测更新",
                    content=f"仓库暂无 Release，不能自动下载。最新提交：{commit.get('short', '未知')}",
                    orient=Qt.Horizontal,
                    position=InfoBarPosition.TOP_RIGHT,
                    duration=6500,
                    parent=self.window(),
                )
                return
            if not info.get("updated"):
                InfoBar.success(title="检测更新", content=f"当前已是最新版本：{info.get('tag') or '未知'}", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=3500, parent=self.window())
                return
            if not self.backend.IS_FROZEN:
                InfoBar.warning(title="检测更新", content=f"已下载：{info['path']}。源码模式不会自动替换。", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())
                return
            self.backend.launch_update_replacer(Path(info["path"]))
            QApplication.quit()

        self.runTask("检测更新", work, done)

    def restoreCursor(self):
        self.runTask("恢复鼠标方案", self.backend.restore_cursor_backup)

    def openErrorLog(self):
        self.backend.ERROR_LOG.parent.mkdir(parents=True, exist_ok=True)
        self.backend.ERROR_LOG.touch(exist_ok=True)
        subprocess.Popen(
            ["notepad.exe", str(self.backend.ERROR_LOG)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )

    def copyDiagnostics(self):
        text = "\n".join([
            f"程序：{self.backend.APP_NAME}",
            f"版本：{self.backend.APP_VERSION}",
            f"当前提交：{self.backend.current_build_commit()}",
            f"程序目录：{self.backend.APP_DIR}",
            f"数据目录：{self.backend.APP_DATA}",
            f"鼠标文件目录：{self.backend.configured_storage_root()}",
            f"安装包目录：{self.backend.configured_output_root()}",
            f"GitHub：{self.backend.configured_github_url()}",
            f"自启动启用：{self.backend.auto_start_enabled()}",
            f"隐藏任务栏：{self.backend.hide_taskbar_icon_enabled()}",
            f"Run 项：{self.backend.run_auto_start_exists()}",
            f"启动快捷方式：{self.backend.startup_script_path()} / 存在={self.backend.startup_script_path().exists()}",
            f"任务计划：{self.backend.SCHEDULED_TASK_NAME} / 存在={self.backend.scheduled_task_exists()}",
        ])
        QApplication.clipboard().setText(text)
        InfoBar.success(title="已复制", content="诊断信息已复制到剪贴板", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
