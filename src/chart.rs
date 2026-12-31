//! 内存中的实时速率折线图：固定 60 点环形缓冲 + GPUI 自绘（无图表库、不落盘）。

use gpui::{
    Bounds, Context, Hsla, PathBuilder, Pixels, Render, Window, canvas, div, point, prelude::*, px,
    rgb,
};

/// 折线图三条线的绘制点：上行、下行、网格。
type ChartPoints = (
    Vec<gpui::Point<Pixels>>,
    Vec<gpui::Point<Pixels>>,
    Vec<gpui::Point<Pixels>>,
);

pub const CAPACITY: usize = 60;

/// 将任意数值上限向上取整为 1 / 2 / 5 × 10ⁿ；溢出时使用 u64::MAX。
/// 不依赖历史状态，空图和全零图的上限均至少为 1。速率图请用 [`nice_rate_axis_max`]。
pub fn nice_axis_max(max_rate: u64) -> u64 {
    let max_rate = max_rate.max(1);
    let mut magnitude = 1u64;
    while magnitude <= max_rate / 10 {
        magnitude *= 10;
    }
    for multiplier in [1u64, 2, 5, 10] {
        let candidate = magnitude.saturating_mul(multiplier);
        if candidate >= max_rate {
            return candidate;
        }
    }
    u64::MAX
}

/// 把比特/秒的纵轴上限向上取整为 `format_rate` 能整洁显示的刻度。
///
/// 在 `format_rate` 使用的 1024 进制单位（b/s、Kb/s、Mb/s、Gb/s、Tb/s）下，
/// 取不小于实际上限的最小整洁值 `{1,2,4,5,8} × 10ᵏ × 1024ⁿ`（k ≤ 2）：
/// 轴上限与中点标签都是最多一位小数的整洁值（如 8 Kb/s → 上限 8 Kb/s、中点 4 Kb/s；
/// 实测 16 Kb/s → 上限 20 Kb/s、中点 10 Kb/s）。空图 / 全零图至少为 `1 Kb/s`。
/// 超出 `{1,2,4,5,8} × 500 Tb/s` 的异常大值退回按 Tb/s 十进制 1/2/5 取整；
/// 结果饱和到 `u64::MAX`，不会溢出回绕。
pub fn nice_rate_axis_max(bits_per_sec: u64) -> u64 {
    const MANTISSAS: [u128; 14] = [1, 2, 4, 5, 8, 10, 20, 40, 50, 80, 100, 200, 400, 500];
    let raw = (bits_per_sec.max(1024)) as u128;
    let mut best: Option<u128> = None;
    let mut unit = 1u128;
    for _ in 0..5 {
        for mantissa in MANTISSAS {
            let candidate = unit * mantissa;
            if candidate >= raw && best.is_none_or(|b| candidate < b) {
                best = Some(candidate);
            }
        }
        unit *= 1024;
    }
    if let Some(axis) = best {
        return axis.min(u64::MAX as u128) as u64;
    }
    // 超出 {1,2,4,5,8}×500 Tb/s：按 Tb/s 做十进制 1/2/5 取整。
    let tb = 1024u128.pow(4);
    let scaled = raw.div_ceil(tb);
    let mut magnitude = 1u128;
    while magnitude <= scaled / 10 {
        magnitude *= 10;
    }
    let mut limit = u128::MAX;
    for multiplier in [1u128, 2, 5, 10] {
        let candidate = magnitude.saturating_mul(multiplier);
        if candidate >= scaled {
            limit = candidate;
            break;
        }
    }
    limit.saturating_mul(tb).min(u64::MAX as u128) as u64
}

/// 与图表绘制一致的纵轴上限（单位：比特/秒，与 `format_rate` 的显示单位一致）。
pub fn rate_chart_axis_max(buffer: &RingBuffer) -> u64 {
    nice_rate_axis_max(buffer.max_rate())
}

