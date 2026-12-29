use super::*;
use gpui_kit::{assets::IconName, component::button::ButtonVariants};
use std::{collections::BTreeSet, ops::Range};

#[derive(Default)]
pub(super) struct ResourceState {
    grid: bool,
    generation: u64,
    loading: BTreeSet<usize>,
    images: BTreeMap<usize, Vec<Arc<RenderImage>>>,
}

impl ResourceState {
    pub(super) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.images.clear();
        self.loading.clear();
    }
}

pub(super) fn thumbnail(path: &Path) -> Option<Arc<RenderImage>> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if extension == "ani" {
        let frames = load_preview(path).ok()?;
        // Keep the grid cache bounded even for long animations.
        let edge = (131072 / frames.len().max(1)).isqrt().clamp(1, 38) as u32;
        let frames: SmallVec<[_; 1]> = frames
            .into_iter()
            .map(|frame| {
                let delay = frame.delay();
                let mut pixels = image::imageops::thumbnail(frame.buffer(), edge, edge);
                for pixel in pixels.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
                image::Frame::from_parts(pixels, 0, 0, delay)
            })
            .collect();
        return Some(Arc::new(RenderImage::new(frames)));
    }
    let pixels = match extension.as_str() {
        "cur" | "ico" => mousepointer::preview::load_thumbnail(path).ok()?,
        _ => {
            let mut source = image::ImageReader::open(path).ok()?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(64 * 1024 * 1024);
            source.limits(limits);
            source.decode().ok()?.into_rgba8()
        }
    };
    let mut buffer = image::DynamicImage::ImageRgba8(pixels)
        .thumbnail(38, 38)
        .into_rgba8();
    for pixel in buffer.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(SmallVec::from_buf([
        image::Frame::new(buffer),
    ]))))
}

fn scheme_thumbnails(key: &OsStr) -> Option<Vec<Arc<RenderImage>>> {
    let library = configured_library().ok()?;
    let scheme = scheme_store::load_scheme(&library, key.to_str()?, CURSOR_SCHEME_ORDER).ok()?;
    let files = CURSOR_SCHEME_ORDER
        .iter()
        .filter_map(|role| scheme.files.get(*role));
    let paths = if scheme.files.is_empty() {
        scheme.extras.iter().take(18).collect::<Vec<_>>()
    } else {
        files.collect()
    };
    Some(
        paths
            .into_iter()
            .filter_map(|path| thumbnail(&scheme.scheme_dir.join(path)))
            .collect(),
    )
}

