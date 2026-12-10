use gpui_kit::{
    component::{
        button::Button,
        checkbox::Checkbox,
        input::{Input, InputState},
    },
    *,
};
use mousepointer::{
    cursor_apply::CursorStoragePaths,
    schedule_editor::{
        DailyTimeRule, InputStateKind, ScheduleStore, SchemeTarget, TimerOrder, TimerRule, Weekday,
    },
    scheduler_runtime::SchedulePaths,
    shell_associations::{
        JsonAssociationSettingsStore, ShellAssociationService, Win32ClassRegistry,
    },
    update::{self, CurlTransport, ReleaseAsset},
};

type Associations = ShellAssociationService<Win32ClassRegistry, JsonAssociationSettingsStore>;

pub struct SettingsView {
    target: Entity<InputState>,
    rule: Entity<InputState>,
    cursor_assoc: bool,
    inf_assoc: bool,
    result: Option<String>,
    selected_key: Option<String>,
    update_asset: Option<ReleaseAsset>,
    update_busy: bool,
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let associations = associations().ok();
        Self {
            target: cx.new(|cx| InputState::new(window, cx).placeholder("方案存储键")),
            rule: cx.new(|cx| {
                InputState::new(window, cx).placeholder("秒数、HH:MM、星期 1–7 或 zh/en/upper")
            }),
            cursor_assoc: associations
                .as_ref()
                .and_then(|service| service.is_cursor_file_association_enabled().ok())
                .unwrap_or(false),
            inf_assoc: associations
                .as_ref()
                .and_then(|service| service.is_inf_file_association_enabled().ok())
                .unwrap_or(false),
            result: None,
            selected_key: None,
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

    fn save_rule(&mut self, operation: ScheduleAction, cx: &mut Context<Self>) {
        let rule = self.rule.read(cx).value().trim().to_owned();
        let mut target = self.target.read(cx).value().trim().to_owned();
        if target.is_empty()
            && matches!(
                operation,
                ScheduleAction::Daily | ScheduleAction::Week | ScheduleAction::Input
            )
        {
            target = self.selected_key.clone().unwrap_or_default();
        }
        let task = cx.background_spawn(async move { operation.run(&rule, &target) });
        cx.spawn(async move |view, cx| {
            let outcome = task.await;
            let _ = view.update(cx, |view, cx| {
                view.result =
                    Some(outcome.map_or_else(|error| error, |()| "已更新切换计划".into()));
                cx.notify();
            });
        })
        .detach();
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

    pub fn select_key(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        self.selected_key = key;
        cx.notify();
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

#[derive(Clone, Copy)]
enum ScheduleAction {
    Timer(TimerOrder),
    DisableTimer,
    Daily,
    Week,
    Input,
}

impl ScheduleAction {
    fn run(self, rule: &str, target: &str) -> Result<(), String> {
        let store = ScheduleStore::new(
            SchedulePaths::default_from_env().map_err(|error| error.to_string())?,
        );
        let scheme = || {
            SchemeTarget::from_legacy_str(target).ok_or_else(|| "请输入目标方案存储键".to_owned())
        };
        match self {
            Self::Timer(order) => {
                let seconds = rule.parse().map_err(|_| "请输入间隔秒数".to_owned())?;
                let schemes = (!target.is_empty())
                    .then(|| target.to_owned())
                    .into_iter()
                    .collect();
                store
                    .upsert_timer(TimerRule::new(seconds, order, schemes))
                    .map(|_| ())
            }
            Self::DisableTimer => store.delete_timer().map(|_| ()),
            Self::Daily => store
                .add_daily_time(DailyTimeRule::at_time(rule, scheme()?))
                .map(|_| ()),
            Self::Week => {
                let day = rule
                    .parse::<u8>()
                    .ok()
                    .filter(|day| (1..=7).contains(day))
                    .ok_or_else(|| "星期请输入 1 到 7，周一为 1".to_owned())?;
                let day = Weekday::from_index(day - 1).map_err(|error| error.to_string())?;
                store.set_week_day(day, scheme()?)
            }
            Self::Input => {
                let state = InputStateKind::parse(rule).map_err(|error| error.to_string())?;
                store
                    .set_input_state(state, (!target.is_empty()).then_some(target))
                    .map(|_| ())
            }
        }
        .map_err(|error| error.to_string())
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let actions = [
            ("顺序间隔", ScheduleAction::Timer(TimerOrder::Sequential)),
            ("随机间隔", ScheduleAction::Timer(TimerOrder::Random)),
            ("停用间隔", ScheduleAction::DisableTimer),
            ("添加每日切换", ScheduleAction::Daily),
            ("保存星期切换", ScheduleAction::Week),
            ("保存输入状态切换", ScheduleAction::Input),
        ];
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_lg().child("切换与文件关联"))
            .child(Input::new(&self.target))
            .child(Input::new(&self.rule))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .children(actions.into_iter().enumerate().map(
                        |(index, (label, operation))| {
                            Button::new(("schedule", index)).label(label).on_click(
                                cx.listener(move |view, _, _, cx| view.save_rule(operation, cx)),
                            )
                        },
                    )),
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
            .children((!self.update_busy).then(|| {
                let download = self.update_asset.is_some();
                Button::new("release-update")
                    .label(if download {
                        "下载更新"
                    } else {
                        "检查更新"
                    })
                    .on_click(cx.listener(move |view, _, _, cx| view.update_release(download, cx)))
            }))
            .children(
                self.result
                    .as_ref()
                    .map(|result| div().child(result.clone())),
            )
    }
}
