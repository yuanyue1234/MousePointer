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

## 2026-07-07 - Remove Pure Logic Duplicates

### Completed

- Removed legacy duplicate implementations from `main.py` for archive safety, zip extraction, RAR/7z helpers, resource import extraction, filename matching, INF parsing, and scheme manifest helpers.
- Kept `main.py` compatibility functions routed to `cursor_core`.
- Moved the storage sync/settings bridge earlier in `main.py` because module initialization reads settings before bottom-level compatibility wrappers are reached.

### Validation

- `python -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core tests`: passed.
- `python -m unittest tests.test_cursor_metadata`: `OK`, 14 tests run, 12 skipped, 2 pure core tests passed.
- `import main`: passed.
- `git diff --check`: passed with only existing LF/CRLF warnings.

### Pending

- Remaining duplicate definitions in `main.py` are Windows/system integration functions only.
- UI dependency tests still skipped until PySide6/qfluentwidgets are installed.

### Git

- Duplicate core cleanup commit: `f69b4ab` (`refactor: remove duplicated core logic`).

## 2026-07-07 - Remove Windows Duplicates

### Completed

- Adjusted `cursor_core.windows` to preserve legacy behavior for default cursor lookup, cursor size tolerance, and file association backup keys.
- Removed duplicate Windows/system public functions from `main.py`.
- Removed unused file association helper implementations from `main.py`; these now live in `cursor_core.windows`.

### Validation

- `python -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core tests`: passed.
- `python -m unittest tests.test_cursor_metadata`: `OK`, 14 tests run, 12 skipped, 2 pure core tests passed.
- Static check confirmed legacy file association keys remain in `cursor_core.windows`: `file_assoc_backup_cur`, `file_assoc_backup_ani`, `cursor_file_association_enabled`.

### Pending

- Real Windows system behavior still needs manual verification because registry/cursor operations are not exercised by unit tests.
- UI dependency tests still skipped until PySide6/qfluentwidgets are installed.

### Git

- Windows duplicate cleanup commit: `bf6e225` (`refactor: remove duplicated windows logic`).

## 2026-07-07 - Storage Sync Fix

### Completed

- Updated the `main.py` storage sync bridge so `cursor_core.storage` follows the currently configured storage root instead of always using the default root.

### Validation

- `python -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core tests`: passed.
- `python -m unittest tests.test_cursor_metadata`: `OK`, 14 tests run, 12 skipped, 2 pure core tests passed.
- Direct probe confirmed `cursor_core.storage.SCHEME_LIBRARY == main.SCHEME_LIBRARY` after `main.apply_storage_root(...)`.

### Git

- Storage sync fix commit: `d779e1e` (`fix: sync core storage root`).

## 2026-07-07 - Restore Venv And Extract Switching Core

### Completed

- Recreated local `.venv` and installed pinned dependencies from `requirements.txt`.
- Verified PySide6/qfluentwidgets tests now run instead of being skipped.
- Added `cursor_core.switching` for available scheme listing, scheduled picking, input-state scheme resolution, next-switch text, and schedule-state loading.
- Updated `main.py` switching functions to route through `cursor_core.switching`.
- Added pure tests for input switch resolution, timer sequence index persistence, and next-switch text calculation.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: `OK`, 17 tests run, 0 skipped.

### Pending

- Real background switching still needs manual runtime validation because the loop depends on wall-clock and input-state events.
- `.venv` is intentionally ignored and not committed.

### Git

- Switching core extraction commit: `3ff1057` (`refactor: extract schedule switching core`).

## 2026-07-07 - Cursor Metadata Summary Core

### Completed

- Moved cursor kind summary counting/text into `cursor_core.cursors`.
- Kept `fluent_ui.py` wrapper functions for UI compatibility.
- Added a pure test for `.ani/.cur` summary text.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: `OK`, 18 tests run, 0 skipped.

### Git

- Cursor summary metadata commit: `a894869` (`refactor: move cursor summary metadata`).

## 2026-07-07 - Schedule UI Page Extraction

### Completed

- Added `ui_pages/` as the first UI-page split package.
- Moved `WeekPage` into `ui_pages.week_page`.
- Moved `SchedulePage` and `TimerPage` into `ui_pages.time_pages`.
- Moved the shared `polish_spin_box` helper and spinbox stylesheet into `ui_pages.common`.
- Updated `fluent_ui.py` to import the extracted page classes while keeping the existing page layout and navigation behavior.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: `OK`, 18 tests run, 0 skipped.
- `git diff --check`: passed with only the existing LF/CRLF warning for `fluent_ui.py`.

### Pending

- Continue extracting larger remaining pages from `fluent_ui.py` in small chunks.
- Manual UI smoke check is still needed because page navigation/rendering is not covered by the current unit tests.

### Git

- Schedule UI extraction commit: `127e67f` (`refactor: extract schedule ui pages`).

## 2026-07-07 - Switch UI Page Extraction

### Completed

- Moved `SwitchPage` into `ui_pages.switch_page`.
- Kept `fluent_ui.py` as the owner of the main window and remaining large pages while importing the extracted switching page.
- Removed now-unused `fluent_ui.py` imports left behind by the page extraction.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: `OK`, 18 tests run, 0 skipped.
- Offscreen smoke test instantiated `ui_pages.switch_page.SwitchPage` with a fake backend and fake scheme page: `switch-page-smoke-ok`.
- `git diff --check`: passed with only the existing LF/CRLF warning for `fluent_ui.py`.

### Pending

- Manual main-window navigation smoke check is still needed because the current unit tests do not exercise qfluentwidgets navigation.
- Continue extracting `SettingsPage`, `ResourcePage`, and `SchemePage` in later small commits.

### Git

- Switch UI extraction commit: `1475c2d` (`refactor: extract switch ui page`).

## 2026-07-07 - Settings UI Page Extraction

### Completed

- Moved `SettingsPage` into `ui_pages.settings_page`.
- Moved `TaskSignal` into `ui_pages.common` so extracted pages can run background tasks without importing `fluent_ui.py`.
- Kept file dialogs, path opening, URL opening, and translation helpers owned by `fluent_ui.py` and injected them into `SettingsPage`.
- Removed now-unused `LineEdit` import from `fluent_ui.py`.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: `OK`, 18 tests run, 0 skipped.
- Offscreen smoke test instantiated `ui_pages.settings_page.SettingsPage` with a fake backend: `settings-page-smoke-ok`.
- `git diff --check`: passed with only existing LF/CRLF warnings for touched files.

### Pending

- Manual settings-page smoke check remains needed for real Windows startup, file association, update, shortcut, diagnostics, and restore operations.
- Continue extracting `ResourcePage` and `SchemePage` in later small commits.

### Git

- Settings UI extraction commit: `7574f30` (`refactor: extract settings ui page`).

## 2026-07-07 - Resource UI Page Extraction

### Completed

- Moved `ResourcePage` into `ui_pages.resource_page`.
- Kept shared visual widgets (`DropArea`, `CursorPreview`) in `fluent_ui.py` for now and injected them into `ResourcePage`.
- Updated the main window to construct `ResourcePage` through the new module.

### Validation

- Lightweight syntax/import check only: `.venv\Scripts\python.exe -m compileall fluent_ui.py ui_pages`: passed.
- Full unit tests, package build, and real UI/system smoke tests intentionally deferred until the remaining migration is complete.

### Pending

- Move shared scheme/resource widgets out of `fluent_ui.py`.
- Extract `SchemePage`, then leave `fluent_ui.py` focused on helpers and the main window.
- After all migration: build once and produce the requested one-time test list.

### Git

- Resource UI extraction commit: `ba29176` (`refactor: extract resource ui page`).

## 2026-07-07 - Scheme Widget Extraction

### Completed

- Added `ui_pages.scheme_widgets` for shared scheme/resource UI components.
- Moved `DropArea`, `SegmentedSizeBar`, `CursorPreview`, `ReplacementDropArea`, `PreviewPane`, `HotspotDialog`, `CursorPreviewWindow`, `CursorRow`, and extra resource item widgets out of `fluent_ui.py`.
- Moved cursor preview/chip helpers (`pixmap_from_image`, `role_icon_path`, `cursor_kind_summary_text`, `style_summary_chip`, etc.) with those widgets.
- Cleaned now-unused image conversion, drag/drop, and cursor metadata imports from `fluent_ui.py`.

