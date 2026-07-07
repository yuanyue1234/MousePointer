from __future__ import annotations

import json
import os
import socket
import sys
import threading
import time
import webbrowser
import ctypes
from datetime import datetime
from pathlib import Path

from PySide6.QtCore import Qt, Signal, QObject, QTimer
from PySide6.QtGui import QIcon
from PySide6.QtWidgets import (
    QApplication,
    QAbstractButton,
    QDialog,
    QFileDialog,
    QLabel,
    QMenu,
    QMessageBox,
    QSystemTrayIcon,
    QWidget,
)
from qfluentwidgets import (
    FluentIcon as FIF,
    FluentWindow,
    NavigationItemPosition,
    Theme,
    setTheme,
    setThemeColor,
)

from cursor_core import importer as core_importer
from ui_pages.resource_page import ResourcePage
from ui_pages.scheme_page import SchemePage
from ui_pages.scheme_widgets import (
    CursorPreview,
    CursorPreviewWindow,
    DropArea,
    cursor_kind_summary_text,
    style_summary_chip,
)
from ui_pages.settings_page import SettingsPage
from ui_pages.switch_page import SwitchPage
from ui_pages.time_pages import SchedulePage, TimerPage
from ui_pages.week_page import WeekPage


def open_path_no_console(target) -> bool:
    try:
        if sys.platform.startswith("win"):
            result = ctypes.windll.shell32.ShellExecuteW(None, "open", str(target), None, None, 1)
            return int(result) > 32
        return bool(webbrowser.open(str(target)))
    except Exception:
        return False


def open_url_no_console(url: str) -> bool:
    return open_path_no_console(url)


