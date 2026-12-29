//! ZteFlow — 中兴随身 WiFi 低占用系统托盘流量监控。
//!
//! 交互约定：
//! - 主窗口只展示信息，不放功能按钮；
//! - 自绘标题区只保留「置顶」与「隐藏」（无最大化 / 关闭）；
//! - 「设置 / 刷新 / 置顶 / 透明度 / 隐藏 / 退出」统一放在右键菜单（托盘与窗口一致）；
//! - 窗口任意位置（除按钮外）按下左键可拖动。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::{
    App, AppContext, AssetSource, ClickEvent, Context, FocusHandle, Focusable, ImageSource,
    InteractiveElement, KeyDownEvent, MouseButton, Render, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowControlArea, WindowDecorations, WindowOptions, actions, div, img,
    prelude::*, px, rgb, size,
};
use gpui_platform::application;
use image::Frame;
use smallvec::SmallVec;

use zteflow::chart::rate_chart;
use zteflow::device::ApiMode;
use zteflow::menu::{EXIT_HAS_SEPARATOR, MENU_SPECS, MenuAction};
use zteflow::model::{
    AppConfig, AppState, Command, CoreUpdate, DetailUpdate, Indicator, PollerHandle, spawn_poller,
};
use zteflow::platform::{
    WINDOW_EFFECTS_SUPPORTED, set_always_on_top, set_window_opacity, set_window_visible,
};
use zteflow::tray::{TrayHandle, reset_event_handlers};

actions!(zteflow, []);

/// 主窗口尺寸。
///
/// 内容包含：标题区(30) + 5 行摘要 + 速率图 + 折叠标题，
/// 折叠展开时还要放下设备详情与二维码，因此留足高度。
const MAIN_WINDOW_WIDTH: f32 = 380.0;
const MAIN_WINDOW_HEIGHT: f32 = 460.0;

/// 设置窗口尺寸：4 组表单项 + 透明度档位 + 按钮行。
const SETTINGS_WINDOW_WIDTH: f32 = 400.0;
const SETTINGS_WINDOW_HEIGHT: f32 = 400.0;

/// 窗口距屏幕右上角的边距。
const SCREEN_MARGIN: f32 = 16.0;

/// 在屏幕右上角计算窗口位置。
///
/// 用「可见区域」而不是整块屏幕，保证避开任务栏。
fn top_right_bounds(window_size: gpui::Size<gpui::Pixels>, cx: &App) -> gpui::Bounds<gpui::Pixels> {
    let visible = cx
        .primary_display()
        .map(|display| display.visible_bounds())
        .unwrap_or_else(|| gpui::Bounds {
            origin: gpui::point(px(0.0), px(0.0)),
            size: gpui::size(px(1920.0), px(1080.0)),
        });

    let width = window_size.width.min(visible.size.width);
    let height = window_size.height.min(visible.size.height);
    // 减一点边距：窗口有不可见的阴影/边框，否则会贴到屏幕边缘。
    let margin = px(SCREEN_MARGIN);
    let origin = gpui::point(
        visible.origin.x + visible.size.width - width - margin,
        visible.origin.y + margin / 2.0,
    );
    gpui::Bounds::new(origin, gpui::size(width, height))
}

struct EmptyAssets;