### Validation

- Lightweight syntax/import check only: `.venv\Scripts\python.exe -m compileall fluent_ui.py ui_pages`: passed.
- Full unit tests, package build, and real UI/system smoke tests intentionally deferred until migration is complete.

### Pending

- Extract `SchemePage`.
- After all migration: build once and produce the requested one-time test list.

### Git

- Scheme widget extraction commit: `8a446c2` (`refactor: extract scheme ui widgets`).

## 2026-07-07 - Scheme UI Page Extraction

### Completed

- Moved `SchemePage` into `ui_pages.scheme_page`.
- Converted its dependencies on `fluent_ui.py` helper functions to constructor-injected callbacks.
- Updated the main window to instantiate the extracted page with file-dialog, path-opening, translation, and resource-filter helpers.
- Reduced `fluent_ui.py` to main-window/tray/startup glue plus shared helpers.

### Validation

- Lightweight syntax/import check only: `.venv\Scripts\python.exe -m compileall fluent_ui.py ui_pages`: passed.
- Full unit tests, package build, and real UI/system smoke tests intentionally deferred until migration is complete.

### Pending

- Decide whether to move remaining helper functions (`open_path`, file dialogs, translation, popup styling) out of `fluent_ui.py`.
- After migration: build once and produce the requested one-time test list.

### Git

- Scheme UI extraction commit: `5742b7f` (`refactor: extract scheme ui page`).

## 2026-07-07 - UI I18n Helper Extraction

### Completed

- Moved Chinese/English text mapping and widget-language helpers into `ui_pages.i18n`.
- Updated `fluent_ui.py` to import i18n helpers from the new module.

### Validation

- Lightweight syntax/import check only: `.venv\Scripts\python.exe -m compileall fluent_ui.py ui_pages`: passed.
- Import sanity check: `.venv\Scripts\python.exe -c "import fluent_ui; print('fluent-ui-import-ok')"` passed.
- Full unit tests, package build, and real UI/system smoke tests intentionally deferred until migration is complete.

### Pending

- Move remaining file-dialog/path/popup helper code out of `fluent_ui.py`.
- After migration: build once and produce the requested one-time test list.

### Git

- UI i18n extraction commit: `6375b04` (`refactor: extract ui i18n helpers`).

## 2026-07-07 - UI Helper Extraction

### Completed

- Added `ui_pages.io_helpers` for path opening, URL opening, file/folder dialogs, and UI resource-filter wrapper.
- Added `ui_pages.popup_style` for popup QSS styling and qfluentwidgets combo-menu patching.
- Updated `fluent_ui.py` to import those helpers and removed local duplicates.
- `fluent_ui.py` now only owns the main window, tray/background shell, command server, and app startup functions.

### Validation

- Lightweight syntax/import check only: `.venv\Scripts\python.exe -m compileall fluent_ui.py ui_pages`: passed.
- Import sanity check: `.venv\Scripts\python.exe -c "import fluent_ui; print('fluent-ui-import-ok')"` passed.
- Full unit tests, package build, and real UI/system smoke tests intentionally deferred until migration is complete.

### Pending

- Package build and one-time full test list after migration.

### Git

- UI helper extraction commit: `1c15e78` (`refactor: extract ui helper modules`).

## 2026-07-08 - Migration Closeout And Package Build

### Completed

- Restored compatibility exports from `fluent_ui.py` for `cursor_kind_badge`, `cursor_kind_summary`, `cursor_kind_summary_text`, and `resource_filter_reason` imports used by tests and older callers.
- Made `ui_pages.scheme_page.SchemePage` support the legacy `SchemePage(backend)` constructor by defaulting its helper callbacks to extracted modules.
- Fixed a missing `QHBoxLayout` import in `ui_pages.scheme_widgets` after moving shared widgets out of `fluent_ui.py`.
- Fixed the package checksum metadata so `SHA256SUMS.txt` uses the real release exe name and writes UTF-8 instead of replacing Chinese characters with `?`.
- Built the one-file portable package with `scripts/build_portable.ps1 -PackageMode OneFile`.
- Verified the packaged runtime with `release-assets/鼠标指针配置生成器_绿色程序.exe --runtime-check`.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: passed, 18 tests run.
- Offscreen import sanity passed:
  - `import main, fluent_ui`
  - `from fluent_ui import SchemePage, cursor_kind_badge, cursor_kind_summary, cursor_kind_summary_text, resource_filter_reason`
- Package build passed:
  - `dist/鼠标指针配置生成器_绿色程序.exe`
  - `release-assets/鼠标指针配置生成器_绿色程序.exe`
  - Size: 92,016,987 bytes.
  - SHA256: `CF2CD020041344A0149FBE9DF5E39B3DE1953EC0C49D832151BDE7DD34E52D6B`.
  - `release-assets/SHA256SUMS.txt` contains the matching Chinese exe name.
- Runtime check passed with exit code 0:
  - `python_with_pyinstaller=OK`
  - `7zip=OK`
  - `runtime_write=OK`

### Pending

- Manual UI and system verification on real Win10 x64 and Win11 x64 machines.
- Manual checks for app launch, tray/background behavior, auto-start, cursor apply/restore, cursor size, file association, and archive import paths.
- Review PyInstaller warnings again only if packaged launch or import workflows fail; current warnings are mostly cross-platform or optional module hints.

### Git

- Compatibility closeout commit: `c1649d6` (`fix: restore extracted ui compatibility`).

## 2026-08-16 - INF Recognition And Portable Scheme Export

### Completed

- Fixed INF decoding so ordinary ANSI/UTF-8 files are no longer incorrectly accepted as UTF-16 gibberish.
- Added localized `[Strings.*]`, line continuation, partial fallback completion, and `CopyFiles` rename support.
- Expanded filename/number matching to `.cur`, `.ani`, PNG/JPEG/BMP/GIF/WebP/ICO resources.
- Changed no-INF imports from unconditional resource-only packages to applicable schemes when role names or numbering can be recognized.
- Prevented multi-scheme imports from copying sibling-package files into each other's extras.
- Added `cursor_core.exporter` for shared UTF-16 INF generation and ZIP creation.
- Added a Scheme page `Export ZIP` action. ZIP packages contain `install.inf`, `assets/`, and optional `extras/`.
- Generated installer EXEs now embed `install.inf`, copy it beside installed cursor files, and use native Windows messages instead of `tkinter`.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: passed, 25 tests run.
- Generated INF round-trip parsing passed for UTF-16 output.
- Generated ZIP content test passed.
- A minimal installer EXE was built successfully and PyInstaller archive inspection confirmed `install.inf` and cursor assets were embedded.
- Full portable application build passed.
- Packaged `--runtime-check` passed with exit code 0; embedded Python/PyInstaller, 7-Zip, and runtime writes are OK.
- Portable SHA256: `EEC01809CA2C4FACB014B5F58C2A2DB041A63B76EBA2CD73AD9409365149EFD9`.

### Pending

- Validate the user's originally failing INF file; unsupported vendor-specific directives may still require a real sample.
- Manually test right-click INF installation and exported installer execution on Win10/Win11 because those operations modify system cursor settings.

### Git

- Import/export feature commit: `8b493e2` (`feat: improve cursor package import and export`).

## 2026-08-16 - ANI Preview, Editable Resource Schemes, And Navigation State

### Completed