CN_TO_EN = {
    "鼠标指针配置管理器": "Mouse Pointer Manager",
    "鼠标指针配置生成器": "Mouse Pointer Builder",
    "鼠标方案": "Schemes",
    "资源库": "Library",
    "方案切换": "Switching",
    "设置": "Settings",
    "推荐": "推荐",
    "时间切换": "Time switching",
    "计时切换": "Timer switching",
    "星期切换": "Weekday switching",
    "中英文切换": "Input language switching",
    "时间切换、计时切换、星期切换、中英文切换只能启用一种。开启或修改后会自动保存。": "Only one switching mode can be enabled. Changes are saved automatically.",
    "亮色模式": "Light mode",
    "暗色模式": "Dark mode",
    "每": "Every",
    "秒": "Seconds",
    "分钟": "Minutes",
    "随机": "Random",
    "顺序": "Sequential",
    "随机方案": "Random scheme",
    "中文输入": "Chinese input",
    "英文输入": "English input",
    "大写锁定": "Caps Lock",
    "后台根据当前前台窗口输入状态切换；大写锁定优先。": "The background service switches by the active input state. Caps Lock has priority.",
    "打开 Auto Dark Mode": "Open Auto Dark Mode",
    "打开 InputTip": "Open InputTip",
    "中英文切换鼠标指针资源（InputTip）": "InputTip cursor resources",
    "打开指针资源": "Open cursor resources",
    "鼠标文件存放位置": "Cursor file location",
    "选择": "Choose",
    "打开文件夹": "Open folder",
    "添加桌面快捷方式": "Add desktop shortcut",
    "自启动后台": "Start with Windows",
    "修复自启动": "Repair startup",
    "自启动状态：未开启": "Startup: Off",
    "自启动状态：正常": "Startup: OK",
    "任务计划受限，已使用普通自启动方式": "Task Scheduler is restricted; regular startup is being used.",
    "隐藏任务栏": "Hide tray",
    "开启后开机只保留后台进程；关闭窗口也不会显示托盘图标。": "When enabled, only the background service is kept and no tray icon is shown after closing.",
    "语言：英文": "Language: English",
    "保存设置": "Save settings",
    "检测更新": "Check updates",
    "GitHub 源地址": "GitHub source",
    "打开": "Open",
    "退出": "Exit",
    "新建": "New",
    "重命名": "Rename",
    "删除": "Delete",
    "导入": "Import",
    "导入压缩包": "Import archive",
    "导入文件夹": "Explorer",
    "保存": "Save",
    "截图导出": "Export screenshot",
    "方案预览截图": "Scheme preview",
    "导出完成": "Export complete",
    "已导出": "Exported",
    "没有可导出的方案内容。": "There is no scheme content to export.",
    "没有可导出的鼠标指针资源。": "There are no cursor resources to export.",
    "请选择导出位置": "Choose export location",
    "是否在桌面添加快捷方式？": "Add a desktop shortcut?",
    "后续也可以在设置里添加桌面快捷方式。": "You can also add it later from Settings.",
    "创建快捷方式": "Create shortcut",
    "快捷方式已创建": "Shortcut created",
    "自动保存": "Auto save",
    "已自动保存": "Auto saved",
    "版本：": "Version: ",
    "当前配置：": "Current: ",
    "下次切换：": "Next: ",
    "调整鼠标焦点": "Adjust cursor hotspot",
    " 焦点位置": " hotspot",
    "红色十字就是鼠标真正点击的位置。箭头一般在左上角，文本选择通常在中线附近。": "The red cross is the real click point. Arrows usually use the top-left area; text cursors are usually near the center line.",
    "焦点：X ": "Hotspot: X ",
    "已载入：": "Loaded: ",
    "载入失败": "Load failed",
    "添加可替换指针资源": "Add replacement cursor resources",
    "替换鼠标指针[": "Replacement cursors [",
    "已替换：": "Replaced: ",
    "已设置焦点：": "Hotspot saved: ",
    "选择鼠标文件": "Choose cursor file",
    "导入安装包、压缩包或光标文件": "Import installers, archives, or cursor files",
    "导入鼠标指针文件夹": "Import cursor folder",
    "批量导入": "Batch import",
    "识别到 ": "Detected ",
    " 份鼠标指针，正在批量添加。": " cursor schemes. Importing them now.",
    "发现重复方案": "Duplicate scheme",
    " 已存在，是否继续导入为新副本？\n选择“否”将跳过该方案。": " already exists. Import as a new copy?\nChoose No to skip it.",
    "已跳过": "Skipped",
    " 已存在，未重复导入。": " already exists and was skipped.",
    "导入失败": "Import failed",
    "导入完成": "Import complete",
    "已添加：": "Added: ",
    "请至少选择一个鼠标状态文件。": "Choose at least one cursor state file.",
    "文件不存在：": "File does not exist: ",
    "还不能保存": "Cannot save yet",
    "保存完成": "Save complete",
    "已保存：": "Saved: ",
    "保存失败": "Save failed",
    "还不能应用": "Cannot apply yet",
    "应用完成": "Apply complete",
    "正在应用鼠标方案": "Applying cursor scheme",
    "还不能生成": "Cannot build yet",
    "选择安装包保存位置": "Choose installer output folder",
    "生成完成": "Build complete",
    "正在生成安装包": "Building installer",
    "已恢复": "Restored",
    "已恢复应用前鼠标方案": "Restored the previous cursor scheme",
    "正在恢复鼠标方案": "Restoring cursor scheme",
    "删除完成": "Delete complete",
    "已删除：": "Deleted: ",
    "删除失败": "Delete failed",
    "操作失败": "Operation failed",
    "完成": "Complete",
    "失败": "Failed",
    "九宫格": "Grid",
    "资源已添加": "Resources added",
    "已导入 ": "Imported ",
    " 个方案": " schemes",
    " 个鼠标状态": " cursor states",
    "导入资源包或安装器": "Import resource package or installer",
    "导入资源文件夹": "Import resource folder",
    "点击时间框可选择时间，也可以手写具体时间。留空则不切换。": "Click a time field to choose a time, or type one manually. Leave blank to skip.",
    "应用时间切换": "Apply time switching",
    "时间切换已保存并开启后台自启动": "Time switching was saved and background startup was enabled.",
    "按固定间隔自动切换方案。选择“随机方案”时每次从方案库随机挑选。": "Switch at a fixed interval. Random scheme picks from the library each time.",
    "启用计时切换": "Enable timer switching",
    "应用计时切换": "Apply timer switching",
    "计时切换已保存并开启后台自启动": "Timer switching was saved and background startup was enabled.",
    "切换设置已保存": "Switching settings saved",
    "切换设置已保存并按当前状态应用": "Switching settings saved and applied to the current state.",
    "星期切换已保存并开启后台自启动": "Weekday switching was saved and background startup was enabled.",
    "选择鼠标文件存放位置": "Choose cursor file location",
    "设置已应用": "Settings applied",
    "没有可用的 GitHub Release": "No available GitHub Release",
    "仓库暂无 Release，不能自动下载。最新提交：": "The repository has no Release for automatic download. Latest commit: ",
    "当前已是最新版本：": "You are already on the latest version: ",
    "已下载：": "Downloaded: ",
    "。源码模式不会自动替换。": ". Source mode will not replace the app automatically.",
    "恢复鼠标方案": "Restore cursor scheme",
    "程序：": "App: ",
    "版本：": "Version: ",
    "当前提交：": "Commit: ",
    "程序目录：": "App folder: ",
    "数据目录：": "Data folder: ",
    "鼠标文件目录：": "Cursor folder: ",
    "安装包目录：": "Installer folder: ",
    "自启动启用：": "Startup enabled: ",
    "Run 项：": "Run entry: ",
    "启动快捷方式：": "Startup shortcut: ",
    "任务计划：": "Scheduled task: ",
    "诊断信息已复制到剪贴板": "Diagnostic info copied to clipboard.",
    "替换鼠标指针": "Replacement cursors",
    "添加资源": "Add resource",
    "清空资源": "Clear resources",
    "实时预览": "Live preview",
    "鼠标移入左侧配置行时同步切换": "Hover rows on the left to preview them here.",
    "预览大小": "Preview size",
    "鼠标大小": "Cursor size",
    "实时更新鼠标大小": "Live cursor size",
    "拖动可实时调整系统鼠标大小，应用和安装包会包含当前大小。": "Drag to update Windows cursor size live. Apply and installers include this size.",
    "正常选择": "Normal select",
    "帮助选择": "Help select",
    "后台运行": "Working in background",
    "忙": "Busy",
    "精确选择": "Precision select",
    "文本选择": "Text select",
    "手写": "Handwriting",
    "不可用": "Unavailable",
    "垂直调整大小": "Vertical resize",
    "水平调整大小": "Horizontal resize",
    "沿对角线调整大小 1": "Diagonal resize 1",
    "沿对角线调整大小 2": "Diagonal resize 2",
    "移动": "Move",
    "候选": "Alternate select",
    "链接选择": "Link select",
    "位置选择": "Location select",
    "个人选择": "Person select",
    "普通箭头": "Default pointer",
    "帮助提示": "Help pointer",
    "系统忙碌": "System busy",
    "准星": "Crosshair",
    "文本输入": "Text input",
    "手写笔": "Pen",
    "禁止": "Blocked",
    "上下拖动": "Vertical drag",
    "左右拖动": "Horizontal drag",
    "左上右下": "Top-left to bottom-right",
    "右上左下": "Top-right to bottom-left",
    "四向移动": "Four-way move",
    "候选选择": "Alternate choice",
    "链接": "Link",
    "位置": "Location",
    "个人": "Person",
    "鼠标大小设置": "Cursor size settings",
    "应用": "Apply",
    "生成安装包": "Build installer",
    "恢复": "Restore",
    "恢复应用前方案": "Restore previous scheme",
    "选择、导入、预览并应用鼠标指针方案": "Choose, import, preview, and apply cursor schemes.",
    "拖入 zip/rar/7z/exe 或文件夹开始导入鼠标方案": "Drop a zip/rar/7z/exe file or folder to import cursor schemes.",
    "导入后会告诉你哪些是可直接应用的方案，哪些只是资源包。": "After import, the app will show which items can be applied and which are resource packs.",
    "打开在线资源库下载更多鼠标方案。": "Open the online library to download more cursor schemes.",
    "打开在线资源库下载文件，放入鼠标文件目录后点击刷新。": "Open the online library, download files into the cursor folder, then refresh.",
    "在线资源库": "Online library",
    "导入资源": "Import resources",
    "刷新": "Refresh",
    "恢复上一份鼠标方案": "Restore previous scheme",
    "暂无资源": "No resources",
    "拖动鼠标资源到此可以快速替换鼠标文件": "Drop cursor resources here to replace files quickly.",
    "拖入文件即可导入或替换当前选中项": "Drop files to import or replace the selected item.",
    "支持拖入 .cur / .ani / 图片 / zip / rar / 7z / exe": "Supports .cur / .ani / images / zip / rar / 7z / exe.",
    "拖入压缩包、安装器或文件夹添加到资源库": "Drop archives, installers, or folders to add to the library.",
    "未选择": "Not selected",
    "星期一": "Monday",
    "星期二": "Tuesday",
    "星期三": "Wednesday",
    "星期四": "Thursday",
    "星期五": "Friday",
    "星期六": "Saturday",
    "星期日": "Sunday",
    "根据星期自动应用对应方案。留空则当天不切换。": "Apply schemes by weekday. Leave empty to skip that day.",
    "应用星期切换": "Apply weekday switching",
}


