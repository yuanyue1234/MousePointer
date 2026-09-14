from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import threading

from PIL import Image
from cursor_core.preview import fit_alpha_to_canvas

from PySide6.QtCore import QAbstractListModel, QModelIndex, QObject, QRect, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QFont, QPainter, QPen, QPixmap
from PySide6.QtWidgets import QAbstractItemView, QHBoxLayout, QListView, QStyle, QStyledItemDelegate, QVBoxLayout, QWidget
from qfluentwidgets import (
    BodyLabel,
    FluentIcon as FIF,
    PrimaryPushButton,
    PushButton,
    ScrollArea,
    Slider,
    SubtitleLabel,
    ToolButton,
)

from .preview_controller import PreviewController
from .scheme_widgets import pixmap_from_image


@dataclass
class ResourceCardRecord:
    name: str
    display_name: str
    resource_only: bool
    paths: tuple[Path, ...]
    tooltip: str
    preview: QPixmap | None = None
    preview_state: str = "idle"


class ResourceCardModel(QAbstractListModel):
    NameRole = Qt.UserRole + 1
    RecordRole = Qt.UserRole + 2

    def __init__(self, parent=None):
        super().__init__(parent)
        self.records: list[ResourceCardRecord] = []

    def rowCount(self, _parent=QModelIndex()) -> int:
        return 0 if _parent.isValid() else len(self.records)

    def data(self, index: QModelIndex, role=Qt.DisplayRole):
        if not index.isValid() or not 0 <= index.row() < len(self.records):
            return None
        record = self.records[index.row()]
        if role == Qt.DisplayRole:
            return record.display_name
        if role == Qt.ToolTipRole:
            return record.tooltip
        if role == self.NameRole:
            return record.name
        if role == self.RecordRole:
            return record
        return None

    def resetRecords(self) -> None:
        self.beginResetModel()
        self.records = []
        self.endResetModel()

    def appendRecords(self, records: list[ResourceCardRecord]) -> None:
        if not records:
            return
        start = len(self.records)
        self.beginInsertRows(QModelIndex(), start, start + len(records) - 1)
        self.records.extend(records)
        self.endInsertRows()

    def indexForName(self, name: str) -> QModelIndex:
        for row, record in enumerate(self.records):
            if record.name == name:
                return self.index(row, 0)
        return QModelIndex()

    def setPreview(self, row: int, preview: QPixmap | None, state: str) -> None:
        if not 0 <= row < len(self.records):
            return
        record = self.records[row]
        record.preview = preview
        record.preview_state = state
        index = self.index(row, 0)
        self.dataChanged.emit(index, index, [self.RecordRole])