- Reproduced blank previews with the real imported `萨姆的鼠标指针_2` and `流萤的鼠标指针_4` ANI files.
- Fixed the Windows GDI preview path: `GetDIBits` returned valid RGB cursor pixels with an all-zero alpha channel, so previews were previously composited as fully transparent.
- Isolated extracted ANI frame caches by resolved source path, file size, and modification time to prevent same-named files from different schemes sharing a cache directory.
- Added resource-only packages to the Scheme editor dropdown while keeping them out of schedule/timer/input switching lists.
- Made assigning an extra resource immediately save, invalidate the applicable-scheme cache, refresh action availability, and remove the `resource_only` state.
- Added cross-volume fallback and rollback to scheme directory replacement, fixing WinError 17 when runtime staging and user storage use different drive letters.
- Restored qfluentwidgets navigation to its 48px compact default and added maximize/fullscreen expansion with restore collapse.
- Built the final one-file portable package from code commit `4ed4cf3`.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: passed, 28 tests run.
- Real ANI probes passed:
  - `萨姆的鼠标指针_2/arrow.ani`: 24 frames; repaired preview visually confirmed.
  - `流萤的鼠标指针_4/arrow.ani`: 8 frames; alpha `(255, 255)` and non-background RGB pixels confirmed.
- Resource-only editor test confirms the package appears in the editor, loads its extras, converts to an applicable scheme after role assignment, and remains excluded from switch lists beforehand.
- Packaged `--runtime-check` exited with code 0: embedded Python/PyInstaller, 7-Zip, and runtime writes are all `OK`.
- Final portable size: 92,026,276 bytes.
- Final SHA256: `4C5F63D7805D0754740E37B09918D37756F858FCAFB881A8298812E9D1BD514E`.

### Pending

- Manually confirm the maximized/fullscreen navigation transition in the real desktop window; the offscreen Qt platform cannot safely restore qframelesswindow handles.
- Manually sample additional vendor ANI formats and verify animated timing in both the Scheme page and Resource library.
- Real Win10/Win11 cursor apply/restore remains a system-level acceptance item.

### Git

- Behavior fix commit: `4ed4cf3` (`fix: restore cursor previews and editable resource schemes`).

## 2026-08-17 - Version 2.2 Startup And Workflow Optimization

### Completed

- Removed the once-per-second Task Scheduler query from the GUI switching loop and added signature-based schedule caching for GUI, background, and tray processes.
- Changed close behavior to exit completely when no automatic rule exists; added an explicit “关闭后驻留托盘” setting.
- Deferred switch/settings page construction and system tray creation until after the first window paint.
- Removed the duplicate show/restore pass during startup.
- Limited resource cards to six previews and rendered previews in batches of four.
- Cached ANI preview pixmaps and stopped rebuilding animation frames on every resize.
- Fixed the live preview pane at 360px.
- Replaced four simultaneously expanded switch cards with one five-mode selector and one active configuration panel.
- Added `OneDir`, `OneFile`, and `Both` package modes. The onedir package is the recommended fast-start build.
- Removed unnecessary `qfluentwidgets.multimedia` collection, reducing the final one-file package to 77.12MB and the extracted fast-start directory to 176.36MB.
- Bumped the application version to 2.2.0.

### Validation

- `compileall`: passed.
- Unit tests: 31 passed, 0 skipped.
- Offscreen main-window constructor: about 0.61s, +27.0MB, 325 widgets; baseline was about 1.42s, +40.3MB, 452 widgets.
- Preview window startup: one-file 3335ms; fast-start 1804ms.
- Full main window startup: one-file 4513ms; fast-start 2208ms.
- Fast-start settled idle sample: 0ms CPU over 5 seconds; memory did not grow.
- Normal close with no automatic rule: 0 remaining processes.
- Both packages passed `--runtime-check` with Python/PyInstaller, 7-Zip, and runtime write status `OK`.
- Windows 11 x64 packaging and launch passed. Windows 10 x64 remains a separate machine check.

### Artifacts

- `release-assets/鼠标指针配置生成器_绿色程序.exe`, 77.12MB.
- `release-assets/鼠标指针配置生成器_绿色程序_快速启动版/`, 176.36MB extracted.
- `release-assets/鼠标指针配置生成器_绿色程序_快速启动版.zip`, 79.27MB.
- One-file SHA256: `89CC93C46335D9544F738A74A61FC60F56F9166344F5D716C3546DE5B1146B60`.
- Fast-start ZIP SHA256: `B0B098362159D1DD23D0C519B55B726686DDD153BC77712D70F034D403F63299`.

### Pending

- Run `docs/qa-release-spec.md` system-level checks on Windows 10 x64 and a second Windows 11 machine.
- For 3.0, prototype a C# WPF shell only if lower idle memory and sub-second warm launch become hard product requirements.

### Git

- Performance and UI commit: `354b76c` (`perf: speed up startup and streamline switching`).

## 2026-08-17 - Version 2.3 Scheme Navigation And Preview Polish

### Completed

- Replaced the visible scheme ComboBox with a newest-first horizontal quick picker while retaining the hidden ComboBox as a compatibility state API.
- Fixed first-load selection to choose the newest scheme and post-import selection to choose the newly imported scheme.
- Compacted Scheme-page actions into one primary import command plus icon tools with tooltips.
- Kept the live preview pane at 360px and added internal vertical scrolling for short windows.
- Removed Resource-library list mode, mode switching, and the duplicate restore action; the library is now a responsive one-to-five-column grid sorted newest-first.
- Removed the automatic-switch page's `保存中/已保存` status text while preserving debounced auto-save and visible error reporting.
- Added `cursor_core.preview` and routed static `.cur` previews through proportional visible-content fitting with opaque GDI background removal.
- Bumped the application version to 2.3.0 and built both release formats.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: passed, 34 tests run.
- `git diff --check`: passed.
- Offscreen visual checks passed at 1360x820 and 1024x700 for the Scheme picker, fixed preview pane, Resource grid, and clean automatic-switch header.
- A real static `.cur` sample visually passed transparent-background and proportional-fit checks.
- Both packaged `--runtime-check` runs exited 0 with app version 2.3.0, Python/PyInstaller, 7-Zip, and runtime writes all `OK`.
- Packaged static cursor preview appeared without timeout: one-file 3678ms; fast-start 1703ms.
- Fresh-data fast-start main window opened, accepted a normal close, exited 0, and left 0 processes. Recorded first-visible startup was 3.512s on this Windows 11 host; startup varies with Windows/antivirus cache.

### Artifacts

- `release-assets/鼠标指针配置生成器_绿色程序.exe`, 80,874,173 bytes.
- `release-assets/鼠标指针配置生成器_绿色程序_快速启动版.zip`, 83,122,416 bytes.
- One-file SHA256: `A2AD9F5F2A16B1EFE496FA797046857DFE630698719546EDCE319F3E6B30573A`.
- Fast-start ZIP SHA256: `90F4CFAACC790C1859F1CCC077BCEA6066EE157A1969245FCF07BA0F3F9B868B`.

### Pending

- Manually verify the horizontal picker with a very large real scheme library and mixed Chinese/English long names.
- Run the full system-level acceptance list on Windows 10 x64; Windows 11 packaging and launch passed.
- Continue treating the fast-start directory build as the daily-use package. A WPF shell is still the 3.0 option if native startup and lower memory become hard requirements.

### Git

- UI workflow commit: `395d29e` (`feat: streamline scheme and resource navigation`).

## 2026-08-22 - Version 2.4 Preview Density And Desktop UI Refinement

### Completed

- Removed the six-item Resource-library preview cap. Scheme cards now show all 17 standard cursor roles when available, include extras up to 20 items, default to four 48px rows, and expose a persisted 38-64px size slider.
- Replaced recent-scheme text buttons with icon-only 66px buttons rendered from each scheme's `Arrow` (`正常选择`) cursor; names remain available through tooltips.
- Replaced the fixed live-preview column with a persisted horizontal splitter. The preview pane defaults to 430px, stays within 400-640px, and remains vertically scrollable at 1024x700.
- Reorganized Scheme-page tools: create/edit/delete/package-import/folder-import are icon-only, preview sizing and application controls have more space, and ZIP+INF/installer EXE/preview image are grouped under a described export section.
- Added an independent `.inf` file association. The registered open command uses `--import-inf`, forwards to an existing GUI instance when present, and imports the INF parent folder through the standard importer.
- Rebuilt Settings into three scrollable groups with independent `.cur/.ani` preview and `.inf` import switches; removed low-value status and explanatory text.
- Enlarged the automatic-switch mode strip and its time, scheme, timer, and checkbox controls while retaining silent auto-save.
- Bumped the application version to 2.4.0 and built both release formats.

