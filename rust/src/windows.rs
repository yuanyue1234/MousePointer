use std::{
    env,
    ffi::{OsString, c_void},
    io, mem, ptr,
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_NAME: &str = "鼠标指针配置管理器";
const LEGACY_STARTUP_NAME: &str = "MouseCursorThemeBuilder";
pub const MANAGER_WINDOW: &str = "鼠标指针配置管理器";

pub struct ManagerInstance(*mut c_void);

impl Drop for ManagerInstance {
    fn drop(&mut self) {
        // The guard exclusively owns this Win32 handle.
        unsafe { CloseHandle(self.0) };
    }
}

pub fn acquire_manager_instance() -> io::Result<Option<ManagerInstance>> {
    let name = wide_null(r"Local\MousePointer.GPUI.Manager");
    // No initial ownership is needed. Keeping the handle retains the named object.
    let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    let result = io::Error::last_os_error();
    if handle.is_null() {
        return Err(result);
    }
    let guard = ManagerInstance(handle);
    if result.raw_os_error() == Some(183) {
        return Ok(None);
    }
    Ok(Some(guard))
}

pub fn show_running_manager() {
    let title = wide_null(MANAGER_WINDOW);
    for _ in 0..20 {
        // Only the active interactive desktop is searched for the manager window.
        let window = unsafe { FindWindowW(ptr::null(), title.as_ptr()) };
        if !window.is_null() {
            unsafe {
                ShowWindow(window, 9);
                SetForegroundWindow(window);
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn wide_null(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn confirm_scheme_install(text: &str) -> bool {
    let title = wide_null("安装鼠标指针方案");
    let text = wide_null(text);
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            0x0004 | 0x0020,
        ) == 6
    }
}

pub fn show_scheme_install_result(text: &str, error: bool) {
    let title = wide_null("安装鼠标指针方案");
    let text = wide_null(text);
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            if error { 0x0010 } else { 0x0040 },
        )
    };
}

#[derive(Debug, PartialEq, Eq)]
pub struct ActiveCursorScheme {
    pub name: Option<String>,
    pub base_size: Option<u32>,
}

pub fn active_cursor_scheme() -> io::Result<ActiveCursorScheme> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Control Panel\Cursors")?;
    Ok(ActiveCursorScheme {
        name: optional(key.get_value(""))?,
        base_size: Some(crate::cursor_apply::normalize_cursor_size(
            key.get_value("CursorBaseSize").ok(),
            crate::cursor_apply::DEFAULT_CURSOR_SIZE,
        )),
    })
}

#[cfg(feature = "preview")]
pub fn apply_library_scheme(
    library: &std::path::Path,
    key: &str,
    backup: bool,
) -> Result<(), String> {
    apply_library_scheme_with_size(library, key, backup, None)
}

/// Only an explicit, unapplied adjustment in the UI may override the global size.
/// Otherwise the service reads Windows under the apply lock, including scheduled switches.
#[cfg(feature = "preview")]
pub fn apply_library_scheme_with_size(
    library: &std::path::Path,
    key: &str,
    backup: bool,
    cursor_size_pixels: Option<u32>,
) -> Result<(), String> {
    use crate::{
        cursor_apply::{ApplyOptions, CursorApplyService, CursorStoragePaths},
        inf::CURSOR_SCHEME_ORDER,
        preview::validate_cursor_file,
        scheme_store::load_scheme,
    };

    let snapshot =
        load_scheme(library, key, CURSOR_SCHEME_ORDER).map_err(|error| error.to_string())?;
    if snapshot.files.is_empty() {
        return Err("此方案没有可应用的指针".to_owned());
    }
    let files = snapshot
        .files
        .iter()
        .map(|(role, relative)| (role.clone(), snapshot.scheme_dir.join(relative)))
        .collect::<std::collections::BTreeMap<_, _>>();
    for path in files.values() {
        validate_cursor_file(path).map_err(|error| format!("{}：{error}", path.display()))?;
    }
    let paths = CursorStoragePaths::default_from_env().map_err(|error| error.to_string())?;
    CursorApplyService::new_win32(paths)
        .apply_cursor_scheme(
            &snapshot.name,
            &files,
            ApplyOptions {
                backup,
                cursor_size_pixels,
                ..Default::default()
            },
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub fn starts_at_login() -> io::Result<bool> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let Some(key) = optional(user.open_subkey(RUN_KEY))? else {
        return Ok(false);
    };
    Ok(optional::<OsString>(key.get_value(STARTUP_NAME))?.is_some()
        || optional::<OsString>(key.get_value(LEGACY_STARTUP_NAME))?.is_some())
}

pub fn set_start_at_login(enabled: bool) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    if enabled {
        let executable = env::current_exe()?;
        let mut command = OsString::from("\"");
        command.push(executable);
        command.push("\" --background");
        let (key, _) = user.create_subkey(RUN_KEY)?;
        key.set_value(STARTUP_NAME, &command)?;
        optional(key.delete_value(LEGACY_STARTUP_NAME))?;
    } else if let Some(key) = optional(user.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE))? {
        optional(key.delete_value(STARTUP_NAME))?;
        optional(key.delete_value(LEGACY_STARTUP_NAME))?;
    }
    Ok(())
}

