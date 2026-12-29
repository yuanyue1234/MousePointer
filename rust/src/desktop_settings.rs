use gpui_kit::{
    component::{
        IndexPath,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        combobox::{Combobox, ComboboxEvent, ComboboxState},
        input::{Input, InputEvent, InputState, NumberInput},
        menu::{DropdownMenu, PopupMenuItem},
        select::{Select, SelectEvent, SelectItem, SelectState},
        switch::Switch,
    },
    *,
};
use mousepointer::{
    cursor_apply::CursorStoragePaths,
    library::{configured_library, read_library},
    schedule_editor::{
        DailyTimeRule, InputRule, InputStateKind, IntervalUnit, MODE_DARK, MODE_LIGHT, MODE_TIME,
        ScheduleDocument, ScheduleStore, SchemeTarget, TimerOrder, TimerRule, Weekday,
    },
    scheduler_runtime::SchedulePaths,
    shell_associations::{
        JsonAssociationSettingsStore, ShellAssociationService, Win32ClassRegistry,
    },
    update::{self, CurlTransport, ReleaseAsset},
};

type Associations = ShellAssociationService<Win32ClassRegistry, JsonAssociationSettingsStore>;

pub struct SettingsView {
    cursor_assoc: bool,
    inf_assoc: bool,
    result: Option<String>,
    update_asset: Option<ReleaseAsset>,
    update_busy: bool,
}