impl AssetSource for EmptyAssets {
    fn load(&self, _path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        Ok(None)
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

struct Runtime {
    core_rx: Receiver<CoreUpdate>,
    detail_rx: Receiver<DetailUpdate>,
    poller: PollerHandle,
    tray: TrayHandle,
}

/// 窗口内自绘右键菜单的状态。
#[derive(Default, Clone, Copy)]
struct ContextMenuState {
    anchor: Option<gpui::Point<gpui::Pixels>>,
}

/// 设置窗口的表单状态。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsField {
    Address,
    Password,
    Interval,
    Mode,
}

struct SettingsApp {
    base: String,
    password: String,
    interval: String,
    mode: ApiMode,
    active_field: SettingsField,
    show_password: bool,
    focus: FocusHandle,
    /// 窗口透明度（20–100）
    opacity: u8,
    /// 透明度即时回传通道
    opacity_tx: std::sync::mpsc::Sender<u8>,
    saved_tx: std::sync::mpsc::Sender<AppConfig>,
}

impl SettingsApp {
    fn new(
        config: &AppConfig,
        opacity: u8,
        opacity_tx: std::sync::mpsc::Sender<u8>,
        saved_tx: std::sync::mpsc::Sender<AppConfig>,
        cx: &mut App,
    ) -> Self {
        Self {
            base: config.base.clone(),
            password: config.password.clone(),
            interval: config.interval_secs.to_string(),
            mode: config.mode,
            active_field: SettingsField::Address,
            show_password: false,
            focus: cx.focus_handle(),
            opacity,
            opacity_tx,
            saved_tx,
        }
    }

    fn current_config(&self) -> AppConfig {
        AppConfig {
            base: self.base.clone(),
            password: self.password.clone(),
            mode: self.mode,
            interval_secs: self.interval.trim().parse::<u64>().unwrap_or(3),
        }
        .normalized()
    }

    fn save(&mut self) {
        let _ = self.saved_tx.send(self.current_config());
        let _ = self.opacity_tx.send(self.opacity);
    }

    /// 透明度变化时立即回传，主窗口即时生效。
    fn publish_opacity(&self) {
        let _ = self.opacity_tx.send(self.opacity);
    }

    fn edit_active_field(&mut self, key: &str) {
        let target = match self.active_field {
            SettingsField::Address => &mut self.base,
            SettingsField::Password => &mut self.password,
            SettingsField::Interval => &mut self.interval,
            SettingsField::Mode => return,
        };
        match key {
            "backspace" => {
                target.pop();
            }
            "space" => target.push(' '),
            "slash" => target.push('/'),
            "colon" => target.push(':'),
            "period" => target.push('.'),
            "minus" => target.push('-'),
            "underscore" => target.push('_'),
            "at" => target.push('@'),
            "equal" => target.push('='),
            "plus" => target.push('+'),
            "shift-slash" => target.push('?'),
            _ if key.len() == 1 => target.push_str(key),
            _ => {}
        }
    }
}

impl Focusable for SettingsApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base = self.base.clone();
        let masked = if self.show_password {
            self.password.clone()
        } else {
            "*".repeat(self.password.chars().count())
        };
        let interval = self.interval.clone();
        let mode = self.mode;
        let active = self.active_field;
        let opacity = self.opacity;

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .size_full()
            .bg(rgb(0x11161D))
            .text_color(rgb(0xE6EDF3))
            .text_sm()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if key == "enter" {
                    this.save();
                    window.remove_window();
                    return;
                }
                if key == "escape" {
                    window.remove_window();
                    return;
                }
                this.edit_active_field(key);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(label("设备地址（默认 http://192.168.0.1）"))
            .child(
                div()
                    .id("settings-address")
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.active_field = SettingsField::Address;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .child(input_box(&base, active == SettingsField::Address)),
            )
            .child(label("登录密码（仅存内存，不落盘）"))
            .child(
                div()
                    .id("settings-password")
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.active_field = SettingsField::Password;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .child(input_box(&masked, active == SettingsField::Password))
                    .child(button(
                        "显示/隐藏",
                        cx.listener(|this, _, _, cx| {
                            this.show_password = !this.show_password;
                            cx.notify();
                        }),
                    )),
            )
            .child(label("轮询间隔（1–30 秒，默认 3）"))
            .child(
                div()
                    .id("settings-interval")
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.active_field = SettingsField::Interval;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .child(input_box(&interval, active == SettingsField::Interval)),
            )
            .child(label("接口模式（自动先试 reqproc，失败试 goform）"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(mode_button(
                        "自动",
                        ApiMode::Auto,
                        mode,
                        cx.listener(|this, _, _, cx| {
                            this.mode = ApiMode::Auto;
                            this.active_field = SettingsField::Mode;
                            cx.notify();
                        }),
                    ))
                    .child(mode_button(
                        "reqproc",
                        ApiMode::Reqproc,
                        mode,
                        cx.listener(|this, _, _, cx| {
                            this.mode = ApiMode::Reqproc;
                            this.active_field = SettingsField::Mode;
                            cx.notify();
                        }),
                    ))
                    .child(mode_button(
                        "goform",
                        ApiMode::Goform,
                        mode,
                        cx.listener(|this, _, _, cx| {
                            this.mode = ApiMode::Goform;
                            this.active_field = SettingsField::Mode;
                            cx.notify();
                        }),
                    )),
            )
            .child(label("窗口透明度"))
            .child(
                div().flex().gap_1().items_center().children(
                    OPACITY_PRESETS
                        .iter()
                        .map(|preset| {
                            opacity_preset_button(
                                *preset,
                                opacity,
                                cx.listener(move |this, _, _, cx| {
                                    this.opacity = *preset;
                                    this.publish_opacity();
                                    cx.notify();
                                }),
                            )
                        })
                        .collect::<Vec<_>>(),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .mt_2()
                    .child(button(
                        "保存",
                        cx.listener(|this, _, window, _| {
                            this.save();
                            window.remove_window();
                        }),
                    ))
                    .child(button(
                        "取消",
                        cx.listener(|_, _, window, _| {
                            window.remove_window();
                        }),
                    )),
            )
    }
}

/// 透明度可选档位。
pub const OPACITY_PRESETS: &[u8] = &[20, 40, 60, 80, 100];

/// 透明度档位按钮。
fn opacity_preset_button(
    preset: u8,
    current: u8,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let active = current == preset;
    div()
        .id(format!("opacity-{preset}"))
        .occlude()
        .flex_1()
        .px_2()
        .py_1()
        .rounded_sm()
        .text_center()
        .bg(if active { rgb(0x2563EB) } else { rgb(0x26313E) })
        .text_color(rgb(0xE6EDF3))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0x344255)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(format!("{preset}%"))
}

