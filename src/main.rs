//! ZteFlow — 中兴随身 WiFi 低占用系统托盘流量监控。
//!
//! 交互约定：
//! - 主窗口无独立顶栏，图钉置顶与眼睛隐藏按钮融入正文；
//! - 「设备详情 / 设置 / 刷新 / 置顶 / 隐藏 / 退出」统一放在右键菜单（托盘与窗口一致）；
//! - 窗口任意位置（除按钮外）按下左键可拖动。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::{
    App, AppContext, AssetSource, ClickEvent, Context, FocusHandle, Focusable, InteractiveElement,
    KeyDownEvent, MouseButton, Render, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowDecorations, WindowOptions, actions, div, prelude::*, px, rgb, size,
};
use gpui_platform::application;
use image::Frame;
use smallvec::SmallVec;

use ui::{BACKGROUND, BORDER, DOWNLOAD, DetailsApp, MUTED, PANEL, TEXT, UPLOAD};
use zteflow::chart::{rate_chart_axis_max, rate_chart_scaled};
use zteflow::device::ApiMode;
use zteflow::menu::{EXIT_HAS_SEPARATOR, MENU_SPECS, MenuAction};
use zteflow::model::{
    AppConfig, AppState, Command, CoreUpdate, DetailUpdate, Indicator, PollerHandle, spawn_poller,
};
use zteflow::platform::{
    WINDOW_EFFECTS_SUPPORTED, set_always_on_top, set_window_opacity, set_window_visible,
};
use zteflow::tray::{TrayHandle, reset_event_handlers};

mod input;
mod ui;

actions!(zteflow, []);

/// 主窗口尺寸。
///
/// 紧凑监控视图：下沿停在速率图，设备详情使用独立窗口。
const MAIN_WINDOW_WIDTH: f32 = 380.0;
const MAIN_WINDOW_HEIGHT: f32 = 310.0;

/// 设置窗口尺寸：连接表单 + 不透明度滑块 + 按钮行。
const SETTINGS_WINDOW_WIDTH: f32 = 400.0;
const SETTINGS_WINDOW_HEIGHT: f32 = 480.0;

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

    fit_top_right_bounds(window_size, visible)
}

fn fit_top_right_bounds(
    window_size: gpui::Size<gpui::Pixels>,
    visible: gpui::Bounds<gpui::Pixels>,
) -> gpui::Bounds<gpui::Pixels> {
    let fit = (f32::from(visible.size.width - px(SCREEN_MARGIN * 2.0))
        / f32::from(window_size.width))
    .min(f32::from(visible.size.height - px(SCREEN_MARGIN * 2.0)) / f32::from(window_size.height))
    .clamp(0.1, 1.0);
    let width = window_size.width * fit;
    let height = window_size.height * fit;
    // 减一点边距：窗口有不可见的阴影/边框，否则会贴到屏幕边缘。
    let margin = px(SCREEN_MARGIN);
    let origin = gpui::point(
        visible.origin.x + visible.size.width - width - margin,
        visible.origin.y + margin / 2.0,
    );
    gpui::Bounds::new(origin, gpui::size(width, height))
}

/// GPUI's Windows backend only applies the requested placement when `show` is true.
/// Native ShowWindowAsync on an initially hidden HWND would expose CW_USEDEFAULT bounds.
/// Keep this shared by all windows; taskbar styles are applied in the root constructor.
fn initial_window_options(bounds: gpui::Bounds<gpui::Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        show: true,
        focus: true,
        ..Default::default()
    }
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
    Mode,
    Opacity,
}

