# Optimization Log

## 2026-07-07 - Phase 1 Core Split

### Completed

- Created `cursor_core/` business-core package.
- Moved cursor role definitions, cursor kind labels, filename matching, INF parsing, storage helpers, import safety/resource filtering, and Windows cursor operations into core modules.
- Kept `main.py` as a compatibility backend by routing public function names to `cursor_core`.
- Routed `fluent_ui.py` resource filtering and cursor kind badges to `cursor_core`.
- Routed `cursor_preview_light.py` cursor kind detection to `cursor_core`.
- Added pure unit tests for ambiguous English aliases and Chinese role matching, plus INF scheme-list parsing.

### Validation

- Baseline before edits:
  - `.venv` was absent, so planned `.venv\Scripts\python.exe` commands could not run.
  - `python --version`: `Python 3.14.2`.
  - `python -m compileall main.py fluent_ui.py cursor_preview_light.py tests`: passed.
  - `python -m unittest tests.test_cursor_metadata`: `OK (skipped=12)`.
- After core split:
  - `python -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core tests`: passed.
  - `python -m unittest tests.test_cursor_metadata`: `OK`, 14 tests run, 12 skipped, 2 pure core tests passed.

### Pending

- Install UI dependencies or restore `.venv` to run the PySide6/qfluentwidgets tests instead of skipping them.
- Run packaged app verification after the duplicate legacy bodies in `main.py` are removed.
- Real-machine checks remain pending for Win10/Win11 cursor application, backup/restore, startup, tray, and file associations.
- Later phase: split `fluent_ui.py` pages after core behavior is stable.

### Git

- Branch: `codex/core-split-phase1`.
- Core split commit: `58bd0f6` (`refactor: extract cursor core modules`).
