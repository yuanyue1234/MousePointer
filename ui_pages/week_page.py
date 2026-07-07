from __future__ import annotations

import json

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QHBoxLayout, QVBoxLayout, QWidget
from qfluentwidgets import (
    CaptionLabel,
    CardWidget,
    ComboBox,
    InfoBar,
    InfoBarPosition,
    PrimaryPushButton,
    StrongBodyLabel,
    SubtitleLabel,
)


class WeekPage(QWidget):
    weekdays = ["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"]

    def __init__(self, backend, scheme_page, parent=None):
        super().__init__(parent)
        self.backend = backend
        self.scheme_page = scheme_page
        self.combos: dict[str, ComboBox] = {}
        layout = QVBoxLayout(self)
        layout.setContentsMargins(22, 18, 22, 18)
        layout.setSpacing(14)
        layout.addWidget(SubtitleLabel("星期切换"))
        layout.addWidget(CaptionLabel("根据星期自动应用对应方案。留空则当天不切换。"))
        values = ["", "随机方案"] + self.scheme_page.schemeNames()
        for index, day in enumerate(self.weekdays):
            card = CardWidget()
            row = QHBoxLayout(card)
            row.setContentsMargins(16, 12, 16, 12)
            row.addWidget(StrongBodyLabel(day))
            row.addStretch(1)
            combo = ComboBox()
            combo.setMinimumWidth(260)
            for value in values:
                combo.addItem(value, self.backend.RANDOM_SCHEME_VALUE if value == "随机方案" else None)
            row.addWidget(combo)
            layout.addWidget(card)
            self.combos[str(index)] = combo
        save = PrimaryPushButton("应用星期切换")
        save.clicked.connect(self.save)
        layout.addWidget(save, alignment=Qt.AlignLeft)
        layout.addStretch(1)
        self.load()

    def load(self):
        try:
            _items, week_items = self.backend.load_schedule_state()
            for day, combo in self.combos.items():
                value = week_items.get(day, "")
                combo.setCurrentText("随机方案" if value == self.backend.RANDOM_SCHEME_VALUE else value)
        except Exception:
            pass

    def refreshSchemes(self):
        values = ["", "随机方案"] + self.scheme_page.schemeNames()
        for combo in self.combos.values():
            current = combo.currentText()
            combo.clear()
            for value in values:
                combo.addItem(value, self.backend.RANDOM_SCHEME_VALUE if value == "随机方案" else None)
            if current in values:
                combo.setCurrentText(current)

    def save(self):
        try:
            week_items = {}
            for day, combo in self.combos.items():
                value = str(combo.currentData()) if combo.currentData() else combo.currentText().strip()
                if value:
                    week_items[day] = value
            self.backend.WEEK_SCHEDULE_FILE.parent.mkdir(parents=True, exist_ok=True)
            self.backend.WEEK_SCHEDULE_FILE.write_text(json.dumps(week_items, ensure_ascii=False, indent=2), encoding="utf-8")
            self.backend.set_auto_start(True)
            today = str(__import__("datetime").datetime.now().weekday())
            scheme = week_items.get(today)
            if scheme == self.backend.RANDOM_SCHEME_VALUE:
                scheme = self.backend.pick_scheduled_scheme(scheme, "随机", 0)
            if scheme:
                self.backend.apply_library_scheme(scheme)
                self.scheme_page.schemeBox.setCurrentText(scheme)
                self.scheme_page.loadScheme(scheme)
            InfoBar.success(title="已应用", content="星期切换已保存并开启后台自启动", orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
        except Exception as exc:
            self.backend.log_error("Fluent 星期切换保存失败", exc)
            InfoBar.error(title="保存失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())