struct SettingsApp {
    base: gpui::Entity<input::TextInput>,
    password: gpui::Entity<input::TextInput>,
    interval: gpui::Entity<input::TextInput>,
    mode: ApiMode,
    active_field: SettingsField,
    show_password: bool,
    focus: FocusHandle,
    /// 窗口透明度（20–100）
    opacity: u8,
    initial_opacity: u8,
    dragging_opacity: bool,
    slider_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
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
            base: cx.new(|cx| input::TextInput::new(config.base.clone(), false, cx)),
            password: cx.new(|cx| input::TextInput::new(config.password.clone(), true, cx)),
            interval: cx
                .new(|cx| input::TextInput::new(config.interval_secs.to_string(), false, cx)),
            mode: config.mode,
            active_field: SettingsField::Mode,
            show_password: false,
            focus: cx.focus_handle(),
            opacity,
            initial_opacity: opacity,
            dragging_opacity: false,
            slider_bounds: Default::default(),
            opacity_tx,
            saved_tx,
        }
    }

    fn current_config(&self, cx: &App) -> AppConfig {
        AppConfig {
            base: self.base.read(cx).text(),
            password: self.password.read(cx).text(),
            mode: self.mode,
            interval_secs: self
                .interval
                .read(cx)
                .text()
                .trim()
                .parse::<u64>()
                .unwrap_or(3),
        }
        .normalized()
    }

    fn save(&mut self, cx: &App) {
        let _ = self.saved_tx.send(self.current_config(cx));
        let _ = self.opacity_tx.send(self.opacity);
    }

    fn cancel(&self) {
        let _ = self.opacity_tx.send(self.initial_opacity);
    }

    fn set_opacity_at(&mut self, position: gpui::Point<gpui::Pixels>) {
        let bounds = self.slider_bounds.get();
        self.opacity = opacity_at(
            f32::from(position.x),
            f32::from(bounds.origin.x) + 8.0,
            f32::from(bounds.size.width) - 16.0,
        );
        self.publish_opacity();
    }

    /// 透明度变化时立即回传，主窗口即时生效。
    fn publish_opacity(&self) {
        let _ = self.opacity_tx.send(self.opacity);
    }
}

