from __future__ import annotations

import json

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QHBoxLayout, QVBoxLayout, QWidget
from qfluentwidgets import (
    BodyLabel,
    CaptionLabel,
    CardWidget,
    ComboBox,
    EditableComboBox,
    InfoBar,
    InfoBarPosition,
    PrimaryPushButton,
    ScrollArea,
    SpinBox,
    StrongBodyLabel,
    SubtitleLabel,
    SwitchButton,
)

from .common import polish_spin_box


class SchedulePage(QWidget):
    def __init__(self, backend, parent=None):
        super().__init__(parent)
        self.backend = backend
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
        layout.addWidget(SubtitleLabel("时间切换"))
        layout.addWidget(CaptionLabel("点击时间框可选择时间，也可以手写具体时间。留空则不切换。"))
        self.lightTime = self.createTimeBox()
        self.lightScheme = ComboBox()
        self.darkTime = self.createTimeBox()
        self.darkScheme = ComboBox()
        for widget in [self.lightScheme, self.darkScheme]:
            widget.addItem("")
            widget.addItem("随机方案", self.backend.RANDOM_SCHEME_VALUE)
            widget.addItems(self.schemeNames())
        for title, time_edit, scheme in [("亮色模式", self.lightTime, self.lightScheme), ("暗色模式", self.darkTime, self.darkScheme)]:
            card = CardWidget()
            row = QHBoxLayout(card)
            row.setContentsMargins(16, 14, 16, 14)
            row.addWidget(StrongBodyLabel(title))
            row.addWidget(time_edit)
            row.addWidget(scheme)
            layout.addWidget(card)
        save = PrimaryPushButton("应用时间切换")
        save.clicked.connect(self.save)
        layout.addWidget(save, alignment=Qt.AlignLeft)
        layout.addStretch(1)
        self.scroll.setWidget(self.contentWidget)
        outer.addWidget(self.scroll)
        self.load()

    def schemeNames(self) -> list[str]:
        root = self.backend.SCHEME_LIBRARY
        return sorted([p.name for p in root.iterdir() if p.is_dir()], key=lambda name: self.backend.scheme_order_value(root / name)) if root.exists() else []

    def createTimeBox(self) -> EditableComboBox:
        box = EditableComboBox()
        box.setMinimumWidth(180)
        options = [f"{hour:02d}:{minute:02d}" for hour in range(24) for minute in (0, 30)]
        box.addItems(options)
        box.setText("")
        return box

    def currentSchemeValue(self, combo: ComboBox) -> str:
        data = combo.currentData()
        if data:
            return str(data)
        text = combo.currentText().strip()
        return text if text and combo.findText(text) >= 0 else ""

    def setSchemeValue(self, combo: ComboBox, value: str):
        target = "随机方案" if value == self.backend.RANDOM_SCHEME_VALUE else value
        index = combo.findText(target)
        combo.setCurrentIndex(index if index >= 0 else 0)

    def load(self):
        try:
            items, _week = self.backend.load_schedule_state()
            by_mode = {item.get("mode"): item for item in items}
            for mode, time_edit, scheme in [("light", self.lightTime, self.lightScheme), ("dark", self.darkTime, self.darkScheme)]:
                item = by_mode.get(mode, {})
                time_edit.setText(item.get("time", ""))
                self.setSchemeValue(scheme, item.get("scheme", ""))
        except Exception:
            pass

    def save(self):
        try:
            items = []
            for mode, time_edit, scheme in [("light", self.lightTime, self.lightScheme), ("dark", self.darkTime, self.darkScheme)]:
                value = self.currentSchemeValue(scheme)
                at = time_edit.currentText().strip()
                if value:
                    self.backend.validate_time(at)
                    items.append({"mode": mode, "time": at, "scheme": value})
            self.backend.SCHEDULE_FILE.parent.mkdir(parents=True, exist_ok=True)
            self.backend.SCHEDULE_FILE.write_text(json.dumps(items, ensure_ascii=False, indent=2), encoding="utf-8")
            self.backend.set_auto_start(True)
            InfoBar.success(title="已应用", content="时间切换已保存并开启后台自启动", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
        except Exception as exc:
            self.backend.log_error("Fluent 时间切换保存失败", exc)
            InfoBar.error(title="保存失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())


class TimerPage(QWidget):
    def __init__(self, backend, parent=None):
        super().__init__(parent)
        self.backend = backend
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
        layout.addWidget(SubtitleLabel("计时切换"))
        layout.addWidget(CaptionLabel("按固定间隔自动切换方案。选择“随机方案”时每次从方案库随机挑选。"))
        card = CardWidget()
        row = QHBoxLayout(card)
        row.setContentsMargins(16, 14, 16, 14)
        self.enabled = SwitchButton("启用计时切换")
        self.interval = SpinBox()
        self.interval.setRange(1, 86400)
        self.interval.setValue(5)
        polish_spin_box(self.interval)
        self.unit = ComboBox()
        self.unit.addItems(["秒", "分钟"])
        self.scheme = ComboBox()
        self.scheme.addItem("")
        self.scheme.addItem("随机", self.backend.RANDOM_SCHEME_VALUE)
        self.scheme.addItem("顺序", "顺序")
        row.addWidget(self.enabled)
        row.addWidget(BodyLabel("每"))
        row.addWidget(self.interval)
        row.addWidget(self.unit)
        row.addWidget(self.scheme)
        layout.addWidget(card)
        save = PrimaryPushButton("应用计时切换")
        save.clicked.connect(self.save)
        layout.addWidget(save, alignment=Qt.AlignLeft)
        layout.addStretch(1)
        self.scroll.setWidget(self.contentWidget)
        outer.addWidget(self.scroll)
        self.load()

    def schemeNames(self) -> list[str]:
        root = self.backend.SCHEME_LIBRARY
        return sorted([p.name for p in root.iterdir() if p.is_dir()], key=lambda name: self.backend.scheme_order_value(root / name)) if root.exists() else []

    def currentSchemeValue(self) -> str:
        data = self.scheme.currentData()
        if data:
            return str(data)
        text = self.scheme.currentText().strip()
        return text if text and self.scheme.findText(text) >= 0 else ""

    def load(self):
        try:
            items, _week = self.backend.load_schedule_state()
            timer = next((item for item in items if item.get("mode") == "timer"), {})
            self.enabled.setChecked(bool(timer.get("scheme")))
            seconds = int(timer.get("interval_seconds") or 300)
            if seconds % 60 == 0 and seconds >= 60:
                self.unit.setCurrentText("分钟")
                self.interval.setValue(max(1, seconds // 60))
            else:
                self.unit.setCurrentText("秒")
                self.interval.setValue(seconds)
            value = timer.get("scheme", "")
            if value == self.backend.RANDOM_SCHEME_VALUE:
                self.scheme.setCurrentText("随机")
            elif value == "顺序":
                self.scheme.setCurrentText("顺序")
            else:
                self.scheme.setCurrentText(value)
        except Exception:
            pass

    def save(self):
        try:
            items, week = self.backend.load_schedule_state()
            items = [item for item in items if item.get("mode") != "timer"]
            value = self.currentSchemeValue()
            if self.enabled.isChecked() and value:
                interval = int(self.interval.value()) * (60 if self.unit.currentText() == "分钟" else 1)
                items.append({"mode": "timer", "interval_seconds": interval, "scheme": value})
            self.backend.SCHEDULE_FILE.parent.mkdir(parents=True, exist_ok=True)
            self.backend.SCHEDULE_FILE.write_text(json.dumps(items, ensure_ascii=False, indent=2), encoding="utf-8")
            self.backend.set_auto_start(True)
            InfoBar.success(title="已应用", content="计时切换已保存并开启后台自启动", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
        except Exception as exc:
            self.backend.log_error("Fluent 计时切换保存失败", exc)
            InfoBar.error(title="保存失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())

