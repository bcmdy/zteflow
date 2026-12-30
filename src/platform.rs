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

#[cfg(any(windows, test))]
fn taskbar_style(style: u32) -> u32 {
    // TOOLWINDOW excludes taskbar/Alt+Tab; preserve layered/topmost and all unrelated bits.
    (style | 0x00000080) & !0x00040000
}

#[cfg(windows)]
pub fn set_taskbar_hidden(window: &Window) -> bool {
    use windows_sys::Win32::{
        Foundation::{GetLastError, SetLastError},
        UI::WindowsAndMessaging::*,
    };
    let Some(handle) = hwnd(window) else {
        return false;
    };
    // SAFETY: the HWND belongs to the live GPUI window on the UI thread. No hide/show or activation.
    unsafe {
        SetLastError(0);
        let old = GetWindowLongPtrW(handle, GWL_EXSTYLE);
        if old == 0 && GetLastError() != 0 {
            return false;
        }
        SetLastError(0);
        let previous = SetWindowLongPtrW(handle, GWL_EXSTYLE, taskbar_style(old as u32) as isize);
        if previous == 0 && GetLastError() != 0 {
            return false;
        }
        SetWindowPos(
            handle,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        ) != 0
    }
}

#[cfg(not(windows))]
pub fn set_taskbar_hidden(_window: &Window) -> bool {
    false
}

/// 显示 / 隐藏窗口。
///
/// Windows 下用 `ShowWindowAsync(SW_HIDE / SW_RESTORE)`：隐藏后 HWND 保留，
/// 托盘或菜单可以再次 `SW_RESTORE` 显示。
/// 仅用于已完成初始布局的窗口；不能替代 GPUI 创建时的 `show: true`，
/// 否则 Windows 后端缓存的初始位置与尺寸不会应用。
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

/// Install a client-area aspect ratio constraint without replacing GPUI's window procedure.
#[cfg(windows)]
pub fn install_aspect_ratio(window: &Window, width: f64, height: f64, min: f64, max: f64) -> bool {
    let Some(handle) = hwnd(window) else {
        return false;
    };
    aspect::install(handle, width, height, min, max)
}

#[cfg(not(windows))]
pub fn install_aspect_ratio(
    _window: &Window,
    _width: f64,
    _height: f64,
    _min: f64,
    _max: f64,
) -> bool {
    false
}

/// The same scale must drive both dimensions; small screens may override the preferred minimum.
#[cfg(any(windows, test))]
fn constrained_size(width: f64, height: f64, scale: f64, min: f64, max: f64) -> (i32, i32) {
    let scale = scale.clamp(min.min(max), max);
    (
        (width * scale).round().max(1.0) as i32,
        (height * scale).round().max(1.0) as i32,
    )
}

