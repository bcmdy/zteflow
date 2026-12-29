//! 平台相关的窗口能力：置顶、显示/隐藏。
//!
//! GPUI 0.3.0 未暴露 always-on-top 接口，这里按平台自行实现：
//! - Windows：`SetWindowPos` + `HWND_TOPMOST` / `HWND_NOTOPMOST`
//! - 其它平台：暂不支持（返回 `false`，UI 上隐藏置顶入口）

use gpui::Window;

/// 取得原生窗口句柄（仅 Windows 有意义）。
#[cfg(windows)]
pub fn hwnd(window: &Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    // 注意：gpui::Window 还有一个同名固有方法 window_handle() -> AnyWindowHandle，
    // 会遮蔽 trait 方法，这里必须用完全限定语法调用 trait 版本。
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => {
            Some(win32.hwnd.get() as windows_sys::Win32::Foundation::HWND)
        }
        _ => None,
    }
}

/// 设置窗口是否始终置顶。返回是否成功。
#[cfg(windows)]
pub fn set_always_on_top(window: &Window, on: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };

    let Some(hwnd) = hwnd(window) else {
        return false;
    };
    let insert_after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: hwnd 来自当前窗口，调用期间窗口有效。
    unsafe { SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) != 0 }
}

#[cfg(not(windows))]
pub fn set_always_on_top(_window: &Window, _on: bool) -> bool {
    false
}

/// 当前平台是否支持置顶。
pub const ALWAYS_ON_TOP_SUPPORTED: bool = cfg!(windows);

/// 显示 / 隐藏窗口（Windows 用 Win32 API，避免 GPUI 隐藏后无法再显示）。
#[cfg(windows)]
pub fn set_window_visible(window: &Window, visible: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_RESTORE, ShowWindowAsync};

    let Some(hwnd) = hwnd(window) else {
        return;
    };
    // SAFETY: hwnd 来自当前窗口，调用期间窗口有效。
    unsafe {
        ShowWindowAsync(hwnd, if visible { SW_RESTORE } else { SW_HIDE });
    }
}

#[cfg(not(windows))]
pub fn set_window_visible(_window: &Window, _visible: bool) {}
