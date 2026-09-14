# Project Memory

## v2.7 Direction And Constraints

- On 2026-09-12 the owner requested decisions, bug investigation, architecture and an AI-executable plan only, explicitly without application code changes.
- The current plan is `docs/plans/v2.7-execution-plan.md`, with `v2.7-audit-evidence.md` and `v2.7-acceptance-checklist.md`. Read these before implementing the next editor changes; old bug/architecture plans now link to this entry. The architecture and compatibility notes below describe the existing implementation, not proof of correctness or a prohibition on the explicitly planned changes.
- Read-only audit of the actual custom storage found 12 schemes, 181 ANI files, 145 ANI sequence chunks and 97 rate chunks. Four persisted ANI hotspot overrides disagreed with the first native frame entry. No user resource was modified.
- Confirmed code paths: file-picker replacement skips the old-resource pool logic; ANI conversion ignores hotspot overrides; the live preview uses a fixed 12% offset; exported theme installers apply files but do not register the library; scheme deletion does not invalidate a loaded resource page; autosave rebuilds full directories and previews synchronously.
- The planned direction remains Python/Qt for 2.7: incremental scheme commits, immutable editor snapshots, bounded worker tasks, native hotspot/ANI metadata, explicit click-selected preview, expandable replacement pool, shared library events, independent system-application snapshots, and theme EXE registration. T1 replacement safety and T2 revisioned scheme storage are implemented; later items remain pending.
- Retain the existing bundled Python/PyInstaller export runtime. The proposed shared theme-installer entry/core must also ship as trusted build-source resources, generated from the same commit, so packaged managers can still export offline without a system Python or development checkout.
- The acceptance plan contains 108 numbered cases and measured performance gates. All future 2.7 implementation/acceptance statuses remain pending. WPF is a later measured prototype, not an approved immediate rewrite.

## v2.7 Implementation Progress