struct ZteFlowApp {
    state: AppState,
    runtime: Option<Runtime>,
    menu: ContextMenuState,
    always_on_top: bool,
    opacity: u8,
    focus: FocusHandle,
    /// 设置窗口保存后回传配置的通道
    settings_rx: Option<Receiver<AppConfig>>,
    /// 设置窗口保存后回传透明度的通道
    opacity_rx: Option<Receiver<u8>>,
}

impl ZteFlowApp {
    fn new(cx: &mut App) -> Self {
        Self {
            state: AppState::default(),
            runtime: None,
            menu: ContextMenuState::default(),
            always_on_top: false,
            opacity: 100,
            focus: cx.focus_handle(),
            settings_rx: None,
            opacity_rx: None,
        }
    }

    fn command(&self, command: Command) {
        if let Some(runtime) = &self.runtime {
            runtime.poller.send(command);
        }
    }

    fn sync_tray(&self) {
        if let Some(runtime) = &self.runtime {
            let tooltip =
                zteflow::menu::tray_tooltip(self.state.indicator(), &self.state.summary());
            runtime.tray.set_status(self.state.indicator(), &tooltip);
            runtime.tray.set_always_on_top(self.always_on_top);
        }
    }

    /// 处理所有异步来源的更新与菜单动作。
    /// 由定时泵在窗口上下文里调用，绝不在 `render()` 中做副作用。
    /// 处理异步数据更新（轮询结果、详情、设置回传）。
    ///
    /// 由定时泵在 GPUI 主线程调用，绝不在 `render()` 里做副作用。
    fn pump_data(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(runtime) = &self.runtime {
            while let Ok(update) = runtime.core_rx.try_recv() {
                self.state.apply_core_update(update);
                changed = true;
            }
            while let Ok(update) = runtime.detail_rx.try_recv() {
                self.state.apply_detail_update(update);
                if let Some(bytes) = self.state.details.qrcode.clone() {
                    self.state.qrcode_image = decode_qrcode(&bytes);
                }
                changed = true;
            }
        }
        if let Some(rx) = &self.settings_rx {
            let mut latest = None;
            while let Ok(config) = rx.try_recv() {
                latest = Some(config);
            }
            if let Some(config) = latest {
                self.state.config = config;
                self.state.status = None;
                self.state.chart.clear();
                self.state.last_error = None;
                self.start_poller(cx);
                changed = true;
            }
        }
        if changed {
            self.sync_tray();
            cx.notify();
        }
    }

