from __future__ import annotations

import sys
import time
from pathlib import Path

from PIL import Image
try:
    from PIL.ImageQt import ImageQt as _ImageQt
except ImportError:
    _ImageQt = None
    from PIL import ImageQt as _PILImageQt
else:
    _PILImageQt = None
from PySide6.QtCore import QMimeData, QPoint, QRect, Qt, QUrl, Signal, QTimer
from PySide6.QtGui import QColor, QDrag, QDragEnterEvent, QDropEvent, QPainter, QPen, QPixmap
from PySide6.QtWidgets import (
    QApplication,
    QDialog,
    QDialogButtonBox,
    QDoubleSpinBox,
    QGridLayout,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QSizePolicy,
    QVBoxLayout,
    QWidget,
)
from qfluentwidgets import (
    CaptionLabel,
    CardWidget,
    FluentIcon as FIF,
    PrimaryPushButton,
    PushButton,
    StrongBodyLabel,
    SubtitleLabel,
    ToolButton,
)

from cursor_core.cursors import (
    cursor_kind as core_cursor_kind,
    cursor_kind_summary as core_cursor_kind_summary,
    cursor_kind_summary_text as core_cursor_kind_summary_text,
)
from cursor_core.preview import fit_alpha_to_canvas
from cursor_core.importer import EXTRA_RESOURCE_EXTS

class DropArea(CardWidget):
    dropped = Signal(list)

    def __init__(self, text: str, parent=None):
        super().__init__(parent)
        self.setAcceptDrops(True)
        layout = QVBoxLayout(self)
        layout.setContentsMargins(16, 14, 16, 14)
        self.title = StrongBodyLabel(text)
        self.tip = CaptionLabel("支持拖入 .cur / .ani / 图片 / zip / rar / 7z / exe")
        self.tip.hide()
        layout.addWidget(self.title)

    def dragEnterEvent(self, event: QDragEnterEvent) -> None:
        if event.mimeData().hasUrls():
            event.acceptProposedAction()

    def dropEvent(self, event: QDropEvent) -> None:
        paths = [Path(url.toLocalFile()) for url in event.mimeData().urls() if url.toLocalFile()]
        if paths:
            self.dropped.emit(paths)


class SegmentedSizeBar(QWidget):
    valueChanged = Signal(int)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.value = 3
        self.setFixedHeight(20)
        self.setMinimumWidth(180)
        self.setFocusPolicy(Qt.StrongFocus)
        self.setCursor(Qt.PointingHandCursor)
        self.setAccessibleName("鼠标大小")
        self.setToolTip("点击或拖动调整大小，也可用左右方向键")

    def setValue(self, value: int) -> None:
        self.value = max(1, min(15, int(value)))
        self.update()

    def chooseValue(self, value: int) -> None:
        value = max(1, min(15, value))
        if value != self.value:
            self.setValue(value)
            self.valueChanged.emit(value)

    def mousePressEvent(self, event) -> None:
        if event.button() == Qt.LeftButton:
            self.chooseValue(int(event.position().x() * 15 / max(1, self.width())) + 1)
            event.accept()
        else:
            super().mousePressEvent(event)

    def mouseMoveEvent(self, event) -> None:
        if event.buttons() & Qt.LeftButton:
            self.chooseValue(int(event.position().x() * 15 / max(1, self.width())) + 1)
            event.accept()
        else:
            super().mouseMoveEvent(event)

    def keyPressEvent(self, event) -> None:
        targets = {Qt.Key_Left: self.value - 1, Qt.Key_Down: self.value - 1,
                   Qt.Key_Right: self.value + 1, Qt.Key_Up: self.value + 1,
                   Qt.Key_Home: 1, Qt.Key_End: 15}
        if event.key() in targets:
            self.chooseValue(targets[event.key()])
            event.accept()
        else:
            super().keyPressEvent(event)

    def paintEvent(self, event) -> None:
        super().paintEvent(event)
        painter = QPainter(self)
        painter.setRenderHint(QPainter.Antialiasing)
        gap = 4
        count = 15
        width = max(2, int((self.width() - gap * (count - 1)) / count))
        height = 8
        y = int((self.height() - height) / 2)
        for index in range(count):
            x = index * (width + gap)
            active = index < self.value
            painter.setPen(Qt.NoPen)
            painter.setBrush(QColor("#4f8cff" if active else "#dbeafe"))
            painter.drawRoundedRect(QRect(x, y, width, height), 4, 4)


