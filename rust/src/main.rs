#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use gpui_kit::component::button::Button;
use gpui_kit::*;
use mousepointer::library::{SchemeSummary, configured_library, read_library};
use mousepointer::windows::active_cursor_scheme;
use std::io;

struct LibraryView(io::Result<Vec<SchemeSummary>>, Option<String>);

impl Render for LibraryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match &self.0 {
            Ok(schemes) if schemes.is_empty() => vec![div().child("暂无鼠标指针方案")],
            Ok(schemes) => schemes
                .iter()
                .map(|scheme| {
                    let detail = if scheme.resource_only {
                        "仅资源".to_owned()
                    } else {
                        format!("{} 个鼠标状态", scheme.assigned_roles)
                    };
                    div()
                        .flex()
                        .justify_between()
                        .gap_4()
                        .child(scheme.name.clone())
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
                            view.0 = configured_library().and_then(|path| read_library(&path));
                            cx.notify();
                        },
                    ))),
            )
            .children(
                self.1
                    .as_ref()
                    .map(|active| div().child(format!("Windows 当前方案：{active}"))),
            )
            .children(content)
    }
}

fn main() {
    let schemes = configured_library().and_then(|path| read_library(&path));
    let active = active_cursor_scheme().ok().and_then(|state| state.name);
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|_| LibraryView(schemes, active))
        })
        .detach_and_log_err(cx);
    });
}