impl LibraryView {
    fn load_visible_thumbnails(&mut self, visible: Range<usize>, cx: &mut Context<Self>) {
        let Ok(schemes) = &self.schemes else { return };
        // UniformList probes row zero for sizing before it draws the scrolled range.
        if self.resources.images.len() > 64 && visible.end > 3 {
            let keep = visible.start.saturating_sub(16)..visible.end.saturating_add(16);
            self.resources
                .images
                .retain(|index, _| *index < 3 || keep.contains(index));
        }
        for index in visible.take_while(|&index| index < schemes.len()) {
            if self.resources.loading.len() >= 2 {
                break;
            }
            if self.resources.images.contains_key(&index) || !self.resources.loading.insert(index) {
                continue;
            }
            let key = schemes[index].key.clone();
            let generation = self.resources.generation;
            let work =
                cx.background_spawn(async move { scheme_thumbnails(&key).unwrap_or_default() });
            cx.spawn(async move |view, cx| {
                let images = work.await;
                let _ = view.update(cx, |view, cx| {
                    if view.resources.generation == generation {
                        view.resources.loading.remove(&index);
                        view.resources.images.insert(index, images);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn resource_card(
        &self,
        index: usize,
        scheme: &SchemeSummary,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let key = scheme.key.clone();
        let edit = scheme.clone();
        let apply = scheme.clone();
        let detail = if scheme.resource_only {
            "仅资源".to_owned()
        } else {
            format!("{} 个鼠标状态", scheme.assigned_roles)
        };
        let name = div()
            .id(("open-resource", index))
            .cursor_pointer()
            .flex()
            .flex_col()
            .min_w_0()
            .gap_3()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(scheme.name.clone()),
            )
            .child(div().text_xs().child(detail))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.page = DesktopPage::Scheme;
                view.select(key.clone(), cx);
            }));
        let previews = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .items_center()
            .w(px(if compact { 302.0 } else { 390.0 }))
            .max_w_full()
            .children(
                self.resources
                    .images
                    .get(&index)
                    .into_iter()
                    .flatten()
                    .map(|image| {
                        div()
                            .bg(rgb(0xf6f8fc))
                            .size(px(38.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(image.clone())
                                    .id(("library-frame", image.id.0))
                                    .object_fit(ObjectFit::Contain)
                                    .size(px(28.0)),
                            )
                    }),
            );
        let actions = div()
            .flex()
            .gap_2()
            .flex_shrink_0()
            .child(
                Button::new(("delete-resource", index))
                    .icon(IconName::Trash)
                    .label("删除")
                    .disabled(self.applying)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.edit(SchemeEdit::Delete(edit.clone()), cx);
                    })),
            )
            .child(
                Button::new(("apply-resource", index))
                    .primary()
                    .w(px(86.0))
                    .label("应用")
                    .disabled(self.applying || scheme.resource_only)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.change_system_scheme(SystemEdit::Apply(apply.clone()), cx);
                    })),
            );
        let card = div()
            .min_w_0()
            .flex_1()
            .h_full()
            .flex()
            .rounded_md()
            .bg(rgb(0xffffff))
            .p_3()
            .gap_3();
        if compact {
            card.flex_col()
                .justify_between()
                .child(name)
                .child(previews)
                .child(actions)
        } else {
            card.items_center()
                .child(name.flex_1())
                .child(previews)
                .child(actions)
        }
    }

    pub(super) fn render_resources(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let grid = self.resources.grid;
        let width = window.viewport_size().width - px(if self.expanded { 110. } else { 0. });
        let compact = grid || width < px(890.0);
        let columns = if grid {
            if width >= px(1200.0) {
                3
            } else if width >= px(870.0) {
                2
            } else {
                1
            }
        } else {
            1
        };
        let toolbar = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .items_center()
            .child(
                Button::new("online-library")
                    .icon(IconName::ExternalLink)
                    .label("在线资源库")
                    .on_click(|_, _, cx| {
                        cx.open_url("https://yuanyue1234.github.io/MousePointer/resources/")
                    }),
            )
            .child(
                Button::new("import-resources")
                    .icon(IconName::Download)
                    .label("导入资源")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_import(false, cx))),
            )
            .child(
                Button::new("import-directory")
                    .icon(IconName::Folder)
                    .label("导入文件夹")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_import(true, cx))),
            )
            .child(
                Button::new("refresh-resources")
                    .icon(IconName::RefreshCw)
                    .label("刷新")
                    .primary()
                    .w(px(104.0))
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| {
                        let key = view.selected.clone();
                        view.reload();
                        if let Some(key) = key.filter(|key| {
                            view.schemes
                                .iter()
                                .flatten()
                                .any(|scheme| scheme.key == *key)
                        }) {
                            view.select(key, cx);
                        }
                        view.status = None;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("restore-resources")
                    .icon(IconName::ArrowLeft)
                    .label("恢复上一份鼠标方案")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.change_system_scheme(SystemEdit::Restore, cx)
                    })),
            )
            .child(
                Button::new("resource-layout")
                    .icon(if grid {
                        IconName::LayoutList
                    } else {
                        IconName::LayoutGrid
                    })
                    .label(if grid { "列表" } else { "九宫格" })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.resources.grid = !view.resources.grid;
                        cx.notify();
                    })),
            )
            .children(self.deleted.clone().map(|deleted| {
                Button::new("undo-resource")
                    .icon(IconName::Undo2)
                    .label("撤销删除")
                    .disabled(self.applying)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.edit(SchemeEdit::Undo(deleted.clone()), cx)
                    }))
            }))
            .children(self.cancel_import.clone().map(|cancel| {
                Button::new("cancel-import")
                    .label("取消导入")
                    .on_click(move |_, _, _| cancel.store(true, Ordering::Relaxed))
            }));
        let drop_area = div()
            .id("resource-drop")
            .rounded_md()
            .border_1()
            .border_color(rgb(0xe6eaf0))
            .p_3()
            .flex()
            .flex_col()
            .gap_1()
            .bg(rgb(0xfcfdfe))
            .drag_over::<ExternalPaths>(|style, _, _, _| {
                style.bg(rgb(0xeaf3ff)).border_color(rgb(0x508cff))
            })
            .on_drop(cx.listener(|view, files: &ExternalPaths, _, cx| {
                view.import_paths(files.paths().to_vec(), cx)
            }))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("拖入文件或文件夹导入"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x617598))
                    .child("CUR · ANI · 图片 · ZIP · RAR · 7Z · EXE"),
            );
        let page = div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(14.0))
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child("资源库"),
            )
            .child(toolbar)
            .child(drop_area)
            .children(
                self.status
                    .as_ref()
                    .map(|status| div().text_sm().child(status.clone())),
            );
        let count = match &self.schemes {
            Err(error) => return page.child(format!("读取资源库失败：{error}")),
            Ok(schemes) if schemes.is_empty() => return page.child("暂无鼠标指针方案"),
            Ok(schemes) => schemes.len(),
        };
        let rows = uniform_list(
            ("resource-rows", columns),
            count.div_ceil(columns),
            cx.processor(move |view, range: Range<usize>, _, cx| {
                let end = (range.end * columns).min(count);
                view.load_visible_thumbnails(range.start * columns..end, cx);
                let Ok(schemes) = &view.schemes else {
                    return Vec::new();
                };
                range
                    .map(|row| {
                        let start = row * columns;
                        let cards = (start..start + columns).map(|index| {
                            schemes.get(index).map_or_else(
                                || div().flex_1(),
                                |scheme| view.resource_card(index, scheme, compact, cx),
                            )
                        });
                        div()
                            .w_full()
                            .h(px(if compact { 284.0 } else { 116.0 }))
                            .px_2()
                            .pb(px(10.0))
                            .flex()
                            .gap_3()
                            .children(cards)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        page.child(div().flex_1().min_h_0().pt_2().child(rows))
    }
}

#[cfg(test)]
mod thumbnail_tests {
    use super::{PathBuf, load_preview, thumbnail};

    #[test]
    fn thumbnails_keep_cursor_steps_and_delays() {
        let cursors = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("Cursors");
        for name in ["aero_arrow.cur", "aero_busy.ani"] {
            let file = cursors.join(name);
            if !file.exists() {
                continue;
            }
            let frames = load_preview(&file).unwrap();
            let icon = thumbnail(&file).unwrap();
            assert_eq!(icon.frame_count(), frames.len());
            for (index, frame) in frames.iter().enumerate() {
                assert_eq!(icon.delay(index), frame.delay());
            }
        }
    }

    #[test]
    fn damaged_animation_has_no_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("invalid.ani");
        std::fs::write(&file, b"RIFF").unwrap();
        assert!(thumbnail(&file).is_none());
    }
}
