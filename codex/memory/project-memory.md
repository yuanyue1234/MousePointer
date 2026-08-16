# Project Memory

## Current Architecture

- Product path remains the Python desktop application.
- `main.py` is still the compatibility entrypoint for CLI, background, tray, packaging, and system integration.
- `fluent_ui.py` remains the active PySide6/qfluentwidgets shell for the main window, tray/background command bridge, and app startup.
- `ui_pages/` holds extracted qfluentwidgets page classes and small shared UI helpers.
- `cursor_core/` is now the business-core package for reusable logic that should survive a future WPF/WinUI shell.

## Core Boundaries

- `cursor_core.cursors`: cursor role definitions, Windows cursor order, default cursor file names, and `.cur/.ani` kind labels.
- `cursor_core.matching`: filename-to-role matching, including English and Chinese role aliases.
- `cursor_core.inf`: INF parsing and cursor mapping, including `[Strings]`, `Control Panel\Cursors`, and `Control Panel\Cursors\Schemes`.
- `cursor_core.storage`: JSON helpers, settings access, and scheme manifest helpers.
- `cursor_core.importer`: archive safety validation, zip extraction, RAR/7z helpers, import package extraction, and resource filtering.
- `cursor_core.exporter`: standard cursor INF generation and ZIP package writing shared by ZIP/EXE export flows.
- `cursor_core.windows`: Windows cursor application, backup/restore, cursor size, broadcast refresh, and `.cur/.ani` file association handling.
- `cursor_core.switching`: schedule loading, available scheme listing, timer/time/week next-switch text, timer sequence/random picking, and input-state scheme resolution.

## UI Boundaries

- `ui_pages.common`: shared UI helpers and `TaskSignal` currently used by extracted pages and the remaining `fluent_ui.py` pages.
- `ui_pages.i18n`: Chinese/English UI text mapping and widget language application helpers.
- `ui_pages.io_helpers`: path opening, file/folder dialog helpers, and UI-facing resource filter wrapper.
- `ui_pages.popup_style`: popup/menu stylesheet and qfluentwidgets combo menu patching.
- `ui_pages.resource_page`: resource-library page for resource import, resource-only scheme browsing, preview, apply, delete, restore, and grid/list switching.
- `ui_pages.scheme_page`: main scheme editor page for role mapping, import, replacement resources, live preview, cursor size, apply, restore, export preview, and installer generation.
- `ui_pages.scheme_widgets`: shared scheme/resource widgets, preview widgets, hotspot dialog, cursor row, cursor preview window, and cursor preview/chip helpers.
- `ui_pages.settings_page`: settings page for storage root, startup, taskbar hiding, file association, language, updates, shortcuts, diagnostics, and restore helpers.
- `ui_pages.switch_page`: combined switching page for time, timer, weekday, and input-state switching controls.
- `ui_pages.time_pages`: `SchedulePage` and `TimerPage`.
- `ui_pages.week_page`: `WeekPage`.
- Keep page extraction behavior-preserving for now; do not restyle or change navigation semantics during this phase.

## Compatibility Constraints

- Do not change `%APPDATA%\MouseCursorThemeBuilder` or existing `scheme.json` shape in this phase.
- Keep `main.py` function names available because UI pages and tests still import the backend module directly.
- Keep the small compatibility exports in `fluent_ui.py` (`SchemePage`, cursor kind summary helpers, and `resource_filter_reason`) because current tests and older imports still use them.
- `ui_pages.scheme_page.SchemePage` can still be constructed as `SchemePage(backend)`; optional helper callbacks default to the extracted UI helper modules.
- Imported packages no longer require INF to become applicable schemes: recognizable `.cur/.ani` or image filenames and numbered files are mapped to roles, while unmatched files remain extras.
- INF parsing supports BOM-aware UTF-16, UTF-8/ANSI Chinese encodings, localized `[Strings.*]`, continued lines, partial filename fallback, and `CopyFiles` source renames.
- Custom schemes can export a ZIP containing `install.inf`, assets, and extras; generated installer EXEs embed the INF and copy it beside installed cursor files.
- GDI cursor previews must normalize an all-zero alpha channel returned by `GetDIBits`; otherwise valid `.cur/.ani` files apply correctly but render as blank UI tiles.
- Resource-only imports remain excluded from automatic switching, but they are visible in the Scheme editor so users can assign extras to cursor roles and convert them into applicable schemes.
- Scheme directory replacement supports cross-volume staging because portable builds and user storage may live on different drive letters.
- The main navigation is compact by default and expands automatically when the window is maximized or fullscreen.
- Keep UI layout and visual behavior unchanged during core extraction.
- System cursor, registry, tray, and auto-start behavior require real Win10/Win11 verification.
- `.venv` has been restored locally and is ignored by git; use it for full UI-dependent tests.

## Known Gaps

- System `python` lacks most project dependencies, but `.venv` now contains the pinned requirements.
- `main.py` is now largely a compatibility bridge for extracted core behavior; further cleanup should wait for packaged app verification.
- UI pages have been extracted from `fluent_ui.py`; further UI work should focus on behavior-preserving smoke tests before any visual redesign.
- Latest packaged one-file artifact verified on 2026-08-16 (commit `4ed4cf3`):
  - `dist/鼠标指针配置生成器_绿色程序.exe`
  - `release-assets/鼠标指针配置生成器_绿色程序.exe`
  - SHA256: `4C5F63D7805D0754740E37B09918D37756F858FCAFB881A8298812E9D1BD514E`
- WPF/WinUI remains a future shell experiment, not part of this phase.
