#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop_scheduler;
mod desktop_settings;
mod tray;

use gpui_kit::{
    component::{
        Disableable, Selectable,
        button::Button,
        checkbox::Checkbox,
        input::{Input, InputState},
    },
    *,
};
use mousepointer::cursor_apply::find_role;
use mousepointer::cursor_apply::{
    ApplyOptions, CURSOR_SIZE_STEP, CursorApplyService, CursorStateStore, CursorStoragePaths,
    JsonSettingsStateStore, MAX_CURSOR_SIZE, MIN_CURSOR_SIZE, RestoreOptions, SetSizeOptions,
};
use mousepointer::editor::set_role;
use mousepointer::exporter::{export_scheme_exe, export_zip};
use mousepointer::import_workflow::import_path;
use mousepointer::inf::CURSOR_SCHEME_ORDER;
use mousepointer::library::{SchemeSummary, close_to_tray, configured_library, read_library};
use mousepointer::preview::load_preview;
use mousepointer::scheme_store::{self, DeletedScheme};
use mousepointer::windows::{
    ActiveCursorScheme, MANAGER_WINDOW, acquire_manager_instance, active_cursor_scheme,
    apply_library_scheme, set_start_at_login, show_running_manager, starts_at_login,
};
use smallvec::SmallVec;
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type CursorImage = io::Result<Arc<RenderImage>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DesktopPage {
    Scheme,
    Library,
    Switching,
    Settings,
}

struct LibraryView {
    page: DesktopPage,
    schemes: io::Result<Vec<SchemeSummary>>,
    active: Option<ActiveCursorScheme>,
    selected: Option<OsString>,
    preview: Option<CursorImage>,
    pending_preview: Option<Task<()>>,
    selected_role: Option<String>,
    preview_assets: BTreeMap<String, PathBuf>,
    thumbnails: BTreeMap<String, Arc<RenderImage>>,
    resource_pool: Vec<PathBuf>,
    status: Option<String>,
    applying: bool,
    pending_apply: Option<Task<()>>,
    name_field: Entity<InputState>,
    deleted: Option<DeletedScheme>,
    cancel_import: Option<Arc<AtomicBool>>,
    starts_at_login: bool,
    system_gate: Arc<Mutex<()>>,
    settings: Entity<desktop_settings::SettingsView>,
}

enum SchemeEdit {
    Create(String),
    Rename(SchemeSummary, String),
    Delete(SchemeSummary),
    Undo(DeletedScheme),
    SetRole(SchemeSummary, String, Option<PathBuf>),
}

enum EditResult {
    Saved(String),
    Deleted(DeletedScheme),
    Restored(String),
}

#[derive(Clone, Copy)]
enum ExportKind {
    Gif,
    Zip,
    Installer,
}

impl ExportKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Gif => "gif",
            Self::Zip => "zip",
            Self::Installer => "exe",
        }
    }
}

enum SystemEdit {
    Apply(SchemeSummary),
    Restore,
    Reset,
    Resize(u32),
}

impl SchemeEdit {
    fn run(self) -> Result<EditResult, String> {
        let library = configured_library().map_err(|error| error.to_string())?;
        let timeout = Duration::from_secs(5);
        let scheme_key = |scheme: &SchemeSummary| {
            scheme
                .key
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| "无效方案标识".to_owned())
        };
        let result = match self {
            Self::Create(name) => {
                let stamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|error| error.to_string())?;
                let key = format!("scheme-{}-{}", std::process::id(), stamp.as_nanos());
                scheme_store::create_scheme(&library, &key, &name, CURSOR_SCHEME_ORDER, timeout)
                    .map(|scheme| EditResult::Saved(scheme.key))
            }
            Self::Rename(scheme, name) => scheme_store::rename_scheme_display(
                &library,
                &scheme_key(&scheme)?,
                &name,
                CURSOR_SCHEME_ORDER,
                Some(scheme.revision),
                timeout,
            )
            .map(|scheme| EditResult::Saved(scheme.key)),
            Self::Delete(scheme) => scheme_store::delete_scheme_to_trash(
                &library,
                &scheme_key(&scheme)?,
                CURSOR_SCHEME_ORDER,
                None,
                timeout,
            )
            .map(EditResult::Deleted),
            Self::Undo(deleted) => scheme_store::restore_deleted_scheme(
                &library,
                &deleted.trash_path,
                CURSOR_SCHEME_ORDER,
                timeout,
            )
            .map(|scheme| EditResult::Restored(scheme.key)),
            Self::SetRole(scheme, role, source) => {
                return set_role(
                    &library,
                    &scheme_key(&scheme)?,
                    scheme.revision,
                    &role,
                    source.as_deref(),
                )
                .map(|snapshot| EditResult::Saved(snapshot.key))
                .map_err(|error| error.to_string());
            }
        };
        result.map_err(|error| error.to_string())
    }
}

