from __future__ import annotations

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication, QMenu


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