- Work began on branch `codex/v2.7-editor-stability`. The planning baseline was committed as `be6de1c`.
- T1 replacement-state implementation is complete in the working branch: `cursor_core.editor_state` owns pure replace/unassign/resource identity operations, and picker/drop/pool paths in `SchemePage` use the same mutation path.
- Replacement validation now rejects damaged resources before state mutation while accepting all 244 current-library resources. Validation sniffs CUR/ANI signatures because one real `.cur` file contains RIFF/ACON ANI data; it also tolerates the exact full-file RIFF size variant present in the library.
- Automated T1 evidence is in `tests/test_editor_state.py`, `tests/test_cursor_metadata.py`, and `docs/validation/v2.7-baseline.md`. The combined suite passed 53 tests; packaged/manual acceptance remains pending.
- T2 revisioned storage is complete in commit `82ca31a`: strict manifest loading, atomic JSON replacement, content-addressed assets/extras/sources, optimistic revision checks, and preservation of unknown manifest fields are now owned by `cursor_core.schemes`.
- The complete automated suite passed 61 tests after T2. A read-only strict load opened all 12 real schemes with 0 errors; legacy manifests remain at revision 0 until their next save.
- T3 foundation is implemented in commit `9272168`: `cursor_core.editor_save` persists immutable requests, `ui_pages.editor_controller` owns per-scheme debounce/merge/revision state and a serial non-daemon writer, and `SchemePage` no longer contains the old synchronous save/distribution path.
- Apply, ZIP export and installer export now use protected save barriers bound to the click-time snapshot. Library changes are signaled to the resource and switch pages; hidden pages become dirty, visible resource refreshes are coalesced and retain scroll position. Exit waits for writes and explicitly handles failed drafts; storage-root changes and deletion are blocked while affected writes are unresolved.
- T3 measured temporary-library evidence: editor mutation returned in 6.97ms and its debounced image save reached revision 2 in 0.606s; offscreen full-window construction took 0.533s. The full suite passed 70 tests.
- T3 editor state is now closed at the product level in commit `c63bd9d`: role/pool/hotspot/source state has bounded undo/redo, external manifest changes are reconciled through `QFileSystemWatcher` across atomic replacement, and storage-generation/save barriers continue to prevent stale tasks from taking over the active editor. The remaining Q17-Q24 items are packaged/manual evidence rather than missing editor mechanisms.
- T4 cursor correctness is implemented in commit `79d9807`: `cursor_core.cursor_codec` strictly parses CUR/ANI, rewrites every CUR resolution and every supported ANI CUR frame hotspot while preserving RIFF chunks, and exposes native hotspot plus seq/rate timing. ICO-frame ANI remains usable but hotspot editing is explicitly disabled.
- `cursor_core.rendering` now declares pointer-width Win32/GDI signatures, checks calls, deselects bitmaps before `GetDIBits`, cleans every handle in `finally`, and reconstructs transparency from black/white renders. The live preview follows native/overridden hotspots without edge clamping and ANI playback uses monotonic seq/rate timing instead of fixed 90ms/36-frame truncation.
- T4 automated suite passed 78 tests. Read-only actual-library evidence: all 182 ANI-signature files parsed and in-memory hotspot rewrites validated across 2,173 frame entries; all 244 resources passed import validation; all 174 mapped cursors rendered nonblank through the new Win32 path. System click-point verification after applying remains a final real-machine acceptance item.
- T5 preview foundation is implemented in commit `f95ca31`: one shared two-worker preview executor, in-flight request coalescing, a 64MiB estimated LRU, generation-checked GUI callbacks and GUI-only QPixmap creation. Large previews, recent-scheme icons and resource cards use it.
- Resource cards now use a `QListView` model/delegate instead of one QWidget tree per scheme. Metadata is streamed by one cancellable worker and previews are requested only for visible indexes, while each visible card retains up to 20 resources and a minimum two-row canvas. The old approximately 477ms synchronous card build is removed: actual-library `render()` returns in 0.47ms and loading heartbeat P95 is 28.1ms; a generated 1,000-scheme library produced 1,000 model rows, 24 recent buttons and zero per-card preview widgets with heartbeat P95 18.7ms.
- T6 layout and selection behavior is implemented in commit `f6766e2`: role hover is visual-only, explicit click/keyboard selection pins the live preview, each row has separate file/hotspot/pool tools, and non-selected edits do not steal the preview.
- The editor now has a persisted vertical splitter and expand/restore state for replacement resources. Below 820 DIP it exposes editor/preview segmented pages while leaving apply/restore and save state in a fixed footer. The same widgets remain in the horizontal splitter, avoiding Qt ownership churn during responsive transitions. The suite passed 83 tests after T6.
- T7 is implemented in commit `20e05e2`: every system application stages content-addressed immutable cursor files in fixed APPDATA, writes a complete 17-role effective mapping, serializes callers with a real cross-process file lock, and publishes `current_applied.json` only after Windows refresh succeeds.
- Cursor backup now captures size and protected copies of external cursor paths. Manual applies advance the restore point; automatic applies preserve it. Failed apply/restore rolls registry values back exactly and records `cursor_state_uncertain=true` if rollback itself fails.
- Scheme deletion from either Scheme or Resource page moves the directory to same-volume `scheme_trash` and offers immediate Undo. Renaming changes the manifest display name and revision but keeps the directory key, so schedules remain valid. All scheme selectors display names while persisting stable keys.
- T8 is implemented in commit `739c048`: ZIP and scheme EXE exports now share a versioned `mousepointer-package.json` payload containing content fingerprints, stable identity, role mapping, hotspots, extras, original-source associations and cursor size.
- Standalone scheme installers register into the configured main resource library before applying through the same T7 Windows service. Reinstalling an intact package is idempotent; a locally modified copy is never mistaken for the original package. Registration is serialized across processes and application failure leaves the registered library copy intact.
- A running manager receives a local authenticated `library_changed` command and refreshes the scheme/resource index without replacing the active editor draft. The Scheme toolbar also exposes an explicit old `%APPDATA%\MouseCursorThemes` import action that counts candidates and skips duplicate content before confirmation.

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
- `cursor_core.package_installer`: versioned package validation, fingerprint checking, idempotent library registration, configured-storage discovery, running-manager notification, and shared apply orchestration for exported scheme EXEs.
- `cursor_core.preview`: transparent-content normalization, background removal, proportional cropping, and canvas fitting for static cursor previews.
- `cursor_core.windows`: Windows cursor application, backup/restore, cursor size, broadcast refresh, file associations, and per-user Installed apps/App Paths registration.
- `cursor_core.switching`: schedule loading, available scheme listing, timer/time/week next-switch text, timer sequence/random picking, and input-state scheme resolution.
- `cursor_core.switching.ScheduleStateCache`: signature-based schedule cache shared by GUI, background, and tray loops to avoid repeated JSON reads.

