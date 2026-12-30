//! Shared visual language and independent device details window.
use gpui::{
    Context, ImageSource, InteractiveElement, Render, Window, div, img, prelude::*, px, rgb,
};
use std::sync::Arc;
use zteflow::device::Details;

pub const BACKGROUND: u32 = 0x101722;
pub const PANEL: u32 = 0x182231;
pub const BORDER: u32 = 0x2A3748;
pub const TEXT: u32 = 0xEDF3FA;
pub const MUTED: u32 = 0x9AAABD;
pub const DOWNLOAD: u32 = 0x60A5FA;
pub const UPLOAD: u32 = 0x2DD4BF;

#[derive(Clone, Copy)]
pub enum ControlIcon {
    Pin,
    Eye,
}

pub struct IconHint(pub &'static str);
impl Render for IconHint {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(PANEL))
            .text_color(rgb(TEXT))
            .text_size(px(12.0))
            .child(self.0)
    }
}

/// Vector strokes avoid platform-specific emoji rendering and external icon/font assets.
pub fn control_icon(icon: ControlIcon, scale: f32, active: bool) -> impl Element {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let p = |x: f32, y: f32| bounds.origin + gpui::point(px(x * scale), px(y * scale));
            let mut path = gpui::PathBuilder::stroke(px(1.5 * scale));
            match icon {
                ControlIcon::Pin => {
                    path.move_to(p(6., 3.));
                    path.line_to(p(14., 3.));
                    path.move_to(p(7., 3.));
                    path.line_to(p(7., 8.));
                    path.line_to(p(4., 12.));
                    path.line_to(p(16., 12.));
                    path.line_to(p(13., 8.));
                    path.line_to(p(13., 3.));
                    path.move_to(p(10., 12.));
                    path.line_to(p(10., 18.));
                }
                ControlIcon::Eye => {
                    path.move_to(p(2., 10.));
                    path.curve_to(p(18., 10.), p(10., 0.));
                    path.curve_to(p(2., 10.), p(10., 20.));
                    path.move_to(p(7., 10.));
                    path.curve_to(p(13., 10.), p(10., 4.));
                    path.curve_to(p(7., 10.), p(10., 16.));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(if active { DOWNLOAD } else { MUTED }));
            }
        },
    )
    .size(px(20.0 * scale))
}

pub fn metric(label: &str, value: &str, color: u32, scale: f32) -> impl IntoElement {
    let (number, unit) = value.rsplit_once(' ').unwrap_or((value, ""));
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0 * scale))
        .child(
            div()
                .text_size(px(11.0 * scale))
                .text_color(rgb(MUTED))
                .child(label.to_string()),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(4.0 * scale))
                .text_size(px(24.0 * scale))
                .line_height(px(29.0 * scale))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .font_family("Consolas")
                .text_color(rgb(color))
                .child(number.to_string())
                .child(
                    div()
                        .text_size(px(11.0 * scale))
                        .font_weight(gpui::FontWeight::NORMAL)
                        .child(unit.to_string()),
                ),
        )
}

pub fn detail_row(label: &str, value: impl Into<String>) -> impl IntoElement {
    let value = value.into();
    let value = if value == "--" {
        "——".to_string()
    } else {
        value
    };
    div()
        .flex()
        .gap_4()
        .py_1()
        .child(
            div()
                .w(px(142.0))
                .flex_shrink_0()
                .text_color(rgb(MUTED))
                .child(label.to_string()),
        )
        .child(div().flex_1().min_w_0().child(value))
}

fn optional(value: Option<u32>) -> String {
    value.map(|v| v.to_string()).unwrap_or_else(|| "——".into())
}

pub struct DetailsApp {
    pub details: Details,
    pub qr: Option<Arc<gpui::RenderImage>>,
    pub loaded: bool,
    show_password: bool,
}

impl DetailsApp {
    pub fn new(details: Details, qr: Option<Arc<gpui::RenderImage>>) -> Self {
        Self {
            details,
            qr,
            loaded: false,
            show_password: false,
        }
    }
}

impl Render for DetailsApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.details;
        let cell = div()
            .flex()
            .flex_col()
            .p_3()
            .rounded_lg()
            .bg(rgb(PANEL))
            .child(
                div()
                    .mb_2()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("蜂窝网络信息"),
            )
            .child(detail_row(
                "频段",
                d.cell
                    .band
                    .map(|b| format!("B{b}"))
                    .unwrap_or_else(|| "——".into()),
            ))
            .child(detail_row("信道号（ARFCN）", optional(d.cell.arfcn)))
            .child(detail_row("物理小区标识（PCI）", optional(d.cell.pci)))
            .child(detail_row("下行频率（MHz）", "未获取"))
            .child(detail_row("QCI", d.qci_text()))
            .child(
                div()
                    .mt_2()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("来源 GET_LOCK_CELL；驻网/锁小区语义待设备确认。"),
            );
        let resources = div()
            .flex()
            .flex_col()
            .p_3()
            .rounded_lg()
            .bg(rgb(PANEL))
            .child(
                div()
                    .mb_2()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("设备资源"),
            )
            .child(detail_row(
                "CPU 使用率",
                zteflow::parse::format_percent(d.sys.cpu),
            ))
            .child(detail_row(
                "运存使用率",
                zteflow::parse::format_percent(d.sys.mem),
            ));
        let password = match &d.wifi_password {
            Some(p) if self.show_password => p.clone(),
            Some(_) => "********".into(),
            None => "——".into(),
        };
        let mut wifi = div()
            .flex()
            .flex_col()
            .p_3()
            .rounded_lg()
            .bg(rgb(PANEL))
            .child(
                div()
                    .mb_2()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Wi-Fi"),
            )
            .child(detail_row(
                "网络名称",
                if d.ssid.is_empty() { "——" } else { &d.ssid },
            ))
            .child(detail_row("密码", password))
            .child(
                div()
                    .id("details-password-toggle")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(rgb(DOWNLOAD))
                    .hover(|s| s.bg(rgb(BORDER)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_password = !this.show_password;
                        cx.notify();
                    }))
                    .child(if self.show_password {
                        "隐藏密码"
                    } else {
                        "显示密码"
                    }),
            );
        if let Some(qr) = &self.qr {
            wifi = wifi.child(
                div().mt_3().flex().justify_center().child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0xFFFFFF))
                        .child(img(ImageSource::Render(qr.clone())).size(px(160.0))),
                ),
            );
        }
        div()
            .id("details-root")
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .child(div().text_color(rgb(MUTED)).child(if self.loaded {
                        "仅在此窗口打开时刷新设备详情"
                    } else {
                        "正在获取设备详情…"
                    }))
                    .child(cell)
                    .child(resources)
                    .child(wifi),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero_pci_is_not_missing() {
        assert_eq!(optional(Some(0)), "0");
        assert_eq!(optional(None), "——");
    }
}