    /// 取出设置窗口回传的最新透明度。
    fn take_opacity(&mut self) -> Option<u8> {
        let rx = self.opacity_rx.as_ref()?;
        let mut latest = None;
        while let Ok(opacity) = rx.try_recv() {
            latest = Some(opacity);
        }
        latest
    }

    /// 取出待处理的托盘菜单动作。
    fn take_tray_actions(&mut self) -> Vec<MenuAction> {
        let mut actions = Vec::new();
        if let Some(runtime) = &self.runtime {
            while let Ok(action) = runtime.tray.actions.try_recv() {
                actions.push(action);
            }
        }
        actions
    }

    fn start_poller(&mut self, cx: &mut Context<Self>) {
        // 停止旧轮询线程，避免新旧线程同时用旧密码登录触发设备锁定
        if let Some(runtime) = &self.runtime {
            runtime
                .poller
                .stop
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = runtime.poller.commands.send(Command::Stop);
        }
        let config = self.state.config.clone();
        let (core_tx, core_rx) = std::sync::mpsc::channel();
        let (detail_tx, detail_rx) = std::sync::mpsc::channel();
        let poller = spawn_poller(config, core_tx, detail_tx);
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.core_rx = core_rx;
            runtime.detail_rx = detail_rx;
            runtime.poller = poller;
        } else {
            let tray = match zteflow::tray::create_tray() {
                Ok(tray) => tray,
                Err(err) => {
                    eprintln!("ZteFlow 托盘初始化失败: {err}");
                    cx.quit();
                    return;
                }
            };
            self.runtime = Some(Runtime {
                core_rx,
                detail_rx,
                poller,
                tray,
            });
        }
        self.sync_tray();
    }

    fn toggle_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.hidden {
            self.state.hidden = false;
            set_window_visible(window, true);
            // 显示后重新应用置顶与透明度，避免隐藏期间系统重置
            if WINDOW_EFFECTS_SUPPORTED {
                set_always_on_top(window, self.always_on_top);
                set_window_opacity(window, self.opacity);
            }
            window.activate_window();
            self.command(Command::SetHidden(false));
        } else {
            set_window_visible(window, false);
            self.state.hidden = true;
            self.state.chart.clear();
            self.menu.anchor = None;
            self.command(Command::SetHidden(true));
            self.command(Command::SetDetailsExpanded(false));
        }
        cx.notify();
    }

    fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        set_window_visible(window, false);
        self.state.hidden = true;
        self.state.chart.clear();
        self.menu.anchor = None;
        self.command(Command::SetHidden(true));
        self.command(Command::SetDetailsExpanded(false));
        cx.notify();
    }

    fn open_settings(&mut self, cx: &mut App) {
        let config = self.state.config.clone();
        let opacity = self.opacity;
        let (tx, rx) = std::sync::mpsc::channel();
        self.settings_rx = Some(rx);
        let (opacity_tx, opacity_rx) = std::sync::mpsc::channel();
        self.opacity_rx = Some(opacity_rx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(top_right_bounds(
                    size(px(SETTINGS_WINDOW_WIDTH), px(SETTINGS_WINDOW_HEIGHT)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("ZteFlow 设置".into()),
                    ..Default::default()
                }),
                show: true,
                focus: true,
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| SettingsApp::new(&config, opacity, opacity_tx, tx, cx)),
        )
        .detach_and_log_err(cx);
    }

    fn apply_menu_action(
        &mut self,
        action: MenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Context<T> 通过 Deref 拿到 &mut App，下面各分支按需使用。
        match action {
            MenuAction::ToggleWindow => self.toggle_window(window, cx),
            MenuAction::Refresh => self.command(Command::RefreshNow),
            MenuAction::OpenSettings => {
                // Context<T> 解引用为 &mut App
                let app: &mut App = cx;
                self.open_settings(app);
            }
            MenuAction::ToggleAlwaysOnTop => {
                if WINDOW_EFFECTS_SUPPORTED {
                    self.always_on_top = !self.always_on_top;
                    set_always_on_top(window, self.always_on_top);
                    self.sync_tray();
                    cx.notify();
                }
            }
            MenuAction::Exit => {
                self.command(Command::Stop);
                cx.quit();
            }
        }
    }

    /// 自绘标题区：只保留「置顶」与「隐藏」。
    fn render_titlebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let always_on_top = self.always_on_top;
        let opacity = self.opacity;

        div()
            .id("titlebar")
            .h(px(30.0))
            .px_2()
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(0x18202A))
            .border_b_1()
            .border_color(rgb(0x2A3441))
            // Windows 上 Window::start_window_move() 是空实现；
            // WindowControlArea::Drag 让 Windows 后端在 WM_NCHITTEST 返回 HTCAPTION，
            // 由系统原生处理整窗拖动。
            .window_control_area(WindowControlArea::Drag)
            .child(
                div().flex().items_center().gap_2().child("ZteFlow").child(
                    div()
                        .size(px(8.0))
                        .rounded_full()
                        .bg(status_color(self.state.indicator())),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(WINDOW_EFFECTS_SUPPORTED, |d| {
                        d.child(titlebar_button(
                            if always_on_top {
                                "置顶 ✓"
                            } else {
                                "置顶"
                            },
                            cx.listener(|this, _, window, cx| {
                                this.always_on_top = !this.always_on_top;
                                set_always_on_top(window, this.always_on_top);
                                this.sync_tray();
                                cx.notify();
                            }),
                        ))
                    })
                    .child(titlebar_button(
                        "隐藏",
                        cx.listener(|this, _, window, cx| {
                            this.hide_to_tray(window, cx);
                        }),
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x8B98A9))
                            .child(format!("{opacity}%")),
                    ),
            )
    }

    /// 窗口内自绘右键菜单。
    fn render_context_menu(&mut self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let anchor = self.menu.anchor?;
        let always_on_top = self.always_on_top;
        let mut items: Vec<gpui::AnyElement> = Vec::new();
        for spec in MENU_SPECS {
            // 「退出」前插入一条分隔线
            if EXIT_HAS_SEPARATOR && spec.action == MenuAction::Exit {
                items.push(
                    div()
                        .h(px(6.0))
                        .w_full()
                        .bg(rgb(0x2A3441))
                        .child(div().h(px(1.0)))
                        .into_any_element(),
                );
            }
            if spec.checkable && !WINDOW_EFFECTS_SUPPORTED {
                continue;
            }
            let action = spec.action;
            let label = spec.label;
            let checked = spec.checkable && always_on_top;
            items.push(
                div()
                    .id(format!("menu-{action:?}"))
                    .flex()
                    .justify_between()
                    .gap_4()
                    .px_3()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x344255)))
                    // 阻止冒泡：避免触发内容区拖动
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu.anchor = None;
                        this.apply_menu_action(action, window, cx);
                    }))
                    .child(label)
                    .when(checked, |d| d.child("✓"))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .id("context-menu")
                .occlude()
                .absolute()
                .left(px(f32::from(anchor.x)))
                .top(px(f32::from(anchor.y)))
                .w(px(160.0))
                .flex()
                .flex_col()
                .gap_1()
                .p_1()
                .rounded_md()
                .bg(rgb(0x1C232C))
                .border_1()
                .border_color(rgb(0x36404D))
                .shadow_md()
                .children(items),
        )
    }
}

