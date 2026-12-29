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
    let inset = px(4.0);
    let origin = bounds.origin + point(inset, inset);
    let width = (bounds.size.width - inset * 2).max(Pixels::ZERO);
    let height = (bounds.size.height - inset * 2).max(Pixels::ZERO);
    let denom = (capacity.saturating_sub(1)).max(1) as f32;
    let height_px: f32 = height.into();
    let scale = height_px / (max_rate.max(1) as f32);

    let mut tx_points = Vec::with_capacity(samples.len());
    let mut rx_points = Vec::with_capacity(samples.len());
    let mut grid = Vec::with_capacity(3);
    for line in 1..=3 {
        let y = origin.y + height * (line as f32 / 4.0);
        grid.push(point(origin.x, y));
        grid.push(point(origin.x + width, y));
    }

    let offset = capacity.saturating_sub(samples.len());
    for (i, s) in samples.iter().enumerate() {
        let x = origin.x + width * ((offset + i) as f32 / denom);
        let tx_y = origin.y + height - px((s.tx.min(max_rate) as f32) * scale);
        let rx_y = origin.y + height - px((s.rx.min(max_rate) as f32) * scale);
        tx_points.push(point(x, tx_y));
        rx_points.push(point(x, rx_y));
    }
    (tx_points, rx_points, grid)
}

fn paint_series(window: &mut Window, points: &[gpui::Point<Pixels>], color: Hsla) {
    if points.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(1.5));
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
    canvas(
        move |_, _, _| buffer,
        move |bounds, buffer, window, _| {
            let samples: Vec<Sample> = buffer.ordered().collect();
            let max_rate = buffer.max_rate();
            let (tx_points, rx_points, grid) = line_points(bounds, &samples, CAPACITY, max_rate);

            for pair in grid.as_chunks::<2>().0 {
                let mut builder = PathBuilder::stroke(px(1.0));
                builder.move_to(pair[0]);
                builder.line_to(pair[1]);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, rgb(0x303840));
                }
            }
            paint_series(window, &tx_points, Hsla::from(rgb(0xF59E0B)));
            paint_series(window, &rx_points, Hsla::from(rgb(0x3B82F6)));
        },
    )
    .w_full()
    .h(px(64.0))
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
}
