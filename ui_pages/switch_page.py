from __future__ import annotations

import json
from datetime import datetime

from PySide6.QtCore import Qt, QTimer
from PySide6.QtWidgets import QGridLayout, QHBoxLayout, QLayout, QVBoxLayout, QWidget
from qfluentwidgets import (
    BodyLabel,
    CaptionLabel,
    CardWidget,
    ComboBox,
    EditableComboBox,
    InfoBar,
    InfoBarPosition,
    ScrollArea,
    SpinBox,
    StrongBodyLabel,
    SubtitleLabel,
    SwitchButton,
    ToggleButton,
)

from .common import polish_spin_box


class SwitchPage(QWidget):
    weekdays = ["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"]

    def __init__(self, backend, scheme_page, parent=None):
        super().__init__(parent)
        self.backend = backend
        self.scheme_page = scheme_page
        self.modeSwitches: dict[str, SwitchButton] = {}
        self.weekCombos: dict[str, ComboBox] = {}
        self.inputCombos: dict[str, ComboBox] = {}
        self.loading = False
        self.pendingApply = False
        self.saveTimer = QTimer(self)
        self.saveTimer.setSingleShot(True)
        self.saveTimer.timeout.connect(self.save)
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
        layout.addWidget(SubtitleLabel("方案切换"))
        layout.addWidget(CaptionLabel("时间切换、计时切换、星期切换、中英文切换只能启用一种。开启或修改后会自动保存。"))

        self.timeCard = CardWidget()
        time_layout = QGridLayout(self.timeCard)
        time_layout.setContentsMargins(16, 14, 16, 14)
        time_title = QHBoxLayout()
        time_title.addWidget(StrongBodyLabel("时间切换"))
        self.timeSwitch = SwitchButton()
        self.modeSwitches["time"] = self.timeSwitch
        time_title.addWidget(self.timeSwitch)
        time_title.addStretch(1)
        time_layout.addLayout(time_title, 0, 0, 1, 4)
        self.lightTime = self.createTimeBox()
        self.lightScheme = self.createSchemeBox()
        self.darkTime = self.createTimeBox()
        self.darkScheme = self.createSchemeBox()
        time_layout.addWidget(BodyLabel("亮色模式"), 1, 0)
        time_layout.addWidget(self.lightTime, 1, 1)
        time_layout.addWidget(self.lightScheme, 1, 2)
        time_layout.addWidget(BodyLabel("暗色模式"), 2, 0)
        time_layout.addWidget(self.darkTime, 2, 1)
        time_layout.addWidget(self.darkScheme, 2, 2)
        layout.addWidget(self.timeCard)

        self.timerCard = CardWidget()
        timer_layout = QVBoxLayout(self.timerCard)
        timer_layout.setContentsMargins(16, 14, 16, 14)
        timer_layout.setSpacing(10)
        timer_header = QHBoxLayout()
        timer_header.addWidget(StrongBodyLabel("计时切换"))
        self.timerSwitch = SwitchButton()
        self.modeSwitches["timer"] = self.timerSwitch
        timer_header.addWidget(self.timerSwitch)
        timer_header.addWidget(BodyLabel("每"))
        self.timerInterval = SpinBox()
        self.timerInterval.setRange(1, 86400)
        self.timerInterval.setValue(5)
        self.timerInterval.setFixedWidth(88)
        polish_spin_box(self.timerInterval)
        self.timerUnit = ComboBox()
        self.timerUnit.setFixedWidth(82)
        self.timerUnit.addItems(["秒", "分钟"])
        self.timerOrder = ComboBox()
        self.timerOrder.setFixedWidth(88)
        self.timerOrder.addItems(["顺序", "随机"])
        self.timerAllButton = ToggleButton("全选")
        self.timerSchemeButtons: dict[str, ToggleButton] = {}
        self.timerSchemeGrid = QGridLayout()
        self.timerSchemeGrid.setHorizontalSpacing(8)
        self.timerSchemeGrid.setVerticalSpacing(8)
        timer_header.addWidget(self.timerInterval)
        timer_header.addWidget(self.timerUnit)
        timer_header.addWidget(BodyLabel("模式"))
        timer_header.addWidget(self.timerOrder)
        timer_header.addWidget(self.timerAllButton)
        timer_header.addStretch(1)
        timer_layout.addLayout(timer_header)
        timer_tip = CaptionLabel("选择参与计时切换的方案；顺序模式按当前宫格顺序循环，随机模式只在勾选范围内抽取。")
        timer_tip.setWordWrap(True)
        timer_tip.setTextColor("#64748b", "#94a3b8")
        timer_layout.addWidget(timer_tip)
        timer_layout.addLayout(self.timerSchemeGrid)
        layout.addWidget(self.timerCard)

        self.weekCard = CardWidget()
        week_layout = QGridLayout(self.weekCard)
        week_layout.setContentsMargins(16, 14, 16, 14)
        week_title = QHBoxLayout()
        week_title.addWidget(StrongBodyLabel("星期切换"))
        self.weekSwitch = SwitchButton()
        self.modeSwitches["week"] = self.weekSwitch
        week_title.addWidget(self.weekSwitch)
        week_title.addStretch(1)
        week_layout.addLayout(week_title, 0, 0, 1, 4)
        for index, day in enumerate(self.weekdays):
            combo = self.createSchemeBox()
            self.weekCombos[str(index)] = combo
            row = index // 2 + 1
            col = (index % 2) * 2
            week_layout.addWidget(BodyLabel(day), row, col)
            week_layout.addWidget(combo, row, col + 1)
        layout.addWidget(self.weekCard)

        self.inputCard = CardWidget()
        input_layout = QGridLayout(self.inputCard)
        input_layout.setContentsMargins(16, 14, 16, 14)
        input_title = QHBoxLayout()
        input_title.addWidget(StrongBodyLabel("中英文切换"))
        self.inputSwitch = SwitchButton()
        self.modeSwitches["input"] = self.inputSwitch
        input_title.addWidget(self.inputSwitch)
        input_title.addStretch(1)
        input_layout.addLayout(input_title, 0, 0, 1, 4)
        for index, (key, label) in enumerate([("zh", "中文输入"), ("en", "英文输入"), ("upper", "大写锁定")]):
            combo = self.createSchemeBox(False)
            self.inputCombos[key] = combo
            input_layout.addWidget(BodyLabel(label), index + 1, 0)
            input_layout.addWidget(combo, index + 1, 1)
        input_tip = CaptionLabel("后台根据当前前台窗口输入状态切换；大写锁定优先。")
        input_tip.setWordWrap(True)
        input_tip.setTextColor("#64748b", "#94a3b8")
        input_layout.addWidget(input_tip, 4, 0, 1, 2)
        layout.addWidget(self.inputCard)

        layout.addStretch(1)
        self.scroll.setWidget(self.contentWidget)
        outer.addWidget(self.scroll)

        for mode, switch in self.modeSwitches.items():
            switch.checkedChanged.connect(lambda checked, m=mode: self.onModeChanged(m, checked))
        for widget in [self.lightTime, self.darkTime, self.lightScheme, self.darkScheme, self.timerUnit, self.timerOrder, *self.weekCombos.values(), *self.inputCombos.values()]:
            try:
                widget.currentTextChanged.connect(self.scheduleSave)
            except Exception:
                pass
        self.timerInterval.valueChanged.connect(self.scheduleSave)
        self.timerAllButton.clicked.connect(self.onTimerAllChanged)
        self.load()

    def showEvent(self, event) -> None:
        super().showEvent(event)
        self.refreshSchemeBoxes()
        self.applyResponsiveLayout()

    def resizeEvent(self, event) -> None:
        super().resizeEvent(event)
        self.applyResponsiveLayout()

    def applyResponsiveLayout(self) -> None:
        width = self.scroll.viewport().width() if hasattr(self, "scroll") else self.width()
        columns = 2 if width >= 760 else 1
        if getattr(self, "_timerColumns", None) != columns:
            self._timerColumns = columns
            self.rebuildTimerSchemeGrid(self.scheme_page.schemeNames(), self.timerSelectedSchemes())

    def createTimeBox(self) -> EditableComboBox:
        box = EditableComboBox()
        box.setMinimumWidth(120)
        box.addItems([f"{hour:02d}:{minute:02d}" for hour in range(24) for minute in (0, 30)])
        box.setText("")
        return box

    def createSchemeBox(self, include_random: bool = True) -> ComboBox:
        box = ComboBox()
        box.setMinimumWidth(150)
        box.addItem("")
        if include_random:
            box.addItem("随机方案", self.backend.RANDOM_SCHEME_VALUE)
        for name in self.scheme_page.schemeNames():
            box.addItem(name)
        return box

    def allSchemeBoxes(self) -> list[ComboBox]:
        return [self.lightScheme, self.darkScheme, *self.weekCombos.values(), *self.inputCombos.values()]

    def refreshSchemeBoxes(self) -> None:
        if not hasattr(self, "timerSchemeGrid"):
            return
        old_loading = self.loading
        self.loading = True
        names = self.scheme_page.schemeNames()
        selected = self.timerSelectedSchemes()
        input_boxes = {id(box) for box in self.inputCombos.values()}
        for box in self.allSchemeBoxes():
            value = self.currentSchemeValue(box)
            box.clear()
            box.addItem("")
            if id(box) not in input_boxes:
                box.addItem("随机方案", self.backend.RANDOM_SCHEME_VALUE)
            for name in names:
                box.addItem(name)
            self.setSchemeValue(box, "" if id(box) in input_boxes and value == self.backend.RANDOM_SCHEME_VALUE else value)
        self.rebuildTimerSchemeGrid(names, selected)
        self.loading = old_loading

    def clearLayout(self, layout: QLayout) -> None:
        while layout.count():
            item = layout.takeAt(0)
            widget = item.widget()
            child_layout = item.layout()
            if widget:
                widget.deleteLater()
            elif child_layout:
                self.clearLayout(child_layout)

    def rebuildTimerSchemeGrid(self, names: list[str], selected: list[str] | None = None) -> None:
        selected_set = set(names if selected is None else selected)
        self.clearLayout(self.timerSchemeGrid)
        self.timerSchemeButtons = {}
        if not names:
            empty = CaptionLabel("暂无可选方案，请先在鼠标方案页导入或保存方案。")
            empty.setTextColor("#64748b", "#94a3b8")
            self.timerSchemeGrid.addWidget(empty, 0, 0)
            return
        for index, name in enumerate(names):
            button = ToggleButton(name)
            button.setCheckable(True)
            button.setChecked(name in selected_set)
            button.setMinimumWidth(112)
            button.clicked.connect(self.onTimerSchemeToggled)
            self.timerSchemeButtons[name] = button
            columns = max(1, int(getattr(self, "_timerColumns", 2)))
            self.timerSchemeGrid.addWidget(button, index // columns, index % columns)
        self.syncTimerAllButton()

    def timerSelectedSchemes(self) -> list[str]:
        return [name for name, button in self.timerSchemeButtons.items() if button.isChecked()]

    def setTimerSelectedSchemes(self, names: list[str]) -> None:
        selected = set(names)
        for name, button in self.timerSchemeButtons.items():
            button.setChecked(name in selected)
        self.syncTimerAllButton()

    def syncTimerAllButton(self) -> None:
        if not hasattr(self, "timerAllButton"):
            return
        buttons = list(self.timerSchemeButtons.values())
        blocked = self.timerAllButton.blockSignals(True)
        self.timerAllButton.setChecked(bool(buttons) and all(button.isChecked() for button in buttons))
        self.timerAllButton.blockSignals(blocked)

    def onTimerAllChanged(self, checked: bool = False) -> None:
        if self.loading:
            return
        for button in self.timerSchemeButtons.values():
            button.setChecked(bool(checked))
        self.scheduleSave()

    def onTimerSchemeToggled(self, checked: bool = False) -> None:
        if self.loading:
            return
        self.syncTimerAllButton()
        self.scheduleSave()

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

    def onModeChanged(self, mode: str, checked: bool):
        if checked:
            for key, switch in self.modeSwitches.items():
                if key != mode and switch.isChecked():
                    switch.setChecked(False)
            self.pendingApply = True
        self.scheduleSave()

    def scheduleSave(self, *args):
        if self.loading:
            return
        self.saveTimer.start(250)

    def activeMode(self) -> str:
        for mode, switch in self.modeSwitches.items():
            if switch.isChecked():
                return mode
        return ""

    def load(self):
        try:
            self.loading = True
            items, week_items = self.backend.load_schedule_state()
            by_mode = {item.get("mode"): item for item in items}
            light = by_mode.get("light", {})
            dark = by_mode.get("dark", {})
            self.lightTime.setText(light.get("time", ""))
            self.setSchemeValue(self.lightScheme, light.get("scheme", ""))
            self.darkTime.setText(dark.get("time", ""))
            self.setSchemeValue(self.darkScheme, dark.get("scheme", ""))
            timer = by_mode.get("timer", {})
            seconds = int(timer.get("interval_seconds") or 300)
            if seconds % 60 == 0 and seconds >= 60:
                self.timerUnit.setCurrentText("分钟")
                self.timerInterval.setValue(max(1, seconds // 60))
            else:
                self.timerUnit.setCurrentText("秒")
                self.timerInterval.setValue(seconds)
            order = timer.get("order") or ("随机" if timer.get("scheme") == self.backend.RANDOM_SCHEME_VALUE else "顺序")
            self.timerOrder.setCurrentText("随机" if order == "随机" else "顺序")
            names = self.scheme_page.schemeNames()
            selected = timer.get("selected_schemes")
            if not isinstance(selected, list):
                scheme = timer.get("scheme", "")
                if scheme in {self.backend.RANDOM_SCHEME_VALUE, "顺序"}:
                    selected = names
                elif scheme:
                    selected = [scheme]
                else:
                    selected = names
            self.rebuildTimerSchemeGrid(names, [name for name in selected if name in names])
            input_item = by_mode.get("input", {})
            for key, combo in self.inputCombos.items():
                self.setSchemeValue(combo, input_item.get(f"{key}_scheme", ""))
            for day, combo in self.weekCombos.items():
                self.setSchemeValue(combo, week_items.get(day, ""))
            if input_item:
                self.inputSwitch.setChecked(True)
            elif timer.get("scheme") or timer.get("selected_schemes"):
                self.timerSwitch.setChecked(True)
            elif week_items:
                self.weekSwitch.setChecked(True)
            elif light.get("scheme") or dark.get("scheme"):
                self.timeSwitch.setChecked(True)
        except Exception:
            pass
        finally:
            self.loading = False

    def save(self):
        if self.loading:
            return
        try:
            apply_now = self.pendingApply
            self.pendingApply = False
            mode = self.activeMode()
            items = []
            week_items = {}
            if mode == "time":
                for name, time_edit, scheme in [("light", self.lightTime, self.lightScheme), ("dark", self.darkTime, self.darkScheme)]:
                    value = self.currentSchemeValue(scheme)
                    at = time_edit.currentText().strip()
                    if value:
                        self.backend.validate_time(at)
                        items.append({"mode": name, "time": at, "scheme": value})
            elif mode == "timer":
                selected = self.timerSelectedSchemes()
                if selected:
                    interval = int(self.timerInterval.value()) * (60 if self.timerUnit.currentText() == "分钟" else 1)
                    order = self.timerOrder.currentText().strip() or "顺序"
                    items.append({
                        "mode": "timer",
                        "interval_seconds": interval,
                        "scheme": self.backend.RANDOM_SCHEME_VALUE if order == "随机" else "顺序",
                        "selected_schemes": selected,
                        "order": order,
                    })
            elif mode == "week":
                for day, combo in self.weekCombos.items():
                    value = self.currentSchemeValue(combo)
                    if value:
                        week_items[day] = value
            elif mode == "input":
                item = {"mode": "input"}
                for key, combo in self.inputCombos.items():
                    value = self.currentSchemeValue(combo)
                    if value:
                        item[f"{key}_scheme"] = value
                if len(item) > 1:
                    items.append(item)
            self.backend.SCHEDULE_FILE.parent.mkdir(parents=True, exist_ok=True)
            self.backend.SCHEDULE_FILE.write_text(json.dumps(items, ensure_ascii=False, indent=2), encoding="utf-8")
            self.backend.WEEK_SCHEDULE_FILE.parent.mkdir(parents=True, exist_ok=True)
            self.backend.WEEK_SCHEDULE_FILE.write_text(json.dumps(week_items, ensure_ascii=False, indent=2), encoding="utf-8")
            self.backend.set_auto_start(bool(mode))
            if apply_now and mode == "input":
                input_item = next((item for item in items if item.get("mode") == "input"), {})
                state = self.backend.current_input_state()
                picked = self.backend.resolve_input_switch_scheme(input_item, state)
                if picked:
                    self.backend.apply_library_scheme(picked)
                    self.scheme_page.schemeBox.setCurrentText(picked)
                    self.scheme_page.loadScheme(picked)
            elif apply_now and mode == "week":
                today = str(datetime.now().weekday())
                scheme = week_items.get(today)
                if scheme == self.backend.RANDOM_SCHEME_VALUE:
                    scheme = self.backend.pick_scheduled_scheme(scheme, "随机", 0)
                if scheme:
                    self.backend.apply_library_scheme(scheme)
                    self.scheme_page.schemeBox.setCurrentText(scheme)
                    self.scheme_page.loadScheme(scheme)
            content = "切换设置已保存"
            if apply_now and mode:
                content = "切换设置已保存并按当前状态应用"
            InfoBar.success(title="已保存", content=content, orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=2500, parent=self.window())
        except Exception as exc:
            self.backend.log_error("Fluent 切换设置保存失败", exc)
            InfoBar.error(title="保存失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())