## UI Boundaries

- `ui_pages.common`: shared UI helpers, `TaskSignal`, `DeferredPage`, and event-driven `SchemeLibraryWatcher`; switch/settings pages are created only when first opened.
- `ui_pages.i18n`: Chinese/English UI text mapping and widget language application helpers.
- `ui_pages.io_helpers`: path opening, file/folder dialog helpers, and UI-facing resource filter wrapper.
- `ui_pages.popup_style`: popup/menu stylesheet and qfluentwidgets combo menu patching.
- `ui_pages.resource_page`: grid-only resource library for import, resource-only scheme browsing, preview, apply, and delete. Cards are globally newest-first, show up to 20 mapped/extra previews, and reflow responsively with adjustable 38-64px previews.
- `ui_pages.scheme_page`: main scheme editor page for icon-only newest-first quick selection, role mapping, import, replacement resources, draggable live preview, cursor size, apply, restore, and the grouped ZIP/EXE/image export tools.
- `ui_pages.scheme_widgets`: shared scheme/resource widgets, preview widgets, hotspot dialog, cursor row, cursor preview window, and cursor preview/chip helpers.
- `ui_pages.settings_page`: scrollable grouped settings page for storage root, startup, tray/taskbar behavior, file associations, language, shortcuts, and a release-notes card with explicit update installation.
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
- Custom schemes export ZIP/EXE payloads with the same manifest, `install.inf`, mapped assets, extras and retained original sources. The EXE contains only the small standard-library installer core and does not depend on an installed manager or development checkout.
- GDI previews currently normalize all-zero alpha, but the 2.7 audit found an earlier correctness issue: `GetDIBits` is called while the bitmap is still selected and its result is unchecked. Correct capture, API signatures and mask/alpha handling must precede any transparency fallback; never conceal a failed read as a valid preview.
- Resource-only imports remain excluded from automatic switching, but they are visible in the Scheme editor so users can assign extras to cursor roles and convert them into applicable schemes.
- Automatic scheme discovery requires at least one existing mapped file. Resource-only, malformed and deleted schedule targets are ignored. Automatic application must not load a different scheme into the editor or overwrite an existing manual restore point.
- Cursor size uses one contract everywhere: 15 levels map to 32-256px in 16px steps. Editor saves persist `cursor_size_pixels`; automatic/time/input/week application uses that value when present and preserves the current system size for legacy manifests without it. Live resize requests are serialized and coalesced so the newest request always wins. Changing `CursorBaseSize`/Accessibility values is not enough for custom CUR/ANI files: every explicit size apply, restore and rollback must reload all 17 registry cursor files with `LoadImageW` using the target `cx/cy`, then install those sized handles with `SetSystemCursor`.
- Scheme directory replacement supports cross-volume staging because portable builds and user storage may live on different drive letters.
- The main navigation is compact by default and expands automatically when the window is maximized or fullscreen.
- The visible scheme selector is a horizontal newest-first quick picker whose buttons use each scheme's `Arrow` (`正常选择`) cursor as the icon and keep names in tooltips only. Keep the hidden `schemeBox` compatibility state because switch/resource/week pages and older callers still use its API.
- On first load, select the newest applicable/editor-visible scheme; after import, select the last imported scheme. Never fall back to the oldest index merely because it is index zero.
- The Scheme editor and live preview use a horizontal splitter in wide layouts. Persist the preview width within 400-640px, default it to 430px, and retain the pane's vertical scrolling so 1024x700 windows do not clip export tools. Below 820 DIP, show an editor/preview segmented selector by hiding one splitter child at a time; do not reparent or rebuild the pages. Apply/restore and save status remain in the page footer.
- Role hover is visual-only and must never decode or change `current_preview`. Explicit click/keyboard selection pins one role. File replacement, hotspot editing and move-to-pool are separate row tools; edits to another role do not steal the selected preview.
- The role list and replacement pool use a vertical splitter. Keep at least 220 DIP for roles when possible, persist normal/expanded pool state, and allow internal scrolling when 800x600 cannot display two full pool rows.
- The switch page uses one mutually exclusive mode selector and renders only the active mode configuration.
- Switch settings auto-save silently; only failures should interrupt the user with an error message.
- Resource-library previews render in queued batches and show all standard 17 Windows roles when present, plus extras up to 20 previews per card. The default 48px size produces four rows; users can adjust it from 38-64px. Do not restore the removed list/grid mode toggle or duplicate restore action.
- `.cur/.ani` preview association and `.inf` import association are independent opt-in settings. Double-clicking an associated INF forwards `--import-inf <path>` to the existing GUI instance or first startup, then imports the INF parent folder through the normal importer.
- Scheme-page create, edit, delete, package import, and folder import commands are icon-only with tooltips. Export commands stay grouped under `导出工具` with a short ZIP/EXE/preview-image explanation.
- The application installer is an Inno Setup package published as `鼠标指针配置生成器_安装程序.exe` locally and `MousePointer_Installer.exe` on GitHub. It LZMA2-compresses the tested onedir build and provides a standard wizard, progress UI, shortcuts, and uninstaller; do not return to cloning the one-file executable as the installer.
- Installation is per-user and does not require elevation. It extracts the fast-start build to `%LOCALAPPDATA%\Programs\MouseCursorPointerManager`, creates both application and uninstall shortcuts on the desktop and Start Menu using Windows known folders, and lets Inno Setup register Installed apps. The application performs association/runtime cleanup through `--prepare-uninstall`; user schemes and settings are preserved by default.
- Only the installed main executable performs the automatic GitHub Release metadata check. The check starts after first paint on a background thread, and failures are logged without delaying or interrupting startup.
- An available update creates a red `!` badge on the Settings navigation item and a Settings-page card containing the tag, Release title/body, release-page link, and explicit download/install action.
- Installed updates must download `MousePointer_Installer.exe`, launch it with Inno Setup silent close/restart parameters, quit the old app, and then overwrite the installation. Portable updates continue to use the existing PowerShell replacement path.
- GitHub Releases must contain both `MousePointer_Installer.exe` and `MousePointer_Portable.exe`; installed builds must never fall back to replacing themselves with the portable asset.
- Static `.cur` previews must crop to visible content, preserve aspect ratio, and remove opaque GDI corner backgrounds before fitting. ANI timing/rendering remains on the existing animation path.
- Closing hides the current GUI into the visible tray by default. It must not quit and spawn a second tray process. Users can explicitly disable tray retention; active automatic rules still retain a background process when the tray is disabled.
- The packaged default should be the onedir fast-start build. Keep the one-file build for transport compatibility because its bootloader extraction roughly doubles startup time.
- System cursor, registry, tray, and auto-start behavior require real Win10/Win11 verification.
- Registry paths for applied schemes must point only to `%APPDATA%\MouseCursorThemeBuilder\applied_cursors\files`, Windows system defaults, or a protected restore copy. Never point them directly at a mutable scheme directory or user source file. `current_applied.json` and `cursor_state_uncertain` are the authoritative success/uncertainty records.
- `.venv` has been restored locally and is ignored by git; use it for full UI-dependent tests.

