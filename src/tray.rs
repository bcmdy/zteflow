//! tray-icon 封装：静态状态色图标、tooltip、原生右键菜单。
//!
//! 菜单条目与窗口右键菜单共用 `crate::menu` 的统一定义。

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use tray_icon::menu::{CheckMenuItem, ContextMenu, MenuEvent};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::menu::{MenuAction, action_from_menu_event, build_tray_menu};
use crate::model::Indicator;

pub struct TrayHandle {
    icon: TrayIcon,
    /// 「置顶」菜单项，用于同步勾选态
    always_on_top_item: CheckMenuItem,
    /// 必须持有菜单本身。
    ///
    /// tray-icon 在创建托盘图标时只取出菜单的原生句柄（Windows 上是裸 `HMENU`），
    /// 并不保存拥有菜单的 `Box<dyn ContextMenu>`。若这里不持有菜单，菜单会被释放，
    /// 托盘右键时拿到的是悬垂指针 —— 表现为菜单空白 / 没有「退出」/ 偶发崩溃。
    _menu: Box<dyn ContextMenu>,
    pub actions: Receiver<MenuAction>,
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

/// 必须在主线程创建（Windows 托盘窗口依赖主线程消息循环；GPUI 主线程已有消息泵）。
pub fn create_tray() -> Result<TrayHandle, String> {
    let (menu, always_on_top_item, _plain_count) = build_tray_menu();
    // 菜单必须一直存活：tray-icon 只借用它的原生句柄（Windows 裸 HMENU）。
    // muda::Menu 内部是 Rc 共享的，克隆一份给 builder，另一份由 TrayHandle 持有。
    let menu_clone = menu.clone();
    let icon = TrayIconBuilder::new()
        .with_id("zteflow-tray")
        .with_icon(rgba_icon(Indicator::Relogging))
        .with_tooltip("ZteFlow · 启动中")
        .with_menu(Box::new(menu_clone))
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
            let _ = tray_tx.send(MenuAction::ToggleWindow);
        }
    }));
    let menu_handler: Arc<dyn Fn(MenuEvent) + Send + Sync + 'static> = Arc::new(move |event| {
        if let Some(action) = action_from_menu_event(&event) {
            let _ = menu_tx.send(action);
        }
    });
    MenuEvent::set_event_handler(Some(menu_handler));

    Ok(TrayHandle {
        icon,
        always_on_top_item,
        _menu: Box::new(menu),
        actions: rx,
    })
}

impl TrayHandle {
    /// 更新状态色图标与 tooltip。
    pub fn set_status(&self, indicator: Indicator, tooltip: &str) {
        let _ = self.icon.set_icon(Some(rgba_icon(indicator)));
        let _ = self.icon.set_tooltip(Some(tooltip));
    }

    /// 同步「置顶」菜单项的勾选态。
    pub fn set_always_on_top(&self, on: bool) {
        self.always_on_top_item.set_checked(on);
    }
}

/// 退出时清理托盘事件回调，避免进程结束后仍有 handler 引用。
pub fn reset_event_handlers() {
    TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
    let _ = MenuEvent::set_event_handler(None);
}