impl SettingsView {
    pub fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        let associations = associations().ok();
        Self {
            cursor_assoc: associations
                .as_ref()
                .and_then(|service| service.is_cursor_file_association_enabled().ok())
                .unwrap_or(false),
            inf_assoc: associations
                .as_ref()
                .and_then(|service| service.is_inf_file_association_enabled().ok())
                .unwrap_or(false),
            result: None,
            update_asset: None,
            update_busy: false,
        }
    }

    fn associate(&mut self, inf: bool, enabled: bool, cx: &mut Context<Self>) {
        let result = associations().and_then(|service| {
            if inf {
                service.apply_inf_file_association_setting(enabled, None)
            } else {
                service.apply_cursor_file_association_setting(enabled, None)
            }
            .map_err(|error| error.to_string())
        });
        if result.is_ok() {
            if inf {
                self.inf_assoc = enabled;
            } else {
                self.cursor_assoc = enabled;
            }
        }
        self.result = Some(result.map_or_else(|error| error, |()| "已更新文件关联".into()));
        cx.notify();
    }

    fn update_release(&mut self, download: bool, cx: &mut Context<Self>) {
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        let asset = if download {
            self.update_asset.clone()
        } else {
            None
        };
        self.result = Some(
            if asset.is_some() {
                "正在下载更新…"
            } else {
                "正在检查更新…"
            }
            .into(),
        );
        cx.notify();
        let task = cx.background_spawn(async move {
            let transport = CurlTransport::new();
            if let Some(asset) = asset {
                let path =
                    CursorStoragePaths::default_from_env().map_err(|error| error.to_string())?;
                let directory = path.app_data.join("updates");
                let file = update::download_asset(&asset, &directory, &transport)
                    .map_err(|error| error.to_string())?;
                return Ok((format!("校验通过，文件已保存到 {}", file.display()), None));
            }
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            let name = exe
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            let check = update::check_latest_release(
                &transport,
                update::CURRENT_VERSION,
                update::detect_flavor(name),
            )
            .map_err(|error| error.to_string())?;
            let status = if check.available {
                format!("发现版本 {}\n{}", check.tag, check.notes)
            } else {
                format!("当前版本 {}，没有可下载的更新", update::CURRENT_VERSION)
            };
            Ok::<_, String>((status, check.asset))
        });
        cx.spawn(async move |view, cx| {
            let outcome = task.await;
            let _ = view.update(cx, |view, cx| {
                view.update_busy = false;
                match outcome {
                    Ok((message, asset)) => {
                        view.result = Some(message);
                        view.update_asset = asset;
                    }
                    Err(error) => view.result = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
pub fn prepare_uninstall() -> Result<(), String> {
    let service = associations()?;
    if service
        .is_cursor_file_association_enabled()
        .map_err(|error| error.to_string())?
    {
        service
            .unregister_cursor_file_associations()
            .map_err(|error| error.to_string())?;
    }
    if service
        .is_inf_file_association_enabled()
        .map_err(|error| error.to_string())?
    {
        service
            .unregister_inf_file_association()
            .map_err(|error| error.to_string())?;
    }
    mousepointer::windows::remove_own_startup_entry().map_err(|error| error.to_string())
}

fn associations() -> Result<Associations, String> {
    let paths = CursorStoragePaths::default_from_env().map_err(|error| error.to_string())?;
    Ok(ShellAssociationService::new_win32(paths.settings_file))
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("文件关联"),
            )
            .child(
                Checkbox::new("preview-association")
                    .label("双击 CUR / ANI 时预览")
                    .checked(self.cursor_assoc)
                    .on_change(cx.listener(|view, checked: &bool, _, cx| {
                        view.associate(false, *checked, cx)
                    })),
            )
            .child(
                Checkbox::new("inf-association")
                    .label("双击 INF 时导入")
                    .checked(self.inf_assoc)
                    .on_change(cx.listener(|view, checked: &bool, _, cx| {
                        view.associate(true, *checked, cx)
                    })),
            )
            .child(
                div()
                    .mt_2()
                    .border_t_1()
                    .border_color(rgb(0xe2e7ed))
                    .pt_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!("MousePointer  v{}", update::CURRENT_VERSION))
                    .children(self.update_busy.then(|| div().child("处理中…")))
                    .children((!self.update_busy).then(|| {
                        let download = self.update_asset.is_some();
                        Button::new("release-update")
                            .label(if download {
                                "下载更新"
                            } else {
                                "检查更新"
                            })
                            .on_click(
                                cx.listener(move |view, _, _, cx| {
                                    view.update_release(download, cx)
                                }),
                            )
                    })),
            )
            .children(
                self.result
                    .as_ref()
                    .map(|result| div().child(result.clone())),
            )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Daily,
    Timer,
    Week,
    Input,
}

#[derive(Clone)]
struct Choice {
    label: String,
    key: String,
}

impl SelectItem for Choice {
    type Value = String;
    fn title(&self) -> SharedString {
        self.label.clone().into()
    }
    fn value(&self) -> &String {
        &self.key
    }
}

type Picker = Entity<SelectState<Vec<Choice>>>;

fn available_schemes() -> std::io::Result<Vec<Choice>> {
    Ok(read_library(&configured_library()?)?
        .into_iter()
        .filter(|scheme| !scheme.resource_only)
        .filter_map(|scheme| {
            Some(Choice {
                label: scheme.name,
                key: scheme.key.into_string().ok()?,
            })
        })
        .collect())
}

fn choices(schemes: &[Choice], random: bool, current: Option<&str>) -> Vec<Choice> {
    let mut items = schemes.to_vec();
    if random {
        items.insert(
            0,
            Choice {
                label: "随机方案".into(),
                key: SchemeTarget::Random.as_str().into(),
            },
        );
    }
    if let Some(key) = current
        && !items.iter().any(|item| item.key == key)
    {
        items.push(Choice {
            key: key.into(),
            label: format!("{key}（未找到）"),
        });
    }
    items
}

fn picker(
    items: Vec<Choice>,
    current: Option<&str>,
    mode: Mode,
    window: &mut Window,
    cx: &mut Context<SwitchingView>,
) -> Picker {
    let index = items
        .iter()
        .position(|item| Some(item.key.as_str()) == current)
        .map(|row| IndexPath::default().row(row));
    let field = cx.new(|cx| SelectState::new(items, index, window, cx));
    cx.subscribe(&field, move |view, _, _: &SelectEvent<Vec<Choice>>, cx| {
        if view.mode == Some(mode) {
            view.save(cx);
        }
    })
    .detach();
    field
}

fn text_entry(
    value: String,
    mode: Mode,
    window: &mut Window,
    cx: &mut Context<SwitchingView>,
) -> Entity<InputState> {
    let field = cx.new(|cx| {
        let input = InputState::new(window, cx).default_value(value);
        if mode == Mode::Timer {
            input.min(1.0).max(86400.0)
        } else {
            input
        }
    });
    cx.subscribe(&field, move |view, _, event: &InputEvent, cx| {
        if view.mode != Some(mode) {
            return;
        }
        match event {
            InputEvent::Change => {
                let timer = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(350));
                view.pending_input = Some(cx.spawn(async move |view, cx| {
                    timer.await;
                    let _ = view.update(cx, |view, cx| view.save(cx));
                }));
            }
            InputEvent::Blur | InputEvent::PressEnter { .. } => {
                view.pending_input = None;
                view.save(cx);
            }
            InputEvent::Focus => {}
        }
    })
    .detach();
    field
}

#[derive(Default)]
struct Rules {
    keep_legacy_times: bool,
    daily: Vec<DailyTimeRule>,
    timer: Option<TimerRule>,
    week: std::collections::BTreeMap<Weekday, SchemeTarget>,
    input: InputRule,
}

impl Rules {
    fn save(self) -> Result<(), String> {
        let paths = SchedulePaths::default_from_env().map_err(|e| e.to_string())?;
        ScheduleStore::new(paths)
            .update(move |doc| {
                if let Some(timer) = self.timer {
                    doc.upsert_timer(timer)?;
                } else {
                    doc.delete_timer();
                }
                doc.set_week_schedule(&self.week)?;
                if self.input.is_empty() {
                    doc.delete_input_rule();
                } else {
                    doc.set_input_rule(self.input)?;
                }
                if !self.keep_legacy_times {
                    while doc.delete_daily_time_by_mode(MODE_TIME)? {}
                }
                for mode in [MODE_LIGHT, MODE_DARK] {
                    if !self.daily.iter().any(|rule| rule.mode == mode) {
                        while doc.delete_daily_time_by_mode(mode)? {}
                    }
                }
                for rule in self.daily {
                    doc.upsert_daily_time_by_mode(rule)?;
                }
                Ok(())
            })
            .map_err(|e| e.to_string())
    }
}

pub struct SwitchingView {
    mode: Option<Mode>,
    times: [Entity<InputState>; 2],
    daily: [Picker; 2],
    interval: Entity<InputState>,
    unit: Picker,
    order: Picker,
    timer_filter: Entity<ComboboxState<Vec<Choice>>>,
    week: [Picker; 7],
    input: [Picker; 3],
    error: Option<String>,
    saving: bool,
    queued: Option<Rules>,
    pending_input: Option<Task<()>>,
}

impl SwitchingView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut error = None;
        let doc = SchedulePaths::default_from_env()
            .map_err(|e| e.to_string())
            .and_then(|paths| ScheduleStore::new(paths).load().map_err(|e| e.to_string()))
            .unwrap_or_else(|e| {
                error = Some(e);
                ScheduleDocument::new()
            });
        let schemes = available_schemes().unwrap_or_else(|e| {
            error = Some(e.to_string());
            Vec::new()
        });
        let daily = doc.daily_time_rules();
        let week = doc.week_rules();
        let input = doc.input_rule();
        let timer = doc.timer_rule();
        let mode = if input.is_some() {
            Some(Mode::Input)
        } else if timer.is_some() {
            Some(Mode::Timer)
        } else if !week.is_empty() {
            Some(Mode::Week)
        } else if !daily.is_empty() {
            Some(Mode::Daily)
        } else {
            None
        };
        let input = input.map(|(_, rule)| rule).unwrap_or_default();
        let timer = timer
            .map(|(_, rule)| rule)
            .unwrap_or_else(|| TimerRule::new(300, TimerOrder::Sequential, vec![]));
        let (interval, unit) = timer.display_interval();
        let timer_filter = cx.new(|cx| {
            let mut filter = ComboboxState::new(schemes.clone(), vec![], window, cx).multiple(true);
            filter.set_selected_values(&timer.selected_schemes, window, cx);
            filter
        });
        cx.subscribe(
            &timer_filter,
            |view, _, event: &ComboboxEvent<Vec<Choice>>, cx| {
                if view.mode == Some(Mode::Timer) && matches!(event, ComboboxEvent::Change(_)) {
                    view.save(cx);
                }
            },
        )
        .detach();
        let daily_rules = [MODE_LIGHT, MODE_DARK].map(|mode| {
            daily
                .iter()
                .find(|(_, rule)| rule.mode == mode)
                .map(|(_, rule)| rule)
        });
        let daily_slots = daily_rules.map(|rule| {
            let current = rule.map(|rule| rule.scheme.as_str());
            picker(
                choices(&schemes, true, current),
                current,
                Mode::Daily,
                window,
                cx,
            )
        });
        let options = |labels: [&str; 2]| {
            labels
                .map(|label| Choice {
                    label: label.into(),
                    key: label.into(),
                })
                .to_vec()
        };
        Self {
            mode,
            times: std::array::from_fn(|i| {
                text_entry(
                    daily_rules[i]
                        .map(|rule| rule.time.clone())
                        .unwrap_or_else(|| ["08:00", "18:00"][i].to_owned()),
                    Mode::Daily,
                    window,
                    cx,
                )
            }),
            daily: daily_slots,
            interval: text_entry(interval.to_string(), Mode::Timer, window, cx),
            unit: picker(
                options(["秒", "分钟"]),
                Some(unit.label_zh()),
                Mode::Timer,
                window,
                cx,
            ),
            order: picker(
                options(["顺序", "随机"]),
                Some(timer.order.as_str()),
                Mode::Timer,
                window,
                cx,
            ),
            timer_filter,
            week: Weekday::ALL.map(|day| {
                let current = week.get(&day).map(SchemeTarget::as_str);
                picker(
                    choices(&schemes, true, current),
                    current,
                    Mode::Week,
                    window,
                    cx,
                )
            }),
            input: InputStateKind::ALL.map(|kind| {
                let current = input.get(kind);
                picker(
                    choices(&schemes, false, current),
                    current,
                    Mode::Input,
                    window,
                    cx,
                )
            }),
            error,
            saving: false,
            queued: None,
            pending_input: None,
        }
    }

    pub fn refresh_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let schemes = match available_schemes() {
            Ok(schemes) => schemes,
            Err(e) => {
                self.error = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        for (field, random) in self
            .daily
            .iter()
            .chain(&self.week)
            .map(|field| (field, true))
            .chain(self.input.iter().map(|field| (field, false)))
        {
            field.update(cx, |picker, cx| {
                let items = choices(
                    &schemes,
                    random,
                    picker.selected_value().map(String::as_str),
                );
                picker.set_items(items, window, cx);
            });
        }
        self.timer_filter.update(cx, |filter, cx| {
            let selected = filter.selected_values();
            filter.set_items(schemes, window, cx);
            filter.set_selected_values(&selected, window, cx);
        });
    }

    fn rules(&self, cx: &App) -> Result<Rules, String> {
        let mut rules = Rules::default();
        let value = |field: &Picker| field.read(cx).selected_value().cloned();
        match self.mode {
            Some(Mode::Daily) => {
                rules.keep_legacy_times = true;
                for (i, mode) in [MODE_LIGHT, MODE_DARK].into_iter().enumerate() {
                    if let Some(key) = value(&self.daily[i]) {
                        let rule = DailyTimeRule::new(
                            mode,
                            self.times[i].read(cx).value().to_string(),
                            SchemeTarget::named(key),
                        );
                        rules
                            .daily
                            .push(rule.validate().map_err(|e| e.to_string())?);
                    }
                }
            }
            Some(Mode::Timer) => {
                let interval = self
                    .interval
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| "请输入正整数间隔")?;
                let unit = if value(&self.unit).as_deref() == Some("分钟") {
                    IntervalUnit::Minutes
                } else {
                    IntervalUnit::Seconds
                };
                let order = value(&self.order)
                    .as_deref()
                    .and_then(TimerOrder::parse)
                    .unwrap_or(TimerOrder::Sequential);
                rules.timer = Some(
                    TimerRule::from_unit(
                        interval,
                        unit,
                        order,
                        self.timer_filter.read(cx).selected_values(),
                    )
                    .map_err(|e| e.to_string())?,
                );
            }
            Some(Mode::Week) => {
                for (day, field) in Weekday::ALL.into_iter().zip(&self.week) {
                    if let Some(key) = value(field) {
                        rules.week.insert(day, SchemeTarget::named(key));
                    }
                }
            }
            Some(Mode::Input) => {
                for (kind, field) in InputStateKind::ALL.into_iter().zip(&self.input) {
                    rules.input.set(kind, value(field));
                }
            }
            None => {}
        }
        Ok(rules)
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        match self.rules(cx) {
            Ok(rules) => self.queued = Some(rules),
            Err(error) => {
                self.error = Some(error);
                self.queued = None;
            }
        }
        cx.notify();
        if !self.saving {
            self.save_next(cx);
        }
    }

    fn save_next(&mut self, cx: &mut Context<Self>) {
        let Some(rules) = self.queued.take() else {
            return;
        };
        self.saving = true;
        let task = cx.background_spawn(async move { rules.save() });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                view.saving = false;
                if let Err(error) = result {
                    view.error = Some(error);
                }
                view.save_next(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn time_input(&self, index: usize, cx: &Context<Self>) -> Input {
        let view = cx.entity().downgrade();
        let menu = Button::new(("time-options", index))
            .label("⌄")
            .ghost()
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.scrollable(true).max_h(px(280.0));
                for half_hour in 0..48 {
                    let time = format!("{:02}:{:02}", half_hour / 2, (half_hour % 2) * 30);
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(time.clone()).on_click(
                        move |_, window, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.times[index].update(cx, |input, cx| {
                                    input.set_value(time.clone(), window, cx)
                                });
                                if view.mode == Some(Mode::Daily) {
                                    view.save(cx);
                                }
                            });
                        },
                    ));
                }
                menu
            });
        Input::new(&self.times[index]).suffix(menu)
    }

    fn heading(&self, mode: Mode, label: &'static str, cx: &mut Context<Self>) -> Div {
        let checked = self.mode == Some(mode);
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
            .child(
                Switch::new(label)
                    .checked(checked)
                    .color(rgb(0x508bff))
                    .on_change(cx.listener(move |view, enabled: &bool, _, cx| {
                        view.mode = enabled.then_some(mode);
                        view.save(cx);
                    })),
            )
    }
}