## Known Gaps

- System `python` lacks most project dependencies, but `.venv` now contains the pinned requirements.
- `main.py` still contains real conversion/rendering, installer-template and system-application orchestration in addition to compatibility exports; the editor also still owns major persistence logic. The file split is not a complete separation of business state from UI.
- Historical measurements reported near-zero idle CPU and roughly 190-210MB working set. This is not a proven minimum or a new 2.7 measurement. Reassess after bounded caches, visible-only previews and task lifecycle changes before concluding a new shell is required.
- Latest v2.6.0 packages verified on Windows 11 x64:
  - One-file portable: 94,611,344 bytes; SHA256 `3CB03A78D8B0668961351FA78DD928F382A24E10154235E01291A4673673E4FB`.
  - Windows installer: 59,397,497 bytes; SHA256 `900B18CD5A8B358B5E052BC299D713A40544E6D64CFE5CC81586CB1299E58094`.
  - Fast-start ZIP: 83,191,641 bytes; SHA256 `ECC5B280F6D2650EFD293337F2939C72843EF1BE1A403C8897F4DD66147BA75E`.
  - The real installer completed per-user installation, registered version 2.6.0 in Installed apps, installed the onedir runtime, and launched the main window. The independent tray entry remained alive until explicitly stopped.
- v2.6.0 is the current public release on GitHub. Tag `v2.6.0` points to `37a02fe`, and release run `34623809873` uploaded `MousePointer_Installer.exe`, `MousePointer_Portable.exe`, and `SHA256SUMS.txt` successfully.
- Python 3.14's bundled `icuuc.dll` exports version-suffixed ICU 78 symbols that are incompatible with Qt6Core's Windows ICU imports. The packager removes `icuuc.dll` and `icudt78.dll` from onedir output, and `scripts/pyi_rth_windows_icu.py` removes them before the PySide6 runtime hook in one-file extraction so Qt uses the compatible Windows system ICU. A successful `--runtime-check` alone cannot detect this class of Qt loading failure, so every release must also open a real main window.
- WPF remains the recommended 3.0 shell experiment if lower memory and native Windows startup become release requirements. Port the UI first and preserve the current storage/manifest contracts; do not rewrite the working core and UI simultaneously.