impl Focusable for SettingsApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.mode;
        let opacity = self.opacity;

        div()
            .flex()
            .id("settings-root")
            .flex_col()
            .gap(px(6.0))
            .p_4()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .track_focus(&self.focus)
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if this.dragging_opacity {
                        if !window.is_window_active()
                            || event.pressed_button != Some(MouseButton::Left)
                        {
                            this.dragging_opacity = false;
                        } else {
                            this.set_opacity_at(event.position);
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging_opacity = false;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging_opacity = false;
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if key == "enter" {
                    if [&this.base, &this.password, &this.interval]
                        .iter()
                        .any(|field| field.read(cx).is_composing())
                    {
                        return;
                    }
                    this.save(cx);
                    window.remove_window();
                    cx.stop_propagation();
                    return;
                }
                if key == "escape" {
                    this.cancel();
                    window.remove_window();
                    cx.stop_propagation();
                    return;
                }
                if key == "tab" {
                    let fields = [&this.base, &this.password, &this.interval];
                    let current = fields
                        .iter()
                        .position(|f| f.focus_handle(cx).is_focused(window));
                    let next = match current {
                        Some(i) if event.keystroke.modifiers.shift => (i + 2) % 3,
                        Some(i) => (i + 1) % 3,
                        None => 0,
                    };
                    window.focus(&fields[next].focus_handle(cx), cx);
                    cx.stop_propagation();
                    return;
                }
                if this.focus.is_focused(window)
                    && this.active_field == SettingsField::Opacity
                    && WINDOW_EFFECTS_SUPPORTED
                {
                    this.opacity = match key {
                        "left" | "down" => this.opacity.saturating_sub(1).max(20),
                        "right" | "up" => this.opacity.saturating_add(1).min(100),
                        "home" => 20,
                        "end" => 100,
                        _ => this.opacity,
                    };
                    this.publish_opacity();
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("连接设置"),
            )
            .child(label("设备地址（默认 http://192.168.0.1）"))
            .child(
                div()
                    .id("settings-address")
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .child(self.base.clone()),
            )
            .child(label("登录密码（仅存内存，不落盘）"))
            .child(
                div()
                    .id("settings-password")
                    .flex()
                    .gap_2()
                    .items_center()
                    .cursor_pointer()
                    .child(self.password.clone())
                    .child(button(
                        "显示/隐藏",
                        cx.listener(|this, _, _, cx| {
                            this.show_password = !this.show_password;
                            this.password
                                .update(cx, |field, cx| field.set_masked(!this.show_password, cx));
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
                    .child(self.interval.clone()),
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
            .child(
                div()
                    .mt_2()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("外观设置"),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(label("窗口不透明度"))
                    .child(format!("{opacity}%")),
            )
            .child({
                let measured = self.slider_bounds.clone();
                div()
                    .id("opacity-slider")
                    .h(px(28.0))
                    .w_full()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                            if WINDOW_EFFECTS_SUPPORTED {
                                this.active_field = SettingsField::Opacity;
                                this.dragging_opacity = true;
                                this.set_opacity_at(event.position);
                                window.focus(&this.focus, cx);
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }),
                    )
                    .child(
                        gpui::canvas(
                            move |bounds, _, _| {
                                measured.set(bounds);
                                bounds
                            },
                            move |_, bounds, window, _| {
                                let x = bounds.origin.x + px(8.0);
                                let y = bounds.origin.y + px(12.0);
                                let width = (bounds.size.width - px(16.0)).max(px(0.0));
                                let filled = width * ((opacity.saturating_sub(20)) as f32 / 80.0);
                                window.paint_quad(
                                    gpui::fill(
                                        gpui::Bounds::new(gpui::point(x, y), size(width, px(4.0))),
                                        rgb(BORDER),
                                    )
                                    .corner_radii(px(2.0)),
                                );
                                window.paint_quad(
                                    gpui::fill(
                                        gpui::Bounds::new(gpui::point(x, y), size(filled, px(4.0))),
                                        rgb(DOWNLOAD),
                                    )
                                    .corner_radii(px(2.0)),
                                );
                                window.paint_quad(
                                    gpui::fill(
                                        gpui::Bounds::new(
                                            gpui::point(x + filled - px(6.0), y - px(5.0)),
                                            size(px(12.0), px(14.0)),
                                        ),
                                        rgb(TEXT),
                                    )
                                    .corner_radii(px(7.0)),
                                );
                            },
                        )
                        .size_full(),
                    )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(if WINDOW_EFFECTS_SUPPORTED {
                        "20%–100% · 拖动或点击调整 · 方向键微调 · 取消恢复原值"
                    } else {
                        "当前平台不支持窗口整体透明度"
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .justify_end()
                    .mt_2()
                    .child(button(
                        "保存",
                        cx.listener(|this, _, window, cx| {
                            this.save(cx);
                            window.remove_window();
                        }),
                    ))
                    .child(button(
                        "取消",
                        cx.listener(|this, _, window, _| {
                            this.cancel();
                            window.remove_window();
                        }),
                    )),
            )
    }
}

/// Map a pointer to an opacity, independent of the actual window size.
fn opacity_at(pointer: f32, left: f32, width: f32) -> u8 {
    if width <= 0.0 || !pointer.is_finite() {
        return 100;
    }
    (20.0 + ((pointer - left) / width).clamp(0.0, 1.0) * 80.0).round() as u8
}

struct ZteFlowApp {
    state: AppState,
    runtime: Option<Runtime>,
    menu: ContextMenuState,
    always_on_top: bool,
    opacity: u8,
    focus: FocusHandle,
    details_window: Option<gpui::WindowHandle<DetailsApp>>,
    details_closed_rx: Option<Receiver<()>>,
    settings_window: Option<gpui::WindowHandle<SettingsApp>>,
    settings_opening: bool,
    details_opening: bool,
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
            details_window: None,
            details_closed_rx: None,
            settings_window: None,
            settings_opening: false,
            details_opening: false,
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
        let mut detail_loaded = false;
        let mut reset_details = false;
        if self
            .details_closed_rx
            .as_ref()
            .is_some_and(|rx| rx.try_recv().is_ok())
        {
            self.details_window = None;
            self.details_closed_rx = None;
            self.state.details_expanded = false;
            self.command(Command::SetDetailsExpanded(false));
        }
        if let Some(runtime) = &self.runtime {
            while let Ok(update) = runtime.core_rx.try_recv() {
                self.state.apply_core_update(update);
                changed = true;
            }
            while let Ok(update) = runtime.detail_rx.try_recv() {
                self.state.apply_detail_update(update);
                detail_loaded = true;
                self.state.qrcode_image = None;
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
                self.state.details = Default::default();
                self.state.qrcode_image = None;
                self.start_poller(cx);
                reset_details = true;
                changed = true;
            }
        }
        if changed {
            if let Some(handle) = self.details_window {
                let details = self.state.details.clone();
                let qr = self.state.qrcode_image.clone();
                if handle
                    .update(cx, |view, _, cx| {
                        view.details = details;
                        view.qr = qr;
                        if reset_details {
                            view.loaded = false;
                        } else if detail_loaded {
                            view.loaded = true;
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    self.details_window = None;
                    self.state.details_expanded = false;
                    self.command(Command::SetDetailsExpanded(false));
                }
            }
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
        self.command(Command::SetDetailsExpanded(self.state.details_expanded));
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
        }
        cx.notify();
    }

    fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        set_window_visible(window, false);
        self.state.hidden = true;
        self.state.chart.clear();
        self.menu.anchor = None;
        self.command(Command::SetHidden(true));
        cx.notify();
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_opening {
            return;
        }
        if let Some(handle) = self.settings_window
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let config = self.state.config.clone();
        let opacity = self.opacity;
        let (tx, rx) = std::sync::mpsc::channel();
        self.settings_rx = Some(rx);
        let (opacity_tx, opacity_rx) = std::sync::mpsc::channel();
        self.opacity_rx = Some(opacity_rx);
        self.settings_opening = true;
        let bounds = top_right_bounds(
            size(px(SETTINGS_WINDOW_WIDTH), px(SETTINGS_WINDOW_HEIGHT)),
            cx,
        );
        let result = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("ZteFlow 设置".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(360.0), px(460.0))),
                ..initial_window_options(bounds)
            },
            move |window, cx| {
                zteflow::platform::set_taskbar_hidden(window);
                let cancel_tx = opacity_tx.clone();
                window.on_window_should_close(cx, move |_, _| {
                    let _ = cancel_tx.send(opacity);
                    true
                });
                let entity = cx.new(|cx| SettingsApp::new(&config, opacity, opacity_tx, tx, cx));
                entity.update(cx, |view, cx| window.focus(&view.base.focus_handle(cx), cx));
                entity
            },
        );
        cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |view, cx| {
                view.settings_opening = false;
                match result {
                    Ok(handle) => view.settings_window = Some(handle),
                    Err(err) => view.state.last_error = Some(format!("设置窗口创建失败: {err}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_details(&mut self, cx: &mut Context<Self>) {
        if self.details_opening {
            return;
        }
        if let Some(handle) = self.details_window
            && handle
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return;
        }
        let details = self.state.details.clone();
        let qr = self.state.qrcode_image.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.details_opening = true;
        let bounds = top_right_bounds(size(px(440.0), px(620.0)), cx);
        let result = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("ZteFlow 设备详情".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(360.0), px(400.0))),
                ..initial_window_options(bounds)
            },
            move |window, cx| {
                zteflow::platform::set_taskbar_hidden(window);
                window.on_window_should_close(cx, move |_, _| {
                    let _ = tx.send(());
                    true
                });
                cx.new(|_| DetailsApp::new(details, qr))
            },
        );
        cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |view, cx| {
                view.details_opening = false;
                match result {
                    Ok(handle) => {
                        view.details_window = Some(handle);
                        view.details_closed_rx = Some(rx);
                        view.state.details_expanded = true;
                        view.command(Command::SetDetailsExpanded(true));
                    }
                    Err(err) => view.state.last_error = Some(format!("详情窗口创建失败: {err}")),
                }
                cx.notify();
            });
        })
        .detach();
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
            MenuAction::OpenDetails => self.open_details(cx),
            MenuAction::Refresh => self.command(Command::RefreshNow),
            MenuAction::OpenSettings => self.open_settings(cx),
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

    /// Small icon controls share the status row, without a separate titlebar surface.
    fn render_controls(&mut self, scale: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pinned = self.always_on_top;
        div()
            .flex()
            .items_center()
            .gap(px(3.0 * scale))
            .when(WINDOW_EFFECTS_SUPPORTED, |d| {
                d.child(icon_button(
                    "pin-window",
                    ui::ControlIcon::Pin,
                    scale,
                    pinned,
                    cx.listener(|this, _, window, cx| {
                        let next = !this.always_on_top;
                        if set_always_on_top(window, next) {
                            this.always_on_top = next;
                            this.sync_tray();
                        }
                        cx.notify();
                    }),
                ))
            })
            .child(icon_button(
                "hide-window",
                ui::ControlIcon::Eye,
                scale,
                false,
                cx.listener(|this, _, window, cx| this.hide_to_tray(window, cx)),
            ))
    }

    /// 窗口内自绘右键菜单。
    fn render_context_menu(
        &mut self,
        scale: f32,
        viewport: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let mut anchor = self.menu.anchor?;
        let menu_width = 176.0 * scale;
        let menu_height = 210.0 * scale;
        anchor.x =
            px(f32::from(anchor.x).min((f32::from(viewport.width) - menu_width - 4.0).max(0.0)));
        anchor.y =
            px(f32::from(anchor.y).min((f32::from(viewport.height) - menu_height - 4.0).max(0.0)));
        let always_on_top = self.always_on_top;
        let mut items: Vec<gpui::AnyElement> = Vec::new();
        for spec in MENU_SPECS {
            // 「退出」前插入一条分隔线
            if EXIT_HAS_SEPARATOR && spec.action == MenuAction::Exit {
                items.push(
                    div()
                        .h(px(6.0 * scale))
                        .w_full()
                        .bg(rgb(BORDER))
                        .child(div().h(px(1.0 * scale)))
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
                    .gap(px(16.0 * scale))
                    .px(px(12.0 * scale))
                    .py(px(4.0 * scale))
                    .rounded(px(5.0 * scale))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(BORDER)))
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
                .w(px(menu_width))
                .text_size(px(12.0 * scale))
                .line_height(px(20.0 * scale))
                .flex()
                .flex_col()
                .gap_1()
                .p_1()
                .rounded_md()
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(BORDER))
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let scale = (f32::from(viewport.width) / MAIN_WINDOW_WIDTH).max(0.1);
        let indicator = self.state.indicator();
        let lines = self.state.summary_lines();
        let value = |index: usize| lines[index].1.as_str();
        let mut root = div()
            .id("root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .text_size(px(12.0 * scale))
            .line_height(px(18.0 * scale))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.menu.anchor = None;
                    cx.notify();
                }
            }))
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
        let status_text = self.state.last_error.clone().unwrap_or_else(|| {
            format!(
                "{} · 每 {} 秒采样",
                indicator.label(),
                self.state.config.interval_secs
            )
        });
        let speed = div()
            .flex()
            .gap(px(12.0 * scale))
            .h(px(60.0 * scale))
            .flex_shrink_0()
            .child(ui::metric("↓ 下载速率", value(1), DOWNLOAD, scale))
            .child(ui::metric("↑ 上传速率", value(0), UPLOAD, scale));
        let summary = div()
            .flex()
            .gap(px(16.0 * scale))
            .h(px(36.0 * scale))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().text_color(rgb(MUTED)).child("本次流量"))
                    .child(
                        div()
                            .text_size(px(16.0 * scale))
                            .font_family("Consolas")
                            .child(value(2).to_string()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().text_color(rgb(MUTED)).child("在线时长"))
                    .child(
                        div()
                            .text_size(px(16.0 * scale))
                            .font_family("Consolas")
                            .child(value(3).to_string()),
                    ),
            );
        let mut monthly = div()
            .flex()
            .flex_col()
            .h(px(26.0 * scale))
            .flex_shrink_0()
            .gap(px(4.0 * scale))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().text_color(rgb(MUTED)).child("本月流量"))
                    .child(div().font_family("Consolas").child(value(4).to_string())),
            );
        if let Some(limit) = self.state.status.as_ref().and_then(|s| s.limit.as_ref()) {
            let progress = limit.percent.clamp(0.0, 100.0) as f32 / 100.0;
            monthly = monthly.child(
                div()
                    .h(px(3.0 * scale))
                    .w_full()
                    .rounded_full()
                    .bg(rgb(BORDER))
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(progress))
                            .rounded_full()
                            .bg(rgb(if progress >= 0.9 { 0xFBBF24 } else { DOWNLOAD })),
                    ),
            );
        }
        let duration = (zteflow::chart::CAPACITY - 1) as u64 * self.state.config.interval_secs;
        let chart = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(2.0 * scale))
            .p(px(6.0 * scale))
            .line_height(px(12.0 * scale))
            .rounded(px(10.0 * scale))
            .bg(rgb(PANEL))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(10.0 * scale))
                    .child("实时速率")
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0 * scale))
                            .child(div().text_color(rgb(DOWNLOAD)).child("● 下载"))
                            .child(div().text_color(rgb(UPLOAD)).child("● 上传")),
                    ),
            )
            .child(
                div()
                    .text_size(px(9.0 * scale))
                    .line_height(px(10.0 * scale))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "纵轴 0–{}（比特速率）· 60 点 / 约 {} 分 {} 秒",
                        zteflow::parse::format_rate(rate_chart_axis_max(&self.state.chart)),
                        duration / 60,
                        duration % 60
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(3.0 * scale))
                    .child(
                        div()
                            .w(px(52.0 * scale))
                            .h(px(86.0 * scale))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .justify_between()
                            .py(px(4.0 * scale))
                            .text_size(px(8.0 * scale))
                            .line_height(px(10.0 * scale))
                            .text_color(rgb(MUTED))
                            .child(zteflow::parse::format_rate(rate_chart_axis_max(
                                &self.state.chart,
                            )))
                            .child(zteflow::parse::format_rate(
                                rate_chart_axis_max(&self.state.chart) / 2,
                            ))
                            .child("0"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(rate_chart_scaled(self.state.chart, scale)),
                    ),
            )
            .when(self.state.chart.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(12.0 * scale))
                        .top(px(50.0 * scale))
                        .text_size(px(9.0 * scale))
                        .text_color(rgb(MUTED))
                        .child("等待采样…"),
                )
            });
        let controls = self.render_controls(scale, cx);
        let body = div()
            .id("body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(10.0 * scale))
            .gap(px(5.0 * scale))
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .h(px(22.0 * scale))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(5.0 * scale))
                            .child(
                                div()
                                    .size(px(6.0 * scale))
                                    .rounded_full()
                                    .bg(status_color(indicator)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(10.0 * scale))
                                    .text_color(if self.state.last_error.is_some() {
                                        rgb(0xF87171)
                                    } else {
                                        rgb(MUTED)
                                    })
                                    .truncate()
                                    .child(status_text),
                            ),
                    )
                    .child(controls),
            )
            .child(speed)
            .child(summary)
            .child(monthly)
            .child(chart);
        root = root.child(body);
        if let Some(menu) = self.render_context_menu(scale, viewport, cx) {
            root = root.child(menu);
        }
        root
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
        .bg(rgb(if text == "保存" { 0x2563EB } else { PANEL }))
        .text_color(rgb(TEXT))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(if text == "保存" { 0x3B82F6 } else { BORDER })))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(text)
}

