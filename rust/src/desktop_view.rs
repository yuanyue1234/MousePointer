use super::*;
use gpui_kit::component::{
    button::ButtonVariants,
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    switch::Switch,
};

fn heading(label: &'static str) -> Div {
    div()
        .text_size(px(21.))
        .font_weight(FontWeight::BOLD)
        .child(label)
}

fn hint(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(0x576f93))
        .child(text.into())
}

fn panel() -> Div {
    div()
        .bg(rgb(0xfcfdfe))
        .border_1()
        .border_color(rgb(0xe8ebef))
        .rounded_md()
        .p_4()
}

fn glyph(symbol: &'static str) -> Div {
    if symbol == "\u{e838}" {
        return div().child(gpui_kit::component::Icon::new(
            gpui_kit::assets::IconName::Folder,
        ));
    }
    div()
        .font_family("Segoe MDL2 Assets")
        .text_size(px(16.))
        .child(symbol)
}

fn tool(id: &'static str, symbol: &'static str, label: &'static str) -> Button {
    Button::new(id).child(glyph(symbol)).child(label)
}

impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let nav = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .p_1()
            .w(px(if self.expanded { 158. } else { 48. }))
            .bg(rgb(0xeff3f8))
            .child(
                Button::new("expand")
                    .ghost()
                    .child(glyph("\u{e700}"))
                    .tooltip("展开或收起导航")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.expanded = !view.expanded;
                        cx.notify();
                    })),
            )
            .children(
                [
                    (DesktopPage::Scheme, "\u{e771}", "鼠标方案"),
                    (DesktopPage::Library, "\u{e838}", "资源库"),
                    (DesktopPage::Switching, "\u{e823}", "方案切换"),
                    (DesktopPage::Settings, "\u{e713}", "设置"),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (page, icon, label))| {
                    let selected = self.page == page;
                    let mut button = Button::new(("nav", index))
                        .ghost()
                        .w_full()
                        .h(px(36.))
                        .child(glyph(icon))
                        .tooltip(label)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if page == DesktopPage::Switching {
                                view.switching.update(cx, |switching, cx| {
                                    switching.refresh_library(window, cx)
                                });
                            }
                            view.trial = None;
                            view.page = page;
                            view.naming = None;
                            cx.notify();
                        }));
                    if self.expanded {
                        button = button.child(label);
                    }
                    let mut row = div().rounded_md().flex().items_center();
                    if selected {
                        row = row.bg(rgb(0xe5eaf1)).child(
                            div()
                                .flex_shrink_0()
                                .w(px(3.))
                                .h(px(16.))
                                .bg(rgb(0x508cff))
                                .rounded_full(),
                        );
                    }
                    if page == DesktopPage::Settings {
                        row = row.mt_auto();
                    }
                    row.child(button)
                }),
            );
        let page = match self.page {
            DesktopPage::Scheme => self.render_scheme(window, cx),
            DesktopPage::Library => self.render_resources(window, cx),
            DesktopPage::Switching => div().size_full().child(
                div()
                    .size_full()
                    .id("switch-page")
                    .overflow_y_scroll()
                    .child(self.switching.clone()),
            ),
            DesktopPage::Settings => div().size_full().child(
                div()
                    .id("settings-page")
                    .max_w(px(780.))
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(heading("设置"))
                    .child(
                        panel()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                Checkbox::new("animate")
                                    .label("播放应用动画（本次运行）")
                                    .checked(!cx.reduce_motion())
                                    .on_change(cx.listener(|_, enabled: &bool, _, cx| {
                                        cx.set_reduce_motion(!*enabled);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Checkbox::new("start-login")
                                    .label("登录 Windows 时后台启动")
                                    .checked(self.starts_at_login)
                                    .on_change(cx.listener(|view, enabled: &bool, _, cx| {
                                        match set_start_at_login(*enabled) {
                                            Ok(()) => view.starts_at_login = *enabled,
                                            Err(e) => view.status = Some(e.to_string()),
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(panel().child(self.settings.clone()))
                    .child(
                        Button::new("reset")
                            .w(px(210.))
                            .label("恢复默认指针")
                            .disabled(self.applying)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.change_system_scheme(SystemEdit::Reset, cx)
                            })),
                    )
                    .children(self.status.clone().map(hint)),
            ),
        };
        div()
            .flex()
            .size_full()
            .bg(rgb(0xeff3f8))
            .font_family("Microsoft YaHei UI")
            .text_size(px(13.))
            .text_color(rgb(0x111820))
            .child(nav)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .rounded_tl_lg()
                    .border_1()
                    .border_color(rgb(0xe2e7ed))
                    .p_5()
                    .bg(rgb(0xf6f8fb))
                    .child(page),
            )
    }
}

impl LibraryView {
    pub(super) fn current(&self) -> Option<SchemeSummary> {
        self.schemes
            .iter()
            .flatten()
            .find(|s| Some(&s.key) == self.selected.as_ref())
            .cloned()
    }

    fn render_scheme(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let scheme = self.current();
        let schemes = self.schemes.as_ref().cloned().unwrap_or_default();
        let weak = cx.entity().downgrade();
        let name = scheme
            .as_ref()
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "选择方案".into());
        let picker = Button::new("scheme-picker")
            .w(px(220.))
            .label(name)
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.min_w(px(220.)).max_h(px(380.)).scrollable(true);
                for item in &schemes {
                    let weak = weak.clone();
                    let key = item.key.clone();
                    menu = menu.item(PopupMenuItem::new(item.name.clone()).on_click(
                        move |_, _, cx| {
                            let _ = weak.update(cx, |view, cx| view.select(key.clone(), cx));
                        },
                    ));
                }
                menu
            });
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(heading("鼠标方案"))
            .child(picker);
        let disabled = self.applying || scheme.as_ref().is_none_or(|s| s.resource_only);
        let toolbar = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(
                tool("new", "\u{e710}", "新建")
                    .disabled(self.applying)
                    .on_click(
                        cx.listener(|view, _, window, cx| view.begin_name(false, window, cx)),
                    ),
            )
            .child(
                tool("rename", "\u{e70f}", "重命名")
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, window, cx| view.begin_name(true, window, cx))),
            )
            .child(
                tool("delete", "\u{e74d}", "删除")
                    .disabled(disabled)
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(s) = view.current() {
                            view.edit(SchemeEdit::Delete(s), cx)
                        }
                    })),
            )
            .child(
                tool("import", "\u{e896}", "导入")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_import(false, cx))),
            )
            .child(
                tool("import-folder", "\u{e838}", "导入文件夹")
                    .disabled(self.applying)
                    .on_click(cx.listener(|view, _, _, cx| view.choose_import(true, cx))),
            )
            .child(
                tool("gif", "\u{eb9f}", "导出 GIF")
                    .disabled(self.applying || scheme.as_ref().is_none_or(|s| s.resource_only))
                    .on_click(cx.listener(|view, _, _, cx| {
                        if let Some(s) = view.current() {
                            view.choose_export(s, ExportKind::Gif, cx)
                        }
                    })),
            )
            .children(self.deleted.clone().map(|deleted| {
                Button::new("undo").label("撤销删除").on_click(cx.listener(
                    move |view, _, _, cx| view.edit(SchemeEdit::Undo(deleted.clone()), cx),
                ))
            }))
            .children(self.cancel_import.clone().map(|cancel| {
                Button::new("cancel")
                    .label("取消导入")
                    .on_click(move |_, _, _| cancel.store(true, Ordering::Relaxed))
            }));
        let area = panel()
            .py_3()
            .id("drop-import")
            .flex_shrink_0()
            .on_drop(cx.listener(|view, files: &ExternalPaths, _, cx| {
                if let [path] = files.0.as_slice()
                    && let Some((scheme, role)) = view.current().zip(view.roles.selected.clone())
                    && path.extension().is_some_and(|ext| {
                        matches!(
                            ext.to_string_lossy().to_lowercase().as_str(),
                            "cur" | "ani" | "jpg" | "png" | "webp" | "gif" | "bmp" | "ico" | "jpeg"
                        )
                    })
                {
                    view.edit(SchemeEdit::SetRole(scheme, role, Some(path.clone())), cx);
                } else {
                    view.import_paths(files.0.to_vec(), cx);
                }
            }))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("拖入方案导入，拖入指针替换选中项"),
            );
        let roles = div()
            .id("role-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_x_3()
                    .gap_y_2()
                    .p_3()
                    .children(
                        CURSOR_SCHEME_ORDER
                            .iter()
                            .enumerate()
                            .map(|(index, &role)| {
                                let label = find_role(role).map_or(role, |r| r.label);
                                let selected = self.roles.preview() == Some(role);
                                let weak = cx.entity().downgrade();
                                div()
                                    .id(("role", index))
                                    .flex()
                                    .items_center()
                                    .h(px(56.))
                                    .gap_3()
                                    .cursor_pointer()
                                    .on_hover(cx.listener(move |view, hover: &bool, _, cx| {
                                        view.role_event(
                                            role,
                                            if *hover {
                                                RoleEvent::Enter
                                            } else {
                                                RoleEvent::Leave
                                            },
                                            cx,
                                        );
                                    }))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.role_event(role, RoleEvent::Select, cx);
                                    }))
                                    .on_drop(cx.listener(
                                        move |view, files: &ExternalPaths, _, cx| {
                                            if let (Some(s), Some(path)) =
                                                (view.current(), files.0.first())
                                            {
                                                view.edit(
                                                    SchemeEdit::SetRole(
                                                        s,
                                                        role.into(),
                                                        Some(path.clone()),
                                                    ),
                                                    cx,
                                                );
                                            }
                                        },
                                    ))
                                    .child(
                                        div()
                                            .id(("role-image", index))
                                            .on_click(cx.listener(move |view, _, window, cx| {
                                                cx.stop_propagation();
                                                view.open_hotspot(role, window, cx);
                                            }))
                                            .size(px(50.))
                                            .flex_shrink_0()
                                            .border_1()
                                            .border_color(rgb(0xdce8fa))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .children(self.thumbnails.get(role).map(|image| {
                                                img(image.clone())
                                                    .id(("role-frame", index))
                                                    .size(px(38.))
                                            })),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .h(px(50.))
                                            .rounded_md()
                                            .flex()
                                            .flex_col()
                                            .justify_center()
                                            .gap_1()
                                            .px_3()
                                            .bg(rgb(if selected { 0xe9f4ff } else { 0xf9fbfd }))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(label),
                                            ),
                                    )
                                    .child(
                                        Button::new(("hotspot", index))
                                            .label("⊕")
                                            .tooltip("设置鼠标焦点")
                                            .disabled(
                                                self.applying
                                                    || !self.preview_assets.contains_key(role),
                                            )
                                            .on_click(cx.listener(move |view, _, window, cx| {
                                                view.open_hotspot(role, window, cx)
                                            })),
                                    )
                                    .context_menu(move |menu, _, _| {
                                        let replace = weak.clone();
                                        let clear = weak.clone();
                                        let zip = weak.clone();
                                        let hotspot = weak.clone();
                                        menu.item(PopupMenuItem::new("替换指针").on_click(
                                            move |_, _, cx| {
                                                let _ = replace.update(cx, |view, cx| {
                                                    if let Some(s) = view.current() {
                                                        view.choose_role_file(s, role.into(), cx);
                                                    }
                                                });
                                            },
                                        ))
                                        .item(PopupMenuItem::new("清除角色").on_click(
                                            move |_, _, cx| {
                                                let _ = clear.update(cx, |view, cx| {
                                                    if let Some(s) = view.current() {
                                                        view.edit(
                                                            SchemeEdit::SetRole(
                                                                s,
                                                                role.into(),
                                                                None,
                                                            ),
                                                            cx,
                                                        );
                                                    }
                                                });
                                            },
                                        ))
                                        .item(PopupMenuItem::new("设置鼠标焦点").on_click(
                                            move |_, window, cx| {
                                                let _ = hotspot.update(cx, |view, cx| {
                                                    view.open_hotspot(role, window, cx);
                                                });
                                            },
                                        ))
                                        .item(
                                            PopupMenuItem::new("导出方案 ZIP").on_click(
                                                move |_, _, cx| {
                                                    let _ = zip.update(cx, |view, cx| {
                                                        if let Some(s) = view
                                                            .current()
                                                            .filter(|s| !s.resource_only)
                                                        {
                                                            view.choose_export(
                                                                s,
                                                                ExportKind::Zip,
                                                                cx,
                                                            );
                                                        }
                                                    });
                                                },
                                            ),
                                        )
                                    })
                            }),
                    ),
            );
        let pool = div()
            .rounded_md()
            .bg(rgb(0xffffff))
            .p_3()
            .h(px(if window.viewport_size().height < px(740.) {
                118.
            } else {
                144.
            }))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .id("pool")
            .on_drop(cx.listener(|view, files: &ExternalPaths, _, cx| {
                if let Some(s) = view.current() {
                    view.edit(SchemeEdit::Pool(s, files.0.to_vec(), false), cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("备用指针"),
                    )
                    .child(
                        tool("add-pool", "\u{e710}", "添加资源")
                            .disabled(disabled)
                            .on_click(cx.listener(|view, _, _, cx| view.add_pool(cx))),
                    )
                    .child(
                        tool("clear-pool", "\u{e74d}", "清空资源")
                            .disabled(disabled || self.resource_pool.is_empty())
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(s) = view.current() {
                                    view.edit(SchemeEdit::Pool(s, vec![], true), cx)
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .id("pool-items")
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .justify_center()
                    .children(self.resource_pool.is_empty().then(|| hint("拖入备用指针")))
                    .children(self.resource_pool.iter().enumerate().map(|(index, path)| {
                        let path = path.clone();
                        let name = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        let button = Button::new(("asset", index));
                        let button = if let Some(image) = self.pool_images.get(&path) {
                            button
                                .h(px(52.))
                                .tooltip(name)
                                .child(img(image.clone()).id(("pool-frame", index)).size(px(38.)))
                        } else {
                            button.label(name)
                        };
                        button.on_click(cx.listener(move |view, _, _, cx| {
                            if let Some((s, role)) = view.current().zip(view.roles.selected.clone())
                            {
                                view.edit(SchemeEdit::SetRole(s, role, Some(path.clone())), cx);
                            }
                        }))
                    })),
            );
        let left = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(header)
            .child(toolbar)
            .children(self.naming.map(|rename| self.name_form(rename, cx)))
            .child(area)
            .child(roles)
            .child(pool);
        div()
            .size_full()
            .flex()
            .gap_4()
            .child(left)
            .child(self.preview_panel(window, scheme, cx))
    }

    fn begin_name(&mut self, rename: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .current()
            .filter(|_| rename)
            .map(|s| s.name)
            .unwrap_or_default();
        self.name_field
            .update(cx, |field, cx| field.set_value(name, window, cx));
        self.naming = Some(rename);
        cx.notify();
    }

    fn name_form(&self, rename: bool, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap_2()
            .child(Input::new(&self.name_field))
            .child(
                Button::new("save-name")
                    .label("确定")
                    .disabled(self.applying)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let name = view.name_field.read(cx).value().trim().to_owned();
                        if name.is_empty() {
                            view.status = Some("请输入方案名称".into());
                            cx.notify();
                            return;
                        }
                        if rename {
                            if let Some(s) = view.current() {
                                view.edit(SchemeEdit::Rename(s, name), cx);
                            }
                        } else {
                            view.edit(SchemeEdit::Create(name), cx);
                        }
                    })),
            )
            .child(
                Button::new("cancel-name")
                    .label("取消")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.naming = None;
                        cx.notify();
                    })),
            )
    }

    fn add_pool(&mut self, cx: &mut Context<Self>) {
        let Some(scheme) = self.current() else { return };
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("添加资源".into()),
        });
        cx.spawn(async move |view, cx| {
            let result = request.await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    Ok(Ok(Some(paths))) => view.edit(SchemeEdit::Pool(scheme, paths, false), cx),
                    Ok(Ok(None)) => {}
                    Ok(Err(e)) => view.status = Some(e.to_string()),
                    Err(e) => view.status = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn preview_panel(
        &self,
        window: &Window,
        scheme: Option<SchemeSummary>,
        cx: &mut Context<Self>,
    ) -> Div {
        let size = self.global_size();
        let step = mousepointer::cursor_apply::cursor_size_level(Some(size));
        let resize = |id, label, target| {
            Button::new(id)
                .label(label)
                .disabled(self.applying || !(32..=MAX_CURSOR_SIZE).contains(&target))
                .on_click(cx.listener(move |view, _, _, cx| view.adjust_size(target, cx)))
        };
        let segments = div().flex().flex_1().gap_1().children((0..15).map(|index| {
            div()
                .id(("size-level", index as usize))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.adjust_size((index + 2) * CURSOR_SIZE_STEP, cx);
                }))
                .flex_1()
                .h(px(14.))
                .rounded_full()
                .bg(rgb(if index < step { 0x508bff } else { 0xdbeafe }))
        }));
        let blocked = self.applying || scheme.as_ref().is_none_or(|s| s.resource_only);
        let role = self.roles.preview().unwrap_or("Arrow");
        let path = self
            .preview_assets
            .get(role)
            .and_then(|p| p.file_name())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未配置".into());
        let preview = match &self.preview {
            _ if self.trial.is_some() => div(),
            Some(Ok(image)) => div().child(
                img(image.clone())
                    .id(("live-frame", image.id.0))
                    .size(px(size as f32)),
            ),
            Some(Err(error)) => hint(error.to_string()),
            None => hint("未配置"),
        };
        let width = (window.viewport_size().width * 0.32).clamp(px(300.), px(460.));
        panel()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_3()
            .child(heading("实时预览"))
            .child(hint("悬停预览，选中后移入框内试用"))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child("全局鼠标大小")
                    .child(hint(format!("Windows 第 {step} / 15 档"))),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(resize(
                        "minus",
                        "−",
                        if step > 1 { step * CURSOR_SIZE_STEP } else { 0 },
                    ))
                    .child(segments)
                    .child(resize("plus", "+", (step + 2) * CURSOR_SIZE_STEP)),
            )
            .child(
                div().flex().items_center().gap_3().child("实时更新").child(
                    Switch::new("live-size")
                        .checked(self.live_size)
                        .on_change(cx.listener(|view, on: &bool, _, cx| {
                            view.live_revision.fetch_add(1, Ordering::SeqCst);
                            view.live_size = *on;
                            view.pending_size = None;
                            view.active = active_cursor_scheme().ok();
                            view.status = None;
                            cx.notify();
                        })),
                ),
            )
            .children((!self.live_size).then(|| hint("点击「应用」后生效")))
            .child(
                div()
                    .id("trial-area")
                    .min_h(px(96.))
                    .on_hover(cx.listener(|view, inside: &bool, window, cx| {
                        view.trial_hover(*inside, window, cx)
                    }))
                    .flex_1()
                    .bg(rgb(0xf7faff))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(0xdbe9ff))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(preview),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(find_role(role).map_or("鼠标指针", |r| r.label)),
            )
            .child(hint(path).truncate())
            .child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_2()
                    .child(
                        tool("system-settings", "\u{e713}", "鼠标大小设置").on_click(|_, _, cx| {
                            cx.open_url("ms-settings:easeofaccess-mousepointer")
                        }),
                    )
                    .child(
                        tool("installer", "\u{e7b8}", "生成安装包")
                            .disabled(blocked)
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(s) = view.current() {
                                    view.choose_export(s, ExportKind::Installer, cx)
                                }
                            })),
                    )
                    .child(
                        tool("restore", "\u{e72b}", "恢复")
                            .disabled(self.applying)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.change_system_scheme(SystemEdit::Restore, cx)
                            })),
                    )
                    .child(
                        tool("apply", "\u{e73e}", "应用")
                            .primary()
                            .disabled(blocked)
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(s) = view.current() {
                                    view.change_system_scheme(SystemEdit::Apply(s), cx)
                                }
                            })),
                    ),
            )
            .children(
                self.status
                    .clone()
                    .or_else(|| scheme.is_none().then(|| "请新建或导入方案".into()))
                    .map(|status| hint(status).max_h(px(46.)).overflow_hidden()),
            )
    }
}
