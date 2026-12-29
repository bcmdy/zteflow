//! ZteFlow — 中兴随身 WiFi 低占用系统托盘流量监控。
//! GPUI 主线程负责 UI 与托盘事件；1 条后台线程做阻塞式 ureq 轮询。

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext, AssetSource, Bounds, ClickEvent, Context, FocusHandle, Focusable, ImageSource,
    InteractiveElement, KeyDownEvent, Render, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowOptions, actions, div, img, prelude::*, px, rgb, size,
};
use gpui_platform::application;
use image::{Frame, ImageBuffer};
use smallvec::SmallVec;

use zteflow::chart::rate_chart;
use zteflow::device::{ApiMode, DEFAULT_BASE};
use zteflow::model::{
    AppConfig, AppState, Command, CoreUpdate, DetailUpdate, Indicator, PollerHandle, spawn_poller,
};
use zteflow::tray::{TrayAction, TrayHandle};

actions!(zteflow, []);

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsField {
    Address,
    Password,
    Interval,
    Mode,
}

struct ZteFlowApp {
    state: AppState,
    runtime: Option<Runtime>,
    settings_focus: FocusHandle,
    field_address: String,
    field_password: String,
    field_interval: String,
    field_mode: ApiMode,
    active_field: SettingsField,
}

impl ZteFlowApp {
    fn new(cx: &mut App) -> Self {
        Self {
            state: AppState::default(),
            runtime: None,
            settings_focus: cx.focus_handle(),
            field_address: DEFAULT_BASE.to_string(),
            field_password: String::new(),
            field_interval: "3".to_string(),
            field_mode: ApiMode::Auto,
            active_field: SettingsField::Address,
        }
    }

    fn command(&self, command: Command) {
        if let Some(runtime) = &self.runtime {
            runtime.poller.send(command);
        }
    }

    fn sync_tray(&self) {
        if let Some(runtime) = &self.runtime {
            runtime
                .tray
                .set_status(self.state.indicator(), &self.state.tooltip());
        }
    }

    fn drain_channels(&mut self, cx: &mut Context<Self>) {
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
        if changed {
            self.sync_tray();
            cx.notify();
        }
    }

    fn start_poller(&mut self, cx: &mut Context<Self>) {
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
            #[cfg(windows)]
            show_win32_window(window, true);
            window.activate_window();
            self.command(Command::SetHidden(false));
        } else {
            #[cfg(windows)]
            show_win32_window(window, false);
            self.state.hidden = true;
            self.state.chart.clear();
            self.command(Command::SetHidden(true));
            self.command(Command::SetDetailsExpanded(false));
        }
        cx.notify();
    }

    fn hide_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        show_win32_window(window, false);
        #[cfg(not(windows))]
        let _ = window;
        self.state.hidden = true;
        self.state.chart.clear();
        self.command(Command::SetHidden(true));
        self.command(Command::SetDetailsExpanded(false));
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.field_address = self.state.config.base.clone();
        self.field_password = self.state.config.password.clone();
        self.field_interval = self.state.config.interval_secs.to_string();
        self.field_mode = self.state.config.mode;
        self.active_field = SettingsField::Address;
        self.state.settings_open = true;
        self.state.show_password = false;
        window.focus(&self.settings_focus, cx);
        cx.notify();
    }

    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let interval = self.field_interval.trim().parse::<u64>().unwrap_or(3);
        let config = AppConfig {
            base: self.field_address.clone(),
            password: self.field_password.clone(),
            mode: self.field_mode,
            interval_secs: interval,
        }
        .normalized();
        self.state.config = config.clone();
        self.state.status = None;
        self.state.chart.clear();
        self.state.last_error = None;
        self.state.settings_open = false;
        self.field_interval = config.interval_secs.to_string();
        window.blur(cx);
        self.start_poller(cx);
        cx.notify();
    }

    fn edit_active_field(&mut self, key: &str) {
        let target = match self.active_field {
            SettingsField::Address => &mut self.field_address,
            SettingsField::Password => &mut self.field_password,
            SettingsField::Interval => &mut self.field_interval,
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

    fn process_tray_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut actions = Vec::new();
        if let Some(runtime) = &self.runtime {
            loop {
                match runtime.tray.actions.try_recv() {
                    Ok(action) => actions.push(action),
                    Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
                }
            }
        }
        for action in actions {
            match action {
                TrayAction::ToggleWindow => self.toggle_window(window, cx),
                TrayAction::Refresh => self.command(Command::RefreshNow),
                TrayAction::OpenSettings => self.open_settings(window, cx),
                TrayAction::Exit => {
                    self.command(Command::Stop);
                    cx.quit();
                    return;
                }
            }
        }
    }

    fn render_settings(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let address = self.field_address.clone();
        let password = self.field_password.clone();
        let interval = self.field_interval.clone();
        let mode = self.field_mode;
        let show_password = self.state.show_password;
        let active = self.active_field;
        let masked = if show_password {
            password.clone()
        } else {
            "*".repeat(password.chars().count())
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(rgb(0x1C232C))
            .border_1()
            .border_color(rgb(0x36404D))
            .track_focus(&self.settings_focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if key == "enter" {
                    this.apply_settings(window, cx);
                    return;
                }
                if key == "escape" || key == "tab" {
                    this.state.settings_open = false;
                    window.blur(cx);
                    cx.notify();
                    return;
                }
                if this.active_field != SettingsField::Mode {
                    this.edit_active_field(key);
                    cx.stop_propagation();
                    cx.notify();
                }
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
                        window.focus(&this.settings_focus, cx);
                        cx.notify();
                    }))
                    .child(input_box(&address, active == SettingsField::Address)),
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
                        window.focus(&this.settings_focus, cx);
                        cx.notify();
                    }))
                    .child(input_box(&masked, active == SettingsField::Password))
                    .child(button(
                        "显示/隐藏",
                        cx.listener(|this, _, _, cx| {
                            this.state.show_password = !this.state.show_password;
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
                        window.focus(&this.settings_focus, cx);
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
                            this.field_mode = ApiMode::Auto;
                            this.active_field = SettingsField::Mode;
                            cx.notify();
                        }),
                    ))
                    .child(mode_button(
                        "reqproc",
                        ApiMode::Reqproc,
                        mode,
                        cx.listener(|this, _, _, cx| {
                            this.field_mode = ApiMode::Reqproc;
                            this.active_field = SettingsField::Mode;
                            cx.notify();
                        }),
                    ))
                    .child(mode_button(
                        "goform",
                        ApiMode::Goform,
                        mode,
                        cx.listener(|this, _, _, cx| {
                            this.field_mode = ApiMode::Goform;
                            this.active_field = SettingsField::Mode;
                            cx.notify();
                        }),
                    )),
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
                            this.apply_settings(window, cx);
                        }),
                    ))
                    .child(button(
                        "取消",
                        cx.listener(|this, _, window, cx| {
                            this.state.settings_open = false;
                            window.blur(cx);
                            cx.notify();
                        }),
                    )),
            )
    }
}

