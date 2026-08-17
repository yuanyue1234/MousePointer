from __future__ import annotations

import time
from pathlib import Path

from PySide6.QtCore import Qt, QTimer
from PySide6.QtWidgets import QGridLayout, QHBoxLayout, QLabel, QSizePolicy, QVBoxLayout, QWidget
from qfluentwidgets import (
    BodyLabel,
    CaptionLabel,
    FluentIcon as FIF,
    InfoBar,
    InfoBarPosition,
    PrimaryPushButton,
    PushButton,
    ScrollArea,
    StrongBodyLabel,
    SubtitleLabel,
)


class ResourcePage(QWidget):
    def __init__(
        self,
        backend,
        scheme_page,
        parent=None,
        *,
        drop_area_cls,
        cursor_preview_cls,
        open_file_names,
        existing_directory,
        open_url,
        cursor_summary_text,
        style_summary_chip,
    ):
        super().__init__(parent)
        self.backend = backend
        self.scheme_page = scheme_page
        self.drop_area_cls = drop_area_cls
        self.cursor_preview_cls = cursor_preview_cls
        self.open_file_names = open_file_names
        self.existing_directory = existing_directory
        self.open_url = open_url
        self.cursor_summary_text = cursor_summary_text
        self.style_summary_chip = style_summary_chip
        self.deleted: dict[str, Path] = {}
        self.selectedName: str | None = None
        self.cardWidgets: dict[str, QWidget] = {}
        self.previewQueue: list[tuple[int, object, Path, int, object]] = []
        self.previewGeneration = 0
        self.previewBatchScheduled = False

        outer = QVBoxLayout(self)
        outer.setContentsMargins(0, 0, 0, 0)
        outer.setSpacing(0)
        self.scroll = ScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.scroll.setStyleSheet("QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget { background: transparent; border: none; }")
        self.contentWidget = QWidget()
        self.contentWidget.setStyleSheet("background: transparent;")
        layout = QVBoxLayout(self.contentWidget)
        layout.setContentsMargins(22, 18, 22, 18)
        layout.setSpacing(14)
        layout.addWidget(SubtitleLabel("资源库"))

        row = QHBoxLayout()
        self.openWeb = PushButton("在线资源库")
        self.openWeb.setIcon(FIF.LINK)
        self.importButton = PushButton("导入资源")
        self.importButton.setIcon(FIF.DOWNLOAD)
        self.importFolderButton = PushButton("导入文件夹")
        self.importFolderButton.setIcon(FIF.FOLDER)
        self.refresh = PrimaryPushButton("刷新")
        self.refresh.setIcon(FIF.SYNC)
        for button in [self.openWeb, self.importButton, self.importFolderButton, self.refresh]:
            button.setMinimumWidth(104)
        row.addWidget(self.openWeb)
        row.addWidget(self.importButton)
        row.addWidget(self.importFolderButton)
        row.addWidget(self.refresh)
        row.addStretch(1)
        layout.addLayout(row)

        self.dropArea = self.drop_area_cls("拖入压缩包、安装器或文件夹添加到资源库")
        self.dropArea.dropped.connect(self.importDroppedResources)
        layout.addWidget(self.dropArea)

        self.container = QWidget()
        self.container.setStyleSheet("background: transparent;")
        self.cards = QGridLayout(self.container)
        self.cards.setSpacing(12)
        scroll = ScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setStyleSheet("QScrollArea, QScrollArea > QWidget, QScrollArea > QWidget > QWidget { background: transparent; border: none; }")
        scroll.setWidget(self.container)
        layout.addWidget(scroll, 1)

        action_bar = QHBoxLayout()
        action_bar.setContentsMargins(0, 2, 0, 0)
        self.selectionStatus = CaptionLabel("未选择方案")
        self.selectionStatus.setTextColor("#64748b", "#94a3b8")
        self.applySelectedButton = PrimaryPushButton("应用")
        self.applySelectedButton.setIcon(FIF.ACCEPT)
        self.applySelectedButton.setMinimumWidth(112)
        self.deleteSelectedButton = PushButton("删除")
        self.deleteSelectedButton.setIcon(FIF.DELETE)
        self.deleteSelectedButton.setMinimumWidth(112)
        action_bar.addWidget(self.selectionStatus)
        action_bar.addStretch(1)
        action_bar.addWidget(self.applySelectedButton)
        action_bar.addWidget(self.deleteSelectedButton)
        layout.addLayout(action_bar)

        self.scroll.setWidget(self.contentWidget)
        outer.addWidget(self.scroll)
        self.openWeb.clicked.connect(lambda: self.open_url(self.backend.RESOURCE_URL))
        self.importButton.clicked.connect(self.importResources)
        self.importFolderButton.clicked.connect(self.importResourceFolder)
        self.refresh.clicked.connect(self.render)
        self.applySelectedButton.clicked.connect(self.applySelectedResource)
        self.deleteSelectedButton.clicked.connect(self.deleteSelectedResources)
        self.loadedOnce = False
        self.cards.addWidget(CaptionLabel("进入资源库页面后再加载资源预览。"))
        self.updateSelectionControls()

    def showEvent(self, event) -> None:
        super().showEvent(event)
        if not self.loadedOnce:
            self.loadedOnce = True
            QTimer.singleShot(0, self.render)

    def resourceGridColumns(self) -> int:
        width = self.scroll.viewport().width() if hasattr(self.scroll, "viewport") else self.width()
        return max(1, min(5, width // 250))

    def resizeEvent(self, event) -> None:
        super().resizeEvent(event)
        if self.loadedOnce:
            columns = self.resourceGridColumns()
            if getattr(self, "_resourceGridColumns", None) != columns:
                self._resourceGridColumns = columns
                QTimer.singleShot(0, self.render)

    def clearCards(self):
        layout = self.container.layout()
        if layout:
            while layout.count():
                item = layout.takeAt(0)
                if item.widget():
                    item.widget().deleteLater()
            QWidget().setLayout(layout)

    def render(self):
        self.previewGeneration += 1
        generation = self.previewGeneration
        self.previewQueue = []
        self.previewBatchScheduled = False
        old = self.container.layout()
        if old:
            while old.count():
                item = old.takeAt(0)
                if item.widget():
                    item.widget().deleteLater()
            QWidget().setLayout(old)
        self.cards = QGridLayout(self.container)
        self.cards.setSpacing(12)
        self.cards.setAlignment(Qt.AlignTop)
        self._resourceGridColumns = self.resourceGridColumns()
        names = sorted(
            self.scheme_page.schemeNames(include_resource_only=True),
            key=lambda name: (self.backend.scheme_order_value(self.backend.SCHEME_LIBRARY / name), name),
            reverse=True,
        )
        if self.selectedName not in names:
            self.selectedName = None
        self.cardWidgets = {}
        if not names:
            empty = BodyLabel("暂无资源")
            self.cards.addWidget(empty, 0, 0)
            self.updateSelectionControls()
            return
        for index, name in enumerate(names):
            card = QWidget()
            card.setObjectName("resourceCard")
            card.setCursor(Qt.PointingHandCursor)
            card.setMinimumWidth(220)
            card.setFixedHeight(206)
            card.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
            self.cardWidgets[name] = card
            layout = QVBoxLayout(card)
            layout.setContentsMargins(14, 12, 14, 12)
            layout.setSpacing(10)
            text = QVBoxLayout()
            text.setSpacing(5)
            title_row = QHBoxLayout()
            title_row.setContentsMargins(0, 0, 0, 0)
            title_row.setSpacing(8)
            title_row.addWidget(StrongBodyLabel(name))
            scheme_dir, manifest = self.backend.scheme_manifest_data(name)
            files = manifest.get("files", {}) if isinstance(manifest, dict) else {}
            summary = self.cursor_summary_text(scheme_dir, files)
            summary_label = QLabel()
            self.style_summary_chip(summary_label, "资源包" if self.backend.scheme_is_resource_only(name) else summary)
            title_row.addWidget(summary_label)
            title_row.addStretch(1)
            text.addLayout(title_row)
            extras = manifest.get("extras", []) if isinstance(manifest, dict) else []
            count_text = f"{len(extras)} 个资源，无映射" if self.backend.scheme_is_resource_only(name) else f"{len(files)} 个鼠标状态"
            text.addWidget(CaptionLabel(count_text))
            layout.addLayout(text)
            preview_grid = QGridLayout()
            preview_grid.setHorizontalSpacing(6)
            preview_grid.setVerticalSpacing(6)
            columns = 3
            preview_grid.setAlignment(Qt.AlignLeft | Qt.AlignTop)
            shown_index = 0
            for role in self.backend.CURSOR_ROLES:
                if shown_index >= 6:
                    break
                file_name = files.get(role.reg_name)
                if not file_name:
                    continue
                path = scheme_dir / file_name
                if not path.exists():
                    continue
                preview = self.cursor_preview_cls(42)
                preview.setToolTip(role.label)
                preview_grid.addWidget(preview, shown_index // columns, shown_index % columns)
                self.previewQueue.append((generation, preview, path, 38, role))
                shown_index += 1
            layout.addLayout(preview_grid, 1)
            card.mousePressEvent = self.resourceCardPressHandler(name)
            self.updateResourceCardStyle(name)
            columns = max(1, getattr(self, "_resourceGridColumns", self.resourceGridColumns()))
            self.cards.addWidget(card, index // columns, index % columns)
        for column in range(max(1, self._resourceGridColumns)):
            self.cards.setColumnStretch(column, 1)
        self.updateSelectionControls()
        self.schedulePreviewBatch()

    def schedulePreviewBatch(self) -> None:
        if self.previewBatchScheduled or not self.previewQueue:
            return
        self.previewBatchScheduled = True
        QTimer.singleShot(0, self.renderPreviewBatch)

    def renderPreviewBatch(self) -> None:
        self.previewBatchScheduled = False
        rendered = 0
        while self.previewQueue and rendered < 4:
            generation, preview, path, size, role = self.previewQueue.pop(0)
            if generation != self.previewGeneration:
                continue
            preview.setPath(self.backend, path, size, role=role, showBadge=False)
            rendered += 1
        self.schedulePreviewBatch()

    def resourceCardPressHandler(self, name: str):
        def handler(event):
            if event.button() == Qt.LeftButton:
                self.toggleResourceSelection(name)
                event.accept()

        return handler

    def updateResourceCardStyle(self, name: str) -> None:
        card = self.cardWidgets.get(name)
        if not card:
            return
        if name == self.selectedName:
            card.setStyleSheet(
                "#resourceCard { background: #eef6ff; border: 1px solid #60a5fa; "
                "border-radius: 8px; } #resourceCard:hover { background: #e0f2fe; }"
            )
        else:
            card.setStyleSheet(
                "#resourceCard { background: #f8fafc; border: 1px solid transparent; "
                "border-radius: 8px; } #resourceCard:hover { background: #eef6ff; }"
            )

    def setResourceSelected(self, name: str, selected: bool) -> None:
        if selected:
            previous = self.selectedName
            self.selectedName = name
            if previous and previous != name:
                self.updateResourceCardStyle(previous)
        else:
            if self.selectedName == name:
                self.selectedName = None
        self.updateResourceCardStyle(name)
        self.updateSelectionControls()

    def toggleResourceSelection(self, name: str) -> None:
        self.setResourceSelected(name, name != self.selectedName)

    def selectedResourceName(self) -> str | None:
        if self.selectedName in self.scheme_page.schemeNames(include_resource_only=True):
            return self.selectedName
        self.selectedName = None
        return None

    def updateSelectionControls(self) -> None:
        if not self.selectedName:
            self.selectionStatus.setText("未选择方案")
            can_apply = False
        else:
            resource_only = self.backend.scheme_is_resource_only(self.selectedName)
            self.selectionStatus.setText(f"已选择：{self.selectedName}{'（资源包，无映射）' if resource_only else ''}")
            can_apply = not resource_only
        self.applySelectedButton.setEnabled(bool(self.selectedName) and can_apply)
        self.deleteSelectedButton.setEnabled(bool(self.selectedName))

    def applySelectedResource(self):
        selected = self.selectedResourceName()
        if not selected:
            self.scheme_page.showWarn("请选择一个方案", "应用资源库方案前需要先选择一个方案。")
            return
        if self.backend.scheme_is_resource_only(selected):
            self.scheme_page.showWarn("无法应用", "该资源包没有 INF 映射，不能直接应用为鼠标方案，可在资源库中作为素材使用。")
            return
        self.applyResource(selected)

    def deleteSelectedResources(self):
        selected = self.selectedResourceName()
        if not selected:
            return
        trash_root = self.backend.WORK_ROOT / "resource_trash"
        trash_root.mkdir(parents=True, exist_ok=True)
        stamp = int(time.time())
        source = self.backend.SCHEME_LIBRARY / selected
        if not source.exists():
            self.selectedName = None
            self.render()
            return
        target = trash_root / f"{selected}_{stamp}"
        suffix = 1
        while target.exists():
            target = trash_root / f"{selected}_{stamp}_{suffix}"
            suffix += 1
        try:
            source.rename(target)
            self.deleted[selected] = target
            self.selectedName = None
            self.scheme_page.refreshSchemes()
            self.render()
            InfoBar.success(
                title="删除完成",
                content=f"已移动到回收区：{selected}。误删可从 build/resource_trash 恢复。",
                orient=Qt.Horizontal,
                isClosable=True,
                position=InfoBarPosition.TOP_RIGHT,
                duration=5000,
                parent=self.window(),
            )
        except Exception as exc:
            self.backend.log_error("删除资源库方案失败", exc)
            self.scheme_page.showWarn("删除失败", str(exc))

    def applyResource(self, name: str):
        self.scheme_page.schemeBox.setCurrentText(name)
        self.scheme_page.loadScheme(name)
        self.scheme_page.applyScheme()

    def importDroppedResources(self, paths: list[Path]):
        paths = [Path(path) for path in paths]
        if not paths:
            return

        def work():
            self.scheme_page.beginImportBatch()
            imported: list[str] = []
            for path in paths:
                imported.extend([name for name in self.scheme_page.importPackagePath(path, notify=False) if name])
            return imported

        def done(imported: list[str]):
            self.scheme_page.refreshSchemes()
            if imported and imported[-1] in self.scheme_page.schemeNames(include_resource_only=True):
                self.scheme_page.schemeBox.setCurrentText(imported[-1])
            self.render()
            self.scheme_page.showImportSummary(imported)

        self.scheme_page.runTask("正在导入资源", work, done)

    def importResources(self):
        files = self.open_file_names(
            self,
            "导入资源包或安装器",
            str(self.backend.configured_storage_root()),
            "资源包 (*.zip *.rar *.7z *.exe);;所有文件 (*.*)",
        )
        if files:
            self.importDroppedResources([Path(file) for file in files])

    def importResourceFolder(self):
        folder = self.existing_directory(self, "导入资源文件夹", str(self.backend.configured_storage_root()))
        if folder:
            self.importDroppedResources([Path(folder)])
