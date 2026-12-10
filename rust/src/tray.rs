use gpui_kit::{AnyWindowHandle, App, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{error::Error, ffi::c_void, sync::Arc};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

enum Command {
    Show,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    commands: async_channel::Receiver<Command>,
}

impl Tray {
    pub fn create() -> Result<Self, Box<dyn Error>> {
        let icon = image::load_from_memory_with_format(
            include_bytes!("../../icon.png"),
            image::ImageFormat::Png,
        )?
        .resize(32, 32, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
        let (width, height) = icon.dimensions();
        let menu = Menu::new();
        menu.append(&MenuItem::with_id("show", "打开鼠标指针管理器", true, None))?;
        menu.append(&MenuItem::with_id("quit", "退出", true, None))?;
        let icon = TrayIconBuilder::new()
            .with_icon(Icon::from_rgba(icon.into_raw(), width, height)?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("鼠标指针管理器")
            .build()?;
        let (send, commands) = async_channel::bounded(8);
        let clicks = send.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = clicks.try_send(Command::Show);
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let command = match event.id.0.as_str() {
                "show" => Command::Show,
                "quit" => Command::Quit,
                _ => return,
            };
            let _ = send.try_send(command);
        })));
        Ok(Self { icon, commands })
    }

    pub fn run(self, window: AnyWindowHandle, cx: &App) {
        cx.spawn(async move |cx| {
            let Self {
                icon: _icon,
                commands,
            } = self;
            while let Ok(command) = commands.recv().await {
                let quit = cx.update(|cx| match command {
                    Command::Show => {
                        let _ = window.update(cx, |_, window, _| {
                            set_visible(window, true);
                            window.activate_window();
                        });
                        false
                    }
                    Command::Quit => {
                        cx.quit();
                        true
                    }
                });
                if quit {
                    break;
                }
            }
        })
        .detach();
    }
}

pub fn set_visible(window: &Window, show: bool) -> bool {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    // The Window borrow keeps its HWND alive for the call.
    unsafe { ShowWindow(handle.hwnd.get() as *mut c_void, if show { 9 } else { 0 }) };
    true
}

#[link(name = "user32")]
unsafe extern "system" {
    fn ShowWindow(window: *mut c_void, command: i32) -> i32;
}