class ResourceCardDelegate(QStyledItemDelegate):
    def __init__(self, page, parent=None):
        super().__init__(parent)
        self.page = page

    def sizeHint(self, _option, _index) -> QSize:
        return QSize(self.page.resourceCardWidth(), self.page.resourceCardHeight())

    def paint(self, painter: QPainter, option, index: QModelIndex) -> None:
        record = index.data(ResourceCardModel.RecordRole)
        if record is None:
            return
        painter.save()
        painter.setRenderHint(QPainter.Antialiasing, True)
        rect = option.rect.adjusted(1, 1, -1, -1)
        selected = bool(option.state & QStyle.State_Selected)
        painter.setBrush(QColor("#eef6ff" if selected else "#f8fafc"))
        painter.setPen(QPen(QColor("#60a5fa" if selected else "#e7edf5"), 1))
        painter.drawRoundedRect(rect, 7, 7)

        title_rect = QRect(rect.left() + 14, rect.top() + 11, rect.width() - 28, 26)
        title_font = QFont(option.font)
        title_font.setBold(True)
        painter.setFont(title_font)
        painter.setPen(QColor("#111827"))
        title = painter.fontMetrics().elidedText(record.display_name, Qt.ElideRight, title_rect.width())
        painter.drawText(title_rect, Qt.AlignLeft | Qt.AlignVCenter, title)

        preview_top = rect.top() + 46
        if record.preview is not None:
            painter.drawPixmap(rect.left() + 14, preview_top, record.preview)
        else:
            cell = self.page.previewSize
            painter.setPen(Qt.NoPen)
            painter.setBrush(QColor("#edf2f7"))
            for slot in range(10):
                x = rect.left() + 14 + (slot % 5) * (cell + 6)
                y = preview_top + (slot // 5) * (cell + 6)
                painter.drawRoundedRect(QRect(x, y, cell, cell), 4, 4)
        painter.restore()


class ResourceMetadataSignal(QObject):
    batchReady = Signal(int, object)
    failed = Signal(int, str, str)


class ResourcePage(QWidget):
    def __init__(
        self,
        backend,
        scheme_page,
        parent=None,
        *,
        library_events=None,
        preview_controller=None,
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
        self.library_events = library_events
        self.previewController = preview_controller or PreviewController(self)
        self.drop_area_cls = drop_area_cls
        self.cursor_preview_cls = cursor_preview_cls
        self.open_file_names = open_file_names
        self.existing_directory = existing_directory
        self.open_url = open_url
        self.cursor_summary_text = cursor_summary_text
        self.style_summary_chip = style_summary_chip
        self.selectedName: str | None = None
        self.previewQueue: list[tuple[int, int, tuple[Path, ...], int, int, tuple]] = []
        self.previewGeneration = 0
        self.previewBatchScheduled = False
        self.pendingMetadataNames: list[str] = []
        self.pendingScrollRestore: tuple[int, int] | None = None
        self.metadataCancel = threading.Event()
        self.metadataSignal = ResourceMetadataSignal(self)
        self.metadataSignal.batchReady.connect(self.finishMetadataBatch)
        self.metadataSignal.failed.connect(self.failMetadataItem)
        try:
            self.previewSize = max(38, min(64, int(self.backend.load_settings().get("resource_preview_size", "48"))))
        except (TypeError, ValueError):
            self.previewSize = 48
        self.previewResizeTimer = QTimer(self)
        self.previewResizeTimer.setSingleShot(True)
        self.previewResizeTimer.timeout.connect(self.applyPreviewSizeChange)
        self.libraryRefreshTimer = QTimer(self)
        self.libraryRefreshTimer.setSingleShot(True)
        self.libraryRefreshTimer.setInterval(80)
        self.libraryRefreshTimer.timeout.connect(self.renderPreservingScroll)
        self.visiblePreviewTimer = QTimer(self)
        self.visiblePreviewTimer.setSingleShot(True)
        self.visiblePreviewTimer.setInterval(40)
        self.visiblePreviewTimer.timeout.connect(self.requestVisiblePreviews)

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
        self.previewSmallerButton = ToolButton()
        self.previewSmallerButton.setIcon(FIF.ZOOM_OUT)
        self.previewSmallerButton.setToolTip("缩小资源卡片")
        self.previewSmallerButton.setFixedSize(38, 38)
        self.previewSizeSlider = Slider(Qt.Horizontal)
        self.previewSizeSlider.setRange(38, 64)
        self.previewSizeSlider.setSingleStep(2)
        self.previewSizeSlider.setValue(self.previewSize)
        self.previewSizeSlider.setFixedWidth(150)
        self.previewSizeSlider.setToolTip("拖动调整资源预览大小")
        self.previewLargerButton = ToolButton()
        self.previewLargerButton.setIcon(FIF.ZOOM_IN)
        self.previewLargerButton.setToolTip("放大资源卡片")
        self.previewLargerButton.setFixedSize(38, 38)
        row.addWidget(self.previewSmallerButton)
        row.addWidget(self.previewSizeSlider)
        row.addWidget(self.previewLargerButton)
        layout.addLayout(row)

        self.dropArea = self.drop_area_cls("拖入压缩包、安装器或文件夹添加到资源库")
        self.dropArea.dropped.connect(self.importDroppedResources)
        layout.addWidget(self.dropArea)

        self.cardModel = ResourceCardModel(self)
        self.cardView = QListView()
        self.cardView.setModel(self.cardModel)
        self.cardView.setItemDelegate(ResourceCardDelegate(self, self.cardView))
        self.cardView.setViewMode(QListView.IconMode)
        self.cardView.setFlow(QListView.LeftToRight)
        self.cardView.setWrapping(True)
        self.cardView.setResizeMode(QListView.Adjust)
        self.cardView.setMovement(QListView.Static)
        self.cardView.setUniformItemSizes(True)
        self.cardView.setSelectionMode(QAbstractItemView.SingleSelection)
        self.cardView.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.cardView.setSpacing(12)
        self.cardView.setStyleSheet("QListView { background: transparent; border: none; outline: none; } QListView::item { background: transparent; }")
        self.cardScroll = self.cardView
        layout.addWidget(self.cardView, 1)

        action_bar = QHBoxLayout()
        action_bar.setContentsMargins(0, 2, 0, 0)
        self.selectionStatus = BodyLabel("未选择方案")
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
        self.previewSmallerButton.clicked.connect(lambda: self.changePreviewSize(-4))
        self.previewLargerButton.clicked.connect(lambda: self.changePreviewSize(4))
        self.previewSizeSlider.valueChanged.connect(self.onPreviewSizeChanged)
        self.cardView.clicked.connect(self.onCardClicked)
        self.cardView.verticalScrollBar().valueChanged.connect(lambda _value: self.scheduleVisiblePreviews())
        self.loadedOnce = False
        self.libraryDirty = False
        if self.library_events is not None:
            self.library_events.changed.connect(self.onLibraryChanged)
        self.updateSelectionControls()

    def showEvent(self, event) -> None:
        super().showEvent(event)
        if not self.loadedOnce or self.libraryDirty:
            self.loadedOnce = True
            self.libraryDirty = False
            QTimer.singleShot(0, self.render)

    def onLibraryChanged(self, _change) -> None:
        self.libraryDirty = True
        if self.loadedOnce and self.isVisible():
            self.libraryDirty = False
            self.libraryRefreshTimer.start()

    def renderPreservingScroll(self) -> None:
        vertical = self.cardScroll.verticalScrollBar().value()
        horizontal = self.cardScroll.horizontalScrollBar().value()
        self.pendingScrollRestore = (vertical, horizontal)
        self.render()

    def resourceGridColumns(self) -> int:
        width = self.cardScroll.viewport().width() if hasattr(self.cardScroll, "viewport") else self.width()
        return max(1, min(4, width // (self.resourceCardWidth() + 12)))

    def resourceCardWidth(self) -> int:
        return max(310, self.previewSize * 5 + 60)

    def resourceCardHeight(self) -> int:
        return 88 + self.previewSize * 4 + 24

    def changePreviewSize(self, delta: int) -> None:
        self.previewSizeSlider.setValue(max(38, min(64, self.previewSizeSlider.value() + delta)))

    def onPreviewSizeChanged(self, value: int) -> None:
        self.previewSize = max(38, min(64, int(value)))
        self.previewResizeTimer.start(100)

    def applyPreviewSizeChange(self) -> None:
        self.backend.update_setting("resource_preview_size", str(self.previewSize))
        self.render()

    def resizeEvent(self, event) -> None:
        super().resizeEvent(event)
        if self.loadedOnce:
            self.scheduleVisiblePreviews()

    def clearCards(self):
        self.metadataCancel.set()
        self.pendingMetadataNames = []
        self.previewQueue = []
        self.cardModel.resetRecords()

    def render(self):
        self.metadataCancel.set()
        self.metadataCancel = threading.Event()
        self.previewGeneration += 1
        self.previewQueue = []
        self.previewBatchScheduled = False
        self.cardModel.resetRecords()
        self.cardView.setGridSize(QSize(self.resourceCardWidth() + 12, self.resourceCardHeight() + 12))
        names = list(reversed(self.scheme_page.schemeNames(include_resource_only=True)))
        if self.selectedName not in names:
            self.selectedName = None
        self.pendingMetadataNames = list(names)
        self.updateSelectionControls()
        if not names:
            self.pendingScrollRestore = None
            return
        self.startMetadataLoad(self.previewGeneration, names, self.metadataCancel)

    def startMetadataLoad(self, generation: int, names: list[str], cancel_event: threading.Event) -> None:
        def work() -> None:
            records = []
            for name in names:
                if cancel_event.is_set():
                    return
                try:
                    records.append(self.resourceRecord(name))
                except Exception as exc:
                    self.metadataSignal.failed.emit(generation, name, str(exc))
                if len(records) >= 8:
                    self.metadataSignal.batchReady.emit(generation, records)
                    records = []
            if records and not cancel_event.is_set():
                self.metadataSignal.batchReady.emit(generation, records)

        threading.Thread(target=work, name="resource-metadata", daemon=True).start()

    def finishMetadataBatch(self, generation: int, records: list[ResourceCardRecord]) -> None:
        if generation != self.previewGeneration:
            return
        completed = {record.name for record in records}
        self.pendingMetadataNames = [name for name in self.pendingMetadataNames if name not in completed]
        self.cardModel.appendRecords(records)
        if self.selectedName:
            self.setResourceSelected(self.selectedName, True)
        self.scheduleVisiblePreviews()
        if not self.pendingMetadataNames and self.pendingScrollRestore is not None:
            vertical, horizontal = self.pendingScrollRestore
            self.pendingScrollRestore = None
            QTimer.singleShot(0, lambda: self.cardScroll.verticalScrollBar().setValue(vertical))
            QTimer.singleShot(0, lambda: self.cardScroll.horizontalScrollBar().setValue(horizontal))

    def failMetadataItem(self, generation: int, name: str, message: str) -> None:
        if generation != self.previewGeneration:
            return
        self.pendingMetadataNames = [item for item in self.pendingMetadataNames if item != name]
        self.backend.log_error(f"资源卡片读取失败：{name}", RuntimeError(message))

    def resourceRecord(self, name: str) -> ResourceCardRecord:
        snapshot = self.backend.load_scheme_snapshot(name)
        scheme_dir = snapshot.scheme_dir
        manifest = snapshot.manifest
        display_name = snapshot.name
        files = snapshot.files
        extras = snapshot.extras
        resource_only = bool(manifest.get("resource_only")) or not files
        paths = []
        mapped = set()
        for role in self.backend.CURSOR_ROLES:
            file_name = files.get(role.reg_name)
            path = scheme_dir / file_name if file_name else None
            if path is None or not path.is_file():
                continue
            paths.append(path)
            try:
                mapped.add(path.resolve())
            except OSError:
                pass
        for file_name in extras:
            path = scheme_dir / file_name
            if not path.is_file():
                continue
            try:
                if path.resolve() in mapped:
                    continue
            except OSError:
                pass
            paths.append(path)
        shown_paths = tuple(paths[:20])
        count_text = f"{len(extras)} 个资源，无映射" if resource_only else f"{len(files)} 个鼠标状态"
        tooltip = f"{display_name}\n{count_text}"
        if shown_paths:
            tooltip += "\n" + "\n".join(path.name for path in shown_paths)
        return ResourceCardRecord(name, display_name, resource_only, shown_paths, tooltip)

    def scheduleVisiblePreviews(self) -> None:
        self.visiblePreviewTimer.start()

    def requestVisiblePreviews(self) -> None:
        viewport = self.cardView.viewport().rect()
        generation = self.previewGeneration
        for row, record in enumerate(self.cardModel.records):
            if record.preview_state != "idle":
                continue
            index = self.cardModel.index(row, 0)
            if not self.cardView.visualRect(index).intersects(viewport):
                continue
            signatures = []
            try:
                for path in record.paths:
                    stat = path.stat()
                    signatures.append((str(path.resolve()), stat.st_mtime_ns, stat.st_size))
            except OSError as exc:
                self.backend.log_error(f"资源预览读取失败：{record.name}", exc)
                self.cardModel.setPreview(row, None, "error")
                continue
            key = (record.name, tuple(signatures), self.previewSize, 5, "resource-sheet-v2")
            record.preview_state = "queued"
            self.previewQueue.append((generation, row, record.paths, self.previewSize, 5, key))
        self.schedulePreviewBatch()

    def schedulePreviewBatch(self) -> None:
        if self.previewBatchScheduled or not self.previewQueue:
            return
        self.previewBatchScheduled = True
        QTimer.singleShot(0, self.renderPreviewBatch)

    def renderPreviewBatch(self) -> None:
        self.previewBatchScheduled = False
        rendered = 0
        while self.previewQueue and rendered < 8:
            generation, row, paths, size, columns, key = self.previewQueue.pop(0)
            if generation != self.previewGeneration:
                continue
            backend = self.backend

            def work(sources=paths, render_size=size, column_count=columns, renderer=backend):
                rows = max(2, (len(sources) + column_count - 1) // column_count)
                sheet = Image.new(
                    "RGBA",
                    (column_count * render_size + (column_count - 1) * 6, rows * render_size + (rows - 1) * 6),
                    (0, 0, 0, 0),
                )
                for index, source in enumerate(sources):
                    image = renderer.render_cursor_with_windows(source, render_size * 2) if source.suffix.lower() in {".cur", ".ani"} else None
                    if image is None:
                        image = renderer.cursor_preview_image_sized(source, (render_size * 2, render_size * 2), min(render_size * 2, 128))
                    cell = fit_alpha_to_canvas(image, render_size, max(4, render_size // 8))
                    x = (index % column_count) * (render_size + 6)
                    y = (index // column_count) * (render_size + 6)
                    sheet.alpha_composite(cell, (x, y))
                return sheet

            def done(image, error, expected=generation, model_row=row):
                if expected != self.previewGeneration:
                    return
                if error is not None or image is None:
                    self.cardModel.setPreview(model_row, None, "error")
                    return
                self.cardModel.setPreview(model_row, pixmap_from_image(image), "ready")

            self.previewController.request(key, work, done)
            rendered += 1
        self.schedulePreviewBatch()
        self.scheduleVisiblePreviews()

    def onCardClicked(self, index: QModelIndex) -> None:
        name = index.data(ResourceCardModel.NameRole)
        if name:
            self.setResourceSelected(str(name), True)

    def updateResourceCardStyle(self, name: str) -> None:
        index = self.cardModel.indexForName(name)
        if index.isValid():
            self.cardModel.dataChanged.emit(index, index, [ResourceCardModel.RecordRole])

    def setResourceSelected(self, name: str, selected: bool) -> None:
        if selected:
            self.selectedName = name
            index = self.cardModel.indexForName(name)
            if index.isValid():
                self.cardView.setCurrentIndex(index)
        else:
            if self.selectedName == name:
                self.selectedName = None
                self.cardView.clearSelection()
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
            index = self.cardModel.indexForName(self.selectedName)
            record = index.data(ResourceCardModel.RecordRole) if index.isValid() else None
            resource_only = record.resource_only if record is not None else self.backend.scheme_is_resource_only(self.selectedName)
            display_name = record.display_name if record is not None else self.selectedName
            self.selectionStatus.setText(f"已选择：{display_name}{'（资源包，无映射）' if resource_only else ''}")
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
        if self.scheme_page.deleteSchemeKey(selected):
            self.selectedName = None
            if self.library_events is None:
                self.render()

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
            if self.library_events is not None and imported:
                self.library_events.publish("imported", *imported)
            else:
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