fn icon_button(
    id: &'static str,
    icon: ui::ControlIcon,
    scale: f32,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hint = match icon {
        ui::ControlIcon::Pin if active => "取消置顶",
        ui::ControlIcon::Pin => "置顶",
        ui::ControlIcon::Eye => "隐藏到托盘",
    };
    div()
        .id(id)
        .occlude()
        .size(px(22.0 * scale))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0 * scale))
        .cursor_pointer()
        .when(active, |d| d.bg(rgb(PANEL)))
        .hover(|style| style.bg(rgb(BORDER)))
        .tooltip(move |_, cx| cx.new(|_| ui::IconHint(hint)).into())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(on_click)
        .child(ui::control_icon(icon, scale, active))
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
        .bg(if active { rgb(0x2563EB) } else { rgb(PANEL) })
        .cursor_pointer()
        .on_click(on_click)
        .child(text)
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
            input::register(cx);
            let bounds = top_right_bounds(size(px(MAIN_WINDOW_WIDTH), px(MAIN_WINDOW_HEIGHT)), cx);
            cx.open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some("ZteFlow".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    ..initial_window_options(bounds)
                },
                |window, cx| {
                    zteflow::platform::set_taskbar_hidden(window);
                    if !zteflow::platform::install_aspect_ratio(
                        window,
                        MAIN_WINDOW_WIDTH as f64,
                        MAIN_WINDOW_HEIGHT as f64,
                        0.85,
                        1.6,
                    ) {
                        eprintln!("当前平台未启用原生窗口比例约束");
                    }
                    let app = cx.new(|cx| ZteFlowApp::new(cx));
                    let weak = app.downgrade();
                    // All hide paths share state and polling behavior (including Alt+F4).
                    window.on_window_should_close(cx, move |window, cx| {
                        let _ = weak.update(cx, |view, cx| view.hide_to_tray(window, cx));
                        false
                    });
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
                                                let opacity =
                                                    zteflow::platform::clamp_opacity(opacity);
                                                if set_window_opacity(window, opacity) {
                                                    app.opacity = opacity;
                                                } else {
                                                    app.state.last_error =
                                                        Some("窗口不透明度设置失败".into());
                                                }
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

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn startup_windows_apply_requested_bounds_instead_of_os_defaults() {
        for (width, height) in [
            (MAIN_WINDOW_WIDTH, MAIN_WINDOW_HEIGHT),
            (SETTINGS_WINDOW_WIDTH, SETTINGS_WINDOW_HEIGHT),
            (440.0, 620.0),
        ] {
            let bounds = gpui::Bounds::new(
                gpui::point(px(1220.0), px(8.0)),
                size(px(width), px(height)),
            );
            let options = initial_window_options(bounds);
            assert!(
                options.show,
                "hidden Windows creation caches rather than applies placement"
            );
            assert!(options.focus);
            let Some(WindowBounds::Windowed(actual)) = options.window_bounds else {
                panic!("missing initial placement");
            };
            assert_eq!(actual, bounds);
        }
    }

    #[test]
    fn startup_position_uses_work_area_not_full_screen() {
        let desired = size(px(MAIN_WINDOW_WIDTH), px(MAIN_WINDOW_HEIGHT));
        let work = gpui::Bounds::new(
            gpui::point(px(40.0), px(48.0)),
            size(px(1880.0), px(1032.0)),
        );
        let actual = fit_top_right_bounds(desired, work);
        assert_eq!(actual.size, desired);
        assert_eq!(actual.origin, gpui::point(px(1524.0), px(56.0)));
        let negative = gpui::Bounds::new(
            gpui::point(px(-1920.0), px(-200.0)),
            size(px(1920.0), px(1080.0)),
        );
        assert_eq!(
            fit_top_right_bounds(desired, negative).origin,
            gpui::point(px(-396.0), px(-192.0))
        );
    }

    #[test]
    fn startup_size_fits_small_work_area_without_breaking_ratio() {
        let work = gpui::Bounds::new(gpui::point(px(0.0), px(0.0)), size(px(640.0), px(240.0)));
        let actual =
            fit_top_right_bounds(size(px(MAIN_WINDOW_WIDTH), px(MAIN_WINDOW_HEIGHT)), work);
        assert!(
            (f32::from(actual.size.width) / f32::from(actual.size.height)
                - MAIN_WINDOW_WIDTH / MAIN_WINDOW_HEIGHT)
                .abs()
                < 0.001
        );
        assert!(actual.origin.x >= work.origin.x);
        assert!(actual.origin.y >= work.origin.y);
        assert!(actual.right() <= work.right());
        assert!(actual.bottom() <= work.bottom());
    }

    #[test]
    fn opacity_slider_maps_and_clamps_actual_track() {
        assert_eq!(opacity_at(10.0, 10.0, 160.0), 20);
        assert_eq!(opacity_at(90.0, 10.0, 160.0), 60);
        assert_eq!(opacity_at(170.0, 10.0, 160.0), 100);
        assert_eq!(opacity_at(-100.0, 10.0, 160.0), 20);
        assert_eq!(opacity_at(500.0, 10.0, 160.0), 100);
        assert_eq!(opacity_at(11.0, 10.0, 160.0), 21);
        assert_eq!(opacity_at(f32::NAN, 10.0, 160.0), 100);
        assert_eq!(opacity_at(10.0, 10.0, 0.0), 100);
    }

    #[test]
    fn compact_layout_fits_chart_with_or_without_limit() {
        // body padding + integrated status/controls + speeds + totals + monthly + chart + four gaps.
        // The empty-state label is absolute and errors share the status slot.
        let chart = 12.0 + 12.0 + 10.0 + 4.0 + 86.0;
        let height = 20.0 + 22.0 + 60.0 + 36.0 + 26.0 + chart + 20.0;
        assert!(height <= MAIN_WINDOW_HEIGHT);
        assert!(MAIN_WINDOW_HEIGHT - height <= 4.0);
    }
}
