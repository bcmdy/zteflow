//! 统一的菜单定义：托盘右键菜单与窗口右键菜单共用同一套条目与动作。
//!
//! - 托盘菜单用 `tray-icon` / `muda` 的原生菜单；
//! - 窗口菜单用 GPUI 在窗口内自绘（避免引入 `gpui-component` 依赖树）。

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};

use crate::model::Indicator;

/// 菜单动作。托盘与窗口两侧都映射到同一组动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    /// 显示 / 隐藏主窗口
    ToggleWindow,
    /// 立即触发一次轮询
    Refresh,
    /// 打开独立设备详情窗口
    OpenDetails,
    /// 打开设置窗口
    OpenSettings,
    /// 切换窗口置顶
    ToggleAlwaysOnTop,
    /// 退出进程
    Exit,
}

/// 菜单项定义（描述性数据，托盘与窗口菜单都从这里生成）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuSpec {
    pub action: MenuAction,
    pub label: &'static str,
    /// 是否显示勾选态（当前仅「置顶」使用）
    pub checkable: bool,
}

/// 完整菜单定义（顺序即显示顺序）。
///
/// 「退出」之前会插入一条分隔线 —— 分隔线由 `MenuSpec::separator_before` 表达，
/// 不能把「退出」本身标成 separator，否则它会被当成线条而不出现在菜单里。
pub const MENU_SPECS: &[MenuSpec] = &[
    MenuSpec {
        action: MenuAction::ToggleWindow,
        label: "显示 / 隐藏窗口",
        checkable: false,
    },
    MenuSpec {
        action: MenuAction::Refresh,
        label: "刷新",
        checkable: false,
    },
    MenuSpec {
        action: MenuAction::OpenDetails,
        label: "设备详情",
        checkable: false,
    },
    MenuSpec {
        action: MenuAction::OpenSettings,
        label: "设置",
        checkable: false,
    },
    MenuSpec {
        action: MenuAction::ToggleAlwaysOnTop,
        label: "置顶",
        checkable: true,
    },
    MenuSpec {
        action: MenuAction::Exit,
        label: "退出",
        checkable: false,
    },
];

/// 「退出」前面是否插入分隔线。
pub const EXIT_HAS_SEPARATOR: bool = true;

/// 菜单动作对应的 `muda` 菜单项 ID（托盘侧使用）。
pub fn muda_id(action: MenuAction) -> &'static str {
    match action {
        MenuAction::ToggleWindow => "zteflow.toggle",
        MenuAction::Refresh => "zteflow.refresh",
        MenuAction::OpenDetails => "zteflow.details",
        MenuAction::OpenSettings => "zteflow.settings",
        MenuAction::ToggleAlwaysOnTop => "zteflow.always_on_top",
        MenuAction::Exit => "zteflow.exit",
    }
}

/// 由 `muda` 菜单项 ID 反查动作。
pub fn action_from_muda_id(id: &str) -> Option<MenuAction> {
    MENU_SPECS
        .iter()
        .find(|spec| muda_id(spec.action) == id)
        .map(|spec| spec.action)
}

/// 构造托盘原生菜单。
///
/// 返回值：(菜单, 「置顶」勾选项, 普通菜单项数量)。
/// 「置顶」用 `CheckMenuItem` 以便显示勾选态。
pub fn build_tray_menu() -> (Menu, CheckMenuItem, usize) {
    let menu = Menu::new();
    let mut always_on_top = None;
    let mut plain_count = 0usize;
    for spec in MENU_SPECS {
        if EXIT_HAS_SEPARATOR && spec.action == MenuAction::Exit {
            let _ = menu.append(&PredefinedMenuItem::separator());
        }
        if spec.checkable {
            let item = CheckMenuItem::with_id(muda_id(spec.action), spec.label, true, false, None);
            let _ = menu.append(&item);
            always_on_top = Some(item);
        } else {
            let item = MenuItem::with_id(muda_id(spec.action), spec.label, true, None);
            let _ = menu.append(&item);
            plain_count += 1;
        }
    }
    (
        menu,
        always_on_top.expect("菜单定义中必须包含可勾选项"),
        plain_count,
    )
}

/// 菜单事件 → 动作。
pub fn action_from_menu_event(event: &MenuEvent) -> Option<MenuAction> {
    action_from_muda_id(event.id().0.as_str())
}

/// 托盘 tooltip：状态 + 一行摘要。
pub fn tray_tooltip(indicator: Indicator, summary: &str) -> String {
    if summary.is_empty() {
        format!("ZteFlow · {}", indicator.label())
    } else {
        format!("ZteFlow · {} · {}", indicator.label(), summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_specs_are_unique_and_have_labels() {
        let mut ids = Vec::new();
        for spec in MENU_SPECS {
            assert!(!spec.label.is_empty());
            ids.push(muda_id(spec.action));
        }
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
    }

    #[test]
    fn action_roundtrip() {
        for spec in MENU_SPECS {
            assert_eq!(action_from_muda_id(muda_id(spec.action)), Some(spec.action));
        }
        assert_eq!(action_from_muda_id("unknown"), None);
    }

    /// 回归：曾把「退出」误标为 separator，导致两个菜单都没有退出项。
    #[test]
    fn exit_is_a_real_menu_item() {
        let exit_spec = MENU_SPECS
            .iter()
            .find(|spec| spec.action == MenuAction::Exit)
            .expect("菜单必须包含退出项");
        assert_eq!(exit_spec.label, "退出");

        let (_, _, plain_count) = build_tray_menu();
        // 每个动作都对应一个可点击项
        assert_eq!(plain_count + 1, MENU_SPECS.len());
    }

    #[test]
    fn tray_menu_builds() {
        let (menu, always_on_top, plain_count) = build_tray_menu();
        assert_eq!(plain_count, MENU_SPECS.len() - 1);
        // MENU_SPECS.len() 个动作 + 1 条分隔线
        assert_eq!(menu.items().len(), MENU_SPECS.len() + 1);
        assert_eq!(
            always_on_top.id().0.as_str(),
            muda_id(MenuAction::ToggleAlwaysOnTop)
        );
    }

    #[test]
    fn tooltip_includes_status() {
        assert_eq!(tray_tooltip(Indicator::Online, ""), "ZteFlow · 在线");
        assert_eq!(
            tray_tooltip(Indicator::Offline, "↑ 0 b/s"),
            "ZteFlow · 离线 · ↑ 0 b/s"
        );
    }
}