fn chart_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale.clamp(0.5, 3.0)
    } else {
        1.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sample {
    pub tx: u64,
    pub rx: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct RingBuffer {
    data: [Option<Sample>; CAPACITY],
    head: usize,
    len: usize,
}

impl Default for RingBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl RingBuffer {
    pub const fn new() -> Self {
        Self {
            data: [None; CAPACITY],
            head: 0,
            len: 0,
        }
    }

    pub fn push(&mut self, sample: Sample) {
        self.data[self.head] = Some(sample);
        self.head = (self.head + 1) % CAPACITY;
        self.len = self.len.min(CAPACITY - 1) + 1;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.data = [None; CAPACITY];
        self.head = 0;
        self.len = 0;
    }

    /// 按时间先后返回已保存的采样点。
    pub fn ordered(&self) -> impl Iterator<Item = Sample> + '_ {
        let start = if self.len == CAPACITY { self.head } else { 0 };
        (0..self.len).filter_map(move |i| self.data[(start + i) % CAPACITY])
    }

    /// 纵轴最大值，至少为 1，避免全 0 时除零。
    pub fn max_rate(&self) -> u64 {
        self.ordered()
            .map(|s| s.tx.max(s.rx))
            .max()
            .unwrap_or(1)
            .max(1)
    }
}

/// 纯函数：把采样点映射成画布内的折线坐标；供单测与绘制共同使用。
pub fn line_points(
    bounds: Bounds<Pixels>,
    samples: &[Sample],
    capacity: usize,
    max_rate: u64,
) -> ChartPoints {
    line_points_scaled(bounds, samples, capacity, max_rate, 1.0)
}

/// 等比缩放内边距，仍只映射已有采样点，不补齐或伪造历史。
pub fn line_points_scaled(
    bounds: Bounds<Pixels>,
    samples: &[Sample],
    capacity: usize,
    max_rate: u64,
    scale: f32,
) -> ChartPoints {
    let inset = px(4.0 * chart_scale(scale));
    let origin = bounds.origin + point(inset, inset);
    let width = (bounds.size.width - inset * 2).max(Pixels::ZERO);
    let height = (bounds.size.height - inset * 2).max(Pixels::ZERO);
    let denom = (capacity.saturating_sub(1)).max(1) as f32;
    let height_px: f32 = height.into();
    let rate_scale = height_px / (max_rate.max(1) as f32);

    let mut tx_points = Vec::with_capacity(samples.len());
    let mut rx_points = Vec::with_capacity(samples.len());
    let mut grid = Vec::with_capacity(6);
    for line in 1..=3 {
        let y = origin.y + height * (line as f32 / 4.0);
        grid.push(point(origin.x, y));
        grid.push(point(origin.x + width, y));
    }

    let offset = capacity.saturating_sub(samples.len());
    for (i, s) in samples.iter().enumerate() {
        let x = origin.x + width * ((offset + i) as f32 / denom);
        let tx_y = origin.y + height - px((s.tx.min(max_rate) as f32) * rate_scale);
        let rx_y = origin.y + height - px((s.rx.min(max_rate) as f32) * rate_scale);
        tx_points.push(point(x, tx_y));
        rx_points.push(point(x, rx_y));
    }
    (tx_points, rx_points, grid)
}

fn paint_series(window: &mut Window, points: &[gpui::Point<Pixels>], color: Hsla, scale: f32) {
    if points.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(1.5 * scale));
    for (i, p) in points.iter().enumerate() {
        if i == 0 {
            builder.move_to(*p);
        } else {
            builder.line_to(*p);
        }
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

pub fn rate_chart(buffer: RingBuffer) -> impl Element {
    rate_chart_scaled(buffer, 1.0)
}

/// 基准高度 86px，缩放同时作用于高度、内边距及线宽。
/// 非法缩放回退到 1；有效缩放限制在 0.5–3 倍，避免退化画布。
pub fn rate_chart_scaled(buffer: RingBuffer, scale: f32) -> impl Element {
    let scale = chart_scale(scale);
    canvas(
        move |_, _, _| buffer,
        move |bounds, buffer, window, _| {
            let samples: Vec<Sample> = buffer.ordered().collect();
            let max_rate = rate_chart_axis_max(&buffer);
            let (tx_points, rx_points, grid) =
                line_points_scaled(bounds, &samples, CAPACITY, max_rate, scale);

            for pair in grid.as_chunks::<2>().0 {
                let mut builder = PathBuilder::stroke(px(1.0 * scale));
                builder.move_to(pair[0]);
                builder.line_to(pair[1]);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, rgb(0x2A3748));
                }
            }
            paint_series(window, &tx_points, Hsla::from(rgb(0x2DD4BF)), scale);
            paint_series(window, &rx_points, Hsla::from(rgb(0x60A5FA)), scale);
        },
    )
    .w_full()
    .h(px(86.0 * scale))
}