### Validation

- `.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`: passed.
- `.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`: passed, 37 tests run.
- `git diff --check`: passed.
- Offscreen visual checks passed at 1360x820 and 1024x700 for the icon-only scheme picker, draggable preview pane, full Resource cards, Settings groups, and enlarged switch controls.
- Both packaged `--runtime-check` runs exited 0 with app version 2.4.0, frozen mode, Python/PyInstaller, 7-Zip, and runtime writes all `OK`.
- Packaged cursor-preview startup completed without timeout: one-file 8733ms; fast-start 3886ms on this cold Windows 11 run.
- Fresh-data fast-start main window appeared in 6423ms, accepted a normal close, exited 0, and left no test process running.
- Release-file SHA256 values were recalculated and matched `release-assets/SHA256SUMS.txt`.

### Artifacts

- `release-assets/鼠标指针配置生成器_绿色程序.exe`, 80,882,392 bytes.
- `release-assets/鼠标指针配置生成器_绿色程序_快速启动版.zip`, 83,131,708 bytes.
- One-file SHA256: `CEEE7AA6A7F2501B6CB7CEE33A2A1BD16BF7D0A576F002AF7EE9E3A1167CA205`.
- Fast-start ZIP SHA256: `38A80CF9D924307BE17ABC26140259BA340661E6E22848964DA1ADE0520B3401`.

### Pending

- Perform real Windows default-app checks for `.cur`, `.ani`, and `.inf`, including preservation/restoration of pre-existing user associations.
- Verify all 17 previews, multiple real ANI formats, splitter persistence, and card-size persistence with the user's production resource library.
- Run the full system-level acceptance list on Windows 10 x64 and a second Windows 11 machine.

### Git

- UI and association commit: `0437f90` (`feat: expand cursor previews and refine desktop ui`).

## 2026-09-10 - Version 2.5 Windows Installer And Update Notifications

### Completed

- Added a dedicated Windows installer artifact while reusing the tested one-file payload; installer filename or `--install` selects installation mode.
- Added per-user HKCU Installed apps and App Paths registration with display name, version, icon, publisher, install location, uninstall command, date, and estimated size.
- Updated uninstall to remove application registration in addition to files, shortcuts, startup state, and file associations.
- Added installed-app detection based on the canonical `%LOCALAPPDATA%\Programs\MouseCursorPointerManager` executable path.
- Added asynchronous installed-build GitHub Release checks after first paint. Network failures remain non-blocking and are logged once.
- Added a red Settings navigation `!` badge and a Settings-page update card showing the Release tag, title, notes, release-page link, and explicit install action.
- Changed manual update checks to present release information before downloading. Installed builds strictly select `MousePointer_Installer.exe`; portable builds select `MousePointer_Portable.exe`.
- Added the installer update handoff: launch with `--wait-pid`, quit the old process, wait up to 60 seconds, install over the existing app, and reopen the installed main executable.
- Extended the PowerShell packager and GitHub Release workflow to produce/publish the installer, portable EXE, and checksum file. README and website downloads now use the latest installer URL.
- Fixed a Python 3.14/Qt runtime collision: bundled ICU 78 DLLs expose version-suffixed symbols while Qt6Core imports the unsuffixed Windows ICU API. A pre-PySide PyInstaller runtime hook removes the incompatible one-file extraction DLLs, and the packager removes the same DLLs from onedir output before zipping.
- Bumped the application version to 2.5.0.

### Validation

- `compileall`: passed.
- `tests.test_cursor_metadata`: passed, 41 tests run.
- `git diff --check`: passed.
- PowerShell parser accepted `scripts/build_portable.ps1` without errors.
- Mocked registry tests verified Installed apps/App Paths values and uninstall cleanup without modifying the real user registry.
- Release tests verified installed builds choose the installer asset and updater commands include `--install --wait-pid <current pid>`.
- Offscreen Qt visual check confirmed the red navigation badge, visible update card, `v2.6.0` tag, release notes, and install button.
- Portable EXE, installer EXE, and fast-start build all passed packaged `--runtime-check` with app version 2.5.0 and all runtime dependencies `OK`.
- The first package passed `--runtime-check` but failed to import QtCore when opening the application, proving the runtime check was too narrow. Dependency inspection identified the ICU symbol mismatch; after the runtime-hook fix, both portable packages opened the real Qt main window without DLL/import errors.
- Clean-profile main-window smoke measured about 11 seconds for the one-file package and 6 seconds for the fast-start package. The fast-start process closed with exit code 0; the one-file child window also closed cleanly.
- Verified that neither the onedir folder nor its ZIP contains `icuuc.dll` or `icudt78.dll`.
- All SHA256 values matched `release-assets/SHA256SUMS.txt`.

### Artifacts

- `release-assets/鼠标指针配置生成器_安装程序.exe`, 94,609,009 bytes.
- `release-assets/鼠标指针配置生成器_绿色程序.exe`, 94,609,009 bytes.
- `release-assets/鼠标指针配置生成器_绿色程序_快速启动版.zip`, 83,190,143 bytes.
- Installer/portable SHA256: `DAA1A72FAF4CC70B08273D21497E0A058AA2C2C502BB44EB59958302604225A2`.
- Fast-start ZIP SHA256: `BBC7404226E04590E6467B369542940C9ED8B4159BBDBEA130E533F078DB363F`.

### Pending

- Run the installer on a clean Windows user and confirm Windows Settings lists the application; this was not done automatically to avoid changing the owner's actual installation and registry.
- Publish a higher test Release containing both standard asset names and perform the complete installed-update handoff.
- Repeat install, update, and uninstall acceptance on Windows 10 x64 and a second Windows 11 x64 machine.
- Consider a friendly retry state for GitHub API rate limiting; update-check failures are currently non-blocking and logged, but an unauthenticated API request can receive HTTP 403 when the shared limit is exhausted.

### Git

- Installer/update implementation commit: `fa454c0` (`feat: add Windows installer and update notifications`).

## 2026-09-12 - Version 2.6 Native Installer And Tray Reliability

### Completed

- Replaced the copied one-file pseudo-installer with an Inno Setup 7 package containing the tested onedir runtime.
- Added a standard Chinese installation wizard, destination confirmation, LZMA2 extraction progress, completion page, desktop/Start Menu shortcuts, Installed apps registration, and standard uninstaller.
- Added a pinned, Authenticode- and SHA256-verified Inno Setup compiler bootstrap for local and GitHub Actions builds.
- Changed installed updates to launch the Inno installer with silent close/restart parameters.
- Added `--prepare-uninstall` to stop background processes and clean file associations, startup state, legacy registration, and shortcuts before Inno removes program files. User schemes/settings are preserved by default.
- Fixed desktop shortcut creation for redirected desktops by reading Windows User Shell Folders instead of assuming `%USERPROFILE%\Desktop`.
- Enabled visible tray retention by default. Closing now hides the current GUI and immediately keeps its tray icon instead of quitting and starting a second process.
- Bumped the application version to 2.6.0 and rebuilt all release artifacts.

### Validation

- `compileall`: passed.
- `tests.test_cursor_metadata`: passed, 44 tests run.
- PowerShell parser and `git diff --check`: passed.
- Inno script compiled successfully before the full package build; final installer metadata reports product/file version 2.6.0.
- Real per-user silent install completed with exit code 0. The installed onedir application passed `--runtime-check`, opened the real `鼠标指针配置管理器` window, and registered version 2.6.0 under Installed apps.
- Installer logs confirm creation of the desktop shortcut at the Windows-known desktop path. The owner's desktop organizer subsequently moved it into the `常用` group.
- The installed first run wrote `close_to_tray=1` and `hide_taskbar_icon=0`. The packaged `--tray` entry remained alive until explicitly stopped.
- A real silent uninstall/reinstall cycle passed: the uninstall entry was removed, user data remained, and v2.6 reinstalled successfully. One transient runtime PID file was removed during cleanup.
- All three final artifact SHA256 values matched `release-assets/SHA256SUMS.txt`.

### Artifacts

