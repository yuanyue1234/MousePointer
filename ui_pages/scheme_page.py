from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import threading
import time
from collections import OrderedDict
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
from PySide6.QtCore import QSize, Qt, QTimer, Signal
from PySide6.QtGui import QIcon, QKeySequence, QPixmap, QShortcut
from PySide6.QtWidgets import (
    QDialog,
    QGridLayout,
    QHBoxLayout,
    QInputDialog,
    QMessageBox,
    QProgressBar,
    QSizePolicy,
    QSplitter,
    QVBoxLayout,
    QWidget,
)
from qfluentwidgets import (
    BodyLabel,
    CaptionLabel,
    CardWidget,
    ComboBox,
    FluentIcon as FIF,
    InfoBar,
    InfoBarPosition,
    PrimaryPushButton,
    PushButton,
    ScrollArea,
    SegmentedWidget,
    StrongBodyLabel,
    SubtitleLabel,
    SwitchButton,
    ToggleButton,
    ToolButton,
)

from cursor_core.editor_save import EditorSaveRequest, EditorSaveResult, persist_editor_save
from cursor_core.editor_state import (
    EditorDraftSnapshot,
    append_unique_resource,
    capture_draft_snapshot,
    remove_resource,
    replace_role,
    unassign_role,
)
from cursor_core.exporter import CURSOR_PACKAGE_MANIFEST, stage_scheme_payload
from cursor_core.importer import (
    ARCHIVE_RESOURCE_EXTS,
    DOCUMENT_RESOURCE_EXTS,
    EXTRA_RESOURCE_EXTS,
    replacement_resource_content_reason,
    resource_content_fingerprint,
)
from cursor_core.preview import fit_alpha_to_canvas

from .common import TaskSignal
from .editor_controller import EditorSaveController, EditorSaveFailure
from .i18n import set_translated_text as default_set_translated_text
from .i18n import tr_text as default_tr_text
from .i18n import ui_english_enabled as default_ui_english_enabled
from .io_helpers import existing_directory as default_existing_directory
from .io_helpers import open_file_name as default_open_file_name
from .io_helpers import open_file_names as default_open_file_names
from .io_helpers import open_path_no_console as default_open_path
from .io_helpers import open_url_no_console as default_open_url
from .io_helpers import resource_filter_reason as default_resource_filter_reason
from .io_helpers import save_file_name as default_save_file_name
from .preview_controller import PreviewController
from .scheme_widgets import (
    CursorRow,
    DropArea,
    ExtraResourceItem,
    HotspotDialog,
    PreviewPane,
    ReplacementDropArea,
    SegmentedSizeBar,
    pixmap_from_image,
    role_icon_path,
)

LOADING_SCHEME_LABEL = "正在加载方案..."


