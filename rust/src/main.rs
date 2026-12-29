#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop_scheduler;
mod desktop_settings;
mod desktop_view;
mod resource_view;
mod tray;
mod trial_cursor;

use gpui_kit::{
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use mousepointer::cursor_apply::find_role;
use mousepointer::cursor_apply::{
    ApplyOptions, CURSOR_SIZE_STEP, CursorApplyService, CursorStateStore, CursorStoragePaths,
    JsonSettingsStateStore, MAX_CURSOR_SIZE, MIN_CURSOR_SIZE, RestoreOptions, SetSizeOptions,
    cursor_size_level,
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

#[derive(Default)]
struct RoleSelection {
    selected: Option<String>,
    hovered: Option<&'static str>,
}

enum RoleEvent {
    Enter,
    Leave,
    Select,
}

impl RoleSelection {
    fn preview(&self) -> Option<&str> {
        self.hovered.or(self.selected.as_deref())
    }

    fn update(&mut self, role: &'static str, event: RoleEvent) {
        match event {
            RoleEvent::Select => {
                self.selected = Some(role.into());
                self.hovered = None;
            }
            RoleEvent::Enter => self.hovered = Some(role),
            RoleEvent::Leave if self.hovered == Some(role) => self.hovered = None,
            RoleEvent::Leave => {}
        }
    }
}

#[cfg(test)]
mod role_tests {
    use super::{CURSOR_SCHEME_ORDER, RoleEvent, RoleSelection};
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn passing_over_rows_never_redirects_replacement(
            actions in prop::collection::vec((0..CURSOR_SCHEME_ORDER.len(), 0..3u8), 0..128)
        ) {
            let mut roles = RoleSelection::default();
            let mut last_click = None;
            for (i, action) in actions {
                let role = CURSOR_SCHEME_ORDER[i];
                let event = match action {
                    0 => { last_click = Some(role); RoleEvent::Select },
                    1 => RoleEvent::Enter,
                    _ => RoleEvent::Leave,
                };
                roles.update(role, event);
                prop_assert_eq!(roles.selected.as_deref(), last_click);
                if action != 2 { prop_assert_eq!(roles.preview(), Some(role)); }
            }
            for role in CURSOR_SCHEME_ORDER { roles.update(role, RoleEvent::Leave); }
            prop_assert_eq!(roles.preview(), last_click);
        }
    }
}

struct LibraryView {
    page: DesktopPage,
    resources: resource_view::ResourceState,
    expanded: bool,
    naming: Option<bool>,
    live_size: bool,
    // One global adjustment, independent of the selected scheme. None follows Windows.
    pending_size: Option<u32>,
    trial: Option<trial_cursor::TrialCursor>,
    switching: Entity<desktop_settings::SwitchingView>,
    schemes: io::Result<Vec<SchemeSummary>>,
    active: Option<ActiveCursorScheme>,
    selected: Option<OsString>,
    preview: Option<CursorImage>,
    pending_preview: Option<Task<()>>,
    roles: RoleSelection,
    preview_assets: BTreeMap<String, PathBuf>,
    hotspots: BTreeMap<String, (f64, f64)>,
    thumbnails: BTreeMap<String, Arc<RenderImage>>,
    pool_images: BTreeMap<PathBuf, Arc<RenderImage>>,
    resource_pool: Vec<PathBuf>,
    status: Option<String>,
    applying: bool,
    pending_apply: Option<Task<()>>,
    name_field: Entity<InputState>,
    deleted: Option<DeletedScheme>,
    cancel_import: Option<Arc<AtomicBool>>,
    starts_at_login: bool,
    live_revision: Arc<std::sync::atomic::AtomicU64>,
    system_gate: Arc<Mutex<()>>,
    settings: Entity<desktop_settings::SettingsView>,
}

enum SchemeEdit {
    Create(String),
    Pool(SchemeSummary, Vec<PathBuf>, bool),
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
}

struct HotspotView {
    image: Arc<RenderImage>,
    bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    dimensions: (u32, u32),
    initial: (f64, f64),
    dragging: bool,
    parent: WeakEntity<LibraryView>,
    scheme: SchemeSummary,
    role: String,
    x: Entity<InputState>,
    y: Entity<InputState>,
    error: Option<String>,
}

impl HotspotView {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        parent: WeakEntity<LibraryView>,
        scheme: SchemeSummary,
        role: String,
        ratio: (f64, f64),
        mut pixels: image::RgbaImage,
    ) -> Self {
        let dimensions = pixels.dimensions();
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let image = Arc::new(RenderImage::new(SmallVec::from_buf([image::Frame::new(
            pixels,
        )])));
        let mut input = |value: f64| {
            let field =
                cx.new(|cx| InputState::new(window, cx).default_value(format!("{value:.6}")));
            cx.subscribe(&field, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.error = None;
                    cx.notify();
                }
            })
            .detach();
            field
        };
        Self {
            image,
            dimensions,
            initial: ratio,
            dragging: false,
            bounds: Default::default(),
            parent,
            scheme,
            role,
            x: input(ratio.0),
            y: input(ratio.1),
            error: None,
        }
    }

    fn set_point(&mut self, point: (f64, f64), window: &mut Window, cx: &mut Context<Self>) {
        for (field, value) in [(&self.x, point.0), (&self.y, point.1)] {
            let text = format!("{value:.6}");
            if field.read(cx).value().as_str() != text.as_str() {
                field.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        self.error = None;
        cx.notify();
    }

    fn point_at(&mut self, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.bounds.get();
        let offset = pos - bounds.origin;
        let (w, h) = self.dimensions;
        self.set_point(
            (
                hotspot_axis(offset.x / bounds.size.width, w),
                hotspot_axis(offset.y / bounds.size.height, h),
            ),
            window,
            cx,
        );
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parse = |field: &Entity<InputState>, cx: &App| {
            field.read(cx).value().trim().parse::<f64>().ok()
        };
        let Some(x) = parse(&self.x, cx) else {
            self.error = Some("X 必须是 0 到 1 之间的小数".into());
            cx.notify();
            return;
        };
        let Some(y) = parse(&self.y, cx) else {
            self.error = Some("Y 必须是 0 到 1 之间的小数".into());
            cx.notify();
            return;
        };
        if !x.is_finite()
            || !y.is_finite()
            || !(0.0..=1.0).contains(&x)
            || !(0.0..=1.0).contains(&y)
        {
            self.error = Some("X/Y 必须在 0 到 1 之间".into());
            cx.notify();
            return;
        }
        let parent = self.parent.clone();
        let scheme = self.scheme.clone();
        let role = self.role.clone();
        let work_role = role.clone();
        let work = cx.background_spawn(async move {
            let library = configured_library().map_err(|error| error.to_string())?;
            mousepointer::editor::set_hotspot(
                &library,
                &scheme.key.to_string_lossy(),
                scheme.revision,
                &work_role,
                (x, y),
            )
            .map_err(|error| error.to_string())
        });
        window.close_dialog(cx);
        let _ = parent.update(cx, |view, cx| {
            view.applying = true;
            cx.notify();
        });
        cx.spawn(async move |_, cx| {
            let result = work.await;
            let _ = parent.update(cx, |view, cx| {
                view.applying = false;
                match result {
                    Ok(snapshot) => {
                        let key = snapshot.key.clone();
                        view.reload();
                        view.select_with_role(key.into(), Some(role.clone()), cx);
                        view.status = Some(format!("已保存{}焦点：X {:.3} / Y {:.3}", role, x, y));
                    }
                    Err(error) => view.status = Some(format!("设置鼠标焦点失败：{error}")),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

// CUR stores integer pixel indices, including both endpoints.
fn hotspot_axis(fraction: f32, pixels: u32) -> f64 {
    let last = pixels.saturating_sub(1) as f64;
    (f64::from(fraction) * f64::from(pixels))
        .floor()
        .clamp(0., last)
        / last.max(1.)
}

impl Render for HotspotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let side = (viewport.height - px(302.))
            .min(viewport.width - px(112.))
            .clamp(px(120.), px(320.));
        let (w, h) = self.dimensions;
        let scale = side / w.max(h) as f32;
        let coord = |field: &Entity<InputState>, count: u32| {
            let ratio = field
                .read(cx)
                .value()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .unwrap_or(0.)
                .clamp(0., 1.);
            scale * ((ratio * f64::from(count - 1)).round() as f32 + 0.5)
        };
        let (x, y) = (coord(&self.x, w), coord(&self.y, h));
        let bounds = self.bounds.clone();
        let owner = cx.entity().downgrade();
        let image = div()
            .relative()
            .flex_shrink_0()
            .w(scale * w as f32)
            .h(scale * h as f32)
            .child(img(self.image.clone()).size_full())
            .child(
                div()
                    .absolute()
                    .left(x - px(12.))
                    .top(y - px(1.))
                    .w(px(24.))
                    .h(px(2.))
                    .bg(rgb(0xef3434)),
            )
            .child(
                div()
                    .absolute()
                    .left(x - px(1.))
                    .top(y - px(12.))
                    .w(px(2.))
                    .h(px(24.))
                    .bg(rgb(0xef3434)),
            )
            .child(
                div()
                    .absolute()
                    .left(x - px(5.))
                    .top(y - px(5.))
                    .size(px(10.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(0x17243a)),
            )
            .child(
                canvas(
                    move |rect, _, _| bounds.set(rect),
                    move |_, _, window, _| {
                        // Capture moves outside the image only for a drag started here.
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase.capture() {
                                let _ = owner.update(cx, |view, cx| {
                                    if view.dragging {
                                        if event.pressed_button == Some(MouseButton::Left)
                                            && window.is_window_active()
                                        {
                                            view.point_at(event.position, window, cx);
                                        } else {
                                            view.dragging = false;
                                        }
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            );
        let board = div()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(side + px(32.))
            .flex_shrink_0()
            .rounded_md()
            .bg(rgb(0xf3f6fb))
            .border_1()
            .border_color(rgb(0xd4dfed))
            .child(image)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, e: &MouseDownEvent, window, cx| {
                    view.dragging = true;
                    view.point_at(e.position, window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, e: &MouseUpEvent, window, cx| {
                    if view.dragging {
                        view.point_at(e.position, window, cx);
                    }
                    view.dragging = false;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.dragging = false),
            );
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().truncate().child(format!(
                "{} · {} · {w} × {h}",
                self.scheme.name,
                find_role(&self.role).map_or(self.role.as_str(), |r| r.label)
            )))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(0x536783))
                    .child("拖动十字定位，保存后应用。"),
            )
            .child(board)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child("X")
                    .child(div().flex_1().min_w_0().child(Input::new(&self.x)))
                    .child("Y")
                    .child(div().flex_1().min_w_0().child(Input::new(&self.y)))
                    .child(
                        Button::new("reset-focus")
                            .label("重置")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.set_point(view.initial, window, cx);
                            })),
                    ),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| div().text_color(rgb(0xb73631)).child(error)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("hotspot-cancel")
                            .label("取消")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("hotspot-apply")
                            .primary()
                            .label("保存")
                            .on_click(cx.listener(|view, _, window, cx| view.apply(window, cx))),
                    ),
            )
    }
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
            Self::Pool(scheme, paths, clear) => {
                return mousepointer::editor::edit_pool(
                    &library,
                    &scheme_key(&scheme)?,
                    scheme.revision,
                    &paths,
                    clear,
                )
                .map(|snapshot| EditResult::Saved(snapshot.key))
                .map_err(|e| e.to_string());
            }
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
        // Explorer may have handed an INF to a second process while we were inactive.
        cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.trial = None;
                cx.notify();
                return;
            }
            view.refresh_global_size(cx);
            if view.applying {
                return;
            }
            let previous = view.schemes.as_ref().ok().cloned();
            let scan = cx.background_spawn(async {
                configured_library().and_then(|path| read_library(&path))
            });
            cx.spawn(async move |view, cx| {
                let Ok(schemes) = scan.await else { return };
                if previous.as_ref() == Some(&schemes) {
                    return;
                }
                let _ = view.update(cx, |view, cx| {
                    if view.applying || view.schemes.as_ref().ok() != previous.as_ref() {
                        return;
                    }
                    let imported = schemes.iter().find(|s| {
                        previous
                            .as_ref()
                            .is_some_and(|list| !list.iter().any(|old| old.key == s.key))
                    });
                    if let Some(scheme) = imported {
                        view.status = Some(format!("已载入：{}", scheme.name));
                    }
                    let selected = imported
                        .map(|s| s.key.clone())
                        .or_else(|| {
                            view.selected
                                .as_ref()
                                .filter(|key| schemes.iter().any(|s| &s.key == *key))
                                .cloned()
                        })
                        .or_else(|| {
                            schemes
                                .iter()
                                .find(|s| !s.resource_only)
                                .or(schemes.first())
                                .map(|s| s.key.clone())
                        });
                    let old = view.current();
                    view.resources.invalidate();
                    view.schemes = Ok(schemes);
                    if let Some(key) = selected {
                        if old != view.current() || view.selected.as_ref() != Some(&key) {
                            view.select_with_role(key, view.roles.selected.clone(), cx);
                        }
                    } else {
                        view.reload();
                    }
                    cx.notify();
                });
            })
            .detach();
        })
        .detach();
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
            roles: RoleSelection::default(),
            preview_assets: BTreeMap::new(),
            hotspots: BTreeMap::new(),
            pool_images: BTreeMap::new(),
            resource_pool: Vec::new(),
            status: uncertain.then(|| "Windows 指针状态待确认，可以恢复备份。".to_owned()),
            applying: false,
            pending_apply: None,
            name_field: cx.new(|cx| InputState::new(window, cx).placeholder("方案名称")),
            deleted: None,
            cancel_import: None,
            starts_at_login: starts_at_login().unwrap_or(false),
            page: DesktopPage::Scheme,
            resources: Default::default(),
            expanded: false,
            naming: None,
            live_size: false,
            pending_size: None,
            trial: None,
            switching: cx.new(|cx| desktop_settings::SwitchingView::new(window, cx)),
            thumbnails: BTreeMap::new(),
            live_revision: Default::default(),
            system_gate,
            settings: cx.new(|cx| desktop_settings::SettingsView::new(window, cx)),
        }
    }

    fn reload(&mut self) {
        self.trial = None;
        self.resources.invalidate();
        self.schemes = configured_library().and_then(|path| read_library(&path));
        self.active = active_cursor_scheme().ok();
        self.selected = None;
        self.preview = None;
        self.pending_preview = None;
        self.roles = RoleSelection::default();
        self.preview_assets.clear();
        self.hotspots.clear();
        self.thumbnails.clear();
        self.resource_pool.clear();
        self.pool_images.clear();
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
        cx.spawn(async move |view, cx| {
            let result = request.await;
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                match result {
                    Ok(Ok(Some(paths))) => view.import_paths(paths, cx),
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => view.status = Some(error.to_string()),
                    Err(error) => view.status = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.applying || paths.is_empty() {
            return;
        }
        self.applying = true;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_import = Some(cancel.clone());
        let work = cx.background_spawn(async move { import_selection(paths, &cancel) });
        self.pending_apply = Some(cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                view.cancel_import = None;
                match result {
                    Ok((message, key)) => {
                        view.reload();
                        if let Some(key) = key {
                            view.select(key.into(), cx);
                        }
                        view.status = Some(message);
                    }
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
                        .then(|| view.roles.selected.clone())
                        .flatten();
                        view.reload();
                        view.select_with_role(key.into(), role, cx);
                        view.naming = None;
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
                        view.select(key.into(), cx);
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
        self.naming = None;
        self.trial = None;
        self.selected = Some(key.clone());
        self.thumbnails.clear();
        self.preview = None;
        self.roles = RoleSelection::default();
        self.preview_assets.clear();
        self.resource_pool.clear();
        self.pool_images.clear();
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
                    resource_view::thumbnail(&snapshot.scheme_dir.join(path))
                        .map(|image| (role.clone(), image))
                })
                .collect();
            let pool = snapshot
                .extras
                .iter()
                .take(64)
                .filter_map(|relative| {
                    let path = snapshot.scheme_dir.join(relative);
                    resource_view::thumbnail(&path).map(|image| (path, image))
                })
                .collect();
            Ok::<_, io::Error>((snapshot, thumbnails, pool))
        });
        self.pending_preview = Some(cx.spawn(async move |entity, cx| {
            let result = load.await;
            let next = entity.update(cx, |view, cx| {
                match result {
                    Ok((snapshot, thumbnails, pool)) => {
                        view.pool_images = pool;
                        view.thumbnails = thumbnails;
                        view.preview_assets = snapshot
                            .files
                            .iter()
                            .map(|(role, relative)| {
                                (role.clone(), snapshot.scheme_dir.join(relative))
                            })
                            .collect();
                        view.hotspots = snapshot.hotspots.clone();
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
                        view.roles.selected = Some(role);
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

    fn role_event(&mut self, role: &'static str, event: RoleEvent, cx: &mut Context<Self>) {
        if self.selected.is_none() || self.roles.selected.is_none() {
            return;
        }
        let previous = self.roles.preview().map(str::to_owned);
        self.roles.update(role, event);
        if previous.as_deref() == self.roles.preview() {
            cx.notify();
            return;
        }
        let path = self
            .roles
            .preview()
            .and_then(|key| self.preview_assets.get(key))
            .cloned();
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
        self.live_revision.fetch_add(1, Ordering::SeqCst);
        let requested_size = self.pending_size;
        let system_gate = self.system_gate.clone();
        let work = cx.background_spawn(async move {
            let _guard = system_gate.lock().map_err(|error| error.to_string())?;
            if let SystemEdit::Apply(scheme) = edit {
                let key = scheme
                    .key
                    .to_str()
                    .ok_or_else(|| "无效方案标识".to_owned())?;
                let library = configured_library().map_err(|error| error.to_string())?;
                mousepointer::windows::apply_library_scheme_with_size(
                    &library,
                    key,
                    true,
                    requested_size,
                )?;
                return Ok("已应用鼠标指针方案");
            }
            let paths =
                CursorStoragePaths::default_from_env().map_err(|error| error.to_string())?;
            let service = CursorApplyService::new_win32(paths);
            match edit {
                SystemEdit::Apply(_) => unreachable!(),
                SystemEdit::Restore => {
                    service
                        .restore_cursor_backup(RestoreOptions {
                            preserve_global_size: true,
                            ..Default::default()
                        })
                        .map_err(|error| error.to_string())?;
                    Ok("已恢复鼠标指针备份")
                }
                SystemEdit::Reset => {
                    service
                        .reset_to_default_cursor_scheme(ApplyOptions::default().lock_timeout)
                        .map_err(|error| error.to_string())?;
                    Ok("已重置为 Windows 默认指针")
                }
            }
        });
        self.pending_apply = Some(cx.spawn(async move |view, cx| {
            let result: Result<&str, String> = work.await;
            let _ = view.update(cx, |view, cx| {
                view.applying = false;
                view.status = Some(match result {
                    Ok(message) => {
                        view.pending_size = None;
                        message.to_owned()
                    }
                    Err(error) => format!("更新失败：{error}"),
                });
                view.active = active_cursor_scheme().ok();
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn refresh_global_size(&mut self, cx: &mut Context<Self>) {
        if let Ok(active) = active_cursor_scheme() {
            if self.active.as_ref() != Some(&active) {
                if !self.live_size
                    && self.active.as_ref().and_then(|a| a.base_size) != active.base_size
                {
                    self.pending_size = None;
                }
                self.active = Some(active);
                cx.notify();
            }
        }
    }

    fn global_size(&self) -> u32 {
        self.pending_size
            .or_else(|| self.active.as_ref().and_then(|s| s.base_size))
            .unwrap_or(32)
    }

    fn adjust_size(&mut self, pixels: u32, cx: &mut Context<Self>) {
        if self.applying {
            return;
        }
        self.pending_size = Some(pixels);
        if !self.live_size {
            self.status = Some("全局大小待应用，切换预览方案不会改变大小".into());
            cx.notify();
            return;
        }
        self.apply_live_size(pixels, cx);
    }

    fn trial_hover(&mut self, inside: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !inside {
            if self.trial.take().is_some() {
                cx.notify();
            }
            return;
        }
        if self.trial.is_some() || window.has_active_dialog(cx) {
            return;
        }
        let Some(path) = self
            .roles
            .selected
            .as_ref()
            .and_then(|r| self.preview_assets.get(r))
        else {
            return;
        };
        let base = if self.live_size {
            self.global_size()
        } else {
            self.active.as_ref().and_then(|s| s.base_size).unwrap_or(32)
        };
        match trial_cursor::TrialCursor::enter(window, path, self.global_size(), base) {
            Ok(trial) => self.trial = Some(trial),
            Err(error) => self.status = Some(format!("无法试用指针：{error}")),
        }
        cx.notify();
    }

    fn apply_live_size(&mut self, pixels: u32, cx: &mut Context<Self>) {
        let gate = self.system_gate.clone();
        let revision = self.live_revision.clone();
        let id = revision.fetch_add(1, Ordering::SeqCst) + 1;
        self.status = Some(format!("正在同步 Windows 鼠标大小：{pixels}px"));
        let work = cx.background_spawn(async move {
            let _guard = gate.lock().map_err(|error| error.to_string())?;
            if revision.load(Ordering::SeqCst) != id {
                return Ok(false);
            }
            let paths =
                CursorStoragePaths::default_from_env().map_err(|error| error.to_string())?;
            CursorApplyService::new_win32(paths)
                .set_system_cursor_size(pixels, SetSizeOptions::default())
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |view, cx| {
            let result = work.await;
            let _ = view.update(cx, |view, cx| {
                if view.live_revision.load(Ordering::SeqCst) != id {
                    if !view.live_size && view.pending_size.is_none() {
                        view.refresh_global_size(cx);
                    }
                    return;
                }
                view.pending_size = None;
                view.active = active_cursor_scheme().ok();
                view.status = Some(match result {
                    Ok(true) => format!("Windows 鼠标大小已同步：{pixels}px"),
                    Ok(false) => "鼠标大小同步已取消".to_owned(),
                    Err(error) => format!("鼠标大小同步失败：{error}"),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_hotspot(&mut self, role: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.applying || window.has_active_dialog(cx) {
            return;
        }
        let Some(scheme) = self.current().filter(|scheme| !scheme.resource_only) else {
            self.status = Some("请先选择一个可编辑的鼠标方案".into());
            cx.notify();
            return;
        };
        let Some(path) = self.preview_assets.get(role).cloned() else {
            self.status = Some("该角色没有可设置焦点的指针文件".into());
            cx.notify();
            return;
        };
        let Ok((image, native)) = mousepointer::preview::hotspot_preview(&path) else {
            self.status = Some("无法读取指针图像".into());
            cx.notify();
            return;
        };
        let ratio = self
            .hotspots
            .get(role)
            .copied()
            .or(native)
            .unwrap_or_else(|| default_hotspot_ratio(role));
        let parent = cx.entity().downgrade();
        let role = role.to_owned();
        let editor = cx.new(|cx| HotspotView::new(window, cx, parent, scheme, role, ratio, image));
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title("设置鼠标焦点")
                .centered()
                .width(px(492.))
                .overlay_closable(false)
                .child(editor.clone())
        });
    }
}

fn default_hotspot_ratio(role: &str) -> (f64, f64) {
    match role {
        "Arrow" | "Help" | "AppStarting" => (0.02, 0.02),
        "NWPen" => (0.05, 0.95),
        "UpArrow" => (0.50, 0.02),
        "Hand" => (0.25, 0.02),
        _ => (0.50, 0.50),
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
    let frames: SmallVec<[_; 1]> = load_preview(path)?
        .into_iter()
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

struct PreviewView {
    image: CursorImage,
    path: String,
    focus: FocusHandle,
    copied: bool,
}

impl Render for PreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = Path::new(&self.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let content = match &self.image {
            Ok(image) => div().child(
                img(image.clone())
                    .id("file-cursor")
                    .object_fit(ObjectFit::Contain)
                    .size(px(128.)),
            ),
            Err(error) => div()
                .text_color(rgb(0xa03135))
                .child(format!("无法预览：{error}")),
        };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => window.remove_window(),
                    "c" if event.keystroke.modifiers.control && !view.path.is_empty() => {
                        cx.write_to_clipboard(ClipboardItem::new_string(view.path.clone()));
                        view.copied = true;
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .font_family("Microsoft YaHei UI")
            .text_color(rgb(0x18263b))
            .bg(rgb(0xf5f7fb))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_3()
                    .bg(rgb(0xffffff))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0xe0e6ef))
                    .child(content),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_sm()
                    .text_color(rgb(0x506585))
                    .child(
                        self.image
                            .as_ref()
                            .map(|img| {
                                if img.frame_count() > 1 {
                                    format!("ANI  ·  {} 帧", img.frame_count())
                                } else {
                                    "静态指针".to_owned()
                                }
                            })
                            .unwrap_or_default(),
                    )
                    .child(if self.copied {
                        "路径已复制    Esc 关闭"
                    } else {
                        "Ctrl+C 复制路径    Esc 关闭"
                    }),
            )
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let action = args.next();
    if action.as_deref() == Some(OsStr::new("--get")) {
        if args.next().is_some() {
            eprintln!("用法：MousePointer.exe --get");
            std::process::exit(2);
        }
        let paths = match CursorStoragePaths::default_from_env() {
            Ok(paths) => paths,
            Err(error) => {
                eprintln!("读取鼠标大小失败：{error}");
                std::process::exit(1);
            }
        };
        let service = CursorApplyService::new_win32(paths);
        let size = service.get_current_cursor_size();
        println!(
            "CursorBaseSize={size}; CursorSize={}",
            cursor_size_level(Some(size))
        );
        return;
    }
    if action.as_deref() == Some(OsStr::new("--set")) {
        let raw = match args.next().and_then(|value| value.into_string().ok()) {
            Some(raw) => raw,
            None => {
                eprintln!("用法：MousePointer.exe --set <1-256>");
                std::process::exit(2);
            }
        };
        if args.next().is_some() {
            eprintln!("用法：MousePointer.exe --set <1-256>");
            std::process::exit(2);
        }
        let requested = match raw.parse::<u32>() {
            Ok(value) => value.clamp(MIN_CURSOR_SIZE, MAX_CURSOR_SIZE),
            Err(_) => {
                eprintln!("鼠标大小必须是 1-256 的整数");
                std::process::exit(2);
            }
        };
        let paths = match CursorStoragePaths::default_from_env() {
            Ok(paths) => paths,
            Err(error) => {
                eprintln!("设置鼠标大小失败：{error}");
                std::process::exit(1);
            }
        };
        let service = CursorApplyService::new_win32(paths);
        if let Err(error) = service.set_system_cursor_size(requested, SetSizeOptions::default()) {
            eprintln!("设置鼠标大小失败：{error}");
            std::process::exit(1);
        }
        let size = service.get_current_cursor_size();
        println!(
            "CursorBaseSize={size}; CursorSize={}",
            cursor_size_level(Some(size))
        );
        return;
    }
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
        let path = args.next().map(PathBuf::from).unwrap_or_default();
        let image = render_preview(&path);
        gpui_kit::application().run(move |cx| {
            let mut options = window_options("鼠标指针预览", true);
            options.window_bounds = Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(640.), px(480.)),
                cx,
            )));
            options.window_min_size = Some(size(px(420.), px(310.)));
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            cx.open_window(options, move |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                cx.new(|_| PreviewView {
                    image,
                    path: path.to_string_lossy().into_owned(),
                    focus,
                    copied: false,
                })
            })
            .detach_and_log_err(cx);
        });
        return;
    }
    let background =
        matches!(action.as_deref(), Some(action) if action == "--background" || action == "--tray");
    let (import_status, imported_key) = if action.as_deref() == Some(OsStr::new("--import-inf")) {
        let path = args.next().map(PathBuf::from);
        let (message, key) = match path {
            Some(path) => import_selection(vec![path], &AtomicBool::new(false))
                .unwrap_or_else(|error| (error, None)),
            None => ("缺少 INF 文件路径".to_owned(), None),
        };
        (Some(message), key)
    } else {
        (None, None)
    };
    let _instance = match acquire_manager_instance() {
        Ok(Some(instance)) => instance,
        Ok(None) => {
            if !background {
                show_running_manager();
                if imported_key.is_none()
                    && let Some(error) = import_status
                {
                    mousepointer::windows::show_scheme_install_result(&error, true);
                }
            }
            return;
        }
        Err(error) => {
            eprintln!("无法建立单实例保护：{error}");
            return;
        }
    };
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // ANI playback is content. GPUI otherwise freezes it with Windows UI effects.
            cx.set_reduce_motion(false);
            gpui_kit::component::Theme::update(cx, |theme| {
                theme.colors.primary = rgb(0x508cff).into();
                theme.colors.button_primary = rgb(0x508cff).into();
                theme.colors.button_primary_hover = rgb(0x427ce8).into();
                theme.colors.button_primary_active = rgb(0x346acd).into();
                theme.colors.button_primary_foreground = rgb(0xffffff).into();
            });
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
            let mut options = window_options(MANAGER_WINDOW, !background || !can_hide);
            if let Some(display) = cx.primary_display() {
                let screen = display.bounds().size;
                let initial = size(
                    (screen.width * 0.92).min(px(1180.)),
                    (screen.height * 0.88).min(px(780.)),
                );
                options.window_bounds =
                    Some(WindowBounds::Windowed(Bounds::centered(None, initial, cx)));
                options.window_min_size = Some(size(
                    initial.width.min(px(960.)),
                    initial.height.min(px(620.)),
                ));
            }
            let window = gpui_kit::open_window(options, cx, move |window, cx| {
                if can_hide {
                    window
                        .on_window_should_close(cx, |window, _| !tray::set_visible(window, false));
                }
                cx.new(|cx| {
                    let mut view = LibraryView::new(window, cx, view_gate);
                    if let Some(key) = imported_key {
                        view.select(key.into(), cx);
                    } else if let Some(scheme) = view
                        .schemes
                        .iter()
                        .flatten()
                        .find(|s| !s.resource_only)
                        .or_else(|| view.schemes.iter().flatten().next())
                    {
                        view.select(scheme.key.clone(), cx);
                    }
                    view.status = import_status.or(view.status);
                    view
                })
            });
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

#[cfg(test)]
mod hotspot_tests {
    use super::hotspot_axis;
    #[test]
    fn hotspot_clamps_drag_and_round_trips_pixel_centers() {
        for count in [1, 2, 16, 32, 48, 64, 128, 255, 256] {
            assert_eq!(hotspot_axis(-1., count), 0.);
            assert_eq!(hotspot_axis(2., count), if count == 1 { 0. } else { 1. });
            for pixel in 0..count {
                let fraction = (pixel as f32 + 0.5) / count as f32;
                let ratio = hotspot_axis(fraction, count);
                let saved = format!("{ratio:.6}").parse::<f64>().unwrap();
                assert_eq!((saved * f64::from(count - 1)).round() as u32, pixel);
            }
        }
    }
}