impl LibraryView {
    fn new(window: &mut Window, cx: &mut Context<Self>, system_gate: Arc<Mutex<()>>) -> Self {
        let uncertain = CursorStoragePaths::default_from_env()
            .ok()
            .and_then(|paths| {
                JsonSettingsStateStore::new(paths.settings_file)
                    .is_cursor_state_uncertain()
                    .ok()
            })
            .unwrap_or(false);
        Self {
            schemes: configured_library().and_then(|path| read_library(&path)),
            active: active_cursor_scheme().ok(),
            selected: None,
            preview: None,
            pending_preview: None,
            selected_role: None,
            preview_assets: BTreeMap::new(),
            resource_pool: Vec::new(),
            status: uncertain.then(|| "Windows 指针状态待确认，可以恢复备份。".to_owned()),
            applying: false,
            pending_apply: None,
            name_field: cx.new(|cx| InputState::new(window, cx).placeholder("方案名称")),
            deleted: None,
            cancel_import: None,
            starts_at_login: starts_at_login().unwrap_or(false),
            page: DesktopPage::Scheme,
            thumbnails: BTreeMap::new(),
            system_gate,
            settings: cx.new(|cx| desktop_settings::SettingsView::new(window, cx)),
        }
    }

    fn reload(&mut self) {
        self.schemes = configured_library().and_then(|path| read_library(&path));
        self.active = active_cursor_scheme().ok();
        self.selected = None;
        self.preview = None;
        self.pending_preview = None;
        self.selected_role = None;
        self.preview_assets.clear();
        self.thumbnails.clear();
        self.resource_pool.clear();
    }

