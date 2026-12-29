//! tray-icon 封装：静态状态色图标、tooltip、右键菜单（Windows 为主，Linux 使用 ksni 后端保证可编译）。

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::model::Indicator;

pub const MENU_TOGGLE: &str = "zteflow.toggle";
pub const MENU_REFRESH: &str = "zteflow.refresh";
pub const MENU_SETTINGS: &str = "zteflow.settings";
pub const MENU_EXIT: &str = "zteflow.exit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleWindow,
    Refresh,
    OpenSettings,
    Exit,
}

pub struct TrayHandle {
    _icon: TrayIcon,
    pub actions: Receiver<TrayAction>,
}

fn rgba_icon(indicator: Indicator) -> Icon {
    let (r, g, b) = match indicator {
        Indicator::Online => (34u8, 197u8, 94u8),
        Indicator::Relogging => (250u8, 204u8, 21u8),
        Indicator::Offline => (239u8, 68u8, 68u8),
    };
    let size = 32u32;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let c = (size as f32 - 1.0) / 2.0;
    let outer = 15.0f32;
    let inner = 10.5f32;
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= outer {
                // 外圈深色描边 + 内圈状态色，任何任务栏底色都清晰
                if dist <= inner {
                    rgba.extend_from_slice(&[r, g, b, 255]);
                } else {
                    rgba.extend_from_slice(&[24, 30, 38, 255]);
                }
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Icon::from_rgba(rgba, size, size).expect("valid RGBA tray icon")
}

fn build_menu() -> (Menu, MenuItem, MenuItem, MenuItem, MenuItem) {
    let toggle = MenuItem::with_id(MENU_TOGGLE, "显示 / 隐藏窗口", true, None);
    let refresh = MenuItem::with_id(MENU_REFRESH, "刷新", true, None);
    let settings = MenuItem::with_id(MENU_SETTINGS, "设置", true, None);
    let exit = MenuItem::with_id(MENU_EXIT, "退出", true, None);
    let menu = Menu::new();
    let _ = menu.append_items(&[&toggle, &refresh, &settings, &exit]);
    (menu, toggle, refresh, settings, exit)
}

/// 必须在主线程创建（Windows 托盘窗口依赖主线程消息循环；GPUI 主线程已有消息泵）。
pub fn create_tray() -> Result<TrayHandle, String> {
    let (menu, _toggle, _refresh, _settings, _exit) = build_menu();
    let icon = TrayIconBuilder::new()
        .with_id("zteflow-tray")
        .with_icon(rgba_icon(Indicator::Relogging))
        .with_tooltip("ZteFlow · 启动中")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_menu_on_right_click(true)
        .build()
        .map_err(|e| e.to_string())?;

    let (tx, rx) = mpsc::channel();
    let menu_tx = tx.clone();
    let tray_tx = tx;
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = tray_tx.send(TrayAction::ToggleWindow);
        }
    }));
    let menu_handler: Arc<dyn Fn(MenuEvent) + Send + Sync + 'static> =
        Arc::new(move |event: MenuEvent| {
            let action = match event.id().0.as_str() {
                MENU_TOGGLE => Some(TrayAction::ToggleWindow),
                MENU_REFRESH => Some(TrayAction::Refresh),
                MENU_SETTINGS => Some(TrayAction::OpenSettings),
                MENU_EXIT => Some(TrayAction::Exit),
                _ => None,
            };
            if let Some(action) = action {
                let _ = menu_tx.send(action);
            }
        });
    MenuEvent::set_event_handler(Some(menu_handler));

    Ok(TrayHandle {
        _icon: icon,
        actions: rx,
    })
}

impl TrayHandle {
    pub fn set_status(&self, indicator: Indicator, tooltip: &str) {
        let _ = self._icon.set_icon(Some(rgba_icon(indicator)));
        let _ = self._icon.set_tooltip(Some(tooltip));
    }
}

/// 退出时清理托盘事件回调，避免进程结束后仍有 handler 引用。
pub fn reset_event_handlers() {
    TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
    let _ = MenuEvent::set_event_handler(None);
}