- `release-assets/鼠标指针配置生成器_安装程序.exe`, 59,397,497 bytes; SHA256 `900B18CD5A8B358B5E052BC299D713A40544E6D64CFE5CC81586CB1299E58094`.
- `release-assets/鼠标指针配置生成器_绿色程序.exe`, 94,611,344 bytes; SHA256 `3CB03A78D8B0668961351FA78DD928F382A24E10154235E01291A4673673E4FB`.
- `release-assets/鼠标指针配置生成器_绿色程序_快速启动版.zip`, 83,191,641 bytes; SHA256 `ECC5B280F6D2650EFD293337F2939C72843EF1BE1A403C8897F4DD66147BA75E`.

### Pending

- Manually walk through the visible installer and uninstaller pages once; the Windows UI automation service was unavailable, while script compilation and silent real-machine install/uninstall passed.
- Manually close the visible main window and confirm the notification-area icon can reopen it and its Exit command terminates the process. The close path is unit-tested and the tray process is live-tested, but the unavailable Windows UI automation service could not click the title-bar close button.
- Repeat install, tray, update, and uninstall acceptance on Windows 10 x64 and a second Windows 11 x64 machine.

### Git

- Installer/tray implementation commit: `c439f73` (`feat: add native installer and reliable tray behavior`).

## 2026-09-12 - Desktop Uninstall Shortcut And v2.6 Release

### Completed

- Added an explicit desktop `卸载 鼠标指针配置管理器` shortcut in addition to the existing Start Menu and Installed apps uninstall entries.
- Recompiled and installed the Inno package; both uninstall shortcuts resolve to `%LOCALAPPDATA%\Programs\MouseCursorPointerManager\unins000.exe`.
- The owner's desktop organizer moved the desktop uninstall shortcut into the `常用` group immediately after creation; the installer log and resolved shortcut target confirm creation succeeded.
- Prepared the committed v2.6.0 source and release workflow for publication with `MousePointer_Installer.exe`, `MousePointer_Portable.exe`, and `SHA256SUMS.txt`.
- Pushed commit `37a02fe` to `master`, published tag `v2.6.0`, and completed GitHub Actions run `34623809873` successfully.
- Verified the public `MousePointer v2.6.0` Release contains the uploaded installer, portable executable, and SHA256 manifest.

### Validation

- `compileall`: passed.
- `tests.test_cursor_metadata`: passed, 44 tests run.
- Real installer overwrite completed with exit code 0.
- Final local installer: 59,397,497 bytes; SHA256 `900B18CD5A8B358B5E052BC299D713A40544E6D64CFE5CC81586CB1299E58094`.
- Public Release: `https://github.com/yuanyue1234/MousePointer/releases/tag/v2.6.0`.

### Git

- Desktop uninstall shortcut and release commit: `37a02fe` (`feat: add desktop uninstall shortcut`).
- GitHub Actions release run: `34623809873` (`success`).

## 2026-09-12 - v2.7 Read-Only Audit And Execution Plan

### Completed

- Followed the owner's planning-only request: investigated the current code and actual resource metadata without implementing application changes.
- Created `docs/plans/v2.7-execution-plan.md`: product decisions, UI behavior, data compatibility, incremental storage, worker/state contracts, native cursor metadata, package installation, T0-T9 tasks and an AI handoff prompt.
- Created `docs/plans/v2.7-audit-evidence.md`: seven reported issues, 25 additional findings, evidence levels, code anchors and primary documentation links.
- Created `docs/plans/v2.7-acceptance-checklist.md`: 108 numbered cases, real Windows acceptance, failure recovery, offline package export and measured performance gates.
- Marked the older bug-fix and architecture plans as historical and linked the new entry. Updated project memory to distinguish current behavior from pending 2.7 design.

### Read-Only Evidence

- The actual configured library contained 12 schemes, 256 files and about 67.05 MiB: 62 CUR and 181 ANI files. All 12 manifests were readable; no missing mapped resource was found.
- Structured ANI inspection counted 2,172 embedded CUR frames, 145 sequence chunks and 97 rate chunks. Four persisted hotspot overrides differed from their first native frame entries.
- The public v2.6 SHA manifest uses local Chinese filenames while the Release uses English filenames, and lists a ZIP that was not uploaded. This is documented for the release task, not changed in this turn.

### Validation

- Final read-only checks passed: Markdown fences and relative file/line links across all seven documentation files, 108 unique acceptance IDs, the complete T0-T9 sequence, and `git diff --check`. Only the repository's expected LF/CRLF conversion warnings were emitted. These checks validate documentation, not application behavior.
- No application tests or performance benchmarks were rerun in this planning turn. Historical 44-test results remain historical; all 2.7 implementation and acceptance items are pending.
- Application source, installer code, registry, Windows cursors and user schemes were left unchanged. The user's untracked `部分修改提示词整合.txt` was left untouched.

### Pending

- T0-T9 implementation, focused regressions, performance measurements and Win10/Win11 real-machine acceptance.
- 2.7 candidate build and any explicitly authorized publication. The released application version remains 2.6.0.

### Git

- Audit baseline: `c79f76ecd8bd4d928162f649782e7460bf0402fa` (`docs: record v2.6 release publication`).
- This turn prepares documentation-only working-tree changes. No new application commit, tag or Release was created.

## 2026-09-12 - v2.7 T0 Baseline And T1 Replacement Safety

### Completed

- Created branch `codex/v2.7-editor-stability` and committed the approved plan separately.
- Added `cursor_core/editor_state.py` with pure replacement, unassignment, resource equality and pool de-duplication operations.
- Routed file-picker and row/pool drop replacements through one `SchemePage.applyFileToRole` path. Displaced resources return to the pool and target-role hotspot overrides are cleared when the material changes.
- Added replacement-time byte validation for images, CUR and ANI. CUR/ANI are detected by signature to preserve a real ANI resource with a `.cur` name; actual full-file RIFF-size variants are accepted.
- Added a true temporary-library save test proving B is persisted as the role, A is persisted under extras, stale hotspot data is removed and the external incoming file is unchanged.
- Added `docs/validation/v2.7-baseline.md` with environment, commands, evidence and unexecuted gates.

### Validation

- Baseline compileall passed.
- Baseline `tests.test_cursor_metadata`: 44 passed in 4.144s.
- T1 combined `tests.test_editor_state tests.test_cursor_metadata`: 53 passed in 7.611s.
- Read-only compatibility scan: 244 configured-library cursor/image resources checked, 0 rejected. No user resource was modified.
- `git diff --check` passed before the stage commit, aside from expected line-ending notices.

### Pending

- T2 incremental scheme store and strict manifest lifecycle.
- T3 snapshot/save queue and cross-page library changes.
- T4-T9 native hotspot/preview, performance, layout, applied snapshots, package registration and release acceptance.
- Q01-Q08 final packaged GUI walkthrough; automated coverage exists but is not a substitute for mouse interaction acceptance.

### Git

- Plan commit: `be6de1c` (`docs: plan v2.7 editor stability work`).
- T1 code commit: `85925f8` (`fix: preserve displaced cursors across replacement paths`).

## 2026-09-13 - v2.7 T2 Revisioned Scheme Storage

### Completed

- Added `cursor_core/schemes.py` as the strict persistence boundary for scheme snapshots, manifest validation, safe scheme paths, cross-process locking and optimistic revision conflicts.
- Replaced shared temporary JSON names with unique same-directory files, flush/fsync and atomic `os.replace`; malformed manifests are now surfaced instead of silently treated as empty dictionaries.
- Changed scheme commits to copy assets, extras and original sources by content hash, then replace the manifest last. Unknown top-level fields and their insertion order survive a save.
- Persisted new empty schemes immediately, retained image source associations for later size regeneration, and routed ordinary saves and imports through the revisioned core API.
- Kept the existing APPDATA root and manifest fields compatible. All 12 actual schemes load strictly without migration; their missing revision fields are interpreted as revision 0.

### Validation