    fn choose_import(&mut self, directory: bool, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.applying = true;
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: !directory,
            prompt: Some("导入鼠标指针方案".into()),
        });
        let executor = cx.background_executor().clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_import = Some(cancel.clone());
        self.pending_apply = Some(cx.spawn(async move |view, cx| {
            let result = match request.await {
                Ok(Ok(Some(paths))) => {
                    executor
                        .spawn(async move { import_selection(paths, &cancel).map(Some) })
                        .await
                }
                Ok(Ok(None)) => Ok(None),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                view.cancel_import = None;
                match result {
                    Ok(Some((message, key))) => {
                        view.reload();
                        if let Some(key) = key {
                            view.select(key.into(), cx);
                        }
                        view.status = Some(message);
                    }
                    Ok(None) => {}
                    Err(error) => view.status = Some(format!("导入失败：{error}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_export(&mut self, scheme: SchemeSummary, kind: ExportKind, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        let Some(key) = scheme.key.to_str().map(str::to_owned) else {
            return;
        };
        let Ok(directory) = std::env::current_dir() else {
            return;
        };
        let suggested = scheme
            .name
            .replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_");
        let extension = kind.extension();
        let request = cx.prompt_for_new_path(&directory, Some(&format!("{suggested}.{extension}")));
        let executor = cx.background_executor().clone();
        self.applying = true;
        self.pending_apply = Some(cx.spawn(async move |view, cx| {
            let result = match request.await {
                Ok(Ok(Some(path))) => executor
                    .spawn(async move {
                        let output = path.with_extension(extension);
                        if output != path && output.exists() {
                            return Err(io::Error::new(
                                io::ErrorKind::AlreadyExists,
                                "目标文件已存在",
                            ));
                        }
                        let library = configured_library()?;
                        if matches!(kind, ExportKind::Gif) {
                            use mousepointer::preview_export::{
                                export_preview_gif, resources_from_files,
                            };
                            let snapshot =
                                scheme_store::load_scheme(&library, &key, CURSOR_SCHEME_ORDER)
                                    .map_err(io::Error::other)?;
                            let resources =
                                resources_from_files(&snapshot.scheme_dir, &snapshot.files);
                            let fonts = std::env::var_os("SystemRoot").map(PathBuf::from);
                            let font = fonts.and_then(|root| {
                                std::fs::read(root.join("Fonts/msyh.ttc"))
                                    .or_else(|_| std::fs::read(root.join("Fonts/segoeui.ttf")))
                                    .ok()
                            });
                            let parent = output.parent().unwrap_or(Path::new("."));
                            let mut staged = tempfile::NamedTempFile::new_in(parent)?;
                            export_preview_gif(
                                staged.as_file_mut(),
                                &snapshot.name,
                                &resources,
                                font.as_deref(),
                            )?;
                            staged.as_file().sync_all()?;
                            staged.persist(&output).map_err(|error| error.error)?;
                        } else if matches!(kind, ExportKind::Installer) {
                            export_scheme_exe(&library, &key, &std::env::current_exe()?, &output)?;
                        } else {
                            export_zip(&library, &key, &output)?;
                        }
                        Ok::<_, io::Error>(output)
                    })
                    .await
                    .map(Some)
                    .map_err(|error| error.to_string()),
                Ok(Ok(None)) => Ok(None),
                Ok(Err(error)) => Err(error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                match result {
                    Ok(Some(path)) => view.status = Some(format!("已导出：{}", path.display())),
                    Ok(None) => {}
                    Err(error) => view.status = Some(format!("导出失败：{error}")),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn edit(&mut self, edit: SchemeEdit, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.applying = true;
        let work = cx.background_spawn(async move { edit.run() });
        self.pending_apply = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                view.status = Some(match result {
                    Ok(EditResult::Saved(key)) => {
                        let role = (view.selected.as_ref().and_then(|key| key.to_str())
                            == Some(&key))
                        .then(|| view.selected_role.clone())
                        .flatten();
                        view.reload();
                        view.select_with_role(key.into(), role, cx);
                        "已保存方案".into()
                    }
                    Ok(EditResult::Deleted(deleted)) => {
                        view.reload();
                        view.deleted = Some(deleted);
                        "已移到回收区".into()
                    }
                    Ok(EditResult::Restored(key)) => {
                        view.reload();
                        view.deleted = None;
                        view.selected = Some(key.into());
                        "已撤销删除".into()
                    }
                    Err(error) => format!("方案操作失败：{error}"),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select(&mut self, key: OsString, cx: &mut Context<Self>) {
        self.select_with_role(key, None, cx);
    }

    fn select_with_role(
        &mut self,
        key: OsString,
        preferred: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.settings.update(cx, |settings, cx| {
            settings.select_key(key.to_str().map(str::to_owned), cx);
        });
        self.selected = Some(key.clone());
        self.preview = None;
        self.selected_role = None;
        self.preview_assets.clear();
        self.resource_pool.clear();
        let load = cx.background_spawn(async move {
            let key = key
                .to_str()
                .ok_or_else(|| io::Error::other("无效方案标识"))?;
            let snapshot =
                scheme_store::load_scheme(&configured_library()?, key, CURSOR_SCHEME_ORDER)
                    .map_err(io::Error::other)?;
            let thumbnails = snapshot
                .files
                .iter()
                .filter_map(|(role, path)| {
                    render_cursor(&snapshot.scheme_dir.join(path), 1)
                        .ok()
                        .map(|image| (role.clone(), image))
                })
                .collect();
            Ok::<_, io::Error>((snapshot, thumbnails))
        });
        self.pending_preview = Some(cx.spawn(async move |entity, cx| {
            let result = load.await;
            let next = entity.update(cx, |view, cx| {
                match result {
                    Ok((snapshot, thumbnails)) => {
                        view.thumbnails = thumbnails;
                        view.preview_assets = snapshot
                            .files
                            .iter()
                            .map(|(role, relative)| {
                                (role.clone(), snapshot.scheme_dir.join(relative))
                            })
                            .collect();
                        view.resource_pool = snapshot
                            .extras
                            .iter()
                            .map(|relative| snapshot.scheme_dir.join(relative))
                            .collect();
                        let role = preferred
                            .or_else(|| {
                                CURSOR_SCHEME_ORDER
                                    .iter()
                                    .find(|role| view.preview_assets.contains_key(**role))
                                    .map(|role| (*role).to_owned())
                            })
                            .unwrap_or_else(|| "Arrow".to_owned());
                        let path = view.preview_assets.get(&role).cloned();
                        view.selected_role = Some(role);
                        if let Some(path) = path {
                            return Some(cx.background_spawn(async move { render_preview(&path) }));
                        }
                    }
                    Err(error) => view.preview = Some(Err(error)),
                }
                cx.notify();
                None
            });
            if let Ok(Some(decode)) = next {
                let result = decode.await;
                let _ = entity.update(cx, |view, cx| {
                    view.preview = Some(result);
                    cx.notify();
                });
            }
        }));
        cx.notify();
    }

    fn preview_role(&mut self, role: String, cx: &mut Context<Self>) {
        if self.selected_role.as_ref() == Some(&role) {
            return;
        }
        let path = self.preview_assets.get(&role).cloned();
        self.selected_role = Some(role);
        self.preview = None;
        self.pending_preview = None;
        let Some(path) = path else {
            cx.notify();
            return;
        };
        let decode = cx.background_spawn(async move { render_preview(&path) });
        self.pending_preview = Some(cx.spawn(async move |view, cx| {
            let result = decode.await;
            let _ = view.update(cx, |view, cx| {
                view.preview = Some(result);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_role_file(&mut self, scheme: SchemeSummary, role: String, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.applying = true;
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择指针或者图片".into()),
        });
        cx.spawn(async move |view, cx| {
            let result = request.await;
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            view.edit(SchemeEdit::SetRole(scheme, role, Some(path)), cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => view.status = Some(format!("无法选择文件：{error}")),
                    Err(error) => view.status = Some(format!("无法选择文件：{error}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn change_system_scheme(&mut self, edit: SystemEdit, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.applying = true;
        self.status = Some("正在更新 Windows 指针方案…".into());
        let system_gate = self.system_gate.clone();
        let work = cx.background_spawn(async move {
            let _guard = system_gate.lock().map_err(|error| error.to_string())?;
            if let SystemEdit::Apply(scheme) = edit {
                let key = scheme
                    .key
                    .to_str()
                    .ok_or_else(|| "无效方案标识".to_owned())?;
                let library = configured_library().map_err(|error| error.to_string())?;
                apply_library_scheme(&library, key, true)?;
                return Ok("已应用鼠标指针方案");
            }
            let paths =
                CursorStoragePaths::default_from_env().map_err(|error| error.to_string())?;
            let service = CursorApplyService::new_win32(paths);
            match edit {
                SystemEdit::Apply(_) => unreachable!(),
                SystemEdit::Restore => {
                    service
                        .restore_cursor_backup(RestoreOptions::default())
                        .map_err(|error| error.to_string())?;
                    Ok("已恢复鼠标指针备份")
                }
                SystemEdit::Reset => {
                    service
                        .reset_to_default_cursor_scheme(ApplyOptions::default().lock_timeout)
                        .map_err(|error| error.to_string())?;
                    Ok("已重置为 Windows 默认指针")
                }
                SystemEdit::Resize(pixels) => {
                    let token = service
                        .cursor_scheme_token()
                        .map_err(|error| error.to_string())?;
                    let updated = service
                        .set_system_cursor_size(
                            pixels,
                            SetSizeOptions {
                                expected_token: Some(&token),
                                ..Default::default()
                            },
                        )
                        .map_err(|error| error.to_string())?;
                    if !updated {
                        return Err("当前指针方案已改变，请重新调整大小".to_owned());
                    }
                    Ok("已调整指针大小")
                }
            }
        });
        self.pending_apply = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                view.status = Some(match result {
                    Ok(message) => message.to_owned(),
                    Err(error) => format!("更新失败：{error}"),
                });
                view.active = active_cursor_scheme().ok();
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for LibraryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.schemes {
            Ok(schemes) if schemes.is_empty() => vec![div().child("暂无鼠标指针方案")],
            Ok(schemes) => schemes
                .iter()
                .enumerate()
                .map(|(index, scheme)| {
                    let detail = if scheme.resource_only {
                        "仅资源".to_owned()
                    } else {
                        format!("{} 个鼠标状态", scheme.assigned_roles)
                    };
                    let key = scheme.key.clone();
                    let selected = self.selected.as_ref() == Some(&key);
                    let mut row = div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_4()
                        .child(
                            Button::new(("scheme", index))
                                .selected(selected)
                                .label(scheme.name.clone())
                                .on_click(
                                    cx.listener(move |view, _, _, cx| view.select(key.clone(), cx)),
                                ),
                        )
                        .child(detail);
                    if selected && !scheme.resource_only {
                        let scheme = scheme.clone();
                        row = row.child(
                            Button::new(("apply", index))
                                .label("应用")
                                .disabled(self.applying)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.change_system_scheme(
                                        SystemEdit::Apply(scheme.clone()),
                                        cx,
                                    );
                                })),
                        );
                    }
                    row
                })
                .collect(),
            Err(error) => vec![div().child(format!("读取方案失败：{error}"))],
        };
        let selected = self.schemes.as_ref().ok().and_then(|schemes| {
            schemes
                .iter()
                .find(|scheme| Some(&scheme.key) == self.selected.as_ref())
                .cloned()
        });
        let mut editor = div()
            .flex()
            .items_center()
            .gap_2()
            .child(Input::new(&self.name_field))
            .child(
                Button::new("create")
                    .label("新建")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| {
                        let name = view.name_field.read(cx).value().to_string();
                        view.edit(SchemeEdit::Create(name), cx);
                    })),
            );
        if let Some(scheme) = selected.clone() {
            let for_rename = scheme.clone();
            let for_export = scheme.clone();
            let for_gif = scheme.clone();
            let for_installer = scheme.clone();
            if let Some(role) = self.selected_role.clone() {
                let for_replace = scheme.clone();
                let for_remove = scheme.clone();
                let remove_role = role.clone();
                editor = editor
                    .child(
                        Button::new("set-role")
                            .label("替换指针")
                            .disabled(self.applying)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.choose_role_file(for_replace.clone(), role.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("remove-role")
                            .label("清除角色")
                            .disabled(
                                self.applying || !self.preview_assets.contains_key(&remove_role),
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.edit(
                                    SchemeEdit::SetRole(
                                        for_remove.clone(),
                                        remove_role.clone(),
                                        None,
                                    ),
                                    cx,
                                );
                            })),
                    );
            }
            editor = editor
                .child(
                    Button::new("export-zip")
                        .label("导出 ZIP")
                        .disabled(self.applying || scheme.resource_only)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.choose_export(for_export.clone(), ExportKind::Zip, cx);
                        })),
                )
                .child(
                    Button::new("export-gif")
                        .label("导出 GIF")
                        .disabled(self.applying || scheme.resource_only)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.choose_export(for_gif.clone(), ExportKind::Gif, cx)
                        })),
                )
                .child(
                    Button::new("export-scheme-exe")
                        .label("生成方案安装包")
                        .disabled(self.applying || scheme.resource_only)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.choose_export(for_installer.clone(), ExportKind::Installer, cx);
                        })),
                )
                .child(
                    Button::new("rename")
                        .label("重命名")
                        .disabled(self.applying)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            let name = view.name_field.read(cx).value().to_string();
                            view.edit(SchemeEdit::Rename(for_rename.clone(), name), cx);
                        })),
                )
                .child(
                    Button::new("delete")
                        .label("移到回收区")
                        .disabled(self.applying)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.edit(SchemeEdit::Delete(scheme.clone()), cx);
                        })),
                );
        }
        if let Some(deleted) = self.deleted.clone() {
            editor = editor.child(
                Button::new("undo")
                    .label("撤销删除")
                    .disabled(self.applying)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.edit(SchemeEdit::Undo(deleted.clone()), cx);
                    })),
            );
        }
        editor = editor
            .child(
                Button::new("import-files")
                    .label("导入文件")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_import(false, cx))),
            )
            .child(
                Button::new("import-folder")
                    .label("导入文件夹")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_import(true, cx))),
            );
        if let Some(cancel) = self.cancel_import.clone() {
            editor = editor.child(
                Button::new("cancel-import")
                    .label("取消导入")
                    .on_click(move |_, _, _| cancel.store(true, Ordering::Relaxed)),
            );
        }
        let nav = div()
            .bg(rgb(0xeef2f8))
            .w(px(108.0))
            .flex_shrink_0()
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .children(
                [
                    (DesktopPage::Scheme, "鼠标方案"),
                    (DesktopPage::Library, "资源库"),
                    (DesktopPage::Switching, "方案切换"),
                    (DesktopPage::Settings, "设置"),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (page, label))| {
                    let entry = div()
                        .border_l_2()
                        .border_color(rgb(if self.page == page {
                            0x4c87f8
                        } else {
                            0xeef2f8
                        }))
                        .child(
                            Button::new(("navigation", index))
                                .label(label)
                                .selected(self.page == page)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.page = page;
                                    cx.notify();
                                })),
                        );
                    if page == DesktopPage::Settings {
                        entry.mt_auto()
                    } else {
                        entry
                    }
                }),
            );
        let shell = div()
            .size_full()
            .flex()
            .bg(rgb(0xf4f7fa))
            .text_color(rgb(0x171b22))
            .child(nav);
        let page = div()
            .id("desktop-page")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_3();
        let title = |label| div().text_xl().font_weight(FontWeight::BOLD).child(label);
        let card = || {
            div()
                .bg(rgb(0xfcfdfe))
                .border_1()
                .border_color(rgb(0xe5eaf1))
                .rounded_md()
                .p_3()
        };
        let scheme_page = self.page == DesktopPage::Scheme;
        if self.page == DesktopPage::Switching {
            return shell.child(
                page.child(title("方案切换"))
                    .child(card().child(self.settings.clone())),
            );
        }
        let system_actions = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("restore-preview")
                    .label("恢复")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.change_system_scheme(SystemEdit::Restore, cx)
                    })),
            )
            .children(
                selected
                    .as_ref()
                    .filter(|scheme| !scheme.resource_only)
                    .map(|scheme| {
                        let scheme = scheme.clone();
                        Button::new("apply-preview")
                            .label("应用")
                            .disabled(self.applying)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.change_system_scheme(SystemEdit::Apply(scheme.clone()), cx)
                            }))
                    }),
            );
        let body = div()
            .id("scheme-library")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(title(if scheme_page {
                        "鼠标方案"
                    } else if self.page == DesktopPage::Library {
                        "资源库"
                    } else {
                        "设置"
                    }))
                    .child(
                        Button::new("restore")
                            .label("恢复备份")
                            .disabled(self.applying)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.change_system_scheme(SystemEdit::Restore, cx)
                            })),
                    )
                    .child(
                        Button::new("reset")
                            .label("Windows 默认")
                            .disabled(self.applying)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.change_system_scheme(SystemEdit::Reset, cx)
                            })),
                    )
                    .child(
                        Button::new("refresh")
                            .label("刷新")
                            .disabled(self.applying)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.reload();
                                cx.notify();
                            })),
                    ),
            )
            .children(
                scheme_page.then(|| div().text_sm().child("选择、导入、预览并应用鼠标指针方案")),
            )
            .children((self.page != DesktopPage::Settings).then(|| editor.flex_wrap()))
            .children(scheme_page.then(|| {
                card()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child("选择鼠标方案")
                    .child(
                        div().flex().flex_wrap().gap_2().children(
                            self.schemes
                                .iter()
                                .flatten()
                                .enumerate()
                                .map(|(index, scheme)| {
                                    let key = scheme.key.clone();
                                    Button::new(("scheme-picker", index))
                                        .label(scheme.name.clone())
                                        .selected(self.selected.as_ref() == Some(&key))
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.select(key.clone(), cx)
                                        }))
                                }),
                        ),
                    )
            }))
            .children((self.page == DesktopPage::Library).then(|| {
                Button::new("online-library")
                    .label("打开在线资源库")
                    .on_click(|_, _, cx| {
                        cx.open_url("https://yuanyue1234.github.io/MousePointer/resources/")
                    })
            }))
            .children((self.page == DesktopPage::Settings).then(|| {
                Checkbox::new("starts-at-login")
                    .label("登录 Windows 时后台启动")
                    .checked(self.starts_at_login)
                    .on_change(cx.listener(|view, enabled: &bool, _, cx| {
                        match set_start_at_login(*enabled) {
                            Ok(()) => view.starts_at_login = *enabled,
                            Err(error) => view.status = Some(format!("无法更新自启动：{error}")),
                        }
                        cx.notify();
                    }))
            }))
            .children(
                self.status
                    .as_ref()
                    .map(|status| div().child(status.clone())),
            )
            .children(
                self.active
                    .as_ref()
                    .and_then(|active| active.name.as_deref())
                    .map(|name| div().child(format!("Windows 当前方案：{name}"))),
            )
            .children(
                self.active
                    .as_ref()
                    .and_then(|active| active.base_size)
                    .map(|size| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("smaller")
                                    .label("−")
                                    .disabled(self.applying || size <= MIN_CURSOR_SIZE)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.change_system_scheme(
                                            SystemEdit::Resize(
                                                size.saturating_sub(CURSOR_SIZE_STEP),
                                            ),
                                            cx,
                                        );
                                    })),
                            )
                            .child(format!("指针大小 {size}"))
                            .child(
                                Button::new("larger")
                                    .label("+")
                                    .disabled(self.applying || size >= MAX_CURSOR_SIZE)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.change_system_scheme(
                                            SystemEdit::Resize(
                                                size.saturating_add(CURSOR_SIZE_STEP),
                                            ),
                                            cx,
                                        );
                                    })),
                            )
                    }),
            )
            .children(
                selected
                    .zip(self.selected_role.clone())
                    .filter(|_| !self.resource_pool.is_empty())
                    .map(|(scheme, role)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(div().text_lg().child("素材池"))
                            .child(div().flex().flex_wrap().gap_2().children(
                                self.resource_pool.iter().enumerate().map(|(index, path)| {
                                    let scheme = scheme.clone();
                                    let role = role.clone();
                                    let path = path.clone();
                                    let label =
                                        path.file_name().unwrap_or_default().to_string_lossy();
                                    let label: String = label.chars().take(12).collect();
                                    Button::new(("pool", index))
                                        .label(label)
                                        .tooltip("用作当前鼠标角色")
                                        .disabled(self.applying)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.edit(
                                                SchemeEdit::SetRole(
                                                    scheme.clone(),
                                                    role.clone(),
                                                    Some(path.clone()),
                                                ),
                                                cx,
                                            );
                                        }))
                                }),
                            ))
                    }),
            )
            .child(
                div().grid().grid_cols(2).gap_3().children(
                    CURSOR_SCHEME_ORDER
                        .iter()
                        .enumerate()
                        .filter_map(|(index, role)| {
                            if !scheme_page || self.selected.is_none() {
                                return None;
                            }
                            let name = (*role).to_owned();
                            let label = find_role(role).map_or(*role, |role| role.label);
                            Some(
                                card()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .children(
                                        self.thumbnails
                                            .get(*role)
                                            .map(|image| img(image.clone()).size(px(44.0))),
                                    )
                                    .child(
                                        Button::new(("role", index))
                                            .label(label)
                                            .selected(self.selected_role.as_deref() == Some(*role))
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.preview_role(name.clone(), cx)
                                            })),
                                    ),
                            )
                        }),
                ),
            )
            .children((self.page == DesktopPage::Library).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(content.into_iter().map(|row| card().child(row)))
            }));
        let preview = scheme_page.then(|| {
            card()
                .w(px(410.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap_3()
                .child(title("实时预览"))
                .child(div().text_sm().child("选择左侧鼠标状态以查看预览"))
                .child(
                    div()
                        .h(px(310.0))
                        .bg(rgb(0xf4f8fc))
                        .border_1()
                        .border_color(rgb(0xdce9fa))
                        .rounded_md()
                        .flex()
                        .justify_center()
                        .items_center()
                        .children(self.preview.as_ref().map(preview_content)),
                )
                .children(
                    self.selected_role
                        .as_deref()
                        .and_then(find_role)
                        .map(|role| div().child(role.label)),
                )
                .child(system_actions)
        });
        shell.child(
            page.child(
                div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(div().flex_1().min_w_0().child(body))
                    .children(preview),
            ),
        )
    }
}