impl Focusable for ZteFlowApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ZteFlowApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let indicator = self.state.indicator();
        let menu_open = self.menu.anchor.is_some();

        let mut col = div()
            .id("root")
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x11161D))
            .text_color(rgb(0xE6EDF3))
            .text_sm()
            // 注意：GPUI 的 on_click 只响应左键，右键事件走 on_aux_click。
            .on_aux_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.is_right_click() {
                    this.menu.anchor = Some(window.mouse_position());
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu.anchor = None;
                cx.notify();
            }));

        col = col.child(self.render_titlebar(cx));

        let mut body = div()
            .id("body")
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .flex_1()
            .overflow_y_scroll()
            .window_control_area(WindowControlArea::Drag);

        if let Some(error) = &self.state.last_error {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(rgb(0xEF4444))
                    .child(error.clone()),
            );
        }

        for (label_text, value) in self.state.summary_lines() {
            let value_color = if label_text == "实时上行" || label_text == "实时下行" {
                status_color(indicator)
            } else {
                rgb(0xE6EDF3)
            };
            body = body.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(label(label_text))
                    .child(div().text_color(value_color).child(value)),
            );
        }

        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_2()
                .rounded_md()
                .bg(rgb(0x18202A))
                .border_1()
                .border_color(rgb(0x2A3441))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x8B98A9))
                        .child("实时速率（上行橙 / 下行蓝，最近 60 点）"),
                )
                .child(rate_chart(self.state.chart)),
        );

        body = body.child(
            div()
                .id("details-toggle")
                .occlude()
                .flex()
                .justify_between()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    let expanded = !this.state.details_expanded;
                    this.state.details_expanded = expanded;
                    this.command(Command::SetDetailsExpanded(expanded));
                    cx.notify();
                }))
                .child(if self.state.details_expanded {
                    "▾ 设备详情"
                } else {
                    "▸ 设备详情"
                }),
        );

        if self.state.details_expanded {
            let details = self.state.details.clone();
            let qr = self.state.qrcode_image.clone();
            let show_pwd = self.state.show_wifi_password;
            body = body
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(label("当前驻网频段"))
                        .child(details.cell_text()),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(label("QCI"))
                        .child(details.qci_text()),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(label("CPU / 运存"))
                        .child(details.sys_text()),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(label("网络名称"))
                        .child(details.ssid.clone()),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(label("WiFi 密码"))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(match &details.wifi_password {
                                    Some(pwd) if show_pwd => pwd.clone(),
                                    Some(_) => "********".to_string(),
                                    None => "--".to_string(),
                                })
                                .child(button(
                                    if show_pwd { "隐藏" } else { "显示" },
                                    cx.listener(|this, _, _, cx| {
                                        this.state.show_wifi_password =
                                            !this.state.show_wifi_password;
                                        cx.notify();
                                    }),
                                )),
                        ),
                );
            if let Some(image) = qr {
                body = body.child(
                    div()
                        .flex()
                        .justify_center()
                        .child(img(ImageSource::Render(image)).size(px(128.0))),
                );
            }
        }

        col = col.child(body);

        if menu_open && let Some(menu) = self.render_context_menu(cx) {
            col = col.child(menu);
        }

        col
    }
}

