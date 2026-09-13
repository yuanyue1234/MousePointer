from __future__ import annotations

import subprocess
import threading
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication, QHBoxLayout, QVBoxLayout, QWidget
from qfluentwidgets import (
    BodyLabel,
    CaptionLabel,
    CardWidget,
    FluentIcon as FIF,
    InfoBar,
    InfoBarPosition,
    LineEdit,
    PrimaryPushButton,
    PushButton,
    ScrollArea,
    StrongBodyLabel,
    SubtitleLabel,
    SwitchButton,
    ToolButton,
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

        outer = QVBoxLayout(self)
        outer.setContentsMargins(0, 0, 0, 0)
        self.scroll = ScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.scroll.setStyleSheet("QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget { background: transparent; border: none; }")
        content = QWidget()
        content.setStyleSheet("background: transparent;")
        layout = QVBoxLayout(content)
        layout.setContentsMargins(26, 22, 26, 24)
        layout.setSpacing(16)

        header = QHBoxLayout()
        header.addWidget(SubtitleLabel("设置"))
        header.addStretch(1)
        version = BodyLabel(f"版本 {self.backend.APP_VERSION}")
        version.setTextColor("#475569", "#cbd5e1")
        header.addWidget(version)
        layout.addLayout(header)

        self.updateInfo: dict | None = None
        self.updateCard = CardWidget()
        update_layout = QVBoxLayout(self.updateCard)
        update_layout.setContentsMargins(18, 16, 18, 16)
        update_layout.setSpacing(10)
        update_header = QHBoxLayout()
        self.updateTitle = StrongBodyLabel("发现新版本")
        self.updateTag = BodyLabel("")
        self.updateTag.setTextColor("#c42b1c", "#ff99a4")
        update_header.addWidget(self.updateTitle)
        update_header.addWidget(self.updateTag)
        update_header.addStretch(1)
        update_layout.addLayout(update_header)
        self.updateNotes = BodyLabel("")
        self.updateNotes.setWordWrap(True)
        self.updateNotes.setTextInteractionFlags(Qt.TextSelectableByMouse)
        update_layout.addWidget(self.updateNotes)
        update_actions = QHBoxLayout()
        self.installUpdateButton = PrimaryPushButton("下载并安装")
        self.installUpdateButton.setIcon(FIF.DOWNLOAD)
        self.openReleaseButton = PushButton("查看发布页")
        self.openReleaseButton.setIcon(FIF.LINK)
        update_actions.addWidget(self.installUpdateButton)
        update_actions.addWidget(self.openReleaseButton)
        update_actions.addStretch(1)
        update_layout.addLayout(update_actions)
        self.updateCard.hide()
        layout.addWidget(self.updateCard)

        self.storage = LineEdit()
        self.storage.setText(str(self.backend.configured_storage_root()))
        storage_card = CardWidget()
        storage_layout = QVBoxLayout(storage_card)
        storage_layout.setContentsMargins(18, 16, 18, 16)
        storage_layout.setSpacing(12)
        storage_layout.addWidget(StrongBodyLabel("鼠标文件位置"))
        row = QHBoxLayout()
        row.setSpacing(10)
        row.addWidget(self.storage, 1)
        pick = ToolButton()
        pick.setIcon(FIF.FOLDER_ADD)
        pick.setToolTip("选择文件夹")
        pick.setFixedSize(40, 40)
        pick.clicked.connect(self.pickStorage)
        row.addWidget(pick)
        open_storage = ToolButton()
        open_storage.setIcon(FIF.FOLDER)
        open_storage.setToolTip("打开文件夹")
        open_storage.setFixedSize(40, 40)
        open_storage.clicked.connect(self.openStorageFolder)
        row.addWidget(open_storage)
        storage_layout.addLayout(row)
        layout.addWidget(storage_card)

        switch_card = CardWidget()
        switch_layout = QVBoxLayout(switch_card)
        switch_layout.setContentsMargins(18, 16, 18, 16)
        switch_layout.setSpacing(16)
        switch_layout.addWidget(StrongBodyLabel("运行方式"))
        autostart_row = QHBoxLayout()
        autostart_row.addWidget(BodyLabel("开机后自动运行"))
        autostart_row.addStretch(1)
        self.autostart = SwitchButton()
        self.autostart.setChecked(self.backend.auto_start_enabled())
        autostart_row.addWidget(self.autostart)
        self.repairStartupButton = ToolButton()
        self.repairStartupButton.setIcon(FIF.SYNC)
        self.repairStartupButton.setToolTip("修复自启动")
        self.repairStartupButton.setFixedSize(36, 36)
        autostart_row.addWidget(self.repairStartupButton)
        self.autostartStatus = CaptionLabel("")
        self.autostartStatus.hide()

        hide_row = QHBoxLayout()
        hide_row.addWidget(BodyLabel("隐藏任务栏图标"))
        hide_row.addStretch(1)
        self.hideTaskbarIcon = SwitchButton()
        self.hideTaskbarIcon.setChecked(self.backend.hide_taskbar_icon_enabled())
        hide_row.addWidget(self.hideTaskbarIcon)

        close_tray_row = QHBoxLayout()
        close_tray_row.addWidget(BodyLabel("关闭窗口后驻留托盘"))
        close_tray_row.addStretch(1)
        self.closeToTray = SwitchButton()
        self.closeToTray.setChecked(self.backend.close_to_tray_enabled())
        close_tray_row.addWidget(self.closeToTray)

        english_row = QHBoxLayout()
        english_row.addWidget(BodyLabel("使用英文界面"))
        english_row.addStretch(1)
        self.englishSwitch = SwitchButton()
        self.englishSwitch.setChecked(self.backend.load_settings().get("english_enabled", "false").lower() == "true")
        english_row.addWidget(self.englishSwitch)
        switch_layout.addLayout(autostart_row)
        switch_layout.addLayout(close_tray_row)
        switch_layout.addLayout(hide_row)
        switch_layout.addLayout(english_row)

        association_card = CardWidget()
        association_layout = QVBoxLayout(association_card)
        association_layout.setContentsMargins(18, 16, 18, 16)
        association_layout.setSpacing(16)
        association_layout.addWidget(StrongBodyLabel("文件打开方式"))

        assoc_row = QHBoxLayout()
        assoc_row.addWidget(BodyLabel("双击 .cur / .ani 预览"))
        assoc_row.addStretch(1)
        self.fileAssociation = SwitchButton()
        self.fileAssociation.setChecked(self.backend.file_association_enabled())
        assoc_row.addWidget(self.fileAssociation)
        association_layout.addLayout(assoc_row)

        inf_assoc_row = QHBoxLayout()
        inf_assoc_row.addWidget(BodyLabel("双击 .inf 导入方案"))
        inf_assoc_row.addStretch(1)
        self.infAssociation = SwitchButton()
        self.infAssociation.setChecked(self.backend.inf_file_association_enabled())
        inf_assoc_row.addWidget(self.infAssociation)
        association_layout.addLayout(inf_assoc_row)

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

        layout.addWidget(switch_card)
        layout.addWidget(association_card)
        layout.addLayout(tools)
        github = ToolButton()
        github.setIcon(FIF.GITHUB)
        github.setToolTip("打开 GitHub")
        github.setFixedSize(40, 40)
        github.clicked.connect(lambda: self.open_url(self.backend.configured_github_url()))
        tools.addWidget(github)
        layout.addStretch(1)

        self.scroll.setWidget(content)
        outer.addWidget(self.scroll)

        self.updateButton.clicked.connect(self.checkUpdates)
        self.shortcutButton.clicked.connect(self.createDesktopShortcut)
        self.repairStartupButton.clicked.connect(self.repairStartup)
        self.fileAssociation.checkedChanged.connect(self.applyCursorAssociationQuick)
        self.infAssociation.checkedChanged.connect(self.applyInfAssociationQuick)
        self.installUpdateButton.clicked.connect(self.installAvailableUpdate)
        self.openReleaseButton.clicked.connect(self.openReleasePage)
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
            text = self.translate_text(self.backend.startup_status_text(), self.isEnglishEnabled())
            self.autostartStatus.setText(text)
            self.repairStartupButton.setToolTip(f"修复自启动\n{text}")
        except Exception as exc:
            self.autostartStatus.setText(f"自启动状态：检测失败（{exc}）")

    def applyCursorAssociationQuick(self, checked: bool) -> None:
        try:
            self.backend.apply_cursor_file_association_setting(bool(checked))
            InfoBar.success(
                title="光标打开方式",
                content="已关联 .cur / .ani" if checked else "已恢复原打开方式",
                orient=Qt.Horizontal,
                position=InfoBarPosition.TOP_RIGHT,
                duration=1800,
                parent=self.window(),
            )
        except Exception as exc:
            self.backend.log_error("修改光标文件关联失败", exc)
            InfoBar.error(title="关联失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=4500, parent=self.window())

    def applyInfAssociationQuick(self, checked: bool) -> None:
        try:
            self.backend.apply_inf_file_association_setting(bool(checked))
            InfoBar.success(
                title="INF 打开方式",
                content="双击 INF 将导入鼠标方案" if checked else "已恢复原打开方式",
                orient=Qt.Horizontal,
                position=InfoBarPosition.TOP_RIGHT,
                duration=1800,
                parent=self.window(),
            )
        except Exception as exc:
            self.backend.log_error("修改 INF 文件关联失败", exc)
            InfoBar.error(title="关联失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=4500, parent=self.window())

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
            window = self.window()
            scheme_page = getattr(window, "schemePage", None)
            if scheme_page is not None and (scheme_page.hasPendingEditorSave() or scheme_page.hasFailedEditorSave()):
                InfoBar.warning(
                    title="方案尚未保存",
                    content="请等待编辑保存完成或处理保存失败后，再切换鼠标文件目录。",
                    orient=Qt.Horizontal,
                    position=InfoBarPosition.TOP_RIGHT,
                    duration=4500,
                    parent=window,
                )
                return
            self.backend.apply_storage_root(Path(self.storage.text()))
            data = self.backend.load_settings()
            data["storage_root"] = str(Path(self.storage.text()).resolve())
            data["hide_taskbar_icon"] = "1" if self.hideTaskbarIcon.isChecked() else "0"
            data[self.backend.CLOSE_TO_TRAY_KEY] = "1" if self.closeToTray.isChecked() else "0"
            data["english_enabled"] = "true" if self.englishSwitch.isChecked() else "false"
            data[self.backend.CURSOR_FILE_ASSOCIATION_KEY] = "1" if self.fileAssociation.isChecked() else "0"
            data[self.backend.INF_FILE_ASSOCIATION_KEY] = "1" if self.infAssociation.isChecked() else "0"
            data.pop("close_tip_enabled", None)
            self.backend.save_settings(data)
            self.backend.apply_cursor_file_association_setting(self.fileAssociation.isChecked())
            self.backend.apply_inf_file_association_setting(self.infAssociation.isChecked())
            self.backend.set_auto_start(self.autostart.isChecked())
            if hasattr(self.window(), "applyLanguage"):
                self.window().applyLanguage()
            if hasattr(self.window(), "syncTrayIconVisibility"):
                self.window().syncTrayIconVisibility()
            if scheme_page is not None:
                scheme_page.refreshSchemes()
                scheme_page.publishLibraryChange("storage_changed")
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

    def setUpdateInfo(self, info: dict) -> None:
        if not info or not info.get("available"):
            return
        self.updateInfo = dict(info)
        self.updateTag.setText(str(info.get("tag", "")))
        title = str(info.get("title", "") or "发现新版本")
        self.updateTitle.setText(title)
        self.updateNotes.setText(str(info.get("notes", "") or "此版本包含功能改进和问题修复。"))
        self.installUpdateButton.setText(f"下载并安装 {info.get('tag', '')}".strip())
        self.updateCard.show()

    def openReleasePage(self) -> None:
        if self.updateInfo:
            self.open_url(str(self.updateInfo.get("page_url", "") or self.backend.configured_github_url()))

    def installAvailableUpdate(self) -> None:
        if not self.updateInfo:
            self.checkUpdates()
            return
        if not self.backend.IS_FROZEN:
            self.openReleasePage()
            InfoBar.warning(
                title="安装更新",
                content="源码运行模式不能自动安装，请从发布页下载安装器。",
                orient=Qt.Horizontal,
                position=InfoBarPosition.TOP_RIGHT,
                duration=4500,
                parent=self.window(),
            )
            return
        asset = dict(self.updateInfo.get("asset", {}))

        def done(path):
            self.backend.launch_update_replacer(Path(path))
            QApplication.quit()

        self.runTask("下载更新", lambda: self.backend.download_release_asset(asset), done)

    def checkUpdates(self):
        url = self.backend.configured_github_url()

        def work():
            try:
                return self.backend.release_update_info(url)
            except RuntimeError as exc:
                if "没有可用的 GitHub Release" in str(exc):
                    commit = self.backend.fetch_latest_github_commit(url)
                    return {"available": False, "release_missing": True, "commit": commit}
                raise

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
            if not info.get("available"):
                InfoBar.success(title="检测更新", content=f"当前已是最新版本：{info.get('tag') or '未知'}", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=3500, parent=self.window())
                return
            self.setUpdateInfo(info)
            window = self.window()
            if hasattr(window, "setAvailableUpdate"):
                window.setAvailableUpdate(info)
            InfoBar.warning(
                title="发现新版本",
                content=f"{info.get('tag', '')} 已发布，请查看更新说明。",
                orient=Qt.Horizontal,
                position=InfoBarPosition.TOP_RIGHT,
                duration=5000,
                parent=window,
            )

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