fn import_selection(
    paths: Vec<PathBuf>,
    cancel: &AtomicBool,
) -> Result<(String, Option<String>), String> {
    let library = configured_library().map_err(|error| error.to_string())?;
    let mut imported = 0;
    let mut messages = Vec::new();
    let mut selected = None;
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            messages.push("已取消剩余导入".to_owned());
            break;
        }
        match import_path(&library, &path, cancel) {
            Ok(schemes) => {
                imported += schemes.len();
                selected = schemes.last().map(|scheme| scheme.key.clone());
            }
            Err(error) => messages.push(format!("{}：{error}", path.display())),
        }
    }
    messages.insert(0, format!("已导入 {imported} 个方案"));
    Ok((messages.join("\n"), selected))
}

fn render_preview(path: &Path) -> CursorImage {
    render_cursor(path, usize::MAX)
}

fn render_cursor(path: &Path, frame_limit: usize) -> CursorImage {
    let frames: SmallVec<[_; 1]> = load_preview(path)?
        .into_iter()
        .take(frame_limit)
        .map(|frame| {
            let delay = frame.delay();
            let mut buffer = frame.into_buffer();
            for pixel in buffer.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            image::Frame::from_parts(buffer, 0, 0, delay)
        })
        .collect();
    Ok(Arc::new(RenderImage::new(frames)))
}