impl Focusable for ZteFlowApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.settings_focus.clone()
    }
}

impl Render for ZteFlowApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drain_channels(cx);
        self.process_tray_actions(window, cx);

        let indicator = self.state.indicator();
        let indicator_color = match indicator {
            Indicator::Online => rgb(0x22C55E),
            Indicator::Relogging => rgb(0xFACC15),
            Indicator::Offline => rgb(0xEF4444),
        };
        let status_color = if indicator == Indicator::Online {
            rgb(0x22C55E)
        } else {
            rgb(0xF59E0B)
        };

        let mut col = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .size_full()
            .bg(rgb(0x11161D))
            .text_color(rgb(0xE6EDF3))
            .text_sm()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child("ZteFlow")
                            .child(div().size(px(8.0)).rounded_full().bg(indicator_color))
                            .child(indicator.label()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(button(
                                "刷新",
                                cx.listener(|this, _, _, cx| {
                                    this.command(Command::RefreshNow);
                                    cx.notify();
                                }),
                            ))
                            .child(button(
                                "设置",
                                cx.listener(|this, _, window, cx| {
                                    this.open_settings(window, cx);
                                }),
                            )),
                    ),
            );

        if let Some(error) = &self.state.last_error {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(rgb(0xEF4444))
                    .child(error.clone()),
            );
        }

        for (label_text, value) in self.state.summary_lines() {
            let value_color = if label_text == "实时上行" || label_text == "实时下行" {
                status_color
            } else {
                rgb(0xE6EDF3)
            };
            col = col.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(label(label_text))
                    .child(div().text_color(value_color).child(value)),
            );
        }

        col = col
            .child(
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
            )
            .child(
                div()
                    .id("details-toggle")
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
            col = col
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
                col = col.child(
                    div()
                        .flex()
                        .justify_center()
                        .child(img(ImageSource::Render(image)).size(px(128.0))),
                );
            } else {
                col = col.child(div().flex().justify_between().child(label("二维码")).child(
                    format!("{}/pic/qrcode_ssid_wifikey.png", self.state.config.base),
                ));
            }
        }

        col = col.child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .text_xs()
                .text_color(rgb(0x8B98A9))
                .child(format!(
                    "间隔 {}s · {} · 3s 核心轮询",
                    self.state.config.interval_secs,
                    self.state.config.mode.as_str()
                ))
                .child(button(
                    "隐藏到托盘",
                    cx.listener(|this, _, window, cx| {
                        this.hide_to_tray(window, cx);
                    }),
                )),
        );

        if self.state.settings_open {
            col = col.child(self.render_settings(window, cx));
        }
        col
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
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(rgb(0x26313E))
        .text_color(rgb(0xE6EDF3))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(0x344255)))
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
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let frame = Frame::new(ImageBuffer::from(rgba));
    Some(Arc::new(gpui::RenderImage::new(SmallVec::from_elem(
        frame, 1,
    ))))
}

#[cfg(windows)]
fn show_win32_window(window: &mut Window, show: bool) {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_RESTORE, ShowWindowAsync};

    if let Ok(handle) = window.window_handle() {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            let hwnd = win32.hwnd.get() as HWND;
            unsafe {
                ShowWindowAsync(hwnd, if show { SW_RESTORE } else { SW_HIDE });
            }
        }
    }
}

#[cfg(not(windows))]
fn show_win32_window(_window: &mut Window, _show: bool) {}

fn main() {
    application()
        .with_assets(EmptyAssets)
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(360.0), px(290.0)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("ZteFlow".into()),
                        ..Default::default()
                    }),
                    show: true,
                    focus: false,
                    ..Default::default()
                },
                |window, cx| {
                    window.on_window_should_close(cx, |_, _| false);
                    let app = cx.new(|cx| ZteFlowApp::new(cx));
                    app.update(cx, |app, cx| app.start_poller(cx));
                    let weak = app.downgrade();
                    cx.spawn(async move |cx| {
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(250))
                                .await;
                            let alive = cx
                                .update(|cx| {
                                    weak.update(cx, |app, cx| {
                                        app.drain_channels(cx);
                                    })
                                    .is_ok()
                                });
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

            cx.on_app_quit(|_cx| {
                Box::pin(async move {
                    zteflow::tray::reset_event_handlers();
                })
            })
            .detach();
        });
}