fn status_color(indicator: Indicator) -> gpui::Rgba {
    match indicator {
        Indicator::Online => rgb(0x22C55E),
        Indicator::Relogging => rgb(0xFACC15),
        Indicator::Offline => rgb(0xEF4444),
    }
}

fn label(text: impl Into<SharedString>) -> impl IntoElement {
    div().child(text.into())
}

fn button(
    text: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(text)
        .occlude()
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(rgb(0x26313E))
        .text_color(rgb(0xE6EDF3))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0x344255)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(text)
}

fn titlebar_button(
    text: &'static str,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(format!("titlebar-{text}"))
        .occlude()
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(rgb(0x26313E))
        .text_color(rgb(0xE6EDF3))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0x344255)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(text)
}

fn mode_button(
    text: &'static str,
    mode: ApiMode,
    selected: ApiMode,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let active = selected == mode;
    div()
        .id(format!("mode-{text}"))
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(if active { rgb(0x2563EB) } else { rgb(0x26313E) })
        .cursor_pointer()
        .on_click(on_click)
        .child(text)
}

fn input_box(text: &str, active: bool) -> impl IntoElement {
    div()
        .flex_1()
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(rgb(0x0C1117))
        .border_1()
        .border_color(if active { rgb(0x2563EB) } else { rgb(0x2A3441) })
        .truncate()
        .child(text.to_string())
}