fn preview_content(preview: &CursorImage) -> Div {
    match preview {
        Ok(image) => div()
            .flex()
            .justify_center()
            .child(img(image.clone()).size(px(128.0))),
        Err(error) => div().child(format!("预览失败：{error}")),
    }
}

struct PreviewView(CursorImage);

impl Render for PreviewView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(preview_content(&self.0))
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let action = args.next();
    if action.is_none()
        && let Ok(exe) = std::env::current_exe()
    {
        match mousepointer::packages::contains_embedded_package(&exe) {
            Ok(true) => {
                if let Err(error) = install_embedded_scheme(&exe) {
                    mousepointer::windows::show_scheme_install_result(&error, true);
                }
                return;
            }
            Ok(false) => {}
            Err(error) => {
                mousepointer::windows::show_scheme_install_result(&error.to_string(), true);
                return;
            }
        }
    }
    if action.as_deref() == Some(OsStr::new("--prepare-uninstall")) {
        if let Err(error) = desktop_settings::prepare_uninstall() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    if action.as_deref() == Some(OsStr::new("--preview-cursor")) {
        let preview = args
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "缺少指针路径"))
            .and_then(|path| render_preview(&path));
        gpui_kit::application().run(move |cx| {
            cx.open_window(window_options("鼠标指针预览", true), |_, cx| {
                cx.new(|_| PreviewView(preview))
            })
            .detach_and_log_err(cx);
        });
        return;
    }
    let background =
        matches!(action.as_deref(), Some(action) if action == "--background" || action == "--tray");
    let import_status = if action.as_deref() == Some(OsStr::new("--import-inf")) {
        let path = args.next().map(PathBuf::from);
        Some(match path {
            Some(path) => import_selection(vec![path], &AtomicBool::new(false))
                .map(|(message, _)| message)
                .unwrap_or_else(|error| error),
            None => "缺少 INF 文件路径".to_owned(),
        })
    } else {
        None
    };
    let _instance = match acquire_manager_instance() {
        Ok(Some(instance)) => instance,
        Ok(None) => {
            if !background {
                show_running_manager();
            }
            return;
        }
        Err(error) => {
            eprintln!("无法建立单实例保护：{error}");
            return;
        }
    };
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        let tray = if background || close_to_tray() {
            match tray::Tray::create() {
                Ok(tray) => Some(tray),
                Err(error) => {
                    eprintln!("创建系统托盘失败：{error}");
                    None
                }
            }
        } else {
            None
        };
        let can_hide = tray.is_some();
        let system_gate = Arc::new(Mutex::new(()));
        let view_gate = system_gate.clone();
        let window = gpui_kit::open_window(
            window_options(MANAGER_WINDOW, !background || !can_hide),
            cx,
            move |window, cx| {
                if can_hide {
                    window
                        .on_window_should_close(cx, |window, _| !tray::set_visible(window, false));
                }
                cx.new(|cx| {
                    let mut view = LibraryView::new(window, cx, view_gate);
                    view.status = import_status;
                    view
                })
            },
        );
        cx.spawn(async move |cx| {
            if let Ok((window, view)) = window.await {
                cx.update(|cx| {
                    desktop_scheduler::run(cx, view.downgrade(), system_gate, background);
                    if let Some(tray) = tray {
                        tray.run(window, cx);
                    }
                });
            } else {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

fn install_embedded_scheme(exe: &Path) -> Result<(), String> {
    use mousepointer::{package_installer, packages, windows};
    let payload =
        packages::unpack(exe, &AtomicBool::new(false)).map_err(|error| error.to_string())?;
    let manifest = package_installer::load_cursor_package(payload.path())
        .map_err(|error| error.to_string())?;
    let name = manifest
        .get("name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("鼠标指针");
    if !windows::confirm_scheme_install(&format!("安装并应用「{name}」？")) {
        return Ok(());
    }
    let library = configured_library().map_err(|error| error.to_string())?;
    let installed =
        package_installer::register_cursor_package(payload.path(), &library, CURSOR_SCHEME_ORDER)
            .map_err(|error| error.to_string())?;
    apply_library_scheme(&library, &installed.snapshot.key, true)
        .map_err(|error| format!("方案已保存，但 Windows 应用失败：{error}"))?;
    windows::show_scheme_install_result(
        &format!("已安装并应用「{}」", installed.snapshot.name),
        false,
    );
    Ok(())
}

fn window_options(title: &'static str, show: bool) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        show,
        focus: show,
        ..Default::default()
    }
}
