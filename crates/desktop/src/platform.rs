#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl WorkArea {
    pub fn right(self) -> i32 {
        self.left + self.width
    }

    pub fn bottom(self) -> i32 {
        self.top + self.height
    }

    pub fn contains_point(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right() && y >= self.top && y < self.bottom()
    }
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

/// True only if no other monitor shares the left border of `mon`.
pub fn is_outer_left_edge(mon: WorkArea, all: &[WorkArea]) -> bool {
    !all.iter().any(|o| {
        *o != mon
            && (o.right() - mon.left).abs() <= 16
            && o.top < mon.bottom()
            && o.bottom() > mon.top
    })
}

/// True only if no other monitor shares the right border of `mon`.
pub fn is_outer_right_edge(mon: WorkArea, all: &[WorkArea]) -> bool {
    !all.iter().any(|o| {
        *o != mon
            && (o.left - mon.right()).abs() <= 16
            && o.top < mon.bottom()
            && o.bottom() > mon.top
    })
}

pub fn monitor_at_point(x: i32, y: i32, all: &[WorkArea]) -> WorkArea {
    if let Some(m) = all.iter().copied().find(|m| m.contains_point(x, y)) {
        return m;
    }
    // Nearest monitor fallback
    all.iter()
        .copied()
        .min_by_key(|m| {
            let cx = x.clamp(m.left, m.right());
            let cy = y.clamp(m.top, m.bottom());
            ((x - cx) as i64).pow(2) + ((y - cy) as i64).pow(2)
        })
        .unwrap_or_else(get_primary_work_area)
}

#[cfg(target_os = "windows")]
mod imp {
    use super::WorkArea;
    use std::ptr;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{
        BOOL, CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, LPARAM,
        POINT, RECT,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowW, GW_OWNER, GWL_EXSTYLE, GetCursorPos, GetForegroundWindow,
        GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, HWND_TOPMOST, IsWindowVisible,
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

    static MUTEX_HANDLE: AtomicIsize = AtomicIsize::new(0);

    pub fn acquire_single_instance(wait_post_update: bool) -> bool {
        let name = to_wide("Local\\io.todoru.desktop.singleton");
        let attempts = if wait_post_update { 25 } else { 1 };
        for i in 0..attempts {
            unsafe {
                let h = CreateMutexW(ptr::null(), 1, name.as_ptr());
                if h.is_null() {
                    return true;
                }
                if GetLastError() != ERROR_ALREADY_EXISTS {
                    MUTEX_HANDLE.store(h as isize, Ordering::SeqCst);
                    return true;
                }
                CloseHandle(h);
            }
            if i + 1 < attempts {
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
        }
        false
    }

    pub fn release_single_instance() {
        let raw = MUTEX_HANDLE.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                CloseHandle(raw as HANDLE);
            }
        }
    }

    pub fn get_primary_work_area() -> WorkArea {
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

    unsafe extern "system" fn enum_mon_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let list = unsafe { &mut *(data as *mut Vec<WorkArea>) };
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(hmon, &mut info) } != 0 {
            let r = info.rcWork;
            list.push(WorkArea {
                left: r.left,
                top: r.top,
                width: (r.right - r.left).max(320),
                height: (r.bottom - r.top).max(240),
            });
        }
        1
    }

    pub fn list_monitors() -> Vec<WorkArea> {
        let mut list: Vec<WorkArea> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                ptr::null_mut(),
                ptr::null(),
                Some(enum_mon_proc),
                (&mut list as *mut Vec<WorkArea>) as LPARAM,
            );
        }
        if list.is_empty() {
            list.push(get_primary_work_area());
        }
        list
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

    pub fn is_lbutton_down() -> bool {
        unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0 }
    }

    /// True if the OS foreground window belongs to this process.
    pub fn is_window_foreground() -> bool {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return false;
            }
            let mut fg_pid: u32 = 0;
            GetWindowThreadProcessId(fg, &mut fg_pid);
            fg_pid == GetCurrentProcessId()
        }
    }

    unsafe extern "system" fn find_own_hwnd_proc(
        hwnd: windows_sys::Win32::Foundation::HWND,
        data: LPARAM,
    ) -> BOOL {
        unsafe {
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == GetCurrentProcessId()
                && IsWindowVisible(hwnd) != 0
                && GetWindow(hwnd, GW_OWNER).is_null()
            {
                let out = &mut *(data as *mut windows_sys::Win32::Foundation::HWND);
                *out = hwnd;
                return 0;
            }
        }
        1
    }

    pub fn apply_tool_window_style(title: &str) {
        let wide = to_wide(title);
        unsafe {
            let mut hwnd: windows_sys::Win32::Foundation::HWND = ptr::null_mut();
            EnumWindows(
                Some(find_own_hwnd_proc),
                (&mut hwnd as *mut windows_sys::Win32::Foundation::HWND) as LPARAM,
            );
            if hwnd.is_null() {
                hwnd = FindWindowW(ptr::null(), wide.as_ptr());
            }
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
                res == ERROR_SUCCESS || res == 2
            };
            RegCloseKey(hkey);
            ok
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::WorkArea;

    pub fn acquire_single_instance(_wait_post_update: bool) -> bool {
        true
    }

    pub fn release_single_instance() {}

    pub fn get_primary_work_area() -> WorkArea {
        WorkArea::default()
    }

    pub fn list_monitors() -> Vec<WorkArea> {
        vec![WorkArea::default()]
    }

    pub fn get_cursor_pos() -> Option<(i32, i32)> {
        None
    }

    pub fn is_lbutton_down() -> bool {
        false
    }

    pub fn is_window_foreground() -> bool {
        true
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
    acquire_single_instance, apply_tool_window_style, copy_text_to_clipboard, get_cursor_pos,
    get_primary_work_area, is_autostart_enabled, is_lbutton_down, is_window_foreground,
    list_monitors, release_single_instance, set_autostart_enabled,
};
