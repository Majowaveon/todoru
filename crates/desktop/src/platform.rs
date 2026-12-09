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
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST,
        SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW,
    };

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
        let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());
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

    pub fn copy_text_to_clipboard(text: &str) {
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Set-Clipboard -Value $input"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .and_then(|mut child| {
                use std::io::Write;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                child.wait()
            });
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

    pub fn copy_text_to_clipboard(_text: &str) {}
}

pub use imp::{apply_tool_window_style, copy_text_to_clipboard, get_cursor_pos, get_work_area};