pub fn remove_own_startup_entry() -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let Some(key) = optional(
        user.open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE | winreg::enums::KEY_QUERY_VALUE),
    )?
    else {
        return Ok(());
    };
    let Some(command) = optional::<OsString>(key.get_value(STARTUP_NAME))? else {
        return Ok(());
    };
    let mut expected = OsString::from("\"");
    expected.push(env::current_exe()?);
    expected.push("\" --background");
    if command == expected {
        optional(key.delete_value(STARTUP_NAME))?;
    }
    Ok(())
}

#[repr(C)]
struct GuiThreadInfo {
    size: u32,
    flags: u32,
    active: *mut c_void,
    focus: *mut c_void,
    capture: *mut c_void,
    menu_owner: *mut c_void,
    move_size: *mut c_void,
    caret: *mut c_void,
    caret_bounds: [i32; 4],
}

pub fn input_state() -> &'static str {
    // GUI thread and IME windows are borrowed handles. Each message has a bounded wait.
    unsafe {
        if GetKeyState(0x14) & 1 != 0 {
            return "upper";
        }
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return "en";
        }
        let thread = GetWindowThreadProcessId(foreground, ptr::null_mut());
        let mut info: GuiThreadInfo = mem::zeroed();
        info.size = mem::size_of::<GuiThreadInfo>() as u32;
        let focus = if GetGUIThreadInfo(thread, &mut info) != 0 && !info.focus.is_null() {
            info.focus
        } else {
            foreground
        };
        let ime = ImmGetDefaultIMEWnd(focus);
        if ime.is_null() {
            return "en";
        }
        let query = |command| {
            let mut result = 0;
            if SendMessageTimeoutW(ime, 0x0283, command, 0, 0x0002, 15, &mut result) != 0 {
                result
            } else {
                0
            }
        };
        if query(0x0005) != 0 && query(0x0001) & 1 != 0 {
            "zh"
        } else {
            "en"
        }
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetKeyState(key: i32) -> i16;
    fn MessageBoxW(owner: *mut c_void, text: *const u16, title: *const u16, options: u32) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
    fn GetGUIThreadInfo(thread: u32, info: *mut GuiThreadInfo) -> i32;
    fn SendMessageTimeoutW(
        window: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        flags: u32,
        timeout_ms: u32,
        result: *mut usize,
    ) -> isize;
    fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
    fn ShowWindow(window: *mut c_void, command: i32) -> i32;
    fn SetForegroundWindow(window: *mut c_void) -> i32;
}

#[link(name = "imm32")]
unsafe extern "system" {
    fn ImmGetDefaultIMEWnd(window: *mut c_void) -> *mut c_void;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(attributes: *const c_void, initial_owner: i32, name: *const u16)
    -> *mut c_void;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
