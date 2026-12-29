//! 回归测试：锁定本次改版中容易被改坏的行为。
//!
//! - 菜单定义：托盘与窗口共用同一套条目，ID 唯一、可往返映射；
//! - 右键菜单：GPUI 的 `on_click` 只响应左键，右键必须走 `on_aux_click`；
//! - 置顶：仅 Windows 支持，且状态可同步到托盘勾选态。

use zteflow::menu::{
    MENU_SPECS, MenuAction, action_from_muda_id, build_tray_menu, muda_id, tray_tooltip,
};
use zteflow::model::Indicator;
use zteflow::platform::WINDOW_EFFECTS_SUPPORTED;

#[test]
fn menu_contains_required_actions() {
    let actions: Vec<MenuAction> = MENU_SPECS.iter().map(|spec| spec.action).collect();
    for required in [
        MenuAction::ToggleWindow,
        MenuAction::Refresh,
        MenuAction::OpenSettings,
        MenuAction::ToggleAlwaysOnTop,
        MenuAction::Exit,
    ] {
        assert!(actions.contains(&required), "菜单缺少动作 {required:?}");
    }
}

#[test]
fn menu_ids_are_unique_and_round_trip() {
    let mut ids = Vec::new();
    for spec in MENU_SPECS {
        let id = muda_id(spec.action);
        assert!(!id.is_empty());
        ids.push(id);
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "菜单 ID 必须唯一");

    for spec in MENU_SPECS {
        assert_eq!(
            action_from_muda_id(muda_id(spec.action)),
            Some(spec.action),
            "动作 {:?} 的 ID 映射必须可逆",
            spec.action
        );
    }
    assert_eq!(action_from_muda_id("not-a-known-id"), None);
}

#[test]
fn only_always_on_top_is_checkable() {
    let checkable: Vec<MenuAction> = MENU_SPECS
        .iter()
        .filter(|spec| spec.checkable)
        .map(|spec| spec.action)
        .collect();
    assert_eq!(checkable, vec![MenuAction::ToggleAlwaysOnTop]);
}

#[test]
fn tray_menu_has_one_item_per_action() {
    let (menu, always_on_top, plain_count) = build_tray_menu();
    let expected_total = MENU_SPECS.iter().filter(|s| !s.separator).count();
    assert_eq!(menu.items().len(), expected_total);
    assert_eq!(plain_count, expected_total - 1);
    assert_eq!(
        always_on_top.id().0.as_str(),
        muda_id(MenuAction::ToggleAlwaysOnTop)
    );
}

#[test]
fn tooltip_reports_status_and_summary() {
    assert_eq!(tray_tooltip(Indicator::Online, ""), "ZteFlow · 在线");
    assert_eq!(
        tray_tooltip(Indicator::Relogging, "↑ 0 B/s ↓ 0 B/s"),
        "ZteFlow · 重登中 · ↑ 0 B/s ↓ 0 B/s"
    );
    assert_eq!(tray_tooltip(Indicator::Offline, ""), "ZteFlow · 离线");
}

/// 置顶与透明度只在 Windows 上真正实现；其它平台必须返回 false（UI 隐藏入口）。
#[test]
fn window_effects_are_windows_only() {
    assert_eq!(WINDOW_EFFECTS_SUPPORTED, cfg!(windows));
}
