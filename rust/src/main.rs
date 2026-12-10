#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui_kit::{
    component::{Selectable, button::Button},
    *,
};
use mousepointer::library::{SchemeSummary, configured_library, read_library, scheme_assets};
use mousepointer::preview::load_preview;
use mousepointer::windows::active_cursor_scheme;
use smallvec::SmallVec;
use std::{
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

type CursorImage = io::Result<Arc<RenderImage>>;

struct LibraryView {
    schemes: io::Result<Vec<SchemeSummary>>,
    active: Option<String>,
    selected: Option<OsString>,
    preview: Option<CursorImage>,
    pending_preview: Option<Task<()>>,
}

impl LibraryView {
    fn load() -> Self {
        Self {
            schemes: configured_library().and_then(|path| read_library(&path)),
            active: active_cursor_scheme().ok().and_then(|state| state.name),
            selected: None,
            preview: None,
            pending_preview: None,
        }
    }

    fn select(&mut self, key: OsString, cx: &mut Context<Self>) {
        self.selected = Some(key.clone());
        self.preview = None;
        let decode = cx.background_spawn(async move {
            let assets = scheme_assets(&configured_library()?, &key)?;
            let path = assets
                .get("Arrow")
                .or_else(|| assets.values().next())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "此方案没有可预览的指针"))?;
            render_preview(path)
        });
        self.pending_preview = Some(cx.spawn(async move |view, cx| {
            let result = decode.await;
            let _ = view.update(cx, |view, cx| {
                view.preview = Some(result);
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
                    div()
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
                        .child(detail)
                })
                .collect(),
            Err(error) => vec![div().child(format!("读取方案失败：{error}"))],
        };
        div()
            .id("scheme-library")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(div().text_xl().child("鼠标指针方案"))
                    .child(Button::new("refresh").label("刷新").on_click(cx.listener(
                        |view, _, _, cx| {
                            *view = Self::load();
                            cx.notify();
                        },
                    ))),
            )
            .children(
                self.active
                    .as_ref()
                    .map(|active| div().child(format!("Windows 当前方案：{active}"))),
            )
            .children(self.preview.as_ref().map(preview_content))
            .children(content)
    }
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
    if args.next().as_deref() == Some(OsStr::new("--preview-cursor")) {
        let preview = args
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "缺少指针路径"))
            .and_then(|path| render_preview(&path));
        gpui_kit::application().run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| PreviewView(preview))
            })
            .detach_and_log_err(cx);
        });
        return;
    }
    let view = LibraryView::load();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| view))
            .detach_and_log_err(cx);
    });
}