impl Render for SwitchingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = || {
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .bg(rgb(0xfbfcfd))
                .rounded_md()
                .border_1()
                .border_color(rgb(0xe9edf2))
                .px_4()
                .py_3()
                .flex_shrink_0()
        };
        let slot = |label: &'static str, picker: &Picker| {
            div()
                .flex()
                .items_center()
                .child(div().flex_1().child(label))
                .child(
                    div().flex_1().min_w_0().child(
                        Select::new(picker)
                            .accessibility_label(label)
                            .placeholder("")
                            .cleanable(true),
                    ),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.0))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(20.0))
                    .child("方案切换"),
            )
            .child("仅可启用一种，修改自动保存。")
            .children(
                self.error
                    .clone()
                    .map(|message| div().text_color(rgb(0xb73631)).child(message)),
            )
            .child(
                card()
                    .child(self.heading(Mode::Daily, "时间切换", cx))
                    .children(["亮色模式", "暗色模式"].into_iter().enumerate().map(
                        |(i, label)| {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().w(px(55.0)).child(label))
                                .child(div().min_w_0().flex_1().child(self.time_input(i, cx)))
                                .child(
                                    div().w(px(220.0)).child(
                                        Select::new(&self.daily[i])
                                            .accessibility_label(label)
                                            .placeholder("")
                                            .cleanable(true),
                                    ),
                                )
                        },
                    )),
            )
            .child(
                card().child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(self.heading(Mode::Timer, "计时切换", cx))
                        .child("每")
                        .child(div().w(px(122.0)).child(NumberInput::new(&self.interval)))
                        .child(div().w(px(90.0)).child(Select::new(&self.unit)))
                        .child(div().w(px(156.0)).child(Select::new(&self.order)))
                        .children((self.mode == Some(Mode::Timer)).then(|| {
                            div().flex_1().min_w(px(180.0)).child(
                                Combobox::new(&self.timer_filter)
                                    .placeholder("全部方案")
                                    .cleanable(true),
                            )
                        })),
                ),
            )
            .child(
                card()
                    .child(self.heading(Mode::Week, "星期切换", cx))
                    .child(
                        div().grid().grid_cols(2).gap_1p5().children(
                            Weekday::ALL
                                .into_iter()
                                .zip(&self.week)
                                .map(|(day, picker)| slot(day.label_zh(), picker)),
                        ),
                    ),
            )
            .child(
                card()
                    .child(self.heading(Mode::Input, "中英文切换", cx))
                    .child(
                        div().grid().grid_cols(2).gap_1p5().child(
                            div().flex().flex_col().gap_1p5().children(
                                InputStateKind::ALL
                                    .into_iter()
                                    .zip(&self.input)
                                    .map(|(kind, picker)| slot(kind.label_zh(), picker)),
                            ),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgb(0x5e769b))
                            .child("跟随输入法，大写锁定优先。"),
                    ),
            )
    }
}