EN_TO_CN = {value: key for key, value in CN_TO_EN.items()}


def ui_english_enabled(backend) -> bool:
    return backend.load_settings().get("english_enabled", "false").lower() in {"1", "true", "yes", "on"}


def tr_text(text: str, english: bool) -> str:
    if not english:
        return text
    if text in CN_TO_EN:
        return CN_TO_EN[text]
    if text == "让新手小白也能用，让鼠标指针制作者能方便编辑和生成。":
        return "Mission: make cursor management simple for beginners and practical for cursor creators."
    if text.startswith("当前配置："):
        return text.replace("当前配置：", "Current: ", 1)
    if text.startswith("下次切换："):
        return text.replace("下次切换：", "Next: ", 1)
    if text.startswith("自启动状态：未开启"):
        return text.replace("自启动状态：未开启", "Startup: Off", 1)
    if text.startswith("自启动状态：正常"):
        return text.replace("自启动状态：正常", "Startup: OK", 1).replace("注册表", "Registry").replace("启动文件夹", "Startup folder").replace("任务计划", "Task Scheduler").replace("任务计划受限，已使用普通自启动方式", "Task Scheduler is restricted; regular startup is being used.")
    if text.startswith("版本："):
        return text.replace("版本：", "Version: ", 1).replace("当前提交：", "Commit: ")
    return text


