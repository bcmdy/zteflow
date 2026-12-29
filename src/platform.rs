//! 平台相关的窗口能力：置顶、显示/隐藏、整体透明度。
//!
//! GPUI 0.3.0 未暴露 always-on-top / 整体透明度接口，这里按平台自行实现：
//! - Windows：置顶用 `SetWindowPos(HWND_TOPMOST)`；透明度用 `WS_EX_LAYERED` + `SetLayeredWindowAttributes`
//! - 其它平台：不支持，返回 `false` / 无操作

use gpui::Window;

/// 取得原生窗口句柄（仅 Windows 有意义）。
#[cfg(windows)]
pub fn hwnd(window: &Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    // 注意：gpui::Window 还有同名固有方法 window_handle() -> AnyWindowHandle，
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

/// 当前平台是否支持置顶与透明度。
pub const WINDOW_EFFECTS_SUPPORTED: bool = cfg!(windows);

/// 显示 / 隐藏窗口。
///
/// Windows 下用 `ShowWindowAsync(SW_HIDE / SW_RESTORE)`：隐藏后 HWND 保留，
/// 托盘或菜单可以再次 `SW_RESTORE` 显示。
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

/// 设置窗口整体透明度（0–100，100 = 完全不透明）。
///
/// Windows 通过 `WS_EX_LAYERED` + `SetLayeredWindowAttributes(LWA_ALPHA)` 实现；
/// 注意 layered 窗口会改变合成方式，但只影响本窗口，不影响 GPUI 的绘制内容。
#[cfg(windows)]
pub fn set_window_opacity(window: &Window, percent: u8) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW,
        WS_EX_LAYERED,
    };

    let Some(hwnd) = hwnd(window) else {
        return false;
    };
    let alpha = ((percent.min(100) as u16 * 255) / 100) as u8;
    // SAFETY: hwnd 来自当前窗口，调用期间窗口有效。
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_LAYERED == 0
            && SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex_style | WS_EX_LAYERED) as isize) == 0
            && std::io::Error::last_os_error().raw_os_error() != Some(0)
        {
            return false;
        }
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) != 0
    }
}

#[cfg(not(windows))]
pub fn set_window_opacity(_window: &Window, _percent: u8) -> bool {
    false
}

/// 把百分比限制在 20–100（避免窗口完全看不见）。
pub fn clamp_opacity(percent: u8) -> u8 {
    percent.clamp(20, 100)
}

#[cfg(test)]
mod tests {
    use super::clamp_opacity;

    #[test]
    fn opacity_is_clamped() {
        assert_eq!(clamp_opacity(0), 20);
        assert_eq!(clamp_opacity(19), 20);
        assert_eq!(clamp_opacity(50), 50);
        assert_eq!(clamp_opacity(100), 100);
        assert_eq!(clamp_opacity(255), 100);
    }
}