## 2026-09-14 - v2.7 Candidate Architecture And Release State

- Version 2.7.0 is implemented on `codex/v2.7-editor-stability`. The application remains Python/PySide6; `cursor_core` owns storage, cursor formats, import/export, package installation, preview work and Windows transactions, while `ui_pages` owns Qt presentation/controllers.
- Scheme editing, selected preview and applied system state are independent. Revisioned manifests, immutable editor snapshots, serial saves, bounded undo/redo and filesystem reconciliation prevent stale UI work from overwriting newer data.
- Windows application never points at an editable scheme directory. All 17 roles are staged under content-addressed `applied_cursors`, missing roles use defaults, backups protect external files, and apply/restore use a per-user cross-process lock.
- On this Windows 11 build, `SPI_SETCURSORS` returns false even when every cursor is loadable. The core now preloads all role files and falls back to documented `SetSystemCursor` IDs; stale legacy paths self-heal to Windows defaults.
- `SPI_SETCURSORBASESIZE` is invoked through an explicitly typed Win32 binding. CursorBaseSize, Accessibility CursorSize and `current_applied.json` are updated as one operation under the same cross-process apply lock; apply, restore and rollback all resynchronize the size.
- The Inno installer is the production installation path. Silent install must not start an interactive GUI; normal install keeps the completion-page launch choice. Desktop and Start Menu each contain app and uninstall shortcuts, and uninstall removes only program state while preserving scheme storage.
- Final candidate evidence is in `docs/validation/v2.7-release-report.md`. Win10 and physical multi-DPI checks remain release gates; do not describe them as passed.