- Full compileall passed for application, core, UI pages and tests.
- Full unittest discovery passed: 61 tests in approximately 5.5 seconds.
- Added coverage for content-addressed storage, empty schemes, unknown-field preservation, source associations, malformed JSON refusal, stale revision conflicts and path traversal.
- Read-only real-library check: 12 schemes loaded, 0 errors, revisions `[0]`. No user resource was modified.

### Pending

- T3 immutable editor save snapshots, debounced serial worker and cross-page scheme-change events.
- T4-T9 native hotspot/preview, performance, layout, installed snapshots, theme package registration and release acceptance.

### Git

- T2 code commit: `82ca31a` (`refactor: add revisioned scheme storage`).

## 2026-09-13 - v2.7 T3 Editor Save Controller Foundation

### Completed

- Added immutable `EditorSaveRequest`/`EditorSaveResult` values and moved conversion, source checks, extras staging and revisioned commits into `cursor_core.editor_save`.
- Added `ui_pages.editor_controller.py`: 200ms debounce, 1s maximum pending delay, one non-daemon writer, per-scheme latest snapshots, protected action snapshots, independent task ids, revision advancement and retained failed drafts.
- Removed the obsolete synchronous save/distribution implementation from `SchemePage`. Rapid editor actions now return before conversion and disk copying begin.
- Bound apply, ZIP export and installer export to their click-time committed snapshot. A save failure prevents the requested system or export action.
- Added one shared Qt scheme-library event source. Resource refreshes are coalesced and preserve scroll; hidden resource/switch pages become dirty; scheme Arrow icons refresh independently.
- Prevented delete and storage-root changes while related writes or failed drafts are unresolved. Real exit waits for saves, offers retry/cancel after five seconds, and requires explicit discard after a save failure; tray exit now follows this path.
- Removed the old `QApplication.processEvents()` calls from candidate-pool mutations.

### Validation

- Full compileall passed.
- Full unittest discovery passed: 70 tests in about 7.3 seconds.
- Controlled concurrency tests use events to prove same-scheme merge, cross-scheme preservation, revision chaining, retained failure drafts and protected action ordering.
- Temporary-library timing: image replacement returned in 6.97ms; debounced save completed in 0.606s at revision 2.
- Offscreen full-window smoke: construction 0.533s, no pending save, no assembly/signal error.

### Pending

- Complete T3 with undo/redo, external library watching/storage-generation invalidation, structured granular `SchemeChange`, local card mutation and remaining Q17-Q24 manual GUI cases.
- T4-T9 native CUR/ANI hotspot and rendering, bounded preview work, layout redesign, installed snapshots, theme EXE registration, packaging and release acceptance.

### Git

- T3 foundation commit: `9272168` (`refactor: isolate editor snapshots and publish library changes`).

## 2026-09-13 - v2.7 T4 Native Hotspot, ANI And Win32 Rendering

### Completed

- Added strict CUR directory parsing, native hotspot ratios and all-resolution hotspot rewriting in `cursor_core.cursor_codec`.
- Added RIFF/ACON chunk traversal limited to `LIST/fram`, strict `anih`/frame/step/seq/rate validation, unknown-chunk preservation and all-frame CUR hotspot rewriting.
- Kept ICO-frame ANI import/application compatible while disabling unsupported hotspot editing with a clear message.
- Routed `main.py` compatibility helpers and editor saving through the codec. ANI playback now honors `seq`, `rate` and `jifRate` on a monotonic clock and no longer truncates to 36 frames or assumes 90ms.
- Replaced the unsafe inline Win32 renderer with a core renderer that declares pointer-width ctypes signatures, validates GDI calls, deselects bitmaps before reading and releases all handles. Dual black/white rendering reconstructs a transparent RGBA cursor without deleting pixels by corner color.
- Live preview positioning now uses the effective native/override hotspot and permits correct edge clipping. The hotspot dialog has X/Y controls and restore-native behavior.

### Validation

- Full compileall passed; unittest discovery passed 78 tests in about 10.2 seconds.
- Actual library read-only scan: 182 ANI-signature files parsed, 0 errors, 2,173 frames. In-memory hotspot rewrite plus reread succeeded for every frame entry without changing file length or touching source files.
- Actual resource compatibility remained 244 accepted, 0 rejected.
- New Win32 renderer read all 174 mapped cursor files from 12 schemes: 0 failures and 0 blank alpha results. The system default Arrow also rendered with a transparent non-full alpha bounding box.
- Offscreen hotspot-dialog visual check found no control overlap at 560x620; the offscreen environment lacked Chinese glyphs, so typography still needs packaged GUI review.

### Pending

- Real Windows apply/readback and click-point checks for CUR/ANI hotspot behavior on Win10 and Win11.
- T5 bounded background preview/cache and measured performance; T6 layout; T7-T9 installed snapshots, theme registration, packaging and release.

### Git

- T4 code commit: `79d9807` (`fix: honor native cursor hotspots and ANI timing`).

## 2026-09-13 - v2.7 T5 Bounded Preview Foundation

### Completed

- Added one shared `PreviewController` with exactly two workers, duplicate in-flight request coalescing, 64MiB estimated LRU eviction and clean shutdown.
- Worker tasks return Pillow images/data; all QPixmap creation and widget mutation stays on the GUI thread and is guarded by page generation.
- Moved large static/ANI preview, recent-scheme icons and resource-library previews off the GUI thread.
- Replaced each resource card's 15-20 preview widgets with one asynchronously composed sheet. Cards still show up to 20 resources and reserve at least two rows.

### Validation

- Full suite passed 80 tests. Controlled tasks proved worker concurrency never exceeded two and duplicate in-flight/cached requests decoded once.
- Actual-library role switching: P50 17.5ms, P95 22.3ms, max 24.3ms.
- Resource decode heartbeat: P95 23.8ms, max 36.6ms; before composite sheets max was 144.4ms.
- Main-page startup heartbeat after asynchronous recent icons: P95 18.3ms, max 30.8ms; window construction 593.9ms.
- Visual screenshot confirmed three resource-card columns, two visible rows and complete 15-17 cursor sheets per card.

### Pending

- Resource-page synchronous card/model construction is still about 477ms on the actual 12-scheme library; use reusable card models or visible-range construction rather than decoding changes.
- T6 responsive editor layout and click-selected preview; remaining T5 long-run memory/GDI packaged checks.

### Git

- T5 foundation commit: `f95ca31` (`perf: bound and cache cursor preview work`).

## 2026-09-13 - v2.7 T6 Stable Selection And Expandable Layout

### Completed

- Removed the hover-to-preview connection and hover wobble. A role is now pinned only by an explicit click or keyboard activation, so crossing the second role column cannot steal the live preview.
- Reworked each role row around a persistent selected state plus separate 32px file, hotspot and move-to-pool tools. Hotspot/remove tools are disabled when the role has no assigned resource and all tools expose accessible names.
- Added arrow-key role navigation with focus and scroll tracking. Replacing or unassigning a non-selected role no longer changes the pinned preview.
- Added a vertical splitter between role rows and the replacement pool, an expand/restore tool, compact-height limits, and persisted normal/expanded state. The pool title now contains only its label and resource count, not the scheme name.
- Added an editor/preview segmented view below 820 DIP without reparenting or rebuilding either page. Returning to wide mode restores two visible panes and retains the selected role.
- Moved apply/restore, save status, progress and cancellation into a fixed page footer. The import drop prompt hides once a scheme has assigned roles, leaving more vertical room for editing.

### Validation

- Full compileall passed for application, core, UI pages and tests.
- Full unittest discovery passed: 83 tests in about 15.0 seconds.
- Added regression coverage for hover isolation, explicit selection, compact editor/preview transitions, wide-layout restoration, selected-role retention, replacement expansion and count-only titles.
- Offscreen screenshots checked 1280x800 wide, 800x600 compact preview and 800x600 compact editor states. Wide view shows two role columns and two replacement rows; compact views keep the footer reachable and use independent scrolling.
- Qt stress smoke repeatedly switched 1200x800 -> 800x600 -> 1200x800. Both wide splitter panes remained nonzero and the selected `Help` role survived.

### Pending

