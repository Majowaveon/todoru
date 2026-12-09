#[derive(Debug, Clone, Copy)]
pub struct WorkArea {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl Default for WorkArea {
    fn default() -> Self {
        Self {
            left: 0,
            top: 0,
            width: 1920,
            height: 1040,
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::WorkArea;
    use std::ptr;
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, POINT, RECT};
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST,
        SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };

    const CF_UNICODETEXT: u32 = 13;
    const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const RUN_VALUE: &str = "todoru";

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn get_work_area() -> WorkArea {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        unsafe {
            if SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                (&mut rect as *mut RECT).cast(),
                0,
            ) != 0
            {
                return WorkArea {
                    left: rect.left,
                    top: rect.top,
                    width: (rect.right - rect.left).max(640),
                    height: (rect.bottom - rect.top).max(480),
                };
            }
        }
        WorkArea::default()
    }

    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut pt) != 0 {
                return Some((pt.x, pt.y));
            }
        }
        None
    }

    /// Hide window from Windows taskbar & Alt+Tab while keeping it topmost.
    pub fn apply_tool_window_style(title: &str) {
        let wide = to_wide(title);
        unsafe {
            let hwnd = FindWindowW(ptr::null(), wide.as_ptr());
            if hwnd.is_null() {
                return;
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next = (ex | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// Native Win32 clipboard copy (instant, zero console flash).
    pub fn copy_text_to_clipboard(text: &str) -> bool {
        let wide = to_wide(text);
        let bytes = wide.len() * std::mem::size_of::<u16>();
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return false;
            }
            EmptyClipboard();
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if hmem.is_null() {
                CloseClipboard();
                return false;
            }
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                CloseClipboard();
                return false;
            }
            ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(hmem);
            let ok = !SetClipboardData(CF_UNICODETEXT, hmem).is_null();
            CloseClipboard();
            ok
        }
    }

    pub fn is_autostart_enabled() -> bool {
        let key_w = to_wide(RUN_KEY);
        let val_w = to_wide(RUN_VALUE);
        unsafe {
            let mut hkey: HKEY = ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, key_w.as_ptr(), 0, KEY_READ, &mut hkey)
                != ERROR_SUCCESS
            {
                return false;
            }
            let mut data_type: u32 = 0;
            let mut data_len: u32 = 0;
            let res = RegQueryValueExW(
                hkey,
                val_w.as_ptr(),
                ptr::null_mut(),
                &mut data_type,
                ptr::null_mut(),
                &mut data_len,
            );
            RegCloseKey(hkey);
            res == ERROR_SUCCESS && data_len > 2
        }
    }

    pub fn set_autostart_enabled(enabled: bool) -> bool {
        let key_w = to_wide(RUN_KEY);
        let val_w = to_wide(RUN_VALUE);
        unsafe {
            let mut hkey: HKEY = ptr::null_mut();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                key_w.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let ok = if enabled {
                match std::env::current_exe() {
                    Ok(exe) => {
                        let cmd = format!("\"{}\"", exe.display());
                        let cmd_w = to_wide(&cmd);
                        let byte_len = (cmd_w.len() * std::mem::size_of::<u16>()) as u32;
                        RegSetValueExW(
                            hkey,
                            val_w.as_ptr(),
                            0,
                            REG_SZ,
                            cmd_w.as_ptr().cast(),
                            byte_len,
                        ) == ERROR_SUCCESS
                    }
                    Err(_) => false,
                }
            } else {
                let res = RegDeleteValueW(hkey, val_w.as_ptr());
                res == ERROR_SUCCESS || res == 2 // ERROR_FILE_NOT_FOUND
            };
            RegCloseKey(hkey);
            ok
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::WorkArea;

    pub fn get_work_area() -> WorkArea {
        WorkArea::default()
    }

    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        None
    }

    pub fn apply_tool_window_style(_title: &str) {}

    pub fn copy_text_to_clipboard(_text: &str) -> bool {
        false
    }

    pub fn is_autostart_enabled() -> bool {
        false
    }

    pub fn set_autostart_enabled(_enabled: bool) -> bool {
        false
    }
}

pub use imp::{
    apply_tool_window_style, copy_text_to_clipboard, get_cursor_pos, get_work_area,
    is_autostart_enabled, set_autostart_enabled,
};
