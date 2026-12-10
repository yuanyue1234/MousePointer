from __future__ import annotations

import json
from datetime import datetime

from PySide6.QtCore import Qt, QTimer
from PySide6.QtWidgets import QGridLayout, QHBoxLayout, QLayout, QStackedWidget, QVBoxLayout, QWidget
from qfluentwidgets import (
    BodyLabel,
    CaptionLabel,
    CardWidget,
    CheckBox,
    ComboBox,
    EditableComboBox,
    InfoBar,
    InfoBarPosition,
    ScrollArea,
    SegmentedWidget,
    SpinBox,
    StrongBodyLabel,
    SubtitleLabel,
)

from .common import polish_spin_box


class SwitchPage(QWidget):
    weekdays = ["星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日"]

    def __init__(self, backend, scheme_page, parent=None):
        super().__init__(parent)
        self.backend = backend
        self.scheme_page = scheme_page
        self.activeModeKey = ""
        self.autoStartRequested = False
        self.weekCombos: dict[str, ComboBox] = {}
        self.inputCombos: dict[str, ComboBox] = {}
        self.loading = False
        self.pendingApply = False
        self.libraryDirty = False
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
        layout.addWidget(SubtitleLabel("自动切换"))

        status_text = QVBoxLayout()
        self.modeStatus = StrongBodyLabel("自动切换已关闭")
        self.modeDetail = CaptionLabel("没有正在运行的规则")
        self.modeDetail.hide()
        status_text.addWidget(self.modeStatus)
        layout.addLayout(status_text)

        self.modeSelector = SegmentedWidget()
        for mode, text in [("off", "关闭"), ("time", "定时"), ("timer", "间隔"), ("week", "每周"), ("input", "输入状态")]:
            item = self.modeSelector.addItem(mode, text)
            item.setFixedHeight(48)
            item.setMinimumWidth(112)
        self.modeSelector.currentItemChanged.connect(self.onModeSelected)
        self.modeSelector.setFixedHeight(48)
        layout.addWidget(self.modeSelector)

        self.modeCard = CardWidget()
        mode_card_layout = QVBoxLayout(self.modeCard)
        mode_card_layout.setContentsMargins(18, 16, 18, 16)
        mode_card_layout.setSpacing(0)
        self.modeCard.setMinimumHeight(280)
        self.modeStack = QStackedWidget()
        self.modePages: dict[str, QWidget] = {}

        off_page = QWidget()
        off_layout = QVBoxLayout(off_page)
        off_layout.setContentsMargins(0, 0, 0, 0)
        off_layout.addStretch(1)

        time_page = QWidget()
        time_layout = QGridLayout(time_page)
        time_layout.setContentsMargins(4, 4, 4, 4)
        time_layout.setHorizontalSpacing(16)
        time_layout.setVerticalSpacing(18)
        self.lightTime = self.createTimeBox()
        self.lightScheme = self.createSchemeBox()
        self.darkTime = self.createTimeBox()
        self.darkScheme = self.createSchemeBox()
        time_layout.addWidget(BodyLabel("日间"), 0, 0)
        time_layout.addWidget(self.lightTime, 0, 1)
        time_layout.addWidget(self.lightScheme, 0, 2)
        time_layout.addWidget(BodyLabel("夜间"), 1, 0)
        time_layout.addWidget(self.darkTime, 1, 1)
        time_layout.addWidget(self.darkScheme, 1, 2)
        time_layout.setColumnStretch(2, 1)

        timer_page = QWidget()
        timer_layout = QVBoxLayout(timer_page)
        timer_layout.setContentsMargins(4, 4, 4, 4)
        timer_layout.setSpacing(16)
        timer_header = QHBoxLayout()
        timer_header.addWidget(BodyLabel("间隔"))
        self.timerInterval = SpinBox()
        self.timerInterval.setRange(1, 86400)
        self.timerInterval.setValue(5)
        self.timerInterval.setFixedSize(104, 42)
        polish_spin_box(self.timerInterval)
        self.timerUnit = ComboBox()
        self.timerUnit.setFixedSize(96, 42)
        self.timerUnit.addItems(["秒", "分钟"])
        self.timerOrder = ComboBox()
        self.timerOrder.setFixedSize(104, 42)
        self.timerOrder.addItems(["顺序", "随机"])
        self.timerAllButton = CheckBox("全选")
        self.timerAllButton.setMinimumHeight(40)
        self.timerSchemeButtons: dict[str, CheckBox] = {}
        self.timerSchemeGrid = QGridLayout()
        self.timerSchemeGrid.setHorizontalSpacing(8)
        self.timerSchemeGrid.setVerticalSpacing(8)
        timer_header.addWidget(self.timerInterval)
        timer_header.addWidget(self.timerUnit)
        timer_header.addWidget(BodyLabel("顺序"))
        timer_header.addWidget(self.timerOrder)
        timer_header.addWidget(self.timerAllButton)
        timer_header.addStretch(1)
        timer_layout.addLayout(timer_header)
        self.timerSelectionStatus = CaptionLabel("")
        self.timerSelectionStatus.hide()
        timer_layout.addLayout(self.timerSchemeGrid)

        week_page = QWidget()
        week_layout = QGridLayout(week_page)
        week_layout.setContentsMargins(4, 4, 4, 4)
        week_layout.setHorizontalSpacing(18)
        week_layout.setVerticalSpacing(16)
        for index, day in enumerate(self.weekdays):
            combo = self.createSchemeBox()
            self.weekCombos[str(index)] = combo
            row = index // 2
            col = (index % 2) * 2
            week_layout.addWidget(BodyLabel(day), row, col)
            week_layout.addWidget(combo, row, col + 1)

        input_page = QWidget()
        input_layout = QGridLayout(input_page)
        input_layout.setContentsMargins(4, 4, 4, 4)
        input_layout.setHorizontalSpacing(18)
        input_layout.setVerticalSpacing(18)
        for index, (key, label) in enumerate([("zh", "中文输入"), ("en", "英文输入"), ("upper", "大写锁定")]):
            combo = self.createSchemeBox(False)
            self.inputCombos[key] = combo
            input_layout.addWidget(BodyLabel(label), index + 1, 0)
            input_layout.addWidget(combo, index + 1, 1)
        input_layout.setColumnStretch(1, 1)

        for mode, page in [("off", off_page), ("time", time_page), ("timer", timer_page), ("week", week_page), ("input", input_page)]:
            self.modePages[mode] = page
            self.modeStack.addWidget(page)
        mode_card_layout.addWidget(self.modeStack)
        layout.addWidget(self.modeCard)

        layout.addStretch(1)
        self.scroll.setWidget(self.contentWidget)
        outer.addWidget(self.scroll)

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
        self.libraryDirty = False
        self.refreshSchemeBoxes()
        self.applyResponsiveLayout()

    def onLibraryChanged(self, _change) -> None:
        self.libraryDirty = True
        if self.isVisible():
            self.libraryDirty = False
            self.refreshSchemeBoxes()

    def resizeEvent(self, event) -> None:
        super().resizeEvent(event)
        self.applyResponsiveLayout()

    def applyResponsiveLayout(self) -> None:
        width = self.scroll.viewport().width() if hasattr(self, "scroll") else self.width()
        columns = 3 if width >= 980 else 2 if width >= 620 else 1
        if getattr(self, "_timerColumns", None) != columns:
            self._timerColumns = columns
            self.rebuildTimerSchemeGrid(self.scheme_page.schemeNames(), self.timerSelectedSchemes())

    def createTimeBox(self) -> EditableComboBox:
        box = EditableComboBox()
        box.setMinimumSize(144, 42)
        box.addItems([f"{hour:02d}:{minute:02d}" for hour in range(24) for minute in (0, 30)])
        box.setText("")
        return box

    def createSchemeBox(self, include_random: bool = True) -> ComboBox:
        box = ComboBox()
        box.setMinimumSize(220, 42)
        box.addItem("")
        if include_random:
            box.addItem("随机方案", self.backend.RANDOM_SCHEME_VALUE)
        for name in self.scheme_page.schemeNames():
            box.addItem(self.scheme_page.schemeDisplayName(name), name)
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
                box.addItem(self.scheme_page.schemeDisplayName(name), name)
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
            button = CheckBox(self.scheme_page.schemeDisplayName(name))
            button.setToolTip(self.scheme_page.schemeDisplayName(name))
            button.setMinimumHeight(40)
            button.setChecked(name in selected_set)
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
        if hasattr(self, "timerSelectionStatus"):
            selected = sum(1 for button in buttons if button.isChecked())
            self.timerSelectionStatus.setText(f"已选择 {selected} / {len(buttons)} 个方案")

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
        index = -1
        for candidate in range(combo.count()):
            if str(combo.itemData(candidate) or "") == value:
                index = candidate
                break
        if index < 0:
            target = "随机方案" if value == self.backend.RANDOM_SCHEME_VALUE else value
            index = combo.findText(target)
        combo.setCurrentIndex(index if index >= 0 else 0)

    def onModeSelected(self, mode: str) -> None:
        page = self.modePages.get(mode)
        if page is not None:
            self.modeStack.setCurrentWidget(page)
        self.modeCard.setVisible(mode != "off")
        self.activeModeKey = "" if mode == "off" else mode
        self.updateModeStatus()
        if not self.loading:
            self.pendingApply = bool(self.activeModeKey)
            self.scheduleSave()

    def scheduleSave(self, *args):
        if self.loading:
            return
        self.saveTimer.start(250)

    def activeMode(self) -> str:
        return self.activeModeKey

    def updateModeStatus(self) -> None:
        mode = self.activeMode()
        labels = {"": "自动切换已关闭", "time": "定时切换", "timer": "间隔切换", "week": "每周切换", "input": "输入状态切换"}
        self.modeStatus.setText(labels.get(mode, "自动切换"))
        if mode == "timer":
            count = len(self.timerSelectedSchemes())
            detail = f"每 {self.timerInterval.value()} {self.timerUnit.currentText()} · {self.timerOrder.currentText()} · {count} 个方案"
        elif mode == "week":
            count = sum(1 for combo in self.weekCombos.values() if self.currentSchemeValue(combo))
            detail = f"已配置 {count} 天"
        elif mode == "input":
            count = sum(1 for combo in self.inputCombos.values() if self.currentSchemeValue(combo))
            detail = f"已配置 {count} 个输入状态"
        elif mode == "time":
            count = sum(1 for combo in (self.lightScheme, self.darkScheme) if self.currentSchemeValue(combo))
            detail = f"已配置 {count} 个时间点"
        else:
            detail = "没有正在运行的规则"
        self.modeDetail.setText(detail)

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
                mode = "input"
            elif timer.get("scheme") or timer.get("selected_schemes"):
                mode = "timer"
            elif week_items:
                mode = "week"
            elif light.get("scheme") or dark.get("scheme"):
                mode = "time"
            else:
                mode = "off"
            self.activeModeKey = "" if mode == "off" else mode
            self.autoStartRequested = bool(self.activeModeKey)
            self.modeSelector.setCurrentItem(mode)
            page = self.modePages.get(mode)
            if page is not None:
                self.modeStack.setCurrentWidget(page)
            self.modeCard.setVisible(mode != "off")
        except Exception:
            pass
        finally:
            self.loading = False
            self.updateModeStatus()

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
            should_enable_startup = bool(mode)
            if should_enable_startup != self.autoStartRequested:
                self.backend.set_auto_start(should_enable_startup)
                self.autoStartRequested = should_enable_startup
            if apply_now and mode == "input":
                input_item = next((item for item in items if item.get("mode") == "input"), {})
                state = self.backend.current_input_state()
                picked = self.backend.resolve_input_switch_scheme(input_item, state)
                if picked:
                    self.backend.apply_library_scheme(picked)
            elif apply_now and mode == "week":
                today = str(datetime.now().weekday())
                scheme = week_items.get(today)
                if scheme == self.backend.RANDOM_SCHEME_VALUE:
                    scheme = self.backend.pick_scheduled_scheme(scheme, "随机", 0)
                if scheme:
                    self.backend.apply_library_scheme(scheme)
            window = self.window()
            if hasattr(window, "refreshScheduleRuntime"):
                window.refreshScheduleRuntime()
            self.updateModeStatus()
        except Exception as exc:
            self.backend.log_error("Fluent 切换设置保存失败", exc)
            InfoBar.error(title="保存失败", content=str(exc), orient=Qt.Horizontal, position=InfoBarPosition.TOP_RIGHT, duration=5000, parent=self.window())