- Packaged Windows checks for Chinese typography, 125/150/200% DPI, keyboard focus visibility and a 20-pass physical pointer traversal.
- T7 independent applied snapshots, trash restore and rename consistency; T8 scheme-installer registration; T9 packaged release acceptance.
- T3 undo/redo and external watcher work, plus remaining T5 resource-card model construction and long-run memory checks.

### Git

- T6 code commit: `f6766e2` (`feat: pin selected cursor preview and expand replacement pool`).

## 2026-09-14 - v2.7 T7 Immutable Applied Cursors And Recoverable Library Operations

### Completed

- Added a per-user cross-process cursor-application lock and content-addressed immutable cursor copies under `%APPDATA%\MouseCursorThemeBuilder\applied_cursors\files`.
- Registry writes now cover all cursor roles. Missing roles use Windows defaults instead of inheriting the previous scheme, and the persisted `current_applied.json` records the complete effective mapping only after refresh succeeds.
- Backups now include `CursorBaseSize` and protected copies of existing external cursor files. Manual apply replaces the restore point; automatic apply preserves it, creating one only when none exists.
- Apply and restore failures attempt an exact registry rollback, including deleting values that did not previously exist. A second rollback failure sets `cursor_state_uncertain=true` without confirming the new current scheme.
- Automatic, timer, input and week application use the shared application service and no longer force the editor to load the applied scheme.
- Added core display-name rename with a stable storage key and revision check. Scheme picker, resource cards, switch controls and week controls show the display name while persisting the key.
- Unified Scheme and Resource page deletion through a same-volume `scheme_trash` operation with an eight-second Undo action. Restore refuses key conflicts and library events refresh both pages.
- Automatic switching now excludes resource-only/malformed entries and ignores deleted stale references instead of logging repeated apply failures.

### Validation

- Full compileall passed; full unittest discovery passed 93 tests in about 23.3 seconds.
- Transaction tests cover immutable staging, all-role writes, default fallback, protected backups, successful applied-state publication, successful rollback, failed rollback uncertainty, stable-key rename and delete/restore conflicts.
- Read-only actual-library staging copied all 174 mapped files from 11 applicable schemes into a temporary immutable store; every source/copy SHA-256 matched.
- Two independent Python processes contended on the real Windows `msvcrt` file lock. The second waited 1.056 seconds while the first held the lock, proving cross-process serialization.

### Pending

- W01-W08 real registry/apply/delete/reload/restore checks on Win10 and Win11. Automated registry fakes verify transaction ordering but do not replace these checks.
- T8 package EXE library registration and payload equivalence; T9 packaged release acceptance.
- Trash history UI beyond the immediate Undo window, and T3 external filesystem watching remain follow-ups.

### Git

- T7 code commit: `20e05e2` (`fix: keep applied cursors independent of editable schemes`).

## 2026-09-14 - v2.7 T8 Versioned Scheme Packages And Library Registration

### Completed

- Added a versioned `mousepointer-package.json` contract shared by ZIP and EXE exports. It records stable package identity, SHA-256 fingerprints, role files, extras, source associations, hotspot ratios and cursor size.
- Added a stdlib-only package installer core that validates paths and fingerprints, honors the configured storage root, registers a content-addressed scheme before applying it, and uses the T7 Windows application transaction instead of a second registry implementation.
- Made package registration idempotent and cross-process serialized. An intact package is reused; a stale package id attached to locally changed resources is rejected as a duplicate match and installed under a unique key.
- Added partial-success handling: when Windows application fails, the scheme remains in the library and the installer reports that exact state. Generated installers provide hidden `--register-only --quiet` switches for non-destructive release verification.
- Added an authenticated localhost `library_changed` command. A running GUI refreshes selectors/resources without loading another scheme into the editor.
- Bundled the installer-core Python sources in the portable manager payload so a packaged, offline manager can continue generating standalone scheme EXEs.
- Added an explicit old-library import tool for `%APPDATA%\MouseCursorThemes`; it scans only on demand, reports counts before import and skips schemes whose resource-content fingerprint already exists.
- Hardened first-use scheme lock initialization after concurrent package tests exposed a zero-byte lock creation race.

### Validation

- Full compileall passed; full unittest discovery passed 103 tests in about 23 seconds.
- Tests cover payload round-trip parity, content mutation, corrupt/missing fingerprints, configured storage roots, apply-failure retention, concurrent registration, ZIP round-trip, GUI refresh isolation and old-library content de-duplication.
- Built a real one-file scheme installer with PyInstaller 6.19.0: 9,714,874 bytes, SHA-256 `182AB16D7286CCFF7567F8EF51A996F5875AE6E49CDF08A47E4B0A205804DC75`.
- Ran that EXE in a clean isolated `APPDATA` without the manager present using `--register-only --quiet`. First run exited 0 and created `t8-smoke`; the second run exited 0, reused the same key and left exactly one scheme. The persisted manifest retained its hotspot, 48px size and content-addressed cursor.

### Pending

- T9 full manager/installer candidate build, cold/warm startup measurement, long-running resource/GDI checks, DPI/window/tray/shortcut/uninstall walkthrough and real registry apply/restore acceptance.
- Win10 x64 coverage remains external to this Windows 11 host. Real cursor application for the final candidate is intentionally deferred until the protected restore walkthrough is ready.
- T3 external watching/history and the T5 synchronous resource-card cost were the next blockers and are resolved in the following stage.

### Git

- T8 code commit: `739c048` (`feat: register exported cursor packages in library`).

## 2026-09-14 - v2.7 T3/T5 Closure: History, External Reconciliation And Virtual Resources

### Completed

- Added bounded, immutable editor history for role assignments, replacement-pool contents, hotspot overrides and original-source associations. Replacement, unassignment, pool deletion/clear and hotspot edits support icon-button plus `Ctrl+Z`/`Ctrl+Y` undo/redo and continue through the serial save controller.
- Added `QFileSystemWatcher` reconciliation for the scheme root and manifests. It hashes only after a filesystem event, re-registers manifest paths after atomic replacement, updates known internal names incrementally and never polls the full library on a timer.
- Replaced resource-card QWidget construction with `QListView + QAbstractListModel + QStyledItemDelegate`. Metadata streams from one cancellable worker; model mutation and QPixmap creation stay on the GUI thread; only visible rows request the existing bounded composite preview cache.
- Cached applicable and complete scheme indexes as one generation, removed repeated resource-only scans and reused sorted order. The top recent picker is capped at 24 buttons while the hidden compatibility selector and resource model retain every scheme.
- Resize now changes view geometry without rebuilding the library or rewriting schemes. Scroll restoration waits for metadata population after a library refresh.

### Validation

- Full compileall and unittest discovery passed 106 tests in 28.049 seconds.
- Added UI regressions for combined role/pool/hotspot undo/redo, undo after clearing the pool, atomic manifest replacement twice, model/delegate resource cards and external refresh isolation.
- Actual 11-visible-scheme library: resource `render()` returned in 0.47ms; metadata/preview loading GUI heartbeat P95 28.07ms, max 111.63ms; first visible preview completed while offscreen and only visible rows decoded.
- Generated 1,000-scheme test library: scheme index plus initial editor load 1,686.08ms; quick picker 24 buttons; resource render 0.42ms; 1,000 model rows streamed in 1,579.18ms; loading heartbeat P95 18.73ms, max 53.44ms; zero per-card `CursorPreview` widgets.
- Offscreen 1280x800 screenshot `mouse-v27-resource-delegate.png` showed three columns, two complete visible rows, up to 20 real cursor thumbnails per loaded card and placeholders only for pending visible work. Offscreen Chinese glyph boxes remain an environment limitation, not a packaged-font result.

### Pending

- T9 final candidate packaging, installed/portable real-window launch, startup series, tray/shortcut/uninstall walkthrough, Windows cursor apply/restore and release report.
- Win10 x64, 100/125/150/200% real DPI and clean-machine offline export remain external/manual gates. The 1,000-scheme initial index is intentionally complete but still takes about 1.7 seconds; it no longer blocks resource scrolling after the shell is populated.

### Git

- T3/T5 closure commit: `c63bd9d` (`perf: virtualize resources and reconcile editor state`).