def role_icon_path(backend, role) -> Path:
    return backend.resource_path(f"assets/role_icons/{role.file_stem}.png")


def pixmap_from_image(image: Image.Image, target_size: int | None = None) -> QPixmap:
    rgba = image.convert("RGBA")
    qimage = _ImageQt(rgba) if _ImageQt else _PILImageQt.toqimage(rgba)
    pixmap = QPixmap.fromImage(qimage)
    if target_size:
        return pixmap.scaled(target_size, target_size, Qt.KeepAspectRatio, Qt.SmoothTransformation)
    return pixmap


def cursor_kind_badge(path: Path | None) -> str:
    return core_cursor_kind(path)


def cursor_kind_summary(scheme_dir: Path, files: dict[str, str]) -> tuple[int, int]:
    return core_cursor_kind_summary(scheme_dir, files)


def cursor_kind_summary_text(scheme_dir: Path, files: dict[str, str]) -> str:
    return core_cursor_kind_summary_text(scheme_dir, files)


def set_label_visible_after_parent(label: QLabel, visible: bool) -> None:
    if visible and label.parentWidget() is None:
        label.hide()

        def show_when_parented():
            if label.parentWidget() is not None and bool(label.text()):
                label.setVisible(True)

        QTimer.singleShot(0, show_when_parented)
        return
    label.setVisible(visible)


def style_kind_chip(label: QLabel, text: str) -> None:
    label.setText(text)
    set_label_visible_after_parent(label, bool(text))
    label.setAlignment(Qt.AlignCenter)
    label.setFixedHeight(20)
    label.setMinimumWidth(30)
    label.setSizePolicy(QSizePolicy.Fixed, QSizePolicy.Fixed)
    label.setStyleSheet(
        "QLabel { background: #eef6ff; color: #1d4ed8; border: 1px solid #bfdbfe; "
        "border-radius: 10px; padding: 1px 7px; font-size: 11px; font-weight: 700; }"
    )
    if text:
        label.setToolTip("动画指针" if text.startswith("动") else "静态指针")
    else:
        label.setToolTip("")


def style_summary_chip(label: QLabel, text: str) -> None:
    label.setText(text)
    set_label_visible_after_parent(label, bool(text))
    label.setAlignment(Qt.AlignCenter)
    label.setFixedHeight(22)
    label.setSizePolicy(QSizePolicy.Fixed, QSizePolicy.Fixed)
    label.setStyleSheet(
        "QLabel { background: #f8fafc; color: #334155; border: 1px solid #dbe4f0; "
        "border-radius: 11px; padding: 2px 8px; font-size: 11px; font-weight: 700; }"
    )