def set_translated_text(widget, text: str, backend) -> None:
    widget.setProperty("_zh_text", text)
    widget.setText(tr_text(text, ui_english_enabled(backend)))


def restore_cn_text(text: str) -> str:
    return EN_TO_CN.get(text, text)


def apply_widget_language(root: QWidget, english: bool) -> None:
    widgets = list(root.findChildren(QLabel)) + list(root.findChildren(QAbstractButton))
    for widget in widgets:
        text = widget.text()
        if not text:
            continue
        original = widget.property("_zh_text")
        if original is None:
            original = restore_cn_text(text)
            widget.setProperty("_zh_text", original)
        widget.setText(tr_text(str(original), english))


class GuiCommandBridge(QObject):
    showRequested = Signal()


def resource_filter_reason(path: Path) -> str:
    return core_importer.resource_filter_reason(path)


def create_file_dialog(
    parent: QWidget | None,
    title: str,
    directory: str,
    name_filter: str = "",
    *,
    file_mode: QFileDialog.FileMode = QFileDialog.FileMode.ExistingFile,
    accept_mode: QFileDialog.AcceptMode = QFileDialog.AcceptMode.AcceptOpen,
) -> QFileDialog:
    dialog = QFileDialog(parent)
    dialog.setWindowTitle(title)
    if directory:
        dialog.setDirectory(directory)
    if name_filter:
        dialog.setNameFilter(name_filter)
    dialog.setFileMode(file_mode)
    dialog.setAcceptMode(accept_mode)
    return dialog


