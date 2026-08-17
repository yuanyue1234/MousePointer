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
- `cursor_core.windows`: Windows cursor application, backup/restore, cursor size, broadcast refresh, and `.cur/.ani` file association handling.
- `cursor_core.switching`: schedule loading, available scheme listing, timer/time/week next-switch text, timer sequence/random picking, and input-state scheme resolution.
- `cursor_core.switching.ScheduleStateCache`: signature-based schedule cache shared by GUI, background, and tray loops to avoid repeated JSON reads.

## UI Boundaries

- `ui_pages.common`: shared UI helpers, `TaskSignal`, and `DeferredPage`; switch/settings pages are created only when first opened.
- `ui_pages.i18n`: Chinese/English UI text mapping and widget language application helpers.
- `ui_pages.io_helpers`: path opening, file/folder dialog helpers, and UI-facing resource filter wrapper.
- `ui_pages.popup_style`: popup/menu stylesheet and qfluentwidgets combo menu patching.
- `ui_pages.resource_page`: grid-only resource library for import, resource-only scheme browsing, preview, apply, and delete. Cards are globally newest-first and reflow from one to five columns.
- `ui_pages.scheme_page`: main scheme editor page for newest-first quick selection, role mapping, import, replacement resources, live preview, cursor size, apply, restore, export preview, and installer generation.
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
- The visible scheme selector is a horizontal newest-first quick picker. Keep the hidden `schemeBox` compatibility state because switch/resource/week pages and older callers still use its API.
- On first load, select the newest applicable/editor-visible scheme; after import, select the last imported scheme. Never fall back to the oldest index merely because it is index zero.
- The live preview pane is fixed at 360px and gains its own vertical scroll area on short windows. Resize events only reflow role rows and do not synchronously rebuild ANI frames.
- The switch page uses one mutually exclusive mode selector and renders only the active mode configuration.
- Switch settings auto-save silently; only failures should interrupt the user with an error message.
- Resource-library previews render in small queued batches and show at most six role samples per scheme card. Do not restore the removed list/grid mode toggle or duplicate restore action.
- Static `.cur` previews must crop to visible content, preserve aspect ratio, and remove opaque GDI corner backgrounds before fitting. ANI timing/rendering remains on the existing animation path.
- Closing exits completely by default when no automatic rule exists. Tray retention is an explicit setting; active automatic rules retain a background process.
- The packaged default should be the onedir fast-start build. Keep the one-file build for transport compatibility because its bootloader extraction roughly doubles startup time.
- System cursor, registry, tray, and auto-start behavior require real Win10/Win11 verification.
- `.venv` has been restored locally and is ignored by git; use it for full UI-dependent tests.

## Known Gaps

- System `python` lacks most project dependencies, but `.venv` now contains the pinned requirements.
- `main.py` is now largely a compatibility bridge for extracted core behavior; further cleanup should wait for packaged app verification.
- Stable idle CPU is zero, but the Python/PySide6/Qt process still has a roughly 190-210MB working-set floor. Further material memory reduction requires a new shell, not more polling tweaks.
- Latest v2.3.0 packages verified on Windows 11 x64 from code commit `395d29e`:
  - One-file SHA256: `A2AD9F5F2A16B1EFE496FA797046857DFE630698719546EDCE319F3E6B30573A`.
  - Fast-start ZIP SHA256: `90F4CFAACC790C1859F1CCC077BCEA6066EE157A1969245FCF07BA0F3F9B868B`.
- WPF remains the recommended 3.0 shell experiment if lower memory and native Windows startup become release requirements. Port the UI first and preserve the current storage/manifest contracts; do not rewrite the working core and UI simultaneously.