class CursorPreview(QLabel):
    def __init__(self, size: int = 46, parent=None):
        super().__init__(parent)
        self.badgeText = ""
        self.setFixedSize(size, size)
        self.setAlignment(Qt.AlignCenter)
        self.setStyleSheet("border-radius: 8px; background: #f8fbff;")

    def setPath(self, backend, path: Path | None, size: int = 42, role=None, showBadge: bool = True) -> None:
        self.badgeText = ""
        kind = cursor_kind_badge(path) if showBadge else ""
        if path:
            suffix_tip = f" · {'动画指针' if kind == '动' else '静态指针'}" if kind else ""
            self.setToolTip(f"{path.name}{suffix_tip}")
        else:
            self.setToolTip("")
        if not path or not path.exists():
            self.setRoleIcon(backend, role, size)
            self.update()
            return
        try:
            if path.suffix.lower() == ".cur":
                image = backend.render_cursor_with_windows(path, size * 3)
                if image is None:
                    image = backend.cursor_preview_image_sized(path, (size * 3, size * 3), min(size * 2, 128))
                image = fit_alpha_to_canvas(image, size * 3, max(6, size // 3))
            else:
                image = backend.cursor_preview_image_sized(path, (size * 3, size * 3), min(size * 2, 128))
            image = image.convert("RGBA")
            pixmap = pixmap_from_image(image)
            self.setPixmap(pixmap.scaled(self.size(), Qt.KeepAspectRatio, Qt.SmoothTransformation))
        except Exception:
            self.setText("...")
        self.update()

    def setImage(self, image: Image.Image) -> None:
        pixmap = pixmap_from_image(image.convert("RGBA"))
        self.setPixmap(pixmap.scaled(self.size(), Qt.KeepAspectRatio, Qt.SmoothTransformation))
        self.update()

    def setRoleIcon(self, backend, role, size: int = 42) -> None:
        if not role:
            self.badgeText = ""
            self.clear()
            return
        try:
            cursor_path = backend.default_cursor_path(role)
            if cursor_path and cursor_path.exists():
                image = backend.render_cursor_with_windows(cursor_path, size * 3)
                if image is None:
                    image = backend.cursor_preview_image_sized(cursor_path, (size * 3, size * 3), min(size * 2, 128))
                image = fit_alpha_to_canvas(image, size * 3, max(6, size // 3)).convert("RGBA")
                pixmap = pixmap_from_image(image)
            else:
                icon = role_icon_path(backend, role)
                if not icon.exists():
                    self.badgeText = ""
                    self.clear()
                    return
                pixmap = QPixmap(str(icon))
            self.setPixmap(pixmap.scaled(self.size(), Qt.KeepAspectRatio, Qt.SmoothTransformation))
        except Exception:
            self.badgeText = ""
            self.clear()


class ReplacementDropArea(QWidget):
    dropped = Signal(list)

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setAcceptDrops(True)

    def dragEnterEvent(self, event: QDragEnterEvent) -> None:
        if event.mimeData().hasUrls():
            event.acceptProposedAction()

    def dropEvent(self, event: QDropEvent) -> None:
        urls = [url for url in event.mimeData().urls() if url.isLocalFile()]
        if not urls:
            return
        self.dropped.emit([Path(url.toLocalFile()) for url in urls])
        event.acceptProposedAction()


class PreviewPane(QWidget):
    def __init__(self, parent=None):
        super().__init__(parent)
        self.setMinimumSize(220, 220)
        self.setMouseTracking(True)
        self.setCursor(Qt.BlankCursor)
        self.pixmap = QPixmap()
        self.follow = False
        self.pointer = QPoint()
        self.hotspotRatio = (0.0, 0.0)

    def setPreview(self, pixmap: QPixmap, hotspot_ratio: tuple[float, float] | None = None):
        self.pixmap = pixmap
        if hotspot_ratio is not None:
            self.hotspotRatio = (
                max(0.0, min(1.0, float(hotspot_ratio[0]))),
                max(0.0, min(1.0, float(hotspot_ratio[1]))),
            )
        if self.pointer.isNull():
            self.pointer = QPoint(self.width() // 2, self.height() // 2)
        self.update()

    def clearPreview(self):
        self.pixmap = QPixmap()
        self.update()

    def enterEvent(self, event) -> None:
        self.follow = True
        self.pointer = event.position().toPoint() if hasattr(event, "position") else self.rect().center()
        self.update()

    def mouseMoveEvent(self, event) -> None:
        self.follow = True
        self.pointer = event.position().toPoint()
        self.update()

    def leaveEvent(self, event) -> None:
        self.follow = False
        self.pointer = self.rect().center()
        self.update()

    def resizeEvent(self, event) -> None:
        super().resizeEvent(event)
        if not self.follow:
            self.pointer = self.rect().center()

    def previewTopLeft(self, pointer: QPoint) -> QPoint:
        return QPoint(
            round(pointer.x() - self.hotspotRatio[0] * max(0, self.pixmap.width() - 1)),
            round(pointer.y() - self.hotspotRatio[1] * max(0, self.pixmap.height() - 1)),
        )

    def paintEvent(self, event) -> None:
        painter = QPainter(self)
        painter.setRenderHint(QPainter.Antialiasing)
        painter.setPen(QPen(QColor("#dbeafe"), 1))
        painter.setBrush(QColor("#f8fbff"))
        painter.drawRoundedRect(self.rect().adjusted(0, 0, -1, -1), 12, 12)
        if self.pixmap.isNull():
            return
        pos = self.pointer if self.follow else self.rect().center()
        top_left = self.previewTopLeft(pos)
        painter.drawPixmap(top_left, self.pixmap)


class HotspotCanvas(QWidget):
    ratioChanged = Signal(float, float)

    def __init__(self, pixmap: QPixmap, ratio: tuple[float, float], parent=None):
        super().__init__(parent)
        self.pixmap = pixmap
        self.ratio = ratio
        self.setMinimumSize(360, 360)

    def paintEvent(self, event) -> None:
        painter = QPainter(self)
        painter.setRenderHint(QPainter.Antialiasing)
        painter.setPen(QPen(QColor("#cbd5e1"), 1, Qt.DashLine))
        painter.setBrush(QColor("#ffffff"))
        painter.drawRoundedRect(self.rect().adjusted(0, 0, -1, -1), 8, 8)
        if self.pixmap.isNull():
            return
        target = self.targetRect()
        painter.drawPixmap(target, self.pixmap)
        x = target.x() + self.ratio[0] * target.width()
        y = target.y() + self.ratio[1] * target.height()
        painter.setPen(QPen(QColor("#ef4444"), 2))
        painter.drawLine(int(x) - 12, int(y), int(x) + 12, int(y))
        painter.drawLine(int(x), int(y) - 12, int(x), int(y) + 12)
        painter.setPen(QPen(QColor("#0f172a"), 1))
        painter.drawEllipse(QPoint(int(x), int(y)), 4, 4)

    def targetRect(self):
        size = self.pixmap.size()
        scaled = size.scaled(self.rect().adjusted(18, 18, -18, -18).size(), Qt.KeepAspectRatio)
        x = (self.width() - scaled.width()) // 2
        y = (self.height() - scaled.height()) // 2
        return QRect(x, y, scaled.width(), scaled.height())

    def mousePressEvent(self, event) -> None:
        target = self.targetRect()
        if target.width() <= 0 or target.height() <= 0:
            return
        pos = event.position().toPoint()
        x = max(target.left(), min(pos.x(), target.right()))
        y = max(target.top(), min(pos.y(), target.bottom()))
        self.ratio = ((x - target.x()) / max(1, target.width() - 1), (y - target.y()) / max(1, target.height() - 1))
        self.ratioChanged.emit(self.ratio[0], self.ratio[1])
        self.update()


class HotspotDialog(QDialog):
    def __init__(self, backend, role, path: Path | None, ratio: tuple[float, float], parent=None):
        super().__init__(parent)
        self.setWindowTitle("调整鼠标焦点")
        self.setStyleSheet(
            "QDialog { background: #ffffff; color: #0f172a; } "
            "QLabel { color: #0f172a; background: transparent; } "
            "QDialogButtonBox QPushButton { color: #0f172a; background: #ffffff; border: 1px solid #dbe4f0; border-radius: 6px; padding: 6px 12px; }"
        )
        self.ratio = ratio
        try:
            self.nativeRatio = backend.cursor_hotspot_ratio(path) if path and path.exists() else None
        except Exception:
            self.nativeRatio = None
        self.nativeRatio = self.nativeRatio or role.hotspot_ratio
        layout = QVBoxLayout(self)
        layout.setContentsMargins(18, 18, 18, 18)
        layout.setSpacing(10)
        title = SubtitleLabel(f"{role.label} 焦点位置")
        tip = CaptionLabel("红色十字就是鼠标真正点击的位置。箭头一般在左上角，文本选择通常在中线附近。")
        tip.setWordWrap(True)
        layout.addWidget(title)
        layout.addWidget(tip)
        pixmap = self.buildPixmap(backend, role, path)
        self.canvas = HotspotCanvas(pixmap, ratio)
        self.canvas.ratioChanged.connect(self.onRatioChanged)
        layout.addWidget(self.canvas)
        value_row = QHBoxLayout()
        self.xValue = QDoubleSpinBox()
        self.yValue = QDoubleSpinBox()
        for label, box, value in (("X", self.xValue, ratio[0]), ("Y", self.yValue, ratio[1])):
            box.setRange(0.0, 1.0)
            box.setDecimals(3)
            box.setSingleStep(0.01)
            box.setPrefix(f"{label}  ")
            box.setValue(value)
            value_row.addWidget(box)
        self.resetButton = PushButton("恢复文件原始焦点")
        self.resetButton.clicked.connect(lambda: self.onRatioChanged(*self.nativeRatio))
        value_row.addWidget(self.resetButton)
        layout.addLayout(value_row)
        self.xValue.valueChanged.connect(lambda value: self.onNumericChanged(value, self.yValue.value()))
        self.yValue.valueChanged.connect(lambda value: self.onNumericChanged(self.xValue.value(), value))
        self.valueText = CaptionLabel("")
        self.valueText.setTextColor("#64748b", "#94a3b8")
        layout.addWidget(self.valueText)
        buttons = QDialogButtonBox(QDialogButtonBox.Ok | QDialogButtonBox.Cancel)
        buttons.accepted.connect(self.accept)
        buttons.rejected.connect(self.reject)
        layout.addWidget(buttons)
        self.onRatioChanged(*ratio)

    def buildPixmap(self, backend, role, path: Path | None) -> QPixmap:
        size = 256
        try:
            if path and path.exists():
                image = None
                if backend.cursor_is_animated(path):
                    frames = backend.ani_frame_paths(path)
                    if frames:
                        path = frames[0]
                if path.suffix.lower() in {".cur", ".ani"}:
                    image = backend.render_cursor_with_windows(path, size)
                if image is None:
                    image = backend.centered_rgba(backend.image_from_path(path), size)
                return pixmap_from_image(image)
        except Exception:
            pass
        cursor_path = backend.default_cursor_path(role)
        if cursor_path and cursor_path.exists():
            try:
                image = backend.cursor_preview_image_sized(cursor_path, (size, size), size).convert("RGBA")
                return pixmap_from_image(image)
            except Exception:
                pass
        return QPixmap(str(role_icon_path(backend, role))).scaled(size, size, Qt.KeepAspectRatio, Qt.SmoothTransformation)

    def onRatioChanged(self, x: float, y: float):
        self.ratio = (max(0.0, min(1.0, x)), max(0.0, min(1.0, y)))
        for box, value in ((self.xValue, self.ratio[0]), (self.yValue, self.ratio[1])):
            blocked = box.blockSignals(True)
            box.setValue(value)
            box.blockSignals(blocked)
        self.canvas.ratio = self.ratio
        self.canvas.update()
        self.valueText.setText(f"焦点：X {self.ratio[0]:.2f} / Y {self.ratio[1]:.2f}")

    def onNumericChanged(self, x: float, y: float) -> None:
        self.onRatioChanged(float(x), float(y))


class CursorPreviewWindow(QDialog):
    def __init__(self, backend, path: Path, parent=None):
        super().__init__(parent)
        self.backend = backend
        self.path = path
        self.frames: list[tuple[QPixmap, int]] = []
        self.frameIndex = 0
        self.animationStartedAt = 0.0
        self.timer = QTimer(self)
        self.timer.timeout.connect(self.nextFrame)
        self.setWindowTitle(f"{backend.APP_NAME} - 光标预览")
        self.setMinimumSize(520, 420)
        app_command = [str(Path(sys.executable).resolve())] if backend.IS_FROZEN else [str(Path(sys.executable).resolve()), str(backend.APP_DIR / "main.py")]

        layout = QVBoxLayout(self)
        layout.setContentsMargins(20, 18, 20, 18)
        layout.setSpacing(12)

        title = StrongBodyLabel(path.name if path.name else "未选择文件")
        subtitle = CaptionLabel(str(path) if path else "")
        subtitle.setWordWrap(True)
        subtitle.setTextColor("#64748b", "#94a3b8")
        self.kind = CaptionLabel("")
        self.kind.setTextColor("#2563eb", "#60a5fa")
        self.preview = QLabel()
        self.preview.setFixedHeight(220)
        self.preview.setAlignment(Qt.AlignCenter)
        self.preview.setStyleSheet("background: #f8fbff; border: 1px solid #dbeafe; border-radius: 12px;")
        self.message = CaptionLabel("")
        self.message.setWordWrap(True)
        self.message.setTextColor("#475569", "#cbd5e1")
        self.message.setVisible(False)

        actions = QHBoxLayout()
        open_main = PrimaryPushButton("打开完整软件")
        open_main.clicked.connect(lambda: backend.start_detached_process(app_command))
        copy_path = PushButton("复制路径")
        copy_path.clicked.connect(lambda: QApplication.clipboard().setText(str(path)))
        close_button = PushButton("关闭")
        close_button.clicked.connect(self.close)
        actions.addWidget(open_main)
        actions.addWidget(copy_path)
        actions.addStretch(1)
        actions.addWidget(close_button)

        layout.addWidget(title)
        layout.addWidget(subtitle)
        layout.addWidget(self.kind)
        layout.addWidget(self.preview)
        layout.addWidget(self.message)
        layout.addLayout(actions)
        self.loadPreview()

    def loadPreview(self) -> None:
        path = self.path
        if not path or not path.exists():
            self.kind.setText("文件不存在")
            self.message.setText("无法预览：文件不存在。")
            self.message.setVisible(True)
            return
        badge = cursor_kind_badge(path)
        self.kind.setText(f"类型：{path.suffix.lower()}  {'动' if badge == '动' else '静' if badge == '静' else ''}".strip())
        try:
            if path.suffix.lower() == ".ani":
                frame_steps = self.backend.ani_playback_steps(path)
                if frame_steps:
                    self.frames = [
                        (pixmap_from_image(self.backend.cursor_preview_image_sized(frame, (200, 200), 128), 200), duration)
                        for frame, duration in frame_steps
                    ]
                else:
                    self.frames = [(pixmap_from_image(self.backend.cursor_preview_image_sized(path, (200, 200), 128), 200), 90)]
            else:
                if path.suffix.lower() == ".cur":
                    image = self.backend.render_cursor_with_windows(path, 200)
                    if image is None:
                        image = self.backend.cursor_preview_image_sized(path, (200, 200), 128)
                    image = fit_alpha_to_canvas(image, 200, 20)
                else:
                    image = self.backend.cursor_preview_image_sized(path, (200, 200), 128)
                self.frames = [(pixmap_from_image(image, 200), 0)]
            if not self.frames:
                raise RuntimeError("没有生成可用预览。")
            self.preview.setPixmap(self.frames[0][0])
            if len(self.frames) > 1:
                self.animationStartedAt = time.monotonic()
                self.nextFrame()
            self.message.setText("")
            self.message.setVisible(False)
        except Exception as exc:
            self.backend.log_error("光标轻量预览失败", exc)
            self.preview.setText("预览失败")
            self.message.setText(f"无法预览：{exc}")
            self.message.setVisible(True)

    def nextFrame(self) -> None:
        if not self.frames:
            return
        total = sum(frame[1] for frame in self.frames)
        position = int((time.monotonic() - self.animationStartedAt) * 1000) % max(1, total)
        elapsed = 0
        selected_index = 0
        next_delay = self.frames[0][1]
        for index, (_pixmap, duration) in enumerate(self.frames):
            if position < elapsed + duration:
                selected_index = index
                next_delay = elapsed + duration - position
                break
            elapsed += duration
        self.preview.setPixmap(self.frames[selected_index][0])
        self.frameIndex = selected_index
        self.timer.start(max(1, next_delay))


class CursorRow(QWidget):
    hovered = Signal(str)
    selected = Signal(str)
    picked = Signal(str)
    dropped = Signal(str, object)
    previewClicked = Signal(str)
    removeRequested = Signal(str)
    navigationRequested = Signal(str, int)

    def __init__(self, backend, role, index: int = 0, parent=None):
        super().__init__(parent)
        self.backend = backend
        self.role = role
        self.path: Path | None = None
        self._selected = False
        self.setAcceptDrops(True)
        self.setFocusPolicy(Qt.StrongFocus)
        self.setAccessibleName(f"鼠标角色：{role.label}")
        self.setMinimumHeight(92)
        self.setObjectName("cursorRow")
        self.applySelectionStyle()

        layout = QGridLayout(self)
        layout.setContentsMargins(12, 10, 12, 10)
        layout.setHorizontalSpacing(12)
        layout.setColumnStretch(1, 1)

        self.previewFrame = QWidget()
        self.previewFrame.setObjectName("previewFrame")
        self.previewFrame.setFixedSize(72, 72)
        self.previewFrame.setCursor(Qt.PointingHandCursor)
        self.previewFrame.setStyleSheet("#previewFrame { border: 1px solid transparent; border-radius: 10px; background: #ffffff; }")
        preview_layout = QGridLayout(self.previewFrame)
        preview_layout.setContentsMargins(3, 3, 3, 3)
        preview_layout.setSpacing(0)
        self.preview = CursorPreview(66)
        self.preview.setStyleSheet("border-radius: 8px; background: #ffffff;")
        self.preview.mousePressEvent = self.selectFromMouse
        self.previewFrame.mousePressEvent = self.selectFromMouse
        preview_layout.addWidget(self.preview, 0, 0)
        self.name = StrongBodyLabel(role.label)
        self.name.setWordWrap(True)
        self.kindChip = QLabel()
        style_kind_chip(self.kindChip, "")
        self.tip = CaptionLabel(role.tip)
        self.tip.setTextColor("#64748b", "#94a3b8")
        self.tip.hide()

        text_box = QWidget()
        text_box.setObjectName("roleText")
        text_box.setCursor(Qt.PointingHandCursor)
        text_box.mousePressEvent = self.selectFromMouse
        text_box.setStyleSheet("#roleText { background: transparent; border-radius: 8px; }")
        text_layout = QVBoxLayout(text_box)
        text_layout.setContentsMargins(8, 4, 4, 4)
        text_layout.setSpacing(5)
        title_row = QHBoxLayout()
        title_row.setContentsMargins(0, 0, 0, 0)
        title_row.setSpacing(8)
        title_row.addWidget(self.name)
        title_row.addWidget(self.kindChip)
        title_row.addStretch(1)
        text_layout.addLayout(title_row)
        text_layout.addWidget(self.tip)

        tools = QHBoxLayout()
        tools.setContentsMargins(0, 0, 0, 0)
        tools.setSpacing(6)
        self.fileButton = ToolButton()
        self.fileButton.setIcon(FIF.FOLDER_ADD)
        self.fileButton.setFixedSize(32, 32)
        self.fileButton.setToolTip("选择鼠标指针文件")
        self.fileButton.setAccessibleName(f"为{role.label}选择文件")
        self.hotspotButton = ToolButton()
        self.hotspotButton.setIcon(FIF.ASTERISK)
        self.hotspotButton.setFixedSize(32, 32)
        self.hotspotButton.setToolTip("设置鼠标焦点")
        self.hotspotButton.setAccessibleName(f"设置{role.label}焦点")
        self.removeButton = ToolButton()
        self.removeButton.setIcon(FIF.REMOVE_FROM)
        self.removeButton.setFixedSize(32, 32)
        self.removeButton.setToolTip("移回替换资源池")
        self.removeButton.setAccessibleName(f"将{role.label}移回替换资源池")
        self.hotspotButton.setEnabled(False)
        self.removeButton.setEnabled(False)
        self.fileButton.clicked.connect(lambda _checked=False: self.picked.emit(self.role.reg_name))
        self.hotspotButton.clicked.connect(lambda _checked=False: self.previewClicked.emit(self.role.reg_name))
        self.removeButton.clicked.connect(lambda _checked=False: self.removeRequested.emit(self.role.reg_name))
        tools.addWidget(self.fileButton)
        tools.addWidget(self.hotspotButton)
        tools.addWidget(self.removeButton)
        tools.addStretch(1)
        text_layout.addLayout(tools)

        layout.addWidget(self.previewFrame, 0, 0, 2, 1)
        layout.addWidget(text_box, 0, 1, 2, 1)

    def enterEvent(self, event) -> None:
        self.setPreviewHover(True)
        super().enterEvent(event)

    def leaveEvent(self, event) -> None:
        self.setPreviewHover(False)
        super().leaveEvent(event)

    def setPreviewHover(self, active: bool) -> None:
        border = "#2563eb" if active or self._selected else "transparent"
        background = "#f8fbff" if active else "#ffffff"
        self.previewFrame.setStyleSheet(
            f"#previewFrame {{ border: 1px solid {border}; border-radius: 10px; background: {background}; }}"
        )

    def applySelectionStyle(self) -> None:
        border = "#2563eb" if self._selected else "transparent"
        background = "#f4f9ff" if self._selected else "#ffffff"
        self.setStyleSheet(
            f"#cursorRow {{ background: {background}; border: 1px solid {border}; border-radius: 8px; }} "
            "#cursorRow:hover { background: #f4fbff; } "
            "#cursorRow:focus { border: 2px solid #60a5fa; }"
        )

    def setSelected(self, selected: bool) -> None:
        self._selected = bool(selected)
        self.applySelectionStyle()
        self.setPreviewHover(False)

    def selectFromMouse(self, event) -> None:
        if event.button() == Qt.LeftButton:
            self.setFocus(Qt.MouseFocusReason)
            self.selected.emit(self.role.reg_name)
            event.accept()

    def mousePressEvent(self, event) -> None:
        if event.button() == Qt.LeftButton:
            self.setFocus(Qt.MouseFocusReason)
            self.selected.emit(self.role.reg_name)
        super().mousePressEvent(event)

    def keyPressEvent(self, event) -> None:
        if event.key() in {Qt.Key_Return, Qt.Key_Enter, Qt.Key_Space}:
            self.selected.emit(self.role.reg_name)
            event.accept()
            return
        if event.key() in {Qt.Key_Left, Qt.Key_Right, Qt.Key_Up, Qt.Key_Down}:
            self.navigationRequested.emit(self.role.reg_name, int(event.key()))
            event.accept()
            return
        super().keyPressEvent(event)

    def setPath(self, path: Path | None) -> None:
        self.path = path
        self.setToolTip(str(path) if path else "")
        self.preview.setPath(self.backend, path, role=self.role)
        style_kind_chip(self.kindChip, cursor_kind_badge(path))
        self.hotspotButton.setEnabled(bool(path))
        self.removeButton.setEnabled(bool(path))

    def dragEnterEvent(self, event: QDragEnterEvent) -> None:
        if event.mimeData().hasUrls():
            event.acceptProposedAction()

    def dropEvent(self, event: QDropEvent) -> None:
        urls = event.mimeData().urls()
        if not urls:
            return
        path = Path(urls[0].toLocalFile())
        if path.exists() and path.suffix.lower() in EXTRA_RESOURCE_EXTS:
            self.dropped.emit(self.role.reg_name, path)
            event.acceptProposedAction()


class ExtraResourceItem(QWidget):
    deleteRequested = Signal(object)

    def __init__(self, backend, path: Path, parent=None):
        super().__init__(parent)
        self.path = path
        self.dragStart = QPoint()
        self.setFixedSize(68, 76)
        self.setToolTip(path.name)
        self.setObjectName("extraResourceItem")
        self.setStyleSheet("#extraResourceItem { background: #ffffff; border: none; border-radius: 8px; } #extraResourceItem:hover { background: #eef7ff; }")
        layout = QVBoxLayout(self)
        layout.setContentsMargins(5, 5, 5, 4)
        layout.setSpacing(3)
        preview_box = QWidget()
        preview_box.setFixedSize(56, 52)
        preview_layout = QGridLayout(preview_box)
        preview_layout.setContentsMargins(0, 0, 0, 0)
        preview_layout.setSpacing(0)
        preview = CursorPreview(46)
        preview.setPath(backend, path, 40)
        preview_layout.addWidget(preview, 0, 0, alignment=Qt.AlignCenter)
        self.closeButton = QLabel("×")
        self.closeButton.setFixedSize(16, 16)
        self.closeButton.setAlignment(Qt.AlignCenter)
        self.closeButton.setCursor(Qt.PointingHandCursor)
        self.closeButton.setStyleSheet("background: #ef4444; color: white; border-radius: 8px; font-weight: 700;")
        self.closeButton.hide()
        self.closeButton.mousePressEvent = lambda _event: self.deleteRequested.emit(self.path)
        preview_layout.addWidget(self.closeButton, 0, 0, alignment=Qt.AlignTop | Qt.AlignRight)
        layout.addWidget(preview_box, alignment=Qt.AlignCenter)
        self.kindChip = QLabel()
        style_kind_chip(self.kindChip, cursor_kind_badge(path))
        layout.addWidget(self.kindChip, alignment=Qt.AlignCenter)

    def enterEvent(self, event) -> None:
        self.closeButton.show()
        super().enterEvent(event)

    def leaveEvent(self, event) -> None:
        self.closeButton.hide()
        super().leaveEvent(event)

    def mousePressEvent(self, event) -> None:
        if event.button() == Qt.LeftButton:
            self.dragStart = event.position().toPoint()

    def mouseMoveEvent(self, event) -> None:
        if not event.buttons() & Qt.LeftButton:
            return
        if (event.position().toPoint() - self.dragStart).manhattanLength() < QApplication.startDragDistance():
            return
        mime = QMimeData()
        mime.setUrls([QUrl.fromLocalFile(str(self.path))])
        drag = QDrag(self)
        drag.setMimeData(mime)
        drag.exec(Qt.CopyAction)
