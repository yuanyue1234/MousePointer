# Project Memory

## Current Architecture

- Product path remains the Python desktop application.
- `main.py` is still the compatibility entrypoint for CLI, background, tray, packaging, and system integration.
- `fluent_ui.py` remains the active PySide6/qfluentwidgets UI surface.
- `cursor_core/` is now the business-core package for reusable logic that should survive a future WPF/WinUI shell.

## Core Boundaries

- `cursor_core.cursors`: cursor role definitions, Windows cursor order, default cursor file names, and `.cur/.ani` kind labels.
- `cursor_core.matching`: filename-to-role matching, including English and Chinese role aliases.
- `cursor_core.inf`: INF parsing and cursor mapping, including `[Strings]`, `Control Panel\Cursors`, and `Control Panel\Cursors\Schemes`.
- `cursor_core.storage`: JSON helpers, settings access, and scheme manifest helpers.
- `cursor_core.importer`: archive safety validation, zip extraction, RAR/7z helpers, import package extraction, and resource filtering.
- `cursor_core.windows`: Windows cursor application, backup/restore, cursor size, broadcast refresh, and `.cur/.ani` file association handling.
- `cursor_core.switching`: schedule loading, available scheme listing, timer/time/week next-switch text, timer sequence/random picking, and input-state scheme resolution.

## Compatibility Constraints

- Do not change `%APPDATA%\MouseCursorThemeBuilder` or existing `scheme.json` shape in this phase.
- Keep `main.py` function names available because UI pages and tests still import the backend module directly.
- Keep UI layout and visual behavior unchanged during core extraction.
- System cursor, registry, tray, and auto-start behavior require real Win10/Win11 verification.
- `.venv` has been restored locally and is ignored by git; use it for full UI-dependent tests.

## Known Gaps

- System `python` lacks most project dependencies, but `.venv` now contains the pinned requirements.
- The old implementations still exist in `main.py` above the compatibility bridge; the effective exported functions now route to `cursor_core`, but later cleanup should delete dead duplicates after packaged app verification.
- WPF/WinUI remains a future shell experiment, not part of this phase.