class SchemePage(QWidget):
    cursorSizeFinished = Signal(object)

    def __init__(
        self,
        backend,
        parent=None,
        *,
        library_events=None,
        preview_controller=None,
        open_path=None,
        open_url=None,
        open_file_name=None,
        open_file_names=None,
        existing_directory=None,
        save_file_name=None,
        resource_filter_reason=None,
        ui_english_enabled=None,
        tr_text=None,
        set_translated_text=None,
    ):
        super().__init__(parent)
        self.backend = backend
        self.libraryEvents = library_events
        self.previewController = preview_controller or PreviewController(self)
        self.open_path = open_path or default_open_path
        self.open_url = open_url or default_open_url
        self.open_file_name = open_file_name or default_open_file_name
        self.open_file_names = open_file_names or default_open_file_names
        self.existing_directory = existing_directory or default_existing_directory
        self.save_file_name = save_file_name or default_save_file_name
        self.resource_filter_reason = resource_filter_reason or default_resource_filter_reason
        self.ui_english_enabled = ui_english_enabled or default_ui_english_enabled
        self.tr_text = tr_text or default_tr_text
        self.set_translated_text = set_translated_text or default_set_translated_text
        self.rows: dict[str, CursorRow] = {}
        self.selected: dict[str, Path] = {}
        self.hotspots: dict[str, tuple[float, float]] = {}
        self.extraFiles: list[Path] = []
        self.resourceSources: dict[str, Path] = {}
        self.undoStack: list[EditorDraftSnapshot] = []
        self.redoStack: list[EditorDraftSnapshot] = []
        self.historyLimit = 50
        self.deletedSchemes: dict[str, object] = {}
        self.schemeRevision = 0
        self._saveGeneration = 0
        self._saveActions: dict[str, tuple[object, object | None]] = {}
        self.current_preview = "Arrow"
        self.sizeLevel = 3
        self._persistCursorSize = False
        self._schemeNamesCache: list[str] | None = None
        self._allSchemeNamesCache: list[str] | None = None
        self._schemeDisplayNameCache: dict[str, str] = {}
        self.animationFrames: list[tuple[QPixmap, tuple[float, float], int]] = []
        self.animationIndex = 0
        self.animationPixmapCache: OrderedDict[tuple, list[tuple[QPixmap, tuple[float, float], int]]] = OrderedDict()
        self.animationStartedAt = 0.0
        self.previewGeneration = 0
        self.schemeIconGeneration = 0
        self.schemeIconQueue: list[tuple[int, str, object, Path | None]] = []
        self.schemeIconBatchScheduled = False
        self.schemeIconCache: OrderedDict[tuple, QPixmap] = OrderedDict()
        self.loadingScheme = False
        self.importSkipped: list[str] = []
        self.importFailed: list[str] = []
        self.importResourceOnly: list[str] = []
        self.importFiltered: list[str] = []
        self.recordImportFilters = False
        self.currentTaskCancel: threading.Event | None = None
        self.taskRunning = False
        self._sizeApplyLock = threading.Lock()
        self._pendingCursorSize: tuple[int, int, str, threading.Event] | None = None
        self._sizeApplyGeneration = 0
        self._sizeApplyCancel: threading.Event | None = None
        self._sizeApplyWorkerRunning = False
        self.cursorSizeFinished.connect(self.finishCursorSize)
        self.animationTimer = QTimer(self)
        self.animationTimer.timeout.connect(self.nextAnimationFrame)
        self.sizeApplyTimer = QTimer(self)
        self.sizeApplyTimer.setSingleShot(True)
        self.sizeApplyTimer.timeout.connect(self.applyCurrentCursorSize)
        self.splitterSaveTimer = QTimer(self)
        self.splitterSaveTimer.setSingleShot(True)
        self.splitterSaveTimer.timeout.connect(self.persistPreviewWidth)
        self.poolSplitterSaveTimer = QTimer(self)
        self.poolSplitterSaveTimer.setSingleShot(True)
        self.poolSplitterSaveTimer.timeout.connect(self.persistReplacementHeight)
        self.replacementExpanded = False
        self._compactMode = False
        self._wideSplitterSizes = [760, 430]
        self.editorSaveController = EditorSaveController(
            lambda request: persist_editor_save(request, self.backend.ROLE_BY_REG, self.backend.convert_to_cursor),
            self,
        )
        self.editorSaveController.saveStarted.connect(self.startEditorSave)
        self.editorSaveController.saved.connect(self.finishEditorSave)
        self.editorSaveController.failed.connect(self.failEditorSave)

        root = QVBoxLayout(self)
        self.rootLayout = root
        root.setContentsMargins(22, 18, 22, 18)
        root.setSpacing(10)
        self.splitter = QSplitter(Qt.Horizontal)
        self.splitter.setChildrenCollapsible(False)
        self.splitter.setHandleWidth(10)
        self.splitter.setStyleSheet("QSplitter::handle { background: transparent; } QSplitter::handle:hover { background: #dbeafe; border-radius: 4px; }")
        root.addWidget(self.splitter, 1)

        left = QWidget()
        self.leftPane = left
        left.setMinimumWidth(340)
        left.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Expanding)
        left_layout = QVBoxLayout(left)
        left_layout.setContentsMargins(0, 0, 0, 0)
        left_layout.setSpacing(12)

        header = QHBoxLayout()
        header.addWidget(SubtitleLabel("鼠标方案"))
        header.addStretch(1)
        self.currentSchemeName = StrongBodyLabel("暂无方案")
        self.currentSchemeName.setAlignment(Qt.AlignRight)
        self.currentSchemeName.setMaximumWidth(320)
        header.addWidget(self.currentSchemeName)
        left_layout.addLayout(header)

        self.schemeBox = ComboBox(left)
        self.schemeBox.hide()
        self.schemeBox.currentTextChanged.connect(self.onSchemeSelected)
        self.schemeButtons: dict[str, ToggleButton] = {}
        self.schemePicker = QWidget()
        picker_layout = QHBoxLayout(self.schemePicker)
        picker_layout.setContentsMargins(0, 0, 0, 0)
        picker_layout.setSpacing(10)
        self.schemePreviousButton = ToolButton()
        self.schemePreviousButton.setIcon(FIF.PAGE_LEFT)
        self.schemePreviousButton.setToolTip("向前查看更多方案")
        self.schemePreviousButton.setFixedSize(42, 64)
        self.schemeNextButton = ToolButton()
        self.schemeNextButton.setIcon(FIF.PAGE_RIGHT)
        self.schemeNextButton.setToolTip("向后查看更多方案")
        self.schemeNextButton.setFixedSize(42, 64)
        self.schemeScroll = ScrollArea()
        self.schemeScroll.setFixedHeight(76)
        self.schemeScroll.setWidgetResizable(False)
        self.schemeScroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.schemeScroll.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.schemeScroll.setStyleSheet("QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget { background: transparent; border: none; }")
        self.schemePickerWidget = QWidget()
        self.schemePickerWidget.setStyleSheet("background: transparent;")
        self.schemeButtonLayout = QHBoxLayout(self.schemePickerWidget)
        self.schemeButtonLayout.setContentsMargins(0, 4, 0, 4)
        self.schemeButtonLayout.setSpacing(10)
        self.schemeButtonLayout.setAlignment(Qt.AlignLeft)
        self.schemeScroll.setWidget(self.schemePickerWidget)
        picker_layout.addWidget(self.schemePreviousButton)
        picker_layout.addWidget(self.schemeScroll, 1)
        picker_layout.addWidget(self.schemeNextButton)
        self.schemePreviousButton.clicked.connect(lambda: self.scrollSchemePicker(-360))
        self.schemeNextButton.clicked.connect(lambda: self.scrollSchemePicker(360))
        left_layout.addWidget(self.schemePicker)

        toolbar = QHBoxLayout()
        toolbar.setSpacing(8)
        self.newButton = ToolButton()
        self.newButton.setIcon(FIF.ADD)
        self.newButton.setToolTip("新建方案")
        self.renameButton = ToolButton()
        self.renameButton.setIcon(FIF.EDIT)
        self.renameButton.setToolTip("重命名当前方案")
        self.deleteButton = ToolButton()
        self.deleteButton.setIcon(FIF.DELETE)
        self.deleteButton.setToolTip("删除当前方案")
        self.undoButton = ToolButton()
        self.undoButton.setIcon(FIF.RETURN)
        self.undoButton.setToolTip("撤销上一步 (Ctrl+Z)")
        self.redoButton = ToolButton()
        self.redoButton.setIcon(FIF.ROTATE)
        self.redoButton.setToolTip("重做上一步 (Ctrl+Y)")
        self.importButton = ToolButton()
        self.importButton.setIcon(FIF.DOWNLOAD)
        self.importButton.setToolTip("导入压缩包、安装器或光标文件")
        self.importFolderButton = ToolButton()
        self.importFolderButton.setIcon(FIF.FOLDER)
        self.importFolderButton.setToolTip("导入文件夹")
        self.legacyImportButton = ToolButton()
        self.legacyImportButton.setIcon(FIF.FOLDER_ADD)
        self.legacyImportButton.setToolTip("导入旧版已安装鼠标样式")
        for button in [self.newButton, self.renameButton, self.deleteButton, self.undoButton, self.redoButton, self.importButton, self.importFolderButton, self.legacyImportButton]:
            button.setFixedSize(42, 42)
            toolbar.addWidget(button)
        toolbar.addStretch(1)
        left_layout.addLayout(toolbar)

        self.emptyGuide = CardWidget()
        empty_layout = QVBoxLayout(self.emptyGuide)
        empty_layout.setContentsMargins(16, 14, 16, 14)
        empty_layout.setSpacing(10)
        empty_title = StrongBodyLabel("拖入 zip/rar/7z/exe 或文件夹开始导入鼠标方案")
        empty_actions = QHBoxLayout()
        self.emptyImportButton = PrimaryPushButton("导入压缩包")
        self.emptyImportButton.setIcon(FIF.DOWNLOAD)
        self.emptyImportFolderButton = PushButton("导入文件夹")
        self.emptyImportFolderButton.setIcon(FIF.FOLDER)
        self.emptyOnlineLibraryButton = PushButton("在线资源库")
        self.emptyOnlineLibraryButton.setIcon(FIF.LINK)
        empty_actions.addWidget(self.emptyImportButton)
        empty_actions.addWidget(self.emptyImportFolderButton)
        empty_actions.addWidget(self.emptyOnlineLibraryButton)
        empty_actions.addStretch(1)
        empty_layout.addWidget(empty_title)
        empty_layout.addLayout(empty_actions)
        left_layout.addWidget(self.emptyGuide)

        self.dropArea = DropArea("拖入 zip/rar/7z/exe 或文件夹开始导入鼠标方案")
        self.dropArea.dropped.connect(self.handleDropped)
        left_layout.addWidget(self.dropArea)

        self.scroll = ScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.scroll.setStyleSheet("QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget { background: transparent; border: none; }")
        self.rowWidget = QWidget()
        self.rowWidget.setStyleSheet("background: transparent;")
        self.rowLayout = QGridLayout(self.rowWidget)
        self.rowLayout.setContentsMargins(2, 2, 8, 2)
        self.rowLayout.setHorizontalSpacing(10)
        self.rowLayout.setVerticalSpacing(10)
        for role in self.backend.CURSOR_ROLES:
            row = CursorRow(backend, role, len(self.rows))
            row.selected.connect(self.selectRole)
            row.picked.connect(self.pickFileForRole)
            row.dropped.connect(self.applyFileToRole)
            row.previewClicked.connect(self.editHotspotForRole)
            row.removeRequested.connect(self.unassignRoleToPool)
            row.navigationRequested.connect(self.navigateRole)
            self.rows[role.reg_name] = row
            index = len(self.rows) - 1
            self.rowLayout.addWidget(row, index // 2, index % 2)
        self.rowLayout.setColumnStretch(0, 1)
        self.rowLayout.setColumnStretch(1, 1)
        self.scroll.setWidget(self.rowWidget)

        self.extraBox = ReplacementDropArea()
        self.extraBox.setObjectName("extraBox")
        self.extraBox.setMinimumHeight(112)
        self.extraBox.setStyleSheet("#extraBox { background: rgba(255, 255, 255, 0.82); border: none; border-radius: 8px; }")
        self.extraBox.dropped.connect(self.handleExtraDropped)
        extra_layout = QVBoxLayout(self.extraBox)
        extra_layout.setContentsMargins(12, 10, 12, 10)
        extra_layout.setSpacing(8)
        extra_header = QHBoxLayout()
        self.extraTitle = StrongBodyLabel("替换鼠标指针")
        self.extraAddButton = ToolButton()
        self.extraAddButton.setIcon(FIF.ADD)
        self.extraAddButton.setToolTip("添加替换资源")
        self.extraAddButton.setFixedSize(38, 38)
        self.extraClearButton = ToolButton()
        self.extraClearButton.setIcon(FIF.DELETE)
        self.extraClearButton.setToolTip("清空替换资源")
        self.extraClearButton.setFixedSize(38, 38)
        self.extraExpandButton = ToolButton()
        self.extraExpandButton.setIcon(FIF.FULL_SCREEN)
        self.extraExpandButton.setToolTip("展开替换区")
        self.extraExpandButton.setAccessibleName("展开替换鼠标指针区域")
        self.extraExpandButton.setFixedSize(38, 38)
        extra_header.addWidget(self.extraTitle)
        extra_header.addStretch(1)
        extra_header.addWidget(self.extraAddButton)
        extra_header.addWidget(self.extraClearButton)
        extra_header.addWidget(self.extraExpandButton)
        extra_layout.addLayout(extra_header)
        self.extraScroll = ScrollArea()
        self.extraScroll.setWidgetResizable(True)
        self.extraScroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.extraScroll.setStyleSheet("QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget { background: transparent; border: none; }")
        self.extraWidget = QWidget()
        self.extraWidget.setStyleSheet("background: transparent;")
        self.extraGrid = QGridLayout(self.extraWidget)
        self.extraGrid.setContentsMargins(0, 0, 0, 0)
        self.extraGrid.setHorizontalSpacing(8)
        self.extraGrid.setVerticalSpacing(8)
        self.extraScroll.setWidget(self.extraWidget)
        extra_layout.addWidget(self.extraScroll, 1)

        self.leftWorkSplitter = QSplitter(Qt.Vertical)
        self.leftWorkSplitter.setChildrenCollapsible(False)
        self.leftWorkSplitter.setHandleWidth(10)
        self.leftWorkSplitter.setStyleSheet(
            "QSplitter::handle { background: transparent; } "
            "QSplitter::handle:hover { background: #dbeafe; border-radius: 4px; }"
        )
        self.leftWorkSplitter.addWidget(self.scroll)
        self.leftWorkSplitter.addWidget(self.extraBox)
        self.leftWorkSplitter.setStretchFactor(0, 1)
        self.leftWorkSplitter.setStretchFactor(1, 0)
        left_layout.addWidget(self.leftWorkSplitter, 1)

        right = CardWidget()
        self.rightPane = right
        right.setMinimumWidth(400)
        right.setMaximumWidth(640)
        right.setSizePolicy(QSizePolicy.Preferred, QSizePolicy.Expanding)
        right_shell_layout = QVBoxLayout(right)
        right_shell_layout.setContentsMargins(0, 0, 0, 0)
        right_shell_layout.setSpacing(0)
        self.rightScroll = ScrollArea()
        self.rightScroll.setWidgetResizable(True)
        self.rightScroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.rightScroll.setStyleSheet("QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget { background: transparent; border: none; }")
        right_content = QWidget()
        right_content.setStyleSheet("background: transparent;")
        right_layout = QVBoxLayout(right_content)
        right_layout.setContentsMargins(18, 16, 18, 18)
        right_layout.setSpacing(10)
        self.rightScroll.setWidget(right_content)
        right_shell_layout.addWidget(self.rightScroll)

        preview_header = QHBoxLayout()
        preview_header.addWidget(SubtitleLabel("实时预览"))
        preview_header.addStretch(1)
        self.sizeSettingsButton = ToolButton()
        self.sizeSettingsButton.setIcon(FIF.SETTING)
        self.sizeSettingsButton.setToolTip("打开 Windows 鼠标指针设置")
        self.sizeSettingsButton.setFixedSize(38, 38)
        preview_header.addWidget(self.sizeSettingsButton)
        right_layout.addLayout(preview_header)

        size_row = QHBoxLayout()
        size_row.setSpacing(8)
        self.sizeMinusButton = ToolButton()
        self.sizeMinusButton.setIcon(FIF.REMOVE)
        self.sizeMinusButton.setToolTip("减小鼠标")
        self.sizeMinusButton.setFixedSize(38, 38)
        self.sizePlusButton = ToolButton()
        self.sizePlusButton.setIcon(FIF.ADD)
        self.sizePlusButton.setToolTip("放大鼠标")
        self.sizePlusButton.setFixedSize(38, 38)
        self.sizeLevel = self.backend.pixels_to_size_level(self.backend.get_current_cursor_size())
        self.sizeProgress = SegmentedSizeBar()
        self.sizeProgress.setValue(self.sizeLevel)
        self.sizeText = BodyLabel("3 / 64px")
        self.sizeText.setMinimumWidth(72)
        self.sizeText.setAlignment(Qt.AlignCenter)
        size_row.addWidget(self.sizeMinusButton)
        size_row.addWidget(self.sizeProgress, 1)
        size_row.addWidget(self.sizePlusButton)
        size_row.addWidget(self.sizeText)
        self.liveSizeSwitch = SwitchButton()
        self.liveSizeSwitch.setChecked(False)
        self.liveSizeSwitch.setToolTip("开启后，加减大小会调整当前 Windows 方案")
        right_layout.addLayout(size_row)
        live_size_row = QHBoxLayout()
        live_size_row.addWidget(BodyLabel("实时更新鼠标大小"))
        live_size_row.addStretch(1)
        live_size_row.addWidget(self.liveSizeSwitch)
        right_layout.addLayout(live_size_row)
        self.liveSizeStatus = CaptionLabel("实时关闭：调整仅保存到当前编辑方案")
        self.liveSizeStatus.setWordWrap(True)
        right_layout.addWidget(self.liveSizeStatus)

        self.largePreview = PreviewPane()
        right_layout.addWidget(self.largePreview, 1)
        self.previewName = StrongBodyLabel("正常选择")
        self.previewFile = CaptionLabel("")
        self.previewFile.hide()
        right_layout.addWidget(self.previewName)

        self.applyButton = PrimaryPushButton("应用当前方案")
        self.applyButton.setIcon(FIF.ACCEPT)
        self.restoreButton = PushButton("恢复")
        self.restoreButton.setIcon(FIF.RETURN)

        right_layout.addWidget(StrongBodyLabel("导出工具"))
        export_description = BodyLabel("ZIP 包含 INF 和全部指针；安装包用于一键安装；预览图用于分享展示。")
        export_description.setWordWrap(True)
        right_layout.addWidget(export_description)
        export_row = QGridLayout()
        export_row.setHorizontalSpacing(8)
        export_row.setVerticalSpacing(8)
        self.exportZipButton = PushButton("ZIP + INF")
        self.exportZipButton.setIcon(FIF.ZIP_FOLDER)
        self.buildButton = PushButton("安装包 EXE")
        self.buildButton.setIcon(FIF.APPLICATION)
        self.exportPreviewButton = PushButton("预览图")
        self.exportPreviewButton.setIcon(FIF.IMAGE_EXPORT)
        export_row.addWidget(self.exportZipButton, 0, 0)
        export_row.addWidget(self.buildButton, 0, 1)
        export_row.addWidget(self.exportPreviewButton, 1, 0, 1, 2)
        right_layout.addLayout(export_row)

        self.status = BodyLabel("")
        self.status.setWordWrap(True)
        self.taskProgress = QProgressBar()
        self.taskProgress.setTextVisible(True)
        self.taskProgress.setVisible(False)
        self.taskProgress.setStyleSheet(
            "QProgressBar { background: #f8fafc; color: #0f172a; border: 1px solid #dbe4f0; "
            "border-radius: 6px; height: 18px; text-align: center; } "
            "QProgressBar::chunk { background: #4f8cff; border-radius: 5px; }"
        )
        self.cancelTaskButton = PushButton("取消")
        self.cancelTaskButton.setIcon(FIF.CLOSE)
        self.cancelTaskButton.setVisible(False)
        self.currentSchemeStatus = CaptionLabel("")
        self.currentSchemeStatus.hide()
        self.nextSwitchStatus = CaptionLabel("")
        self.nextSwitchStatus.hide()

        self.splitter.addWidget(left)
        self.splitter.addWidget(right)
        self.splitter.setStretchFactor(0, 1)
        self.splitter.setStretchFactor(1, 0)
        try:
            preview_width = max(400, min(640, int(self.backend.load_settings().get("scheme_preview_width", "430"))))
        except (TypeError, ValueError):
            preview_width = 430
        self._wideSplitterSizes = [760, preview_width]
        self.splitter.setSizes(self._wideSplitterSizes)
        self.splitter.splitterMoved.connect(self.savePreviewWidth)

        self.compactContainer = QWidget()
        compact_layout = QVBoxLayout(self.compactContainer)
        compact_layout.setContentsMargins(0, 0, 0, 0)
        self.compactTabs = SegmentedWidget()
        self.compactTabs.addItem("editor", "编辑", lambda: self.showCompactPane("editor"), FIF.EDIT)
        self.compactTabs.addItem("preview", "预览", lambda: self.showCompactPane("preview"), FIF.VIEW)
        self.compactTabs.setCurrentItem("editor")
        compact_layout.addWidget(self.compactTabs, 0, Qt.AlignHCenter)
        self.compactContainer.hide()
        root.insertWidget(0, self.compactContainer)

        footer = QWidget()
        footer_layout = QVBoxLayout(footer)
        footer_layout.setContentsMargins(0, 0, 0, 0)
        footer_layout.setSpacing(6)
        footer_layout.addWidget(self.taskProgress)
        footer_actions = QHBoxLayout()
        footer_actions.setSpacing(8)
        footer_actions.addWidget(self.status, 1)
        footer_actions.addWidget(self.cancelTaskButton)
        self.applyButton.setMinimumWidth(180)
        footer_actions.addWidget(self.applyButton)
        footer_actions.addWidget(self.restoreButton)
        footer_layout.addLayout(footer_actions)
        root.addWidget(footer)

        self.importButton.clicked.connect(self.importPackage)
        self.importFolderButton.clicked.connect(self.importFolder)
        self.legacyImportButton.clicked.connect(self.importLegacyLibrary)
        self.emptyImportButton.clicked.connect(self.importPackage)
        self.emptyImportFolderButton.clicked.connect(self.importFolder)
        self.emptyOnlineLibraryButton.clicked.connect(self.openOnlineLibrary)
        self.newButton.clicked.connect(self.newScheme)
        self.deleteButton.clicked.connect(self.deleteScheme)
        self.renameButton.clicked.connect(self.renameScheme)
        self.undoButton.clicked.connect(self.undoEditorChange)
        self.redoButton.clicked.connect(self.redoEditorChange)
        self.undoShortcut = QShortcut(QKeySequence.Undo, self)
        self.redoShortcut = QShortcut(QKeySequence.Redo, self)
        self.undoShortcut.activated.connect(self.undoEditorChange)
        self.redoShortcut.activated.connect(self.redoEditorChange)
        self.applyButton.clicked.connect(self.applyScheme)
        self.buildButton.clicked.connect(self.buildInstaller)
        self.exportZipButton.clicked.connect(self.exportZipPackage)
        self.exportPreviewButton.clicked.connect(self.exportPreviewScreenshot)
        self.restoreButton.clicked.connect(self.restoreCursor)
        self.cancelTaskButton.clicked.connect(self.cancelCurrentTask)
        self.sizeSettingsButton.clicked.connect(self.openPointerSettings)
        self.extraAddButton.clicked.connect(self.importExtraResources)
        self.extraClearButton.clicked.connect(self.clearExtraResources)
        self.extraExpandButton.clicked.connect(self.toggleReplacementExpanded)
        self.leftWorkSplitter.splitterMoved.connect(self.onReplacementSplitterMoved)
        self.sizeMinusButton.clicked.connect(lambda: self.changeSizeLevel(-1))
        self.sizePlusButton.clicked.connect(lambda: self.changeSizeLevel(1))
        self.sizeProgress.valueChanged.connect(lambda value: self.changeSizeLevel(value - self.sizeLevel))
        self.liveSizeSwitch.checkedChanged.connect(self.onLiveSizeChanged)
        self.onSizeChanged(self.sizeLevel)
        blocked = self.schemeBox.blockSignals(True)
        self.schemeBox.addItem(LOADING_SCHEME_LABEL)
        self.schemeBox.blockSignals(blocked)
        self.updateRuntimeInfo()
        self.updateFirstRunState()
        self.updateHistoryActions()
        self.selectRole("Arrow")
        QTimer.singleShot(0, self.restoreReplacementHeight)

    def applyResponsiveLayout(self) -> None:
        if not hasattr(self, "rightPane") or not hasattr(self, "rowLayout"):
            return
        self.setCompactMode(self.width() < 820)
        self.reflowRoleRows()
        if hasattr(self, "extraScroll"):
            columns = self.extraColumnCount()
            if getattr(self, "_extraColumns", None) != columns:
                self._extraColumns = columns
                self.updateExtraBox()

    def setCompactMode(self, compact: bool) -> None:
        compact = bool(compact)
        if compact == self._compactMode:
            return
        if compact:
            if self.splitter.count() == 2:
                self._wideSplitterSizes = self.splitter.sizes()
            self.leftPane.setMinimumWidth(0)
            self.rightPane.setMinimumWidth(0)
            self.rightPane.setMaximumWidth(16777215)
            self.compactTabs.setCurrentItem("editor")
            self.compactContainer.show()
            self._compactMode = True
            self.showCompactPane("editor")
        else:
            self._compactMode = False
            self.leftPane.show()
            self.rightPane.show()
            self.leftPane.setMinimumWidth(340)
            self.rightPane.setMinimumWidth(400)
            self.rightPane.setMaximumWidth(640)
            self.splitter.setStretchFactor(0, 1)
            self.splitter.setStretchFactor(1, 0)
            self.compactContainer.hide()
            sizes = list(self._wideSplitterSizes) if sum(self._wideSplitterSizes) > 0 else [760, 430]
            self.splitter.setSizes(sizes)
            QTimer.singleShot(0, lambda restored=sizes: self.splitter.setSizes(restored))
        QTimer.singleShot(0, self.restoreReplacementHeight)

    def showCompactPane(self, route_key: str) -> None:
        if not self._compactMode:
            return
        show_preview = route_key == "preview"
        self.leftPane.setVisible(not show_preview)
        self.rightPane.setVisible(show_preview)

    def roleColumnCount(self) -> int:
        width = self.scroll.viewport().width() if hasattr(self.scroll, "viewport") else self.width()
        return 1 if width < 620 else 2

    def reflowRoleRows(self) -> None:
        columns = self.roleColumnCount()
        if getattr(self, "_roleColumns", None) == columns:
            return
        self._roleColumns = columns
        while self.rowLayout.count():
            self.rowLayout.takeAt(0)
        for index, role in enumerate(self.backend.CURSOR_ROLES):
            self.rowLayout.addWidget(self.rows[role.reg_name], index // columns, index % columns)
        for column in range(2):
            self.rowLayout.setColumnStretch(column, 1 if column < columns else 0)

    def extraColumnCount(self) -> int:
        width = self.extraScroll.viewport().width() if hasattr(self.extraScroll, "viewport") else self.width()
        return max(2, min(8, width // 78))

    def selectRole(self, reg_name: str) -> None:
        if reg_name not in self.rows:
            return
        self.current_preview = reg_name
        for role_name, row in self.rows.items():
            row.setSelected(role_name == reg_name)
        self.updateLargePreview(reg_name)

    def navigateRole(self, reg_name: str, key: int) -> None:
        role_names = [role.reg_name for role in self.backend.CURSOR_ROLES]
        try:
            index = role_names.index(reg_name)
        except ValueError:
            return
        columns = self.roleColumnCount()
        offsets = {
            int(Qt.Key_Left): -1,
            int(Qt.Key_Right): 1,
            int(Qt.Key_Up): -columns,
            int(Qt.Key_Down): columns,
        }
        target = max(0, min(len(role_names) - 1, index + offsets.get(int(key), 0)))
        target_name = role_names[target]
        self.selectRole(target_name)
        self.rows[target_name].setFocus(Qt.TabFocusReason)
        self.scroll.ensureWidgetVisible(self.rows[target_name], 12, 12)

    def replacementHeightLimit(self) -> tuple[int, int]:
        available = max(0, self.leftWorkSplitter.height() - self.leftWorkSplitter.handleWidth())
        maximum = max(112, available - 220)
        return available, maximum

    def setReplacementExpanded(self, expanded: bool) -> None:
        available, maximum = self.replacementHeightLimit()
        if available <= 0:
            return
        settings = self.backend.load_settings()
        if expanded:
            target = min(maximum, max(232, min(420, int(available * 0.45))))
        else:
            try:
                stored = int(settings.get("scheme_replacement_height", "240"))
            except (TypeError, ValueError):
                stored = 240
            target = min(maximum, max(112, stored))
        self.replacementExpanded = bool(expanded)
        self._adjustingPoolSplitter = True
        self.leftWorkSplitter.setSizes([max(0, available - target), target])
        self._adjustingPoolSplitter = False
        self.updateReplacementExpandButton()

    def toggleReplacementExpanded(self) -> None:
        self.setReplacementExpanded(not self.replacementExpanded)
        self.persistReplacementHeight()

    def restoreReplacementHeight(self) -> None:
        if not hasattr(self, "leftWorkSplitter"):
            return
        expanded = self.backend.load_settings().get("scheme_replacement_expanded", "false").lower() in {
            "1", "true", "yes", "on"
        }
        self.setReplacementExpanded(expanded)

    def onReplacementSplitterMoved(self, *_args) -> None:
        if getattr(self, "_adjustingPoolSplitter", False):
            return
        sizes = self.leftWorkSplitter.sizes()
        if len(sizes) != 2:
            return
        self.replacementExpanded = sizes[1] >= 300
        self.updateReplacementExpandButton()
        self.poolSplitterSaveTimer.start(250)

    def persistReplacementHeight(self) -> None:
        sizes = self.leftWorkSplitter.sizes()
        if len(sizes) != 2:
            return
        if not self.replacementExpanded:
            self.backend.update_setting("scheme_replacement_height", str(max(112, sizes[1])))
        self.backend.update_setting(
            "scheme_replacement_expanded", "true" if self.replacementExpanded else "false"
        )

    def updateReplacementExpandButton(self) -> None:
        if self.replacementExpanded:
            self.extraExpandButton.setIcon(FIF.BACK_TO_WINDOW)
            self.extraExpandButton.setToolTip("还原替换区")
            self.extraExpandButton.setAccessibleName("还原替换鼠标指针区域")
        else:
            self.extraExpandButton.setIcon(FIF.FULL_SCREEN)
            self.extraExpandButton.setToolTip("展开替换区")
            self.extraExpandButton.setAccessibleName("展开替换鼠标指针区域")

    def openPointerSettings(self):
        try:
            if not self.open_path("ms-settings:easeofaccess-mousepointer"):
                self.open_path("control.exe")
        except Exception:
            self.open_path("control.exe")

    def openOnlineLibrary(self) -> None:
        if not self.open_url(self.backend.RESOURCE_URL):
            self.showWarn("无法打开在线资源库", self.backend.RESOURCE_URL)

    def schemeNames(self, include_resource_only: bool = False) -> list[str]:
        cached = self._allSchemeNamesCache if include_resource_only else self._schemeNamesCache
        if cached is not None:
            return list(cached)
        root = self.backend.SCHEME_LIBRARY
        if not root.exists():
            return []
        applicable = []
        all_names = []
        for path in root.iterdir():
            if not path.is_dir():
                continue
            try:
                _scheme_dir, data = self.backend.scheme_manifest_data(path.name)
            except Exception:
                continue
            files = data.get("files", {}) if isinstance(data, dict) else {}
            extras = data.get("extras", []) if isinstance(data, dict) else []
            resource_only = bool(data.get("resource_only")) if isinstance(data, dict) else False
            if files and any((path / name).exists() for name in files.values()):
                applicable.append(path.name)
                all_names.append(path.name)
            elif resource_only or extras:
                all_names.append(path.name)
        self._schemeNamesCache = sorted(applicable, key=lambda name: self.backend.scheme_order_value(root / name))
        self._allSchemeNamesCache = sorted(all_names, key=lambda name: self.backend.scheme_order_value(root / name))
        return list(self._allSchemeNamesCache if include_resource_only else self._schemeNamesCache)

    def invalidateSchemeCache(self) -> None:
        self._schemeNamesCache = None
        self._allSchemeNamesCache = None
        self._schemeDisplayNameCache = {}

    def newestSchemeName(self, names: list[str]) -> str:
        return names[-1] if names else ""

    def clearSchemeButtons(self) -> None:
        self.schemeIconGeneration += 1
        self.schemeIconQueue = []
        self.schemeIconBatchScheduled = False
        while self.schemeButtonLayout.count():
            item = self.schemeButtonLayout.takeAt(0)
            if item.widget():
                item.widget().deleteLater()
        self.schemeButtons = {}

    def refreshSchemePicker(self, names: list[str]) -> None:
        self.clearSchemeButtons()
        generation = self.schemeIconGeneration
        ordered = list(reversed(names))[:24]
        total_width = 0
        for name in ordered:
            button = ToggleButton()
            button.setToolTip(self.schemeDisplayName(name))
            button.setIcon(FIF.BRUSH)
            button.setIconSize(QSize(48, 48))
            button.setFixedSize(66, 66)
            button.clicked.connect(lambda _checked=False, scheme=name: self.selectSchemeFromPicker(scheme))
            self.schemeButtonLayout.addWidget(button)
            self.schemeButtons[name] = button
            self.schemeIconQueue.append((generation, name, button, self.schemeArrowPath(name)))
            total_width += 66
        if ordered:
            total_width += self.schemeButtonLayout.spacing() * (len(ordered) - 1)
        self.schemePickerWidget.setFixedSize(max(1, total_width), 74)
        self.schemePicker.setVisible(bool(ordered))
        self.syncSchemePicker(self.schemeBox.currentText().strip())
        self.scheduleSchemeIconBatch()

    def schemeArrowPath(self, name: str) -> Path | None:
        try:
            scheme_dir, files = self.backend.scheme_manifest(name)
            file_name = files.get("Arrow")
            path = scheme_dir / file_name if file_name else None
            return path if path and path.exists() else None
        except Exception:
            return None

    def schemeIconSource(self, path: Path | None):
        if path is None:
            role = self.backend.ROLE_BY_REG.get("Arrow")
            path = self.backend.default_cursor_path(role) if role else None
        if not path or not path.exists():
            return None
        return path

    def scheduleSchemeIconBatch(self) -> None:
        if self.schemeIconBatchScheduled or not self.schemeIconQueue:
            return
        self.schemeIconBatchScheduled = True
        QTimer.singleShot(0, self.loadSchemeIconBatch)

    def refreshSchemeIcon(self, name: str) -> None:
        button = self.schemeButtons.get(name)
        if button is None:
            return
        self.schemeIconQueue = [item for item in self.schemeIconQueue if item[1] != name]
        self.schemeIconQueue.append((self.schemeIconGeneration, name, button, self.schemeArrowPath(name)))
        self.scheduleSchemeIconBatch()

    def loadSchemeIconBatch(self) -> None:
        self.schemeIconBatchScheduled = False
        loaded = 0
        while self.schemeIconQueue and loaded < 6:
            generation, name, button, path = self.schemeIconQueue.pop(0)
            if generation != self.schemeIconGeneration or self.schemeButtons.get(name) is not button:
                continue
            try:
                source = self.schemeIconSource(path)
                if source is None:
                    continue
                stat = source.stat()
                cache_key = (str(source.resolve()), stat.st_mtime_ns, stat.st_size, 64, "scheme-icon-v2")
                cached = self.schemeIconCache.get(cache_key)
                if cached is not None:
                    self.schemeIconCache.move_to_end(cache_key)
                    button.setIcon(QIcon(cached))
                    loaded += 1
                    continue
                backend = self.backend

                def work(cursor=source, renderer=backend):
                    frame = cursor
                    if renderer.cursor_is_animated(cursor):
                        frames = renderer.ani_frame_paths(cursor)
                        if frames:
                            frame = frames[0]
                    image = renderer.render_cursor_with_windows(frame, 64) if frame.suffix.lower() == ".cur" else None
                    if image is None:
                        image = renderer.cursor_preview_image_sized(frame, (64, 64), 52)
                    return fit_alpha_to_canvas(image, 64, 8)

                def done(image, error, expected=generation, scheme=name, widget=button, key=cache_key):
                    if error is not None or image is None:
                        return
                    if expected != self.schemeIconGeneration or self.schemeButtons.get(scheme) is not widget:
                        return
                    pixmap = pixmap_from_image(image)
                    self.schemeIconCache[key] = pixmap
                    self.schemeIconCache.move_to_end(key)
                    while len(self.schemeIconCache) > 64:
                        self.schemeIconCache.popitem(last=False)
                    widget.setIcon(QIcon(pixmap))

                self.previewController.request(cache_key, work, done)
            except Exception as exc:
                self.backend.log_error(f"方案图标加载失败：{name}", exc)
            loaded += 1
        self.scheduleSchemeIconBatch()

    def syncSchemePicker(self, name: str) -> None:
        display_name = self.schemeDisplayName(name) if name else "暂无方案"
        self.currentSchemeName.setText(display_name)
        self.currentSchemeName.setToolTip(display_name)
        for scheme, button in self.schemeButtons.items():
            blocked = button.blockSignals(True)
            button.setChecked(scheme == name)
            button.blockSignals(blocked)
        button = self.schemeButtons.get(name)
        if button:
            QTimer.singleShot(0, lambda scheme=name: self.revealSchemeButton(scheme))

    def schemeDisplayName(self, key: str) -> str:
        if not key:
            return ""
        if key in self._schemeDisplayNameCache:
            return self._schemeDisplayNameCache[key]
        try:
            display_name = self.backend.load_scheme_snapshot(key).name
        except Exception:
            display_name = key
        self._schemeDisplayNameCache[key] = display_name
        return display_name

    def revealSchemeButton(self, name: str) -> None:
        button = self.schemeButtons.get(name)
        if button:
            self.schemeScroll.ensureWidgetVisible(button, 16, 0)

    def scrollSchemePicker(self, delta: int) -> None:
        bar = self.schemeScroll.horizontalScrollBar()
        bar.setValue(bar.value() + delta)

    def savePreviewWidth(self, *_args) -> None:
        self.splitterSaveTimer.start(250)

    def persistPreviewWidth(self) -> None:
        if self.rightPane.width() >= self.rightPane.minimumWidth():
            self.backend.update_setting("scheme_preview_width", str(self.rightPane.width()))

    def selectSchemeFromPicker(self, name: str) -> None:
        if self.schemeBox.currentText() == name:
            self.syncSchemePicker(name)
            return
        self.schemeBox.setCurrentText(name)

    def onSchemeSelected(self, name: str) -> None:
        name = name.strip()
        if not name or name == LOADING_SCHEME_LABEL:
            return
        self.syncSchemePicker(name)
        self.loadScheme(name)

    def currentSchemeDir(self) -> Path | None:
        name = self.schemeBox.currentText().strip()
        if not name or name == LOADING_SCHEME_LABEL:
            return None
        return self.backend.SCHEME_LIBRARY / self.backend.sanitize_name(name)

    def readManifest(self, name: str) -> tuple[Path, dict]:
        snapshot = self.backend.load_scheme_snapshot(self.backend.sanitize_name(name))
        return snapshot.scheme_dir, snapshot.manifest

    def refreshSchemes(self):
        self.invalidateSchemeCache()
        current = self.schemeBox.currentText().strip()
        if current == LOADING_SCHEME_LABEL:
            current = ""
        names = self.schemeNames(include_resource_only=True)
        target = current if current in names else self.newestSchemeName(names)
        blocked = self.schemeBox.blockSignals(True)
        self.schemeBox.clear()
        self.schemeBox.addItems(names)
        if target:
            self.schemeBox.setCurrentText(target)
        self.schemeBox.blockSignals(blocked)
        self.refreshSchemePicker(names)
        if target:
            self.syncSchemePicker(target)
            self.loadScheme(target)
        else:
            self.syncSchemePicker("")
            self.clearSelection()
        self.updateRuntimeInfo()
        self.updateFirstRunState()

    def refreshSchemeIndex(self) -> None:
        current = self.schemeBox.currentText().strip()
        self.invalidateSchemeCache()
        names = self.schemeNames(include_resource_only=True)
        blocked = self.schemeBox.blockSignals(True)
        self.schemeBox.clear()
        self.schemeBox.addItems(names)
        if current in names:
            self.schemeBox.setCurrentText(current)
        self.schemeBox.blockSignals(blocked)
        self.refreshSchemePicker(names)
        self.syncSchemePicker(current if current in names else "")
        self.updateRuntimeInfo()
        self.updateFirstRunState()

    def clearSelection(self):
        self.invalidateLiveSizeRequests()
        self._persistCursorSize = False
        self.setSizeLevel(self.backend.pixels_to_size_level(self.backend.get_current_cursor_size()), apply_live=False)
        self.selected.clear()
        self.hotspots.clear()
        self.extraFiles = []
        self.resourceSources = {}
        self.resetEditorHistory()
        self.schemeRevision = 0
        for row in self.rows.values():
            row.setPath(None)
        self.updateLargePreview("Arrow")
        self.updateExtraBox()
        self.updateRuntimeInfo()
        self.updateFirstRunState()

    def loadScheme(self, name: str):
        if not name or name.strip() == LOADING_SCHEME_LABEL:
            return
        self.invalidateLiveSizeRequests()
        self.liveSizeSwitch.setToolTip("开启后，加减大小会调整当前 Windows 方案")
        self.syncSchemePicker(name)
        self.loadingScheme = True
        try:
            snapshot = self.backend.load_scheme_snapshot(self.backend.sanitize_name(name))
            scheme_dir = snapshot.scheme_dir
            files = snapshot.files
            manifest = snapshot.manifest
            self.schemeRevision = snapshot.revision
            self.editorSaveController.seedRevision(snapshot.key, snapshot.revision)
            self.selected = {reg: scheme_dir / file_name for reg, file_name in files.items() if (scheme_dir / file_name).exists()}
            self.hotspots = {}
            for reg, value in manifest.get("hotspots", {}).items():
                if isinstance(value, list) and len(value) == 2:
                    self.hotspots[reg] = (float(value[0]), float(value[1]))
            self.extraFiles = []
            for file_name in manifest.get("extras", []):
                path = scheme_dir / file_name
                if path.exists() and path.suffix.lower() in EXTRA_RESOURCE_EXTS:
                    self.extraFiles.append(path)
            self.resourceSources = {
                self.resourceKey(scheme_dir / generated): scheme_dir / source
                for generated, source in snapshot.source_files.items()
            }
            saved_size = manifest.get("cursor_size_pixels")
            self._persistCursorSize = saved_size is not None
            resolved_size = saved_size if saved_size is not None else self.backend.get_current_cursor_size()
            self.setSizeLevel(self.backend.pixels_to_size_level(resolved_size), apply_live=False)
            self.resetEditorHistory()
            for reg, row in self.rows.items():
                row.setPath(self.selected.get(reg))
            self.updateLargePreview(self.current_preview)
            self.updateExtraBox()
            if manifest.get("resource_only") or not files:
                self.status.setText(f"已载入待映射资源包：{name}，可将下方资源拖到鼠标状态。")
            else:
                self.status.setText("")
            self.updateRuntimeInfo()
        except Exception as exc:
            self.showError("载入失败", exc)
        finally:
            self.loadingScheme = False
        self.updateRuntimeInfo()
        self.updateFirstRunState()

    def buildDisabledReason(self) -> str:
        if self.schemeBox.currentText().strip() in {"", LOADING_SCHEME_LABEL}:
            return "请先导入或新建一个可应用方案。"
        error = self.validate()
        if error:
            return error
        return ""

    def updateFirstRunState(self) -> None:
        has_scheme = bool(self.schemeNames(include_resource_only=True))
        has_selection = bool(self.selected)
        self.emptyGuide.setVisible(not has_scheme or not has_selection)
        self.dropArea.setVisible(not has_selection)
        build_reason = self.buildDisabledReason()
        self.buildButton.setEnabled(not build_reason)
        self.exportZipButton.setEnabled(not build_reason)
        self.applyButton.setEnabled(not self.taskRunning and has_selection)
        if build_reason:
            self.buildButton.setToolTip(f"当前方案还不能生成安装包：{build_reason}")
            self.exportZipButton.setToolTip(f"当前方案还不能导出 ZIP：{build_reason}")
            if not self.taskRunning and (not self.status.text() or self.status.text() in {"完成", "失败"}):
                self.status.setText(f"当前方案还不能生成安装包：{build_reason}")
        else:
            self.buildButton.setToolTip("当前方案可生成安装包。")
            self.exportZipButton.setToolTip("当前方案可导出包含 INF 的 ZIP。")

    def clearGrid(self, layout: QGridLayout) -> None:
        while layout.count():
            item = layout.takeAt(0)
            widget = item.widget()
            if widget:
                widget.deleteLater()

    def updateExtraBox(self) -> None:
        title = self.tr_text("替换鼠标指针", self.ui_english_enabled(self.backend))
        if self.extraFiles:
            title = f"{title}  {len(self.extraFiles)}"
        self.extraTitle.setText(title)
        self.clearGrid(self.extraGrid)
        if not self.extraFiles:
            empty = CaptionLabel(self.tr_text("拖动鼠标资源到此可以快速替换鼠标文件", self.ui_english_enabled(self.backend)))
            empty.setAlignment(Qt.AlignCenter)
            empty.setTextColor("#64748b", "#94a3b8")
            self.extraGrid.addWidget(empty, 0, 0)
            return
        columns = self.extraColumnCount()
        self._extraColumns = columns
        for index, path in enumerate(self.extraFiles):
            row = index // columns
            col = index % columns
            item = ExtraResourceItem(self.backend, path)
            item.deleteRequested.connect(self.removeExtraResource)
            self.extraGrid.addWidget(item, row, col)
        self.extraGrid.setRowStretch(max(2, (len(self.extraFiles) + columns - 1) // columns), 1)

    def handleExtraDropped(self, paths: list[Path]) -> None:
        before = self.captureDraftSnapshot()
        added = False
        blocked = False
        for path in paths:
            if path.is_dir() or path.suffix.lower() in ARCHIVE_RESOURCE_EXTS:
                blocked = True
                continue
            if self.resource_filter_reason(path):
                blocked = True
                continue
            self.appendExtraResource(path)
            added = True
        self.updateExtraBox()
        if added:
            self.pushUndoSnapshot(before)
            if blocked:
                self.status.setText("已添加可用替换资源；压缩包、安装器、文件夹或不支持格式已跳过，请到资源库导入。")
            else:
                self.status.setText("已添加替换资源")
            self.autoSaveCurrentScheme()
        elif paths or blocked:
            self.status.setText("替换资源池仅接受 .cur / .ani / 图片文件；压缩包、安装器或文件夹请到资源库导入。")

    def updateRuntimeInfo(self) -> None:
        current = self.backend.configured_current_scheme()
        next_text = self.backend.next_switch_text(*self.backend.load_schedule_state()) or "未设置"
        english = self.ui_english_enabled(self.backend)
        current_prefix = "Current: " if english else "当前配置："
        next_prefix = "Next: " if english else "下次切换："
        if english and next_text == "未设置":
            next_text = "Not set"
        self.currentSchemeStatus.setText(f"{current_prefix}{current}")
        self.nextSwitchStatus.setText(f"{next_prefix}{next_text}")
        window = self.window()
        if hasattr(window, "refreshRuntimeStatus"):
            window.refreshRuntimeStatus()

    def appendExtraResource(self, path: Path) -> None:
        if not path.exists() or path.suffix.lower() not in EXTRA_RESOURCE_EXTS:
            return
        self.extraFiles = list(append_unique_resource(self.extraFiles, path))

    def captureDraftSnapshot(self) -> EditorDraftSnapshot:
        return capture_draft_snapshot(self.selected, self.extraFiles, self.hotspots, self.resourceSources)

    def updateHistoryActions(self) -> None:
        if hasattr(self, "undoButton"):
            self.undoButton.setEnabled(bool(self.undoStack))
        if hasattr(self, "redoButton"):
            self.redoButton.setEnabled(bool(self.redoStack))

    def resetEditorHistory(self) -> None:
        self.undoStack = []
        self.redoStack = []
        self.updateHistoryActions()

    def pushUndoSnapshot(self, snapshot: EditorDraftSnapshot) -> None:
        if snapshot == self.captureDraftSnapshot():
            return
        if not self.undoStack or self.undoStack[-1] != snapshot:
            self.undoStack.append(snapshot)
            if len(self.undoStack) > self.historyLimit:
                del self.undoStack[:-self.historyLimit]
        self.redoStack = []
        self.updateHistoryActions()

    def restoreDraftSnapshot(self, snapshot: EditorDraftSnapshot, message: str) -> None:
        self.selected = {key: Path(value) for key, value in snapshot.selected}
        self.extraFiles = [Path(value) for value in snapshot.extras]
        self.hotspots = {key: value for key, value in snapshot.hotspots}
        self.resourceSources = {key: Path(value) for key, value in snapshot.resource_sources}
        for reg_name, row in self.rows.items():
            row.setPath(self.selected.get(reg_name))
        self.updateExtraBox()
        self.updateLargePreview(self.current_preview)
        self.updateFirstRunState()
        self.status.setText(message)
        self.autoSaveCurrentScheme()

    def undoEditorChange(self) -> None:
        if not self.undoStack:
            return
        target = self.undoStack.pop()
        self.redoStack.append(self.captureDraftSnapshot())
        self.restoreDraftSnapshot(target, "已撤销")
        self.updateHistoryActions()

    def redoEditorChange(self) -> None:
        if not self.redoStack:
            return
        target = self.redoStack.pop()
        self.undoStack.append(self.captureDraftSnapshot())
        self.restoreDraftSnapshot(target, "已重做")
        self.updateHistoryActions()

    def resourceKey(self, path: Path) -> str:
        try:
            return os.path.normcase(str(path.resolve(strict=False)))
        except OSError:
            return os.path.normcase(str(path.absolute()))

    def publishLibraryChange(self, action: str, *names: str) -> None:
        if self.libraryEvents is not None:
            self.libraryEvents.publish(action, *names)

    def captureEditorSave(self, *, notify: bool = False) -> EditorSaveRequest:
        theme = self.backend.sanitize_name(self.schemeBox.currentText() or "新方案")
        self._saveGeneration += 1
        generation = self._saveGeneration
        return EditorSaveRequest(
            key=theme,
            generation=generation,
            expected_revision=self.schemeRevision,
            library=Path(self.backend.SCHEME_LIBRARY),
            work_root=Path(self.backend.WORK_ROOT),
            selected=tuple((reg_name, Path(path)) for reg_name, path in self.selected.items()),
            extras=tuple(Path(path) for path in self.extraFiles),
            hotspots=tuple((reg_name, (float(point[0]), float(point[1]))) for reg_name, point in self.hotspots.items()),
            resource_sources=tuple((key, Path(path)) for key, path in self.resourceSources.items()),
            cursor_size=self.backend.size_level_to_pixels(self.sizeLevel),
            persist_cursor_size=self._persistCursorSize,
            notify=notify,
        )

    def queueEditorSave(
        self,
        *,
        notify: bool = False,
        immediate: bool = False,
        on_saved=None,
        on_failed=None,
    ) -> None:
        request = self.captureEditorSave(notify=notify)
        self.status.setText("等待保存...")
        request = self.editorSaveController.submit(
            request,
            immediate=immediate,
            protected=on_saved is not None,
        )
        if on_saved is not None:
            self._saveActions[request.task_id] = (on_saved, on_failed)

    def hasPendingEditorSave(self) -> bool:
        return self.editorSaveController.hasWork()

    def hasFailedEditorSave(self) -> bool:
        return self.editorSaveController.hasFailedDrafts()

    def retryFailedEditorSaves(self) -> bool:
        return self.editorSaveController.retryAllFailed()

    def startPendingEditorSave(self) -> None:
        self.editorSaveController.startNext()

    def startEditorSave(self, request: EditorSaveRequest) -> None:
        if self.backend.sanitize_name(self.schemeBox.currentText() or "新方案") == request.key:
            self.status.setText("正在保存...")

    def finishEditorSave(self, result: EditorSaveResult) -> None:
        request = result.request
        snapshot = result.snapshot
        current_key = self.backend.sanitize_name(self.schemeBox.currentText() or "新方案")
        is_latest = self.editorSaveController.isLatest(request)
        if current_key == snapshot.key:
            self.schemeRevision = snapshot.revision
        if current_key == snapshot.key and is_latest:
            self.selected = {reg_name: snapshot.scheme_dir / file_name for reg_name, file_name in snapshot.files.items()}
            self.extraFiles = [snapshot.scheme_dir / name for name in snapshot.extras]
            self.applyCommittedSources(snapshot)
            for reg_name, row in self.rows.items():
                row.setPath(self.selected.get(reg_name))
            self.ensureSchemeInBox(snapshot.key)
            self.updateExtraBox()
            self.updateFirstRunState()
            self.status.setText("已保存")
            if request.notify:
                self.showInfo("保存完成", f"已保存：{snapshot.name}")
        self.invalidateSchemeCache()
        self.refreshSchemeIcon(snapshot.key)
        self.publishLibraryChange("saved", snapshot.key)
        action = self._saveActions.pop(request.task_id, None)
        if action is not None:
            action[0](snapshot)

    def failEditorSave(self, failure: EditorSaveFailure) -> None:
        self.backend.log_error("Fluent 自动保存失败", RuntimeError(failure.message))
        request = failure.request
        current_key = self.backend.sanitize_name(self.schemeBox.currentText() or "新方案")
        if current_key == request.key:
            self.status.setText(f"保存失败：{failure.message}")
            if request.notify:
                self.showWarn("保存失败", failure.message)
        action = self._saveActions.pop(request.task_id, None)
        if action is not None and action[1] is not None:
            action[1](failure.message)

    def applyCommittedSources(self, snapshot) -> None:
        self.resourceSources = {
            self.resourceKey(snapshot.scheme_dir / generated): snapshot.scheme_dir / source
            for generated, source in snapshot.source_files.items()
        }

    def removeExtraResource(self, path: Path) -> None:
        before = self.captureDraftSnapshot()
        try:
            target = path.resolve()
            self.extraFiles = [item for item in self.extraFiles if not (item.exists() and item.resolve() == target)]
        except Exception:
            self.extraFiles = [item for item in self.extraFiles if item != path]
        self.pushUndoSnapshot(before)
        self.updateExtraBox()
        self.autoSaveCurrentScheme()

    def clearExtraResources(self) -> None:
        if not self.extraFiles:
            return
        before = self.captureDraftSnapshot()
        self.extraFiles = []
        self.pushUndoSnapshot(before)
        self.updateExtraBox()
        self.autoSaveCurrentScheme()

    def uniqueFileName(self, folder: Path, file_name: str) -> str:
        candidate = self.backend.sanitize_name(Path(file_name).stem) or "resource"
        suffix = Path(file_name).suffix.lower()
        output = f"{candidate}{suffix}"
        index = 2
        while (folder / output).exists():
            output = f"{candidate}_{index}{suffix}"
            index += 1
        return output

    def stageExtraFiles(self, staging_dir: Path, sources: list[Path] | None = None) -> list[Path]:
        if staging_dir.exists():
            shutil.rmtree(staging_dir)
        staging_dir.mkdir(parents=True, exist_ok=True)
        staged = []
        source_list = self.extraFiles if sources is None else sources
        for source in source_list:
            reason = self.resource_filter_reason(source)
            if reason:
                self.noteFilteredResource(source, reason)
                continue
            output_name = self.uniqueFileName(staging_dir, source.name)
            target = staging_dir / output_name
            shutil.copy2(source, target)
            staged.append(target)
        return staged

    def copyExtraFilesToScheme(self, scheme_dir: Path, sources: list[Path] | None = None) -> list[str]:
        extras_dir = scheme_dir / "extras"
        if extras_dir.exists():
            shutil.rmtree(extras_dir)
        extras_dir.mkdir(parents=True, exist_ok=True)
        extra_names: list[str] = []
        source_list = self.extraFiles if sources is None else sources
        for source in source_list:
            reason = self.resource_filter_reason(source)
            if reason:
                self.noteFilteredResource(source, reason)
                continue
            output_name = self.uniqueFileName(extras_dir, source.name)
            target = extras_dir / output_name
            if source.resolve() != target.resolve():
                shutil.copy2(source, target)
            extra_names.append(f"extras/{output_name}")
        return extra_names

    def ensureSchemeInBox(self, theme: str) -> None:
        exists = False
        for index in range(self.schemeBox.count()):
            if self.schemeBox.itemText(index) == theme:
                exists = True
                break
        if not exists:
            blocked = self.schemeBox.blockSignals(True)
            self.schemeBox.addItem(theme)
            self.schemeBox.setCurrentText(theme)
            self.schemeBox.blockSignals(blocked)

    def autoSaveCurrentScheme(self) -> None:
        if self.loadingScheme:
            return
        self.queueEditorSave()

    def importExtraResources(self):
        files = self.open_file_names(
            self,
            "添加可替换指针资源",
            str(self.backend.configured_storage_root()),
            "可替换资源 (*.cur *.ani *.png *.jpg *.jpeg *.bmp *.gif *.webp *.ico);;所有文件 (*.*)",
        )
        if not files:
            return
        before = self.captureDraftSnapshot()
        for file in files:
            self.appendExtraResource(Path(file))
        self.pushUndoSnapshot(before)
        self.autoSaveCurrentScheme()
        self.updateExtraBox()

    def applyFileToRole(self, reg_name: str, path: Path, *, auto_save: bool = True) -> bool:
        path = Path(path)
        role = self.backend.ROLE_BY_REG.get(reg_name)
        if role is None or reg_name not in self.rows:
            self.status.setText(f"无法替换：未知鼠标角色 {reg_name}")
            return False
        reason = self.resource_filter_reason(path)
        if not reason:
            reason = replacement_resource_content_reason(path)
        if reason:
            self.status.setText(f"无法替换 {role.label}：{reason}")
            return False
        mutation = replace_role(self.selected, self.extraFiles, self.hotspots, reg_name, path)
        if not mutation.changed:
            self.status.setText(f"未更改：{role.label} 已使用此鼠标指针")
            return False
        before = self.captureDraftSnapshot()
        self.selected = mutation.selected
        self.extraFiles = list(mutation.extras)
        self.hotspots = mutation.hotspots
        incoming_key = self.resourceKey(path)
        if incoming_key not in self.resourceSources and path.suffix.lower() not in {".cur", ".ani"}:
            self.resourceSources[incoming_key] = path
        self.pushUndoSnapshot(before)
        self.rows[reg_name].setPath(path)
        self.updateExtraBox()
        if self.current_preview == reg_name:
            self.updateLargePreview(reg_name)
        self.status.setText(f"已替换：{role.label}")
        if auto_save:
            self.autoSaveCurrentScheme()
        return True

    def unassignRoleToPool(self, reg_name: str) -> None:
        role = self.backend.ROLE_BY_REG.get(reg_name)
        mutation = unassign_role(self.selected, self.extraFiles, self.hotspots, reg_name)
        if not mutation.changed:
            return
        before = self.captureDraftSnapshot()
        self.selected = mutation.selected
        self.extraFiles = list(mutation.extras)
        self.hotspots = mutation.hotspots
        self.pushUndoSnapshot(before)
        if reg_name in self.rows:
            self.rows[reg_name].setPath(None)
        self.updateExtraBox()
        if self.current_preview == reg_name:
            self.updateLargePreview(reg_name)
        label = role.label if role else reg_name
        self.status.setText(f"已移回替换资源池：{label}")
        self.autoSaveCurrentScheme()

    def removeExtraFromMemory(self, path: Path) -> None:
        self.extraFiles = list(remove_resource(self.extraFiles, path))

    def editHotspotForRole(self, reg_name: str) -> None:
        role = self.backend.ROLE_BY_REG.get(reg_name)
        if not role:
            return
        path = self.selected.get(reg_name)
        ratio = self.hotspots.get(reg_name)
        native_ratio = None
        if path and path.exists() and path.suffix.lower() in {".cur", ".ani"}:
            try:
                native_ratio = self.backend.cursor_hotspot_ratio(path)
            except Exception as exc:
                self.backend.log_error("读取鼠标焦点失败", exc)
        if path and path.exists() and self.backend.cursor_is_animated(path) and native_ratio is None:
            self.showWarn("暂不支持修改焦点", "此 ANI 使用 ICO 动画帧，可以导入、预览和应用，但不能安全改写焦点。")
            return
        ratio = ratio or native_ratio or role.hotspot_ratio
        dialog = HotspotDialog(self.backend, role, path, ratio, self)
        if dialog.exec() == QDialog.Accepted:
            before = self.captureDraftSnapshot()
            self.hotspots[reg_name] = dialog.ratio
            self.pushUndoSnapshot(before)
            self.status.setText(f"已设置焦点：{role.label}")
            if self.current_preview == reg_name:
                self.updateLargePreview(reg_name)
            self.autoSaveCurrentScheme()

    def updateLargePreview(self, reg_name: str):
        self.previewGeneration += 1
        generation = self.previewGeneration
        self.current_preview = reg_name
        self.animationTimer.stop()
        self.animationFrames = []
        self.animationIndex = 0
        role = self.backend.ROLE_BY_REG.get(reg_name)
        path = self.selected.get(reg_name)
        if role:
            self.set_translated_text(self.previewName, role.label, self.backend)
        self.previewFile.setText(str(path) if path else self.tr_text("未选择", self.ui_english_enabled(self.backend)))
        if not path or not path.exists():
            self.largePreview.setPreview(self.renderRoleIconPixmap(role), role.hotspot_ratio if role else (0.0, 0.0))
            return
        try:
            hotspot_override = self.hotspots.get(reg_name)
            if self.backend.cursor_is_animated(path):
                stat = path.stat()
                cursor_size = self.backend.size_level_to_pixels(self.sizeLevel)
                cache_key = (str(path.resolve()), stat.st_mtime_ns, stat.st_size, cursor_size, hotspot_override)
                cached = self.animationPixmapCache.get(cache_key)
                if cached is not None:
                    self.animationPixmapCache.move_to_end(cache_key)
                if cached:
                    self.animationFrames = list(cached)
                    self.animationStartedAt = time.monotonic()
                    self.nextAnimationFrame()
                    return
                backend = self.backend

                def load_animation(source=path, renderer=backend, override=hotspot_override, cursor_role=role, size=cursor_size):
                    loaded = []
                    for frame, duration in renderer.ani_playback_steps(source):
                        image = renderer.cursor_preview_image_sized(frame, (size, size), size)
                        hotspot = override
                        if hotspot is None:
                            try:
                                hotspot = renderer.cursor_hotspot_ratio(frame)
                            except Exception:
                                hotspot = None
                        loaded.append((image, hotspot or cursor_role.hotspot_ratio, duration))
                    return loaded

                def animation_ready(images, error, expected=generation, key=cache_key):
                    if expected != self.previewGeneration:
                        return
                    if error is not None or not images:
                        self.largePreview.clearPreview()
                        if error is not None:
                            self.backend.log_error("Fluent ANI 预览失败", error)
                        return
                    pixmaps = [(pixmap_from_image(image), hotspot, duration) for image, hotspot, duration in images]
                    self.animationPixmapCache[key] = pixmaps
                    self.animationPixmapCache.move_to_end(key)
                    while len(self.animationPixmapCache) > 4:
                        self.animationPixmapCache.popitem(last=False)
                    self.animationFrames = list(pixmaps)
                    self.animationStartedAt = time.monotonic()
                    self.nextAnimationFrame()

                self.previewController.request(cache_key + ("animation-v2",), load_animation, animation_ready)
                return

            stat = path.stat()
            cursor_size = self.backend.size_level_to_pixels(self.sizeLevel)
            cache_key = (str(path.resolve()), stat.st_mtime_ns, stat.st_size, cursor_size, "large-v2")
            backend = self.backend

            def load_static(source=path, renderer=backend, size=cursor_size, override=hotspot_override, cursor_role=role):
                image = renderer.cursor_preview_image_sized(source, (size, size), size)
                hotspot = override
                if hotspot is None and source.suffix.lower() in {".cur", ".ani"}:
                    try:
                        hotspot = renderer.cursor_hotspot_ratio(source)
                    except Exception:
                        hotspot = None
                return image, hotspot or cursor_role.hotspot_ratio

            def static_ready(value, error, expected=generation):
                if expected != self.previewGeneration:
                    return
                if error is not None or value is None:
                    self.largePreview.clearPreview()
                    if error is not None:
                        self.backend.log_error("Fluent 预览失败", error)
                    return
                image, hotspot = value
                self.largePreview.setPreview(pixmap_from_image(image), hotspot)

            self.previewController.request(cache_key, load_static, static_ready)
        except Exception as exc:
            self.largePreview.clearPreview()
            self.backend.log_error("Fluent 预览失败", exc)

    def renderRoleIconPixmap(self, role) -> QPixmap:
        if not role:
            return QPixmap()
        cursor_path = self.backend.default_cursor_path(role)
        if cursor_path and cursor_path.exists():
            try:
                size = min(180, max(96, self.backend.size_level_to_pixels(self.sizeLevel)))
                image = self.backend.cursor_preview_image_sized(cursor_path, (size, size), size).convert("RGBA")
                return pixmap_from_image(image)
            except Exception:
                pass
        icon = role_icon_path(self.backend, role)
        if icon.exists():
            pixmap = QPixmap(str(icon))
            size = min(180, max(96, self.backend.size_level_to_pixels(self.sizeLevel)))
            return pixmap.scaled(size, size, Qt.KeepAspectRatio, Qt.SmoothTransformation)
        return QPixmap()

    def nextAnimationFrame(self):
        if not self.animationFrames:
            return
        total = sum(step[2] for step in self.animationFrames)
        position = int((time.monotonic() - self.animationStartedAt) * 1000) % max(1, total)
        elapsed = 0
        selected_index = 0
        next_delay = self.animationFrames[0][2]
        for index, (_pixmap, _hotspot, duration) in enumerate(self.animationFrames):
            if position < elapsed + duration:
                selected_index = index
                next_delay = elapsed + duration - position
                break
            elapsed += duration
        pixmap, hotspot, _duration = self.animationFrames[selected_index]
        self.largePreview.setPreview(pixmap, hotspot)
        self.animationIndex = selected_index
        self.animationTimer.start(max(1, next_delay))

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.applyResponsiveLayout()

    def setSizeLevel(self, value: int, *, apply_live: bool) -> None:
        self.sizeLevel = max(1, min(15, int(value)))
        pixels = self.backend.size_level_to_pixels(self.sizeLevel)
        self.sizeText.setText(f"{self.sizeLevel} / {pixels}px")
        if hasattr(self, "sizeProgress"):
            self.sizeProgress.setValue(self.sizeLevel)
        if hasattr(self, "sizeMinusButton"):
            self.sizeMinusButton.setEnabled(self.sizeLevel > 1)
        if hasattr(self, "sizePlusButton"):
            self.sizePlusButton.setEnabled(self.sizeLevel < 15)
        if apply_live and getattr(self, "liveSizeSwitch", None) and self.liveSizeSwitch.isChecked():
            self.queueLiveCursorSize(pixels)
        self.updateLargePreview(self.current_preview)

    def onSizeChanged(self, value: int):
        self.setSizeLevel(value, apply_live=True)

    def onLiveSizeChanged(self, checked: bool):
        # Arming the switch must not apply a different editor scheme's saved size.
        self.invalidateLiveSizeRequests()
        self.liveSizeSwitch.setToolTip("开启后，加减大小会调整当前 Windows 方案")
        if hasattr(self, "liveSizeStatus"):
            self.liveSizeStatus.setText("实时开启：调整当前 Windows 光标，同时保存编辑方案大小" if checked else "实时关闭：调整仅保存到当前编辑方案")

    def invalidateLiveSizeRequests(self) -> None:
        self.sizeApplyTimer.stop()
        with self._sizeApplyLock:
            self._sizeApplyGeneration += 1
            if self._sizeApplyCancel is not None:
                self._sizeApplyCancel.set()
            self._pendingCursorSize = None

    def changeSizeLevel(self, delta: int):
        if max(1, min(15, self.sizeLevel + delta)) == self.sizeLevel:
            return
        self._persistCursorSize = True
        self.onSizeChanged(self.sizeLevel + delta)
        scheme_dir = self.currentSchemeDir()
        if scheme_dir is not None and (scheme_dir / "scheme.json").is_file():
            self.autoSaveCurrentScheme()

    def queueLiveCursorSize(self, pixels: int) -> None:
        self.invalidateLiveSizeRequests()
        self.liveSizeSwitch.setToolTip(f"正在更新当前 Windows 方案：{pixels}px")
        if hasattr(self, "liveSizeStatus"):
            self.liveSizeStatus.setText(f"正在将当前 Windows 光标调整为 {pixels}px…")
        try:
            token = self.backend.cursor_scheme_token()
        except Exception as exc:
            self.backend.log_error("Fluent 读取当前鼠标方案失败", exc)
            self.showWarn("实时大小未更新", str(exc))
            return
        with self._sizeApplyLock:
            cancel = threading.Event()
            self._sizeApplyCancel = cancel
            self._pendingCursorSize = (self._sizeApplyGeneration, pixels, token, cancel)
        self.sizeApplyTimer.start(120)

    def hasPendingCursorSize(self) -> bool:
        with self._sizeApplyLock:
            return self._sizeApplyWorkerRunning or self._pendingCursorSize is not None

    def applyCurrentCursorSize(self) -> None:
        with self._sizeApplyLock:
            if self._sizeApplyWorkerRunning or self._pendingCursorSize is None:
                return
            self._sizeApplyWorkerRunning = True

        def work():
            while True:
                with self._sizeApplyLock:
                    target = self._pendingCursorSize
                    self._pendingCursorSize = None
                if target is not None:
                    generation, pixels, token, cancel = target
                    error = ""
                    try:
                        applied = self.backend.set_system_cursor_size(pixels, expected_token=token, cancel_event=cancel)
                    except Exception as exc:
                        applied = False
                        error = str(exc)
                        self.backend.log_error("Fluent 实时调整鼠标大小失败", exc)
                    self.cursorSizeFinished.emit((generation, pixels, applied, error))
                with self._sizeApplyLock:
                    if self._pendingCursorSize is None:
                        self._sizeApplyWorkerRunning = False
                        return

        threading.Thread(target=work, name="cursor-size", daemon=False).start()

    def finishCursorSize(self, result) -> None:
        generation, pixels, applied, error = result
        if generation != self._sizeApplyGeneration or not self.liveSizeSwitch.isChecked():
            return
        if error:
            self.liveSizeSwitch.setToolTip("实时大小更新失败")
            self.showWarn("实时大小未更新", error)
        elif not applied:
            self.liveSizeSwitch.setToolTip("系统方案已切换，请重新调整大小")
            self.showWarn("实时大小未更新", "系统方案已切换，请重新调整大小。")
        else:
            self.liveSizeSwitch.setToolTip(f"当前 Windows 方案已设为 {pixels}px")
        if hasattr(self, "liveSizeStatus"):
            self.liveSizeStatus.setText(self.liveSizeSwitch.toolTip())

    def pickFileForRole(self, reg_name: str):
        file_name = self.open_file_name(
            self,
            "选择鼠标文件",
            str(self.backend.configured_storage_root()),
            "鼠标和图片 (*.cur *.ani *.png *.jpg *.jpeg *.bmp *.gif *.webp *.ico);;所有文件 (*.*)",
        )
        if not file_name:
            return
        self.applyFileToRole(reg_name, Path(file_name))

    def beginImportBatch(self) -> None:
        self.importSkipped = []
        self.importFailed = []
        self.importResourceOnly = []
        self.importFiltered = []
        self.recordImportFilters = True

    def noteFilteredResource(self, path: Path, reason: str) -> None:
        if self.recordImportFilters:
            self.importFiltered.append(f"{path.name}: {reason}")

    def showImportSummary(self, imported: list[str]) -> None:
        imported = [name for name in imported if name]
        resource_only = list(dict.fromkeys(self.importResourceOnly))
        resource_only_set = set(resource_only)
        applicable = [name for name in imported if name not in resource_only_set]
        lines = [
            f"可应用方案：{len(applicable)} 个",
            f"仅资源包：{len(resource_only)} 个",
        ]
        if applicable:
            preview = "、".join(applicable[:6])
            if len(applicable) > 6:
                preview += f" 等 {len(applicable)} 个"
            lines.append(f"可应用：{preview}")
        if resource_only:
            preview = "、".join(resource_only[:6])
            if len(resource_only) > 6:
                preview += f" 等 {len(resource_only)} 个"
            lines.append(f"资源包：{preview}")
            lines.append("资源包未识别到鼠标角色映射，已加入鼠标方案页；可将替换资源拖到对应鼠标状态后应用。")
        if self.importResourceOnly:
            notes = [item for item in self.importResourceOnly[:3]]
            if notes:
                lines.append(f"资源包记录：{'、'.join(notes)}")
        if self.importSkipped:
            lines.append(f"跳过重复：{len(self.importSkipped)} 个（{self.importSkipped[0]}）")
        if self.importFiltered:
            lines.append(f"已过滤：{len(self.importFiltered)} 个（{self.importFiltered[0]}）")
        if self.importFailed:
            lines.append(f"失败：{len(self.importFailed)} 个（{self.importFailed[0]}）")
        content = "\n".join(lines)
        if applicable:
            self.showInfo("导入完成", content)
        elif resource_only:
            self.showWarn("导入完成", content)
        elif self.importSkipped or self.importFiltered:
            self.showWarn("导入完成", content)
        elif self.importFailed:
            self.showWarn("导入失败", content)

    def handleDropped(self, paths: list[Path]):
        packages = [p for p in paths if p.is_dir() or p.suffix.lower() in {".zip", ".rar", ".7z", ".exe"}]
        if packages:
            self.importPackagesAsync(packages)
            return
        files = [p for p in paths if p.suffix.lower() in {".cur", ".ani", ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".ico"}]
        changed = False
        for path in files:
            changed = self.applyFileToRole(self.current_preview, path, auto_save=False) or changed
        if changed:
            self.autoSaveCurrentScheme()
        self.updateFirstRunState()

    def importPackage(self):
        files = self.open_file_names(
            self,
            "导入安装包、压缩包或光标文件",
            str(self.backend.configured_storage_root()),
            "资源包、光标和图片 (*.zip *.rar *.7z *.exe *.cur *.ani *.png *.jpg *.jpeg *.bmp *.gif *.webp *.ico);;所有文件 (*.*)",
        )
        import_paths: list[Path] = []
        for file_name in files:
            path = Path(file_name)
            if path.suffix.lower() in EXTRA_RESOURCE_EXTS:
                self.applyFileToRole(self.current_preview, path)
            else:
                import_paths.append(path)
        if import_paths:
            self.importPackagesAsync(import_paths)

    def importFolder(self):
        folder = self.existing_directory(self, "导入鼠标指针文件夹", str(self.backend.configured_storage_root()))
        if folder:
            self.importPackagesAsync([Path(folder)])

    def legacyImportCandidates(self, legacy_root: Path) -> tuple[list[Path], list[Path]]:
        legacy_root = Path(legacy_root)
        if not legacy_root.is_dir():
            return [], []
        roots = [
            child
            for child in legacy_root.iterdir()
            if child.is_dir() and any(
                path.is_file() and not self.resource_filter_reason(path)
                for path in child.rglob("*")
            )
        ]
        direct_files = [
            path
            for path in legacy_root.iterdir()
            if path.is_file() and not self.resource_filter_reason(path)
        ]
        if direct_files:
            roots.insert(0, legacy_root)

        existing = set()
        for key in self.schemeNames(include_resource_only=True):
            try:
                snapshot = self.backend.load_scheme_snapshot(key)
                paths = [snapshot.scheme_dir / relative for relative in snapshot.files.values()]
                paths.extend(snapshot.scheme_dir / relative for relative in snapshot.extras)
                fingerprint = resource_content_fingerprint(paths)
                if fingerprint:
                    existing.add(fingerprint)
            except Exception:
                continue

        candidates = []
        duplicates = []
        seen = set(existing)
        for root in roots:
            source_paths = root.iterdir() if root == legacy_root else root.rglob("*")
            files = [
                path
                for path in source_paths
                if path.is_file() and not self.resource_filter_reason(path)
            ]
            fingerprint = resource_content_fingerprint(files)
            if not fingerprint:
                continue
            if fingerprint in seen:
                duplicates.append(root)
                continue
            seen.add(fingerprint)
            candidates.append(root)
        return candidates, duplicates

    def importLegacyLibrary(self) -> None:
        legacy_root = Path(self.backend.APP_DATA).parent / "MouseCursorThemes"
        candidates, duplicates = self.legacyImportCandidates(legacy_root)
        discovered = len(candidates) + len(duplicates)
        if not discovered:
            self.showWarn("未找到旧版方案", f"没有在此位置找到可导入资源：\n{legacy_root}")
            return
        if not candidates:
            self.showInfo("无需导入", f"找到 {discovered} 份旧版方案，内容均已存在于当前资源库。")
            return
        detail = f"找到 {discovered} 份旧版方案，可导入 {len(candidates)} 份"
        if duplicates:
            detail += f"，将跳过 {len(duplicates)} 份重复内容"
        detail += "。\n\n是否开始导入？"
        if QMessageBox.question(self, "导入旧版鼠标样式", detail) != QMessageBox.Yes:
            return
        self.importPackagesAsync(candidates, title="正在导入旧版鼠标样式")

    def importPackagesAsync(self, packages: list[Path], title: str = "正在导入资源", after_done=None) -> None:
        packages = [Path(path) for path in packages]
        if not packages:
            return

        def work(progress, cancel_event):
            self.beginImportBatch()
            imported: list[str] = []
            total = max(1, len(packages))
            for index, package in enumerate(packages, start=1):
                if cancel_event is not None and cancel_event.is_set():
                    raise RuntimeError("导入已取消。")
                progress(f"正在导入：{package.name}", index - 1, total)
                imported.extend(self.importPackagePath(package, notify=False, progress=progress, cancel_event=cancel_event))
                progress(f"已处理：{package.name}", index, total)
            return imported

        def done(imported: list[str]):
            if after_done:
                after_done(imported)
            if imported:
                self._selectAfterRefresh = imported[-1]
            if imported or self.importResourceOnly or self.importSkipped or self.importFiltered or self.importFailed:
                self.showImportSummary(imported)
            if imported:
                self.publishLibraryChange("imported", *imported)

        self.runTask(title, work, done, with_progress=True, cancellable=True)

    def importPackagePath(self, package: Path, *, notify: bool = True, progress=None, cancel_event=None) -> list[str]:
        imported = []
        try:
            extracted = self.backend.extract_import_package(package, progress=progress, cancel_event=cancel_event)
            roots = self.detectSchemeRoots(extracted)
            if len(roots) > 1 and notify:
                self.showInfo("批量导入", f"识别到 {len(roots)} 份鼠标指针，正在批量添加。")
            for root in roots:
                name = package.stem if len(roots) == 1 else root.name
                search_root = extracted if len(roots) == 1 else root
                imported_name = self.importRootAsScheme(root, name, search_root, duplicate_policy="ask" if notify else "copy")
                if imported_name:
                    imported.append(imported_name)
            return imported
        except Exception as exc:
            self.importFailed.append(f"{package.name}: {exc}")
            if notify:
                self.showError("导入失败", exc)
            return imported

    def detectSchemeRoots(self, extracted: Path) -> list[Path]:
        package_roots = [path.parent for path in extracted.rglob(CURSOR_PACKAGE_MANIFEST) if path.is_file()]
        if package_roots:
            return list(dict.fromkeys(package_roots))
        inf_roots = []
        for inf in (path for path in extracted.rglob("*") if path.is_file() and path.suffix.lower() == ".inf"):
            root = inf.parent
            if any(p.is_file() and p.suffix.lower() in EXTRA_RESOURCE_EXTS for p in root.rglob("*")):
                inf_roots.append(root)
        unique = list(dict.fromkeys(inf_roots))
        if unique:
            return unique
        child_roots = []
        for child in (extracted.iterdir() if extracted.exists() else []):
            if child.is_dir() and any(p.is_file() and p.suffix.lower() in EXTRA_RESOURCE_EXTS for p in child.rglob("*")):
                child_roots.append(child)
        if len(child_roots) > 1:
            return child_roots
        return [extracted]

    def extraResourcesFromRoot(self, root: Path, mapping: dict[str, Path], search_root: Path | None = None) -> list[Path]:
        base = search_root or root
        mapped = {path.resolve() for path in mapping.values() if path.exists()}
        extras = []
        for path in base.rglob("*"):
            reason = self.resource_filter_reason(path)
            if reason:
                if path.is_file() and path.suffix.lower() in EXTRA_RESOURCE_EXTS | DOCUMENT_RESOURCE_EXTS:
                    self.noteFilteredResource(path, reason)
                continue
            try:
                if path.resolve() in mapped:
                    continue
            except Exception:
                pass
            extras.append(path)
        return extras

    def uniqueImportSchemeName(self, raw_name: str) -> tuple[str, Path]:
        name = self.backend.sanitize_name(raw_name)
        if name in self.backend.DEFAULT_SCHEME_NAMES:
            name = f"{name}_资源"
        base = name
        index = 2
        while (self.backend.SCHEME_LIBRARY / name / "scheme.json").exists():
            name = f"{base}_{index}"
            index += 1
        return name, self.backend.SCHEME_LIBRARY / name

    def importRootAsResourceOnly(self, root: Path, raw_name: str, search_root: Path | None = None, reason: str = "未找到 INF 映射") -> str:
        name, _scheme_dir = self.uniqueImportSchemeName(raw_name)
        self.backend.WORK_ROOT.mkdir(parents=True, exist_ok=True)
        staged_scheme = Path(tempfile.mkdtemp(prefix="resource_import_", dir=self.backend.WORK_ROOT))
        try:
            extra_names = self.copyExtraFilesToScheme(staged_scheme, self.extraResourcesFromRoot(root, {}, search_root))
            self.backend.commit_prepared_scheme(name, staged_scheme, {
                "name": name,
                "files": {},
                "extras": extra_names,
                "resource_only": True,
                "import_note": reason,
            }, 0)
            self.importResourceOnly.append(name)
            return name
        finally:
            shutil.rmtree(staged_scheme, ignore_errors=True)

    def importRootAsScheme(self, root: Path, raw_name: str, search_root: Path | None = None, *, duplicate_policy: str = "ask") -> str:
        try:
            if (root / CURSOR_PACKAGE_MANIFEST).is_file():
                result = self.backend.register_cursor_package(root)
                if result.reused:
                    self.importSkipped.append(result.snapshot.name)
                    return ""
                return result.snapshot.key
            name = self.backend.sanitize_name(raw_name)
            if name in self.backend.DEFAULT_SCHEME_NAMES:
                name = f"{name}_资源"
            scheme_dir = self.backend.SCHEME_LIBRARY / name
            if (scheme_dir / "scheme.json").exists():
                if duplicate_policy == "skip":
                    self.importSkipped.append(name)
                    if duplicate_policy == "ask":
                        self.showWarn("已跳过", f"{name} 已存在，未重复导入。")
                    return ""
                if duplicate_policy == "ask":
                    result = QMessageBox.question(self, "发现重复方案", f"{name} 已存在，是否继续导入为新副本？\n选择“否”将跳过该方案。")
                    if result != QMessageBox.Yes:
                        self.importSkipped.append(name)
                        self.showWarn("已跳过", f"{name} 已存在，未重复导入。")
                        return ""
                base = name
                index = 2
                while (self.backend.SCHEME_LIBRARY / f"{base}_{index}" / "scheme.json").exists():
                    index += 1
                name = f"{base}_{index}"
                scheme_dir = self.backend.SCHEME_LIBRARY / name
            has_inf = any(path.is_file() and path.suffix.lower() == ".inf" for path in root.rglob("*"))
            mapping = self.backend.parse_inf_mapping(root, use_filename_fallback=True)
            if not mapping:
                reason = "INF 和文件名均未识别到鼠标角色映射，已作为资源包导入。" if has_inf else "文件名未识别到鼠标角色映射，已作为资源包导入。"
                return self.importRootAsResourceOnly(root, name, root, reason)
            self.backend.WORK_ROOT.mkdir(parents=True, exist_ok=True)
            staged_scheme = Path(tempfile.mkdtemp(prefix="scheme_import_", dir=self.backend.WORK_ROOT))
            files = {}
            try:
                for reg_name, source in mapping.items():
                    role = self.backend.ROLE_BY_REG.get(reg_name)
                    if not role:
                        continue
                    output_name = f"{role.file_stem}{source.suffix.lower()}"
                    shutil.copy2(source, staged_scheme / output_name)
                    files[reg_name] = output_name
                extra_names = self.copyExtraFilesToScheme(staged_scheme, self.extraResourcesFromRoot(root, mapping, search_root))
                import_note = "INF 映射已识别。" if has_inf else "未包含 INF，已根据文件名或编号识别鼠标角色。"
                self.backend.commit_prepared_scheme(name, staged_scheme, {
                    "name": name,
                    "files": files,
                    "extras": extra_names,
                    "import_note": import_note,
                }, 0)
                return name
            finally:
                shutil.rmtree(staged_scheme, ignore_errors=True)
        except Exception as exc:
            self.importFailed.append(f"{raw_name}: {exc}")
            return ""

    def validate(self) -> str | None:
        if not self.selected:
            return "请至少选择一个鼠标状态文件。"
        for path in self.selected.values():
            if not path.exists():
                return f"文件不存在：{path}"
        return None

    def saveScheme(self):
        error = self.validate()
        if error:
            self.showWarn("还不能保存", error)
            return
        self.queueEditorSave(notify=True, immediate=True)

    def applyScheme(self):
        error = self.validate()
        if error:
            self.showWarn("还不能应用", error)
            return
        if not self.confirmApplyOnce():
            return
        self.invalidateLiveSizeRequests()
        self._persistCursorSize = True
        theme = self.backend.sanitize_name(self.schemeBox.currentText() or "当前方案")
        pixels = self.backend.size_level_to_pixels(self.sizeLevel)

        def after_saved(snapshot):
            self.invalidateLiveSizeRequests()
            def work():
                files = {
                    reg_name: str(snapshot.scheme_dir / relative)
                    for reg_name, relative in snapshot.files.items()
                }
                self.backend.apply_refreshed_cursor_scheme(theme, files, pixels)
                return f"{theme}（{pixels}px）"

            self.runTask("正在应用鼠标方案", work, lambda name: self.showInfo("应用完成", f"已应用：{name}"))

        self.queueEditorSave(
            immediate=True,
            on_saved=after_saved,
            on_failed=lambda message: self.showWarn("无法应用", f"方案保存失败，未修改系统鼠标：{message}"),
        )

    def confirmApplyOnce(self) -> bool:
        settings = self.backend.load_settings()
        if settings.get("apply_confirmed_once"):
            return True
        result = QMessageBox.question(
            self,
            "确认应用鼠标方案",
            "应用后会修改当前 Windows 鼠标指针方案。\n\n软件会先自动备份当前方案，之后可以点击“恢复应用前方案”撤回。",
            QMessageBox.Yes | QMessageBox.No,
            QMessageBox.Yes,
        )
        if result != QMessageBox.Yes:
            return False
        settings["apply_confirmed_once"] = True
        self.backend.save_settings(settings)
        return True

    def exportPreviewScreenshot(self):
        resources = [
            (self.backend.ROLE_BY_REG[reg_name], path)
            for reg_name, path in self.selected.items()
            if path and path.exists() and reg_name in self.backend.ROLE_BY_REG
        ]
        if not resources:
            self.showWarn("截图导出", "没有可导出的鼠标指针资源。")
            return
        default_dir = self.backend.configured_output_root()
        default_dir.mkdir(parents=True, exist_ok=True)
        theme = self.backend.sanitize_name(self.schemeBox.currentText() or "鼠标方案")
        default_path = default_dir / f"{theme}_方案预览截图.gif"
        file_name = self.save_file_name(self, "请选择导出位置", str(default_path), "GIF (*.gif)")
        if not file_name:
            return
        target = Path(file_name)
        if target.suffix.lower() != ".gif":
            target = target.with_suffix(".gif")
        target.parent.mkdir(parents=True, exist_ok=True)

        def work():
            columns = 5
            tile_w = 168
            tile_h = 162
            padding = 24
            header_h = 58
            rows = (len(resources) + columns - 1) // columns
            width = padding * 2 + columns * tile_w
            height = padding * 2 + header_h + rows * tile_h
            title_font = self.previewExportFont(24, bold=True)
            label_font = self.previewExportFont(15)
            small_font = self.previewExportFont(11)
            resource_frames = [(role, self.previewExportSources(path)) for role, path in resources]
            frame_count = max((len(frames) for _role, frames in resource_frames), default=1)
            frame_count = max(1, min(36, frame_count))
            images = []
            for frame_index in range(frame_count):
                image = Image.new("RGBA", (width, height), (245, 250, 255, 255))
                draw = ImageDraw.Draw(image)
                draw.text((padding, padding), theme, fill=(15, 23, 42, 255), font=title_font)
                draw.text((padding, padding + 32), f"{len(resources)} 个鼠标状态", fill=(100, 116, 139, 255), font=small_font)
                for index, (role, frames) in enumerate(resource_frames):
                    if not frames:
                        continue
                    source = frames[frame_index % len(frames)]
                    row = index // columns
                    col = index % columns
                    x = padding + col * tile_w
                    y = padding + header_h + row * tile_h
                    card = (x + 8, y + 8, x + tile_w - 8, y + tile_h - 8)
                    draw.rounded_rectangle(card, radius=12, fill=(255, 255, 255, 235), outline=(219, 234, 254, 255), width=1)
                    preview = self.previewExportImage(source, (118, 104)).convert("RGBA")
                    image.alpha_composite(preview, (x + (tile_w - preview.width) // 2, y + 20))
                    label = role.label
                    bbox = draw.textbbox((0, 0), label, font=label_font)
                    label_x = x + max(10, (tile_w - (bbox[2] - bbox[0])) // 2)
                    draw.text((label_x, y + 128), label, fill=(30, 41, 59, 255), font=label_font)
                images.append(image.convert("P", palette=Image.Palette.ADAPTIVE))
            first, rest = images[0], images[1:]
            first.save(target, "GIF", save_all=True, append_images=rest, duration=90, loop=0, disposal=2)
            return target

        self.runTask("截图导出", work, lambda path: self.showInfo("导出完成", f"已导出：{path}"))

    def previewExportSources(self, path: Path) -> list[Path]:
        if path.suffix.lower() == ".ani":
            frames = self.backend.ani_frame_paths(path)[:36]
            if frames:
                return frames
        return [path]

    def previewExportImage(self, source: Path, box: tuple[int, int]) -> Image.Image:
        return self.backend.cursor_preview_image_sized(source, box, self.backend.size_level_to_pixels(self.sizeLevel))

    def previewExportFont(self, size: int, bold: bool = False):
        candidates = [
            Path(os.environ.get("WINDIR", r"C:\Windows")) / "Fonts" / ("msyhbd.ttc" if bold else "msyh.ttc"),
            Path(os.environ.get("WINDIR", r"C:\Windows")) / "Fonts" / ("seguisb.ttf" if bold else "segoeui.ttf"),
        ]
        for path in candidates:
            try:
                if path.exists():
                    return ImageFont.truetype(str(path), size)
            except Exception:
                pass
        return ImageFont.load_default()

    def prepareDistributionSnapshot(
        self,
        snapshot,
        package_dir: Path,
        theme: str,
        pixels: int,
        *,
        inf_source_subdir: str,
        include_extras: bool = False,
    ) -> tuple[dict[str, str], Path]:
        files = stage_scheme_payload(
            snapshot,
            package_dir,
            include_extras=include_extras,
            cursor_size_pixels=pixels,
        )
        inf_path = self.backend.write_cursor_inf(
            package_dir / "install.inf",
            theme,
            files,
            pixels,
            source_subdir=inf_source_subdir,
        )
        return files, inf_path

    def exportZipPackage(self):
        error = self.validate()
        if error:
            self.showWarn("还不能导出", error)
            return
        default_dir = self.backend.configured_output_root()
        default_dir.mkdir(parents=True, exist_ok=True)
        theme = self.backend.sanitize_name(self.schemeBox.currentText() or "鼠标方案")
        pixels = self.backend.size_level_to_pixels(self.sizeLevel)
        package_theme = self.backend.sanitize_name(f"{theme}_{pixels}px")
        default_path = default_dir / f"{package_theme}_鼠标方案.zip"
        file_name = self.save_file_name(self, "选择 ZIP 保存位置", str(default_path), "ZIP (*.zip)")
        if not file_name:
            return
        target = Path(file_name)
        if target.suffix.lower() != ".zip":
            target = target.with_suffix(".zip")
        target.parent.mkdir(parents=True, exist_ok=True)
        data = self.backend.load_settings()
        data["output_root"] = str(target.parent.resolve())
        self.backend.save_settings(data)

        def after_saved(snapshot):
            def work():
                package_dir = self.backend.WORK_ROOT / f"fluent_zip_package_{snapshot.revision}"
                self.prepareDistributionSnapshot(
                    snapshot,
                    package_dir,
                    package_theme,
                    pixels,
                    inf_source_subdir="assets",
                    include_extras=True,
                )
                return self.backend.write_zip_from_directory(package_dir, target)

            def done(path: Path):
                self.showInfo("ZIP 导出完成", str(path))
                self.open_path(path.parent)

            self.runTask("正在导出 ZIP", work, done)

        self.queueEditorSave(
            immediate=True,
            on_saved=after_saved,
            on_failed=lambda message: self.showWarn("无法导出", f"方案保存失败，未生成 ZIP：{message}"),
        )

    def buildInstaller(self):
        error = self.validate()
        if error:
            self.showWarn("还不能生成", error)
            return
        default_dir = self.backend.configured_output_root()
        default_dir.mkdir(parents=True, exist_ok=True)
        folder = self.existing_directory(self, "选择安装包保存位置", str(default_dir))
        if not folder:
            return
        output_dir = Path(folder)
        data = self.backend.load_settings()
        data["output_root"] = str(output_dir.resolve())
        self.backend.save_settings(data)
        theme = self.backend.sanitize_name(self.schemeBox.currentText() or "鼠标方案")
        pixels = self.backend.size_level_to_pixels(self.sizeLevel)
        installer_theme = self.backend.sanitize_name(f"{theme}_{pixels}px")

        def after_saved(snapshot):
            def work():
                package_dir = self.backend.WORK_ROOT / f"fluent_installer_package_{snapshot.revision}"
                files, inf_path = self.prepareDistributionSnapshot(
                    snapshot,
                    package_dir,
                    installer_theme,
                    pixels,
                    inf_source_subdir="assets",
                    include_extras=True,
                )
                core_source = self.backend.resource_path("assets/package_core/cursor_core")
                if not core_source.is_dir():
                    core_source = self.backend.APP_DIR / "cursor_core"
                if not core_source.is_dir():
                    raise RuntimeError("安装器核心源码缺失，请重新构建完整版本。")
                core_target = package_dir / "cursor_core"
                shutil.copytree(
                    core_source,
                    core_target,
                    dirs_exist_ok=True,
                    ignore=shutil.ignore_patterns("__pycache__", "*.pyc"),
                )
                installer_py = package_dir / "install_cursor_theme.py"
                installer_py.write_text(
                    self.backend.installer_source(installer_theme, files, pixels, inf_path.name),
                    encoding="utf-8",
                )
                exe_name = f"{installer_theme}_鼠标样式安装器"
                arrow = snapshot.files.get("Arrow")
                icon_source = snapshot.scheme_dir / arrow if arrow else None
                icon_path = self.installerIcon(package_dir, icon_source)
                python = self.backend.find_python_with_pyinstaller()
                command = [
                    python,
                    "-m",
                    "PyInstaller",
                    "--noconsole",
                    "--windowed",
                    "--onefile",
                    "--clean",
                    "--name",
                    exe_name,
                    "--distpath",
                    str(output_dir),
                    "--workpath",
                    str(self.backend.WORK_ROOT / "pyinstaller"),
                    "--specpath",
                    str(self.backend.WORK_ROOT / "spec"),
                    "--paths",
                    str(package_dir),
                    "--add-data",
                    f"{package_dir / 'assets'};assets",
                    "--add-data",
                    f"{inf_path};.",
                    "--add-data",
                    f"{package_dir / CURSOR_PACKAGE_MANIFEST};.",
                ]
                for folder_name in ("extras", "sources"):
                    data_folder = package_dir / folder_name
                    if data_folder.is_dir():
                        command.extend(["--add-data", f"{data_folder};{folder_name}"])
                if icon_path and icon_path.exists():
                    command.extend(["--icon", str(icon_path)])
                command.append(str(installer_py))
                creationflags = subprocess.CREATE_NO_WINDOW if hasattr(subprocess, "CREATE_NO_WINDOW") else 0
                result = subprocess.run(command, cwd=self.backend.APP_DIR, text=True, capture_output=True, check=False, creationflags=creationflags)
                if result.returncode != 0:
                    log_path = self.backend.WORK_ROOT / "pyinstaller_error.log"
                    log_path.parent.mkdir(parents=True, exist_ok=True)
                    log_path.write_text(result.stdout + "\n" + result.stderr, encoding="utf-8", errors="replace")
                    raise RuntimeError(f"PyInstaller 打包失败，日志：{log_path}")
                return output_dir / f"{exe_name}.exe"

            def done(path: Path):
                self.showInfo("生成完成", str(path))
                self.open_path(path.parent)

            self.runTask("正在生成安装包", work, done)

        self.queueEditorSave(
            immediate=True,
            on_saved=after_saved,
            on_failed=lambda message: self.showWarn("无法生成", f"方案保存失败，未生成安装包：{message}"),
        )

    def restoreCursor(self):
        self.invalidateLiveSizeRequests()
        self.runTask("正在恢复鼠标方案", self.backend.restore_cursor_backup, lambda _value: self.showInfo("已恢复", "已恢复应用前鼠标方案"))

    def installerIcon(self, package_dir: Path, source: Path | None = None) -> Path | None:
        source = source or self.selected.get("Arrow") or next(iter(self.selected.values()), None)
        if not source:
            return None
        try:
            if source.suffix.lower() in {".cur", ".ani"}:
                frames = self.backend.ani_frame_paths(source) if source.suffix.lower() == ".ani" else []
                icon_source = frames[0] if frames else source
                try:
                    image = self.backend.centered_rgba(Image.open(icon_source).convert("RGBA"), 64)
                except Exception:
                    image = self.backend.render_cursor_with_windows(icon_source, 64)
                    if image is None:
                        image = self.backend.cursor_preview_image(icon_source, (64, 64)).convert("RGBA")
            else:
                image = self.backend.centered_rgba(self.backend.image_from_path(source), 64)
            icon_path = package_dir / "installer_icon.ico"
            image.save(icon_path, format="ICO", sizes=[(64, 64), (32, 32), (16, 16)])
            return icon_path
        except Exception as exc:
            self.backend.log_error("Fluent 生成安装包图标失败", exc)
            return None

    def newScheme(self):
        base = "新方案"
        index = 1
        names = set(self.schemeNames(include_resource_only=True))
        while f"{base}{index}" in names:
            index += 1
        name = f"{base}{index}"
        try:
            self.backend.create_scheme(name)
            self.invalidateSchemeCache()
            self.refreshSchemes()
            self.schemeBox.setCurrentText(name)
            self.loadScheme(name)
            self.status.setText(f"已新建：{name}")
            self.publishLibraryChange("created", name)
        except Exception as exc:
            self.showError("新建失败", exc)

    def renameScheme(self):
        key = self.schemeBox.currentText().strip()
        if not key:
            return
        if self.editorSaveController.hasWorkFor(key):
            self.showWarn("正在保存", "请等待当前方案保存完成后再重命名。")
            return
        if self.editorSaveController.failedDraft(key) is not None:
            self.showWarn("存在未保存修改", "请先处理保存失败，再重命名方案。")
            return
        old_display = self.schemeDisplayName(key)
        new_display, accepted = QInputDialog.getText(self, "重命名方案", "方案名称", text=old_display)
        new_display = new_display.strip()
        if not accepted or not new_display or new_display == old_display:
            return
        try:
            snapshot = self.backend.rename_scheme_display(key, new_display, self.schemeRevision)
            self.schemeRevision = snapshot.revision
            self.editorSaveController.seedRevision(key, snapshot.revision)
            self.refreshSchemes()
            self.schemeBox.setCurrentText(key)
            self.syncSchemePicker(key)
            self.publishLibraryChange("renamed", key)
            self.status.setText(f"已重命名为：{new_display}")
        except Exception as exc:
            self.showError("重命名失败", exc)

    def deleteScheme(self):
        self.deleteSchemeKey(self.schemeBox.currentText().strip())

    def deleteSchemeKey(self, name: str) -> bool:
        key = self.backend.sanitize_name(name)
        if not key:
            return False
        if self.editorSaveController.hasWorkFor(key):
            self.showWarn("正在保存", "请等待当前方案保存完成后再删除。")
            return False
        if self.editorSaveController.failedDraft(key) is not None:
            self.showWarn("存在未保存修改", "请先重试保存或重新载入方案，再执行删除。")
            return False
        try:
            deleted = self.backend.delete_scheme_to_trash(key)
            self.deletedSchemes[key] = deleted
            self.refreshSchemes()
            self.publishLibraryChange("deleted", key)
            bar = InfoBar.success(
                title="已移到回收区",
                content=f"{deleted.display_name} 可立即撤销恢复。",
                orient=Qt.Horizontal,
                isClosable=True,
                position=InfoBarPosition.TOP_RIGHT,
                duration=8000,
                parent=self.window(),
            )
            undo = PushButton("撤销删除")
            undo.setIcon(FIF.RETURN)
            undo.clicked.connect(lambda _checked=False, scheme=key, info=bar: self.restoreDeletedScheme(scheme, info))
            bar.addWidget(undo)
            return True
        except Exception as exc:
            self.showError("删除失败", exc)
            return False

    def restoreDeletedScheme(self, key: str, info_bar=None) -> None:
        deleted = self.deletedSchemes.get(key)
        if deleted is None:
            self.showWarn("无法恢复", "本次删除记录已经失效。")
            return
        try:
            snapshot = self.backend.restore_deleted_scheme(deleted)
            self.deletedSchemes.pop(key, None)
            self.refreshSchemes()
            self.schemeBox.setCurrentText(snapshot.key)
            self.publishLibraryChange("restored", snapshot.key)
            if info_bar is not None:
                info_bar.close()
            self.showInfo("已恢复", snapshot.name)
        except Exception as exc:
            self.showError("恢复失败", exc)

    def runTask(self, title: str, func, on_done, *, with_progress: bool = False, cancellable: bool = False):
        if self.taskRunning:
            self.showWarn("任务正在进行", "请等待当前操作完成后再试。")
            return
        self.taskRunning = True
        self.applyButton.setEnabled(False)
        self.buildButton.setEnabled(False)
        self.exportZipButton.setEnabled(False)
        self.status.setText(title)
        self.taskProgress.setVisible(True)
        self.taskProgress.setRange(0, 0 if with_progress else 1)
        self.taskProgress.setValue(0)
        self.currentTaskCancel = threading.Event() if cancellable else None
        self.cancelTaskButton.setVisible(cancellable)
        signal = TaskSignal(self)
        signal.finished.connect(lambda value: self.finishTask(value, on_done))
        signal.failed.connect(lambda msg: self.failTask(msg))
        signal.progress.connect(self.updateTaskProgress)

        def progress(message: str, current: int = -1, total: int = 0) -> None:
            signal.progress.emit(str(message), int(current), int(total))

        def target():
            try:
                if with_progress and cancellable:
                    value = func(progress, self.currentTaskCancel)
                elif with_progress:
                    value = func(progress)
                else:
                    value = func()
                signal.finished.emit(value)
            except Exception as exc:
                self.backend.log_error(title, exc)
                signal.failed.emit(str(exc))

        threading.Thread(target=target, name="scheme-task", daemon=False).start()

    def cancelCurrentTask(self) -> None:
        if self.currentTaskCancel is not None:
            self.currentTaskCancel.set()
            self.status.setText("正在取消...")

    def updateTaskProgress(self, message: str, current: int, total: int) -> None:
        if message:
            self.status.setText(message)
        self.taskProgress.setVisible(True)
        if total <= 0:
            self.taskProgress.setRange(0, 0)
            return
        self.taskProgress.setRange(0, total)
        self.taskProgress.setValue(max(0, min(current, total)))

    def finishTask(self, value, on_done):
        self.taskRunning = False
        self.recordImportFilters = False
        self.currentTaskCancel = None
        self.taskProgress.setVisible(False)
        self.cancelTaskButton.setVisible(False)
        self.status.setText("完成")
        on_done(value)
        self.refreshSchemes()
        target = getattr(self, "_selectAfterRefresh", "")
        if target and target in self.schemeNames(include_resource_only=True):
            self.schemeBox.setCurrentText(target)
        self._selectAfterRefresh = ""
        self.updateRuntimeInfo()
        self.updateFirstRunState()

    def failTask(self, message: str):
        self.taskRunning = False
        self.recordImportFilters = False
        self.currentTaskCancel = None
        self.taskProgress.setVisible(False)
        self.cancelTaskButton.setVisible(False)
        self.status.setText("失败")
        self.showWarn("操作失败", message)
        self.updateFirstRunState()

    def showInfo(self, title: str, content: str):
        InfoBar.success(title=title, content=content, orient=Qt.Horizontal, isClosable=True, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())

    def showWarn(self, title: str, content: str):
        InfoBar.warning(title=title, content=content, orient=Qt.Horizontal, isClosable=True, position=InfoBarPosition.TOP_RIGHT, duration=4000, parent=self.window())

    def showError(self, title: str, exc):
        self.backend.log_error(title, exc)
        InfoBar.error(title=title, content=str(exc), orient=Qt.Horizontal, isClosable=True, position=InfoBarPosition.TOP_RIGHT, duration=5500, parent=self.window())