/// 把 PNG 字节解码成 GPUI 渲染所需的 BGRA `RenderImage`（仅折叠区展开时调用）。
fn decode_qrcode(bytes: &[u8]) -> Option<Arc<gpui::RenderImage>> {
    let decoder =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png)
            .into_decoder()
            .ok()?;
    let mut rgba = image::DynamicImage::from_decoder(decoder)
        .ok()?
        .into_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let frame = Frame::new(rgba);
    Some(Arc::new(gpui::RenderImage::new(SmallVec::from_elem(
        frame, 1,
    ))))
}

fn main() {
    application()
        .with_assets(EmptyAssets)
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(|cx: &mut App| {
            let bounds = top_right_bounds(size(px(MAIN_WINDOW_WIDTH), px(MAIN_WINDOW_HEIGHT)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("ZteFlow".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    show: true,
                    focus: true,
                    ..Default::default()
                },
                |window, cx| {
                    // 系统关闭请求（Alt+F4 等）只隐藏到托盘
                    window.on_window_should_close(cx, |window, _| {
                        set_window_visible(window, false);
                        false
                    });
                    let app = cx.new(|cx| ZteFlowApp::new(cx));
                    app.update(cx, |app, cx| app.start_poller(cx));

                    // 定时事件泵：托盘菜单、轮询数据、设置回传都在 GPUI 主线程处理。
                    // 窗口隐藏时 GPUI 可能降低/暂停帧刷新，但定时任务仍会唤醒主线程，
                    // 因此「显示窗口」「退出」等托盘菜单动作始终有效。
                    window
                        .spawn(cx, async move |window_cx| {
                            loop {
                                window_cx
                                    .background_executor()
                                    .timer(Duration::from_millis(200))
                                    .await;
                                // update_root 的闭包能拿到 &mut Window 与 &mut App；
                                // Entity::update 的闭包只有 (&mut T, &mut Context<T>)，
                                // 因此窗口相关操作（托盘菜单）放在 update_root 层，
                                // 纯数据处理放进 Entity::update 层。
                                let alive = window_cx
                                    .update_root(|_, window, cx| {
                                        let Some(Some(entity)) = window.root::<ZteFlowApp>() else {
                                            return false;
                                        };
                                        // Entity::update 的闭包签名是 (&mut T, &mut Context<T>)。
                                        // 先取出托盘动作，再在有窗口上下文的地方执行。
                                        let actions =
                                            entity.update(cx, |app, _| app.take_tray_actions());
                                        if !actions.is_empty() {
                                            entity.update(cx, |app, app_cx| {
                                                for action in actions {
                                                    app.apply_menu_action(action, window, app_cx);
                                                }
                                            });
                                        }
                                        // 透明度需要作用到窗口，放在有窗口上下文的这一层
                                        if let Some(opacity) =
                                            entity.update(cx, |app, _| app.take_opacity())
                                        {
                                            entity.update(cx, |app, app_cx| {
                                                app.opacity = opacity;
                                                set_window_opacity(window, opacity);
                                                app_cx.notify();
                                            });
                                        }
                                        // 再处理纯数据更新
                                        entity.update(cx, |app, app_cx| {
                                            app.pump_data(app_cx);
                                        });
                                        true
                                    })
                                    .unwrap_or(false);
                                if !alive {
                                    break;
                                }
                            }
                        })
                        .detach();

                    app
                },
            )
            .detach_and_log_err(cx);

            cx.on_app_quit(|_| {
                Box::pin(async move {
                    reset_event_handlers();
                })
            })
            .detach();
        });
}