def open_file_name(parent: QWidget | None, title: str, directory: str, name_filter: str) -> str:
    dialog = create_file_dialog(parent, title, directory, name_filter)
    return dialog.selectedFiles()[0] if dialog.exec() == QDialog.Accepted and dialog.selectedFiles() else ""


def open_file_names(parent: QWidget | None, title: str, directory: str, name_filter: str) -> list[str]:
    dialog = create_file_dialog(parent, title, directory, name_filter, file_mode=QFileDialog.FileMode.ExistingFiles)
    return dialog.selectedFiles() if dialog.exec() == QDialog.Accepted else []


def existing_directory(parent: QWidget | None, title: str, directory: str) -> str:
    dialog = create_file_dialog(parent, title, directory, file_mode=QFileDialog.FileMode.Directory)
    dialog.setOption(QFileDialog.Option.ShowDirsOnly, True)
    return dialog.selectedFiles()[0] if dialog.exec() == QDialog.Accepted and dialog.selectedFiles() else ""


def save_file_name(parent: QWidget | None, title: str, path: str, name_filter: str) -> str:
    dialog = create_file_dialog(
        parent,
        title,
        str(Path(path).parent) if path else "",
        name_filter,
        file_mode=QFileDialog.FileMode.AnyFile,
        accept_mode=QFileDialog.AcceptMode.AcceptSave,
    )
    if path:
        dialog.selectFile(str(Path(path).name))
    return dialog.selectedFiles()[0] if dialog.exec() == QDialog.Accepted and dialog.selectedFiles() else ""


POPUP_LAYER_QSS = """
QMenu {
    background-color: #ffffff;
    border: 1px solid #dbe4f0;
    border-radius: 8px;
    padding: 5px;
    color: #0f172a;
}
QMenu::item {
    min-height: 26px;
    padding: 6px 18px;
    border-radius: 6px;
    background-color: transparent;
}
QMenu::item:selected {
    background-color: #eef6ff;
    color: #0f172a;
}
QMenu::separator {
    height: 1px;
    background: #e2e8f0;
    margin: 5px 8px;
}
QMenu, QFrame, QListView, QListWidget {
    background-color: #ffffff;
}
QListView, QListWidget {
    background-color: #ffffff;
    border: none;
    border-radius: 0;
    padding: 2px;
    color: #0f172a;
    outline: 0;
    selection-background-color: #eef6ff;
    selection-color: #0f172a;
}
QListView::viewport, QListWidget::viewport {
    background-color: #ffffff;
    border: none;
}
QListView::item, QListWidget::item {
    min-height: 28px;
    padding: 5px 8px;
    border-radius: 6px;
}
QListView::item:selected, QListWidget::item:selected {
    background-color: #eef6ff;
    color: #0f172a;
}
"""

_COMBO_MENU_PATCHED = False


def polish_combo_menu(menu):
    if menu is None:
        return menu
    try:
        menu.setAttribute(Qt.WA_TranslucentBackground, False)
        menu.setWindowFlag(Qt.NoDropShadowWindowHint, True)
        menu.setStyleSheet(POPUP_LAYER_QSS)
        menu.setAutoFillBackground(True)
        if menu.layout():
            menu.layout().setContentsMargins(1, 1, 1, 1)
        menu.setGraphicsEffect(None)
    except Exception:
        pass
    for name in ("view", "listWidget"):
        view = getattr(menu, name, None)
        if view is None:
            continue
        try:
            view.setStyleSheet(POPUP_LAYER_QSS)
            view.setAutoFillBackground(True)
            view.viewport().setAutoFillBackground(True)
            view.viewport().setStyleSheet("background-color: #ffffff; border: none;")
            view.setGraphicsEffect(None)
        except Exception:
            pass
    return menu