#[cfg(windows)]
mod aspect {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        },
        UI::{
            HiDpi::GetDpiForWindow,
            Shell::{DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    };
    const ID: usize = 0x5A544546;
    struct Constraint {
        width: f64,
        height: f64,
        min: f64,
        max: f64,
    }

    pub fn install(hwnd: HWND, width: f64, height: f64, min: f64, max: f64) -> bool {
        if ![width, height, min, max]
            .iter()
            .all(|n| n.is_finite() && *n > 0.0)
            || min > max
        {
            return false;
        }
        // SAFETY: this is called on GPUI's UI thread for its live HWND. The Box is owned by the
        // subclass until WM_NCDESTROY; failed installation releases it immediately.
        unsafe {
            let mut old = 0usize;
            if GetWindowSubclass(hwnd, Some(proc), ID, &mut old) != 0 {
                let data = &mut *(old as *mut Constraint);
                *data = Constraint {
                    width,
                    height,
                    min,
                    max,
                };
                return true;
            }
            let data = Box::into_raw(Box::new(Constraint {
                width,
                height,
                min,
                max,
            }));
            if SetWindowSubclass(hwnd, Some(proc), ID, data as usize) == 0 {
                drop(Box::from_raw(data));
                return false;
            }
            true
        }
    }

    fn metrics(hwnd: HWND, c: &Constraint) -> (f64, f64, i32, i32, f64) {
        // SAFETY: only queried from this window's live subclass callback. APIs initialize the
        // output structures on success; zero defaults are safe fallbacks.
        unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96) as f64 / 96.0;
            let (w, h) = (c.width * dpi, c.height * dpi);
            let mut outer: RECT = std::mem::zeroed();
            let mut client: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut outer);
            GetClientRect(hwnd, &mut client);
            let border_w = ((outer.right - outer.left) - (client.right - client.left)).max(0);
            let border_h = ((outer.bottom - outer.top) - (client.bottom - client.top)).max(0);
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let mut max = c.max;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                max = max
                    .min(
                        ((info.rcWork.right - info.rcWork.left - border_w) as f64 / w)
                            .min((info.rcWork.bottom - info.rcWork.top - border_h) as f64 / h),
                    )
                    .max(0.1);
            }
            (w, h, border_w, border_h, max)
        }
    }

    unsafe extern "system" fn proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        // SAFETY: Win32 invokes this only while installed. Each LPARAM below is a documented
        // pointer for its message. Never retain a borrow across DefSubclassProc (which may reenter).
        unsafe {
            if msg == WM_NCDESTROY {
                RemoveWindowSubclass(hwnd, Some(proc), ID);
                drop(Box::from_raw(data as *mut Constraint));
                return DefSubclassProc(hwnd, msg, wp, lp);
            }
            if msg == WM_SYSCOMMAND && (wp as u32 & 0xFFF0) == SC_MAXIMIZE {
                return 0;
            }
            if msg == WM_NCLBUTTONDBLCLK && wp as u32 == HTCAPTION {
                return 0;
            }
            if msg == WM_NCHITTEST {
                let result = DefSubclassProc(hwnd, msg, wp, lp);
                // Enforce a small resize edge before the content's HTCAPTION drag region.
                let mut r: RECT = std::mem::zeroed();
                if GetWindowRect(hwnd, &mut r) != 0 {
                    let x = (lp as u32 & 0xFFFF) as u16 as i16 as i32;
                    let y = ((lp as u32 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    let edge = (6 * GetDpiForWindow(hwnd).max(96) / 96) as i32;
                    let left = x >= r.left && x < r.left + edge;
                    let right = x < r.right && x >= r.right - edge;
                    let top = y >= r.top && y < r.top + edge;
                    let bottom = y < r.bottom && y >= r.bottom - edge;
                    if left && top {
                        return HTTOPLEFT as isize;
                    }
                    if right && top {
                        return HTTOPRIGHT as isize;
                    }
                    if left && bottom {
                        return HTBOTTOMLEFT as isize;
                    }
                    if right && bottom {
                        return HTBOTTOMRIGHT as isize;
                    }
                    if left {
                        return HTLEFT as isize;
                    }
                    if right {
                        return HTRIGHT as isize;
                    }
                    if top {
                        return HTTOP as isize;
                    }
                    if bottom {
                        return HTBOTTOM as isize;
                    }
                }
                return result;
            }
            if msg == WM_SIZING && lp != 0 {
                let c = &*(data as *const Constraint);
                let (w, h, bw, bh, max) = metrics(hwnd, c);
                let rect = &mut *(lp as *mut RECT);
                let sw = ((rect.right - rect.left - bw).max(1)) as f64 / w;
                let sh = ((rect.bottom - rect.top - bh).max(1)) as f64 / h;
                let edge = wp as u32;
                let scale = if edge == WMSZ_TOP || edge == WMSZ_BOTTOM {
                    sh
                } else if edge == WMSZ_LEFT || edge == WMSZ_RIGHT {
                    sw
                } else {
                    // choose the dimension that moved furthest from the current scale
                    let mut current: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut current);
                    let old = (current.right - current.left) as f64 / w;
                    if (sw - old).abs() >= (sh - old).abs() {
                        sw
                    } else {
                        sh
                    }
                };
                let (cw, ch) = super::constrained_size(w, h, scale, c.min, max);
                let (ow, oh) = (cw + bw, ch + bh);
                if edge == WMSZ_LEFT || edge == WMSZ_TOPLEFT || edge == WMSZ_BOTTOMLEFT {
                    rect.left = rect.right - ow;
                } else {
                    rect.right = rect.left + ow;
                }
                if edge == WMSZ_TOP || edge == WMSZ_TOPLEFT || edge == WMSZ_TOPRIGHT {
                    rect.top = rect.bottom - oh;
                } else {
                    rect.bottom = rect.top + oh;
                }
                return 1;
            }
            if msg == WM_GETMINMAXINFO && lp != 0 {
                let result = DefSubclassProc(hwnd, msg, wp, lp);
                let c = &*(data as *const Constraint);
                let (w, h, bw, bh, max) = metrics(hwnd, c);
                let info = &mut *(lp as *mut MINMAXINFO);
                let (minw, minh) = super::constrained_size(w, h, c.min, c.min, max);
                let (maxw, maxh) = super::constrained_size(w, h, max, c.min, max);
                info.ptMinTrackSize.x = minw + bw;
                info.ptMinTrackSize.y = minh + bh;
                info.ptMaxTrackSize.x = maxw + bw;
                info.ptMaxTrackSize.y = maxh + bh;
                return result;
            }
            // Snap layouts and programmatic resizing may skip WM_SIZING. Normalize them too,
            // without interfering with pure moves, hide/show, or the frame's message chain.
            if msg == WM_WINDOWPOSCHANGING && lp != 0 {
                let result = DefSubclassProc(hwnd, msg, wp, lp);
                let pos = &mut *(lp as *mut WINDOWPOS);
                if pos.flags & SWP_NOSIZE == 0 && pos.cx > 0 && pos.cy > 0 {
                    let c = &*(data as *const Constraint);
                    let (w, h, bw, bh, max) = metrics(hwnd, c);
                    let scale =
                        ((pos.cx - bw).max(1) as f64 / w).min((pos.cy - bh).max(1) as f64 / h);
                    let (cw, ch) = super::constrained_size(w, h, scale, c.min, max);
                    pos.cx = cw + bw;
                    pos.cy = ch + bh;
                }
                return result;
            }
            DefSubclassProc(hwnd, msg, wp, lp)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_opacity, constrained_size};

    #[test]
    fn taskbar_hiding_preserves_other_effects() {
        let original = 0x00040000 | 0x00080000 | 0x00000008;
        assert_eq!(
            super::taskbar_style(original),
            0x00080000 | 0x00000008 | 0x00000080
        );
        assert_eq!(
            super::taskbar_style(super::taskbar_style(original)),
            super::taskbar_style(original)
        );
    }

    #[test]
    fn aspect_size_uses_one_scale_and_screen_limit() {
        assert_eq!(constrained_size(380.0, 340.0, 1.5, 0.85, 1.6), (570, 510));
        assert_eq!(constrained_size(380.0, 340.0, 0.2, 0.85, 1.6), (323, 289));
        assert_eq!(constrained_size(380.0, 340.0, 2.0, 0.85, 0.5), (190, 170));
    }

    #[test]
    fn opacity_is_clamped() {
        assert_eq!(clamp_opacity(0), 20);
        assert_eq!(clamp_opacity(19), 20);
        assert_eq!(clamp_opacity(50), 50);
        assert_eq!(clamp_opacity(100), 100);
        assert_eq!(clamp_opacity(255), 100);
    }
}