/// 主视图的折线图区域（供 `Render` 使用）。
pub struct ChartView {
    pub buffer: RingBuffer,
}

impl ChartView {
    pub fn new() -> Self {
        Self {
            buffer: RingBuffer::new(),
        }
    }

    pub fn push(&mut self, sample: Sample) {
        self.buffer.push(sample);
    }
}

impl Default for ChartView {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for ChartView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(rate_chart(self.buffer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_buffer_is_safe() {
        let b = RingBuffer::new();
        assert_eq!(b.len(), 0);
        assert!(b.is_empty());
        assert_eq!(b.max_rate(), 1);
        assert_eq!(b.ordered().count(), 0);
    }

    #[test]
    fn push_one_to_sixty_keeps_order() {
        let mut b = RingBuffer::new();
        for i in 0..60u64 {
            b.push(Sample { tx: i, rx: i * 2 });
        }
        assert_eq!(b.len(), 60);
        let ordered: Vec<Sample> = b.ordered().collect();
        assert_eq!(ordered.len(), 60);
        assert_eq!(ordered[0].tx, 0);
        assert_eq!(ordered[59].tx, 59);
        assert_eq!(b.max_rate(), 118);
    }

    #[test]
    fn push_beyond_capacity_drops_oldest() {
        let mut b = RingBuffer::new();
        for i in 0..100u64 {
            b.push(Sample { tx: i, rx: 0 });
        }
        assert_eq!(b.len(), 60);
        let ordered: Vec<Sample> = b.ordered().collect();
        assert_eq!(ordered[0].tx, 40);
        assert_eq!(ordered[59].tx, 99);
    }

    #[test]
    fn all_zero_rates_do_not_divide_by_zero() {
        let mut b = RingBuffer::new();
        b.push(Sample::default());
        assert_eq!(b.max_rate(), 1);
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: gpui::size(px(300.0), px(64.0)),
        };
        let (tx, rx, grid) = line_points(bounds, &[Sample::default()], CAPACITY, b.max_rate());
        assert_eq!(tx.len(), 1);
        assert_eq!(rx.len(), 1);
        assert_eq!(grid.len(), 6);
        let y: f32 = tx[0].y.into();
        assert!(y.is_finite());
    }

    #[test]
    fn clear_resets_buffer() {
        let mut b = RingBuffer::new();
        for i in 0..10 {
            b.push(Sample { tx: i, rx: 1 });
        }
        b.clear();
        assert!(b.is_empty());
        assert_eq!(b.max_rate(), 1);
    }

    #[test]
    fn bitrate_samples_share_rate_axis_units() {
        // 固件上报 1024 B/s，原厂网页显示 8 Kb/s；图表采样与纵轴必须使用同一比特单位。
        let mut b = RingBuffer::new();
        b.push(Sample {
            tx: crate::parse::to_bits_per_sec(1024),
            rx: crate::parse::to_bits_per_sec(2048),
        });
        assert_eq!(b.max_rate(), 16384);
        // 纵轴上限按比特单位取整，标签恰好是整洁的 1/2/5 刻度，中点同样整洁。
        let axis_max = rate_chart_axis_max(&b);
        assert_eq!(axis_max, 20480);
        assert_eq!(crate::parse::format_rate(axis_max), "20 Kb/s");
        assert_eq!(crate::parse::format_rate(axis_max / 2), "10 Kb/s");
    }

    #[test]
    fn nice_rate_axis_max_gives_clean_vendor_unit_labels() {
        use crate::parse::format_rate;
        // (实际比特/秒, 期望纵轴上限, 期望上限标签)
        for (bits, expected_max, expected_label) in [
            (0u64, 1024, "1 Kb/s"),
            (1, 1024, "1 Kb/s"),
            (4096, 4096, "4 Kb/s"),
            (8192, 8192, "8 Kb/s"),
            (8193, 10240, "10 Kb/s"),
            (16384, 20480, "20 Kb/s"),
            (16385, 20480, "20 Kb/s"),
            (51200, 51200, "50 Kb/s"),
            (51201, 81920, "80 Kb/s"),
            (524288, 1_048_576, "1 Mb/s"),
            (1_000_000, 1_048_576, "1 Mb/s"),
            (8_388_608, 8_388_608, "8 Mb/s"),
            (134_217_728, 209_715_200, "200 Mb/s"),
            (1_073_741_824, 1_073_741_824, "1 Gb/s"),
            (68_719_476_736, 85_899_345_920, "80 Gb/s"),
            (u64::MAX, u64::MAX, "16777216 Tb/s"),
        ] {
            let axis = nice_rate_axis_max(bits);
            assert_eq!(axis, expected_max, "axis max for {bits} bit/s");
            assert_eq!(format_rate(axis), expected_label);
        }
        // 对任意上限：取整结果不低于实际值；上限与中点标签都是最多一位小数的整洁值。
        for bits in [
            0u64,
            1,
            511,
            512,
            513,
            1024,
            1025,
            5000,
            9999,
            10000,
            10_001,
            123_456,
            777_777,
            9_999_999,
            123_456_789,
            8_589_934_592,
            68_719_476_736,
            1 << 50,
        ] {
            let axis = nice_rate_axis_max(bits);
            assert!(axis >= bits.max(1024), "axis {axis} must cover {bits}");
            for label in [format_rate(axis), format_rate(axis / 2)] {
                let number = label.split(' ').next().unwrap();
                let decimals = number.split('.').nth(1).map(str::len).unwrap_or(0);
                assert!(
                    decimals <= 1,
                    "axis label should be clean, got {label} for {bits}"
                );
            }
        }
    }

    #[test]
    fn nice_axis_max_rounds_up_without_overflow() {
        for (rate, expected) in [
            (0, 1),
            (1, 1),
            (2, 2),
            (3, 5),
            (6, 10),
            (118, 200),
            (500, 500),
            (501, 1000),
            (u64::MAX, u64::MAX),
        ] {
            assert_eq!(nice_axis_max(rate), expected);
        }
        let mut buffer = RingBuffer::new();
        // 空图的纵轴上限按比特单位取整洁值：1 Kb/s。
        assert_eq!(rate_chart_axis_max(&buffer), 1024);
        buffer.push(Sample { tx: 118, rx: 40 });
        assert_eq!(rate_chart_axis_max(&buffer), 1024);
        buffer.push(Sample { tx: 8192, rx: 40 });
        assert_eq!(rate_chart_axis_max(&buffer), 8192);
        buffer.push(Sample { tx: 8193, rx: 40 });
        assert_eq!(rate_chart_axis_max(&buffer), 10240);
    }

    #[test]
    fn scaled_points_preserve_proportions_and_old_interface() {
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: gpui::size(px(300.0), px(86.0)),
        };
        let samples = [Sample { tx: 100, rx: 50 }, Sample { tx: 0, rx: 100 }];
        let original = line_points(bounds, &samples, 2, 100);
        assert_eq!(original, line_points_scaled(bounds, &samples, 2, 100, 1.0));
        let doubled_bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: gpui::size(px(600.0), px(172.0)),
        };
        let doubled = line_points_scaled(doubled_bounds, &samples, 2, 100, 2.0);
        for (base, scaled) in original
            .0
            .iter()
            .chain(&original.1)
            .chain(&original.2)
            .zip(doubled.0.iter().chain(&doubled.1).chain(&doubled.2))
        {
            assert_eq!(scaled.x, base.x * 2.0);
            assert_eq!(scaled.y, base.y * 2.0);
        }
    }

    #[test]
    fn scaled_empty_and_tiny_canvas_are_safe() {
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: gpui::size(px(2.0), px(2.0)),
        };
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, 0.5, 3.0] {
            let (tx, rx, grid) = line_points_scaled(bounds, &[], CAPACITY, 0, scale);
            assert!(tx.is_empty() && rx.is_empty());
            assert_eq!(grid.len(), 6);
            for point in grid {
                let x: f32 = point.x.into();
                let y: f32 = point.y.into();
                assert!(x.is_finite() && y.is_finite());
            }
        }
    }
}