def install_combo_menu_patch() -> None:
    global _COMBO_MENU_PATCHED
    if _COMBO_MENU_PATCHED:
        return
    try:
        from qfluentwidgets.components.widgets.combo_box import ComboBoxBase
    except Exception:
        return
    original = getattr(ComboBoxBase, "_mouse_pointer_original_create_combo_menu", None)
    if original is None:
        original = ComboBoxBase._createComboMenu
        setattr(ComboBoxBase, "_mouse_pointer_original_create_combo_menu", original)

    def patched_create_combo_menu(self):
        menu = original(self)
        try:
            if self.width() > 0:
                menu.setMinimumWidth(self.width())
        except Exception:
            pass
        return polish_combo_menu(menu)

    ComboBoxBase._createComboMenu = patched_create_combo_menu
    _COMBO_MENU_PATCHED = True


def apply_popup_layer_style(app: QApplication, *, force: bool = False) -> None:
    install_combo_menu_patch()
    if app.property("mousePointerPopupLayerStyled") and not force:
        return
    current = app.styleSheet() or ""
    if POPUP_LAYER_QSS.strip() not in current:
        app.setStyleSheet(current + "\n" + POPUP_LAYER_QSS)
    app.setProperty("mousePointerPopupLayerStyled", True)


def style_popup_menu(menu: QMenu) -> QMenu:
    return polish_combo_menu(menu)


