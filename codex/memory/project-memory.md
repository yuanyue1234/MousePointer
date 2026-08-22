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
- `cursor_core.preview`: transparent-content normalization, background removal, proportional cropping, and canvas fitting for static cursor previews.
- `cursor_core.windows`: Windows cursor application, backup/restore, cursor size, broadcast refresh, and `.cur/.ani` plus `.inf` file association handling.
- `cursor_core.switching`: schedule loading, available scheme listing, timer/time/week next-switch text, timer sequence/random picking, and input-state scheme resolution.
- `cursor_core.switching.ScheduleStateCache`: signature-based schedule cache shared by GUI, background, and tray loops to avoid repeated JSON reads.

## UI Boundaries

- `ui_pages.common`: shared UI helpers, `TaskSignal`, and `DeferredPage`; switch/settings pages are created only when first opened.
- `ui_pages.i18n`: Chinese/English UI text mapping and widget language application helpers.
- `ui_pages.io_helpers`: path opening, file/folder dialog helpers, and UI-facing resource filter wrapper.
- `ui_pages.popup_style`: popup/menu stylesheet and qfluentwidgets combo menu patching.
- `ui_pages.resource_page`: grid-only resource library for import, resource-only scheme browsing, preview, apply, and delete. Cards are globally newest-first, show up to 20 mapped/extra previews, and reflow responsively with adjustable 38-64px previews.
- `ui_pages.scheme_page`: main scheme editor page for icon-only newest-first quick selection, role mapping, import, replacement resources, draggable live preview, cursor size, apply, restore, and the grouped ZIP/EXE/image export tools.
- `ui_pages.scheme_widgets`: shared scheme/resource widgets, preview widgets, hotspot dialog, cursor row, cursor preview window, and cursor preview/chip helpers.
- `ui_pages.settings_page`: scrollable grouped settings page for storage root, startup, tray/taskbar behavior, independent `.cur/.ani` and `.inf` associations, language, updates, and shortcuts.
- `ui_pages.switch_page`: combined switching page with a large five-mode selector and enlarged time, timer, weekday, and input-state controls.
- `ui_pages.time_pages`: `SchedulePage` and `TimerPage`.
- `ui_pages.week_page`: `WeekPage`.
- The active shell remains Python/PySide6. `ui_pages/` is a Python UI-module split, not a C# migration; a future WPF shell should consume the stable storage and core contracts instead of changing user data formats.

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
- The visible scheme selector is a horizontal newest-first quick picker whose buttons use each scheme's `Arrow` (`正常选择`) cursor as the icon and keep names in tooltips only. Keep the hidden `schemeBox` compatibility state because switch/resource/week pages and older callers still use its API.
- On first load, select the newest applicable/editor-visible scheme; after import, select the last imported scheme. Never fall back to the oldest index merely because it is index zero.
- The Scheme editor and live preview use a horizontal splitter. Persist the preview width within 400-640px, default it to 430px, and retain the pane's vertical scrolling so 1024x700 windows do not clip apply/export tools. Resize events only reflow role rows and do not synchronously rebuild ANI frames.
- The switch page uses one mutually exclusive mode selector and renders only the active mode configuration.
- Switch settings auto-save silently; only failures should interrupt the user with an error message.
- Resource-library previews render in queued batches and show all standard 17 Windows roles when present, plus extras up to 20 previews per card. The default 48px size produces four rows; users can adjust it from 38-64px. Do not restore the removed list/grid mode toggle or duplicate restore action.
- `.cur/.ani` preview association and `.inf` import association are independent opt-in settings. Double-clicking an associated INF forwards `--import-inf <path>` to the existing GUI instance or first startup, then imports the INF parent folder through the normal importer.
- Scheme-page create, edit, delete, package import, and folder import commands are icon-only with tooltips. Export commands stay grouped under `导出工具` with a short ZIP/EXE/preview-image explanation.
- Static `.cur` previews must crop to visible content, preserve aspect ratio, and remove opaque GDI corner backgrounds before fitting. ANI timing/rendering remains on the existing animation path.
- Closing exits completely by default when no automatic rule exists. Tray retention is an explicit setting; active automatic rules retain a background process.
- The packaged default should be the onedir fast-start build. Keep the one-file build for transport compatibility because its bootloader extraction roughly doubles startup time.
- System cursor, registry, tray, and auto-start behavior require real Win10/Win11 verification.
- `.venv` has been restored locally and is ignored by git; use it for full UI-dependent tests.

## Known Gaps

- System `python` lacks most project dependencies, but `.venv` now contains the pinned requirements.
- `main.py` is now largely a compatibility bridge for extracted core behavior; further cleanup should wait for packaged app verification.
- Stable idle CPU is zero, but the Python/PySide6/Qt process still has a roughly 190-210MB working-set floor. Further material memory reduction requires a new shell, not more polling tweaks.
- Latest v2.4.0 packages verified on Windows 11 x64 from code commit `0437f90`:
  - One-file: 80,882,392 bytes; SHA256 `CEEE7AA6A7F2501B6CB7CEE33A2A1BD16BF7D0A576F002AF7EE9E3A1167CA205`.
  - Fast-start ZIP: 83,131,708 bytes; SHA256 `38A80CF9D924307BE17ABC26140259BA340661E6E22848964DA1ADE0520B3401`.
  - Both packaged runtime checks reported version 2.4.0, frozen mode, Python/PyInstaller, 7-Zip, and runtime writes as `OK`.
- WPF remains the recommended 3.0 shell experiment if lower memory and native Windows startup become release requirements. Port the UI first and preserve the current storage/manifest contracts; do not rewrite the working core and UI simultaneously.