## 2026-09-14 - v2.7 T9 Candidate Packaging And Native Acceptance

### Completed

- Set `APP_VERSION` to 2.7.0 and hardened update downloads with streamed size/SHA-256 verification, `.part` staging and atomic replacement.
- Changed the release workflow to create a draft, upload exactly the installer/portable/checksum assets, verify remote names and sizes, then publish without deleting an existing release.
- Built one-file, one-dir ZIP and Inno installer packages from the same candidate. Public checksums use stable English asset names; the local manifest records all Chinese build names.
- Fixed clean first launch treating the loading placeholder as a real scheme. Fixed silent setup launching a GUI and holding process-tree waits open. Added empty install-directory cleanup.
- Added a documented `SetSystemCursor` fallback after real Windows 11 testing showed `SPI_SETCURSORS` returning false with no useful error. The fallback preloads all 17 files before mutation and old missing paths use Windows defaults.
- Made startup diagnostics opt-in and moved them out of the error log. Normal production launches no longer append two false error sections; the benchmark script enables the dedicated diagnostics file explicitly.
- Performed real install/overwrite/uninstall/reinstall, shortcut, Windows uninstall registry, close-to-tray/wake, system cursor apply and restore checks. Twelve real user manifests retained identical hashes across uninstall.

### Validation

- Full compileall passed; unittest discovery passed 113 tests in 23.380 seconds.
- Final runtime checks passed for one-file, one-dir and installed builds.
- Preview startup, 10 runs each: one-dir median 1.635s/P95 1.884s; one-file median 4.029s/P95 4.259s; no timeouts.
- Actual 17-role apply used 17 immutable files; restore matched the original scheme metadata and all role content, leaving `cursor_state_uncertain=false`.
- Final hashes: portable `C614D41A6DBC410DABDBFEA59AAF086D6B06AA7B116BBBDD809DC9ECE14E0C2F`; fast ZIP `C7A0492137AC6D8B81DE4D1B8B4480617DD168554C46D7B3B29EA50268287DB6`; installer `18E90778DDB53B895995B36545AB86B5AAF99DF37427D5245350813A6D52A506`.

### Pending

- Win10 x64 and physical 100/125/150/200% DPI/cross-monitor checks.
- Clean VM export with no system Python, 60-second tray resource trace and a visible installer-wizard screenshot walkthrough.
- GitHub tag/release publication and post-upload English-name download/hash verification. The workflow is prepared but no release was published in this stage.

### Git

- Release safety: `2e95264`.
- First-launch/setup fixes: `f04ead8`, `afebafd`.
- Windows cursor reload fallback: `451f292`.

## 2026-09-14 - v2.7 Cursor Size Hotfix And Rebuild

### Completed

- Fixed live-size requests racing in independent daemon threads. The Scheme page now runs one coalescing worker, serializes with scheme application and guarantees that the latest selected level is the final applied value.
- Removed the registry-only early return, typed the undocumented `SPI_SETCURSORBASESIZE` call explicitly, and synchronized `CursorBaseSize`, Accessibility `CursorSize` and `current_applied.json`.
- Made scheme apply, restore and rollback use the same validated 32-256px/16px-step contract. Invalid manifest sizes are rejected instead of being clamped silently to the maximum.
- Persisted `cursor_size_pixels` from editor saves. Automatic, timer, input and weekday switching now apply the saved size; legacy manifests without a size preserve the current system value.
- Loaded saved size into the editor without changing Windows merely by selecting a scheme. Size edits auto-save only when a real scheme exists.
- Replaced the cursor-focus action's pushpin icon with the existing Fluent asterisk/crosshair icon.
- Kept startup profiling out of the production error log: it now requires `MOUSEPOINTER_STARTUP_DIAGNOSTICS=1` and writes `startup-diagnostics.md`.

### Validation

- Full compileall and unittest discovery passed 117 tests in 18.488 seconds.
- Added regressions for saved-size propagation into automatic apply, legacy no-size behavior, supported-size normalization, editor persistence and latest-request-wins concurrency.
- Actual Windows 11 size round trip passed at 48px/level 2 and 80px/level 4, then restored 64px/level 3. The current-scheme automatic apply path retained 64px instead of jumping to maximum.
- Rebuilt all three release artifacts from commit `0dfdc60`; one-file and one-dir runtime checks passed. Silent installer overwrite exited 0, registered 2.7.0, and the installed executable hash matches the rebuilt one-dir executable.

### Artifacts

- Portable: 94,737,772 bytes; SHA-256 `7C8BD9BB61E715EC7C25CA245D5AB5138CA5BB563FF31629C6DFCFD00D888B39`.
- Fast ZIP: 81,319,879 bytes; SHA-256 `6FC62F1D6F2874F9D463DFCBD3C078CDF32B96CFFBFC7D6FB6E907F333BBE838`.
- Installer: 59,519,142 bytes; SHA-256 `9D8A34AD1E681E96F5928AF39A8DD92EDA52EC4FFB78E54E583BE6DEA7B960AC`.

### Pending

- Win10 x64 and physical multi-DPI/cross-monitor size verification remain external release gates.
- GitHub tag/release publication remains intentionally separate from the local candidate rebuild.

### Git

- Cursor-size and diagnostics fix: `0dfdc60` (`fix: stabilize cursor size updates`).

## 2026-09-15 - v2.7 Native Cursor Handle Size Fix

### Root Cause

- The first cursor-size hotfix synchronized `CursorBaseSize`, Accessibility `CursorSize`, scheme manifests and worker ordering, but it only verified registry/state values. That was insufficient for custom cursor files.
- `SPI_SETCURSORBASESIZE` updated the Windows setting while the current custom cursor handles remained at their previously loaded dimensions. Scheduled applies then called `LoadImageW` with `cx=0, cy=0`, so each CUR/ANI file was installed at its intrinsic size. This caused live updates to appear at the minimum and some scheduled schemes to jump to the maximum.

### Completed

- Added an explicit-size refresh contract to `cursor_core.windows`. Live resize, scheme apply, scheduled apply, restore and rollback now reload all 17 registry cursor files with the requested `LoadImageW` width/height before installing them through `SetSystemCursor`.
- Preserved the existing preload-before-mutation behavior so missing or unreadable role files fail before any system role is replaced.
- Added rollback to live resizing. A refresh failure restores the previous size and handles; a failed rollback records `cursor_state_uncertain=true` and logs the exact failure.
- Kept the no-size compatibility path unchanged for legacy direct callers.

### Validation

- Full compileall passed; unittest discovery passed 120 tests in 22.682 seconds.
- Real Windows handle inspection, not only registry inspection, produced: 32px request -> 32x32 Arrow handle; 48px -> 48x48; 80px -> 80x80; final restore -> 64x64.
- The same `apply_library_scheme` entry used by timer/input/week switching applied `优香 Win7` at its saved 48px and produced a real 48x48 Arrow handle, then restored the original `流萤的鼠标指针` state at 64x64.
- Rebuilt one-file, fast-start ZIP and Inno installer artifacts. One-file, onedir and installed `--runtime-check` all exited 0. Silent overwrite installation exited 0; Windows reports version 2.7.0 and the installed executable hash equals the rebuilt onedir executable hash.

### Artifacts

- Portable: 94,737,382 bytes; SHA-256 `54B02265BE179B3511DE59747CA7E7B9BA96C4C4017A388CF85A528387AF7306`.
- Fast ZIP: 81,318,572 bytes; SHA-256 `871B1C80F199F116DFFF3D975DE2358122F592530C8D786FD1BD5326D7D8A626`.
- Installer: 59,524,124 bytes; SHA-256 `68AE3B874C0F8214B85FAFCD65B4AC8976177924F8E37247058DFB31EF93FDCD`.
- Installed/onedir executable: SHA-256 `8CEE274B92C61C84094EEF9BABF98F65665E0A99B55244D35B21565ABF037970`.

### Pending

- Win10 x64 and physical multi-DPI/cross-monitor verification remain external release gates.
- GitHub tag/release publication remains separate from this local corrected candidate.

### Git

- Native handle sizing fix: `8d8d491` (`fix: resize installed cursors at apply time`).
