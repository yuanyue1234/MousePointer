//! A temporary cursor owned by the preview area. Never changes the system scheme.
use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::c_void, io, os::windows::ffi::OsStrExt, path::Path};

type Handle = *mut c_void;
type Subclass = unsafe extern "system" fn(Handle, u32, usize, isize, usize, usize) -> isize;

#[link(name = "user32")]
unsafe extern "system" {
    fn LoadImageW(
        instance: Handle,
        path: *const u16,
        kind: u32,
        w: i32,
        h: i32,
        flags: u32,
    ) -> Handle;
    fn SetCursor(cursor: Handle) -> Handle;
    fn GetCursor() -> Handle;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn DestroyCursor(cursor: Handle) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
}

#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(hwnd: Handle, proc: Subclass, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(hwnd: Handle, proc: Subclass, id: usize) -> i32;
    fn DefSubclassProc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
}

// GPUI resets the cursor on every WM_SETCURSOR. While hovering, handle only
// client-area cursor messages on this window. No pointer to Rust state escapes.
unsafe extern "system" fn preview_proc(
    hwnd: Handle,
    msg: u32,
    w: usize,
    l: isize,
    id: usize,
    data: usize,
) -> isize {
    const WM_SETCURSOR: u32 = 0x20;
    const WM_NCDESTROY: u32 = 0x82;
    const HTCLIENT: u16 = 1;
    unsafe {
        if msg == WM_SETCURSOR && w == hwnd as usize && l as u16 == HTCLIENT {
            SetCursor(data as Handle);
            return 1;
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, preview_proc, id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

pub struct TrialCursor {
    hwnd: Handle,
    cursor: Handle,
}

impl TrialCursor {
    pub fn enter(window: &Window, path: &Path, requested: u32, base: u32) -> io::Result<Self> {
        let handle = HasWindowHandle::window_handle(window)
            .map_err(|_| io::Error::other("无法获取预览窗口"))?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("需要 Windows 窗口"));
        };
        let hwnd = handle.hwnd.get() as Handle;
        let path = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        // Windows applies its own magnification. Only compensate for a pending
        // adjustment when real-time updates are disabled.
        let native = unsafe { GetSystemMetrics(13) }.max(1) as u32;
        let base = base.max(1);
        let side = ((native * requested + base / 2) / base).clamp(1, 256) as i32;
        unsafe {
            let cursor = LoadImageW(std::ptr::null_mut(), path.as_ptr(), 2, side, side, 0x10);
            if cursor.is_null() {
                return Err(io::Error::last_os_error());
            }
            if SetWindowSubclass(hwnd, preview_proc, cursor as usize, cursor as usize) == 0 {
                DestroyCursor(cursor);
                return Err(io::Error::other("无法启用窗口预览"));
            }
            SetCursor(cursor);
            Ok(Self { hwnd, cursor })
        }
    }
}

impl Drop for TrialCursor {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(self.hwnd, preview_proc, self.cursor as usize);
            if GetCursor() == self.cursor {
                SetCursor(LoadCursorW(std::ptr::null_mut(), 32512usize as *const u16));
            }
            DestroyCursor(self.cursor);
        }
    }
}