class MousePointerFluentWindow(FluentWindow):
    def __init__(self, backend, start_hidden: bool = False):
        super().__init__()
        self.backend = backend
        self.exiting = False
        self.start_hidden = start_hidden
        self.trayIcon: QSystemTrayIcon | None = None
        self.commandSocket = None
        self.commandStop = threading.Event()
        self.lastScheduleKey = ""
        self.lastTimerAt = 0.0
        self.timerScheduleIndex = 0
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

        self.schemePage = SchemePage(
            backend,
            self,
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
            drop_area_cls=DropArea,
            cursor_preview_cls=CursorPreview,
            open_file_names=open_file_names,
            existing_directory=existing_directory,
            open_url=open_url_no_console,
            cursor_summary_text=cursor_kind_summary_text,
            style_summary_chip=style_summary_chip,
        )
        self.switchPage = SwitchPage(backend, self.schemePage, self)
        self.settingsPage = SettingsPage(
            backend,
            self,
            existing_directory=existing_directory,
            open_path=open_path_no_console,
            open_url=open_url_no_console,
            translate_text=tr_text,
            english_enabled=ui_english_enabled,
        )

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
        self.navigationInterface.setMinimumWidth(nav_width)
        self.navigationInterface.setMaximumWidth(nav_width)
        self.createTrayIcon()
        self.applyLanguage()
        self.scheduleTimer = QTimer(self)
        self.scheduleTimer.timeout.connect(self.checkScheduledSwitch)
        self.scheduleTimer.start(1000)
        self.startupLoaded = False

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
        self.switchPage.refreshSchemeBoxes()
        self.settingsPage.refreshStartupStatus()
        self.backend.startup_timing_mark("startup.deferred_load_complete")
        self.backend.startup_timing_flush()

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
        self.settingsPage.refreshStartupStatus()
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
        if not scheme:
            return
        self.backend.apply_library_scheme(scheme)
        self.schemePage.schemeBox.setCurrentText(scheme)
        self.schemePage.loadScheme(scheme)
        self.refreshRuntimeStatus()

    def createTrayIcon(self):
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
                    if payload.get("token") == token and payload.get("command") == "show":
                        bridge.showRequested.emit()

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
        self.exiting = True
        if self.trayIcon:
            self.trayIcon.hide()
        QApplication.quit()

    def checkScheduledSwitch(self):
        if not (self.settingsPage.autostart.isChecked() or self.backend.auto_start_enabled()):
            return
        try:
            schedule_items, week_items = self.backend.load_schedule_state()
            now = datetime.now()
            has_fast_mode = any(item.get("mode") in {"input", "timer"} for item in schedule_items)
            target_interval = 250 if any(item.get("mode") == "input" for item in schedule_items) else 1000 if has_fast_mode else 10000
            if self.scheduleTimer.interval() != target_interval:
                self.scheduleTimer.setInterval(target_interval)
            for item in schedule_items:
                if item.get("mode") == "input":
                    state = self.backend.current_input_state()
                    scheme = item.get(f"{state}_scheme", "")
                    key = f"input|{state}|{scheme}"
                    if scheme and key != self.lastScheduleKey:
                        picked = self.backend.resolve_input_switch_scheme(item, state)
                        if picked:
                            self.applyScheduledScheme(picked, last_key=key)
                        self.lastScheduleKey = key
                    continue
                if item.get("mode") == "timer":
                    interval = max(1, int(item.get("interval_seconds") or 0))
                    if __import__("time").time() - self.lastTimerAt >= interval:
                        scheme = self.backend.pick_scheduled_scheme(item.get("scheme", ""), item.get("order", "顺序"), self.timerScheduleIndex, item.get("selected_schemes"))
                        self.timerScheduleIndex += 1
                        self.lastTimerAt = __import__("time").time()
                        if scheme:
                            self.applyScheduledScheme(scheme, timer_applied=True)
                    continue
                scheme = item.get("scheme", "")
                key = f"{now:%Y-%m-%d}|{item.get('time')}|{scheme}"
                if scheme and item.get("time") == now.strftime("%H:%M") and key != self.lastScheduleKey:
                    picked = self.backend.pick_scheduled_scheme(scheme, item.get("order", "顺序"), 0)
                    if picked:
                        self.applyScheduledScheme(picked, last_key=key)
                    self.lastScheduleKey = key
                    return
            scheme = week_items.get(str(now.weekday()))
            key = f"{now:%Y-%m-%d}|week|{scheme}"
            if scheme and key != self.lastScheduleKey:
                picked = self.backend.pick_scheduled_scheme(scheme, "随机", 0) if scheme == self.backend.RANDOM_SCHEME_VALUE else scheme
                if picked:
                    self.applyScheduledScheme(picked, last_key=key)
                self.lastScheduleKey = key
        except Exception as exc:
            self.backend.log_error("Fluent 后台切换失败", exc)

    def closeEvent(self, event):
        if self.exiting:
            event.accept()
            return
        try:
            if self.settingsPage.autostart.isChecked() or self.backend.auto_start_enabled():
                self.backend.set_auto_start(True)
            if self.backend.hide_taskbar_icon_enabled():
                self.backend.start_background_process()
            else:
                self.backend.start_tray_process()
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
                    if time.time() - self.lastTimerAt >= interval:
                        scheme = self.backend.pick_scheduled_scheme(item.get("scheme", ""), item.get("order", "顺序"), self.timerScheduleIndex, item.get("selected_schemes"))
                        self.timerScheduleIndex += 1
                        self.lastTimerAt = time.time()
                        if scheme:
                            self.backend.apply_library_scheme(scheme)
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
                picked = self.backend.pick_scheduled_scheme(scheme, "随机", 0) if scheme == self.backend.RANDOM_SCHEME_VALUE else scheme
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


def run_app(backend, start_hidden: bool = False) -> None:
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
        if window.trayIcon and not backend.hide_taskbar_icon_enabled():
            window.trayIcon.show()
            window.trayIcon.showMessage(backend.APP_NAME, "已在后台运行。", QSystemTrayIcon.Information, 1800)
    else:
        window.centerOnScreen()
        window.show()
        window.forceWindowVisible()
        backend.startup_timing_mark("startup.first_window_visible")
        backend.startup_timing_flush()
        QTimer.singleShot(0, window.finishStartupLoad)
        QTimer.singleShot(250, window.openFromTray)
    app.exec()
