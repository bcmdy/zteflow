//! 状态结构、后台轮询线程、channel 与折叠区开关。
//! 后台线程只做阻塞式 ureq 请求；UI 线程通过定时器读取 channel 并 `cx.notify()`。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use crate::chart::{RingBuffer, Sample};
use crate::device::{ApiMode, DEFAULT_BASE, DEFAULT_INTERVAL_SECS, Details, DeviceClient};
use crate::parse::{SessionState, Status, format_bytes, format_duration, format_rate};

/// 核心轮询线程发回 UI 线程的消息。
#[derive(Debug, Clone)]
pub enum CoreUpdate {
    Sample(Status),
    Failed(String),
}

/// 折叠区详情线程发回 UI 线程的消息。
#[derive(Debug, Clone)]
pub enum DetailUpdate {
    Loaded(Details),
}

/// UI 线程发给后台轮询线程的命令。
#[derive(Debug, Clone)]
pub enum Command {
    SetConfig {
        base: String,
        password: String,
        mode: ApiMode,
        interval_secs: u64,
    },
    SetHidden(bool),
    SetDetailsExpanded(bool),
    RefreshNow,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    pub base: String,
    pub password: String,
    pub mode: ApiMode,
    pub interval_secs: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            base: DEFAULT_BASE.to_string(),
            password: "admin".to_string(),
            mode: ApiMode::Auto,
            interval_secs: DEFAULT_INTERVAL_SECS,
        }
    }
}

impl AppConfig {
    pub fn normalized(mut self) -> Self {
        self.base = self.base.trim().trim_end_matches('/').to_string();
        if self.base.is_empty() {
            self.base = DEFAULT_BASE.to_string();
        }
        if !self.base.starts_with("http://") && !self.base.starts_with("https://") {
            self.base = format!("http://{}", self.base);
        }
        self.interval_secs = self.interval_secs.clamp(1, 30);
        self
    }

    pub fn interval(&self) -> Duration {
        Duration::from_secs(self.interval_secs.clamp(1, 30))
    }

    pub fn hidden_interval(&self) -> Duration {
        Duration::from_secs(self.interval_secs.clamp(1, 30).max(10))
    }
}

/// 把核心轮询循环的等待时间做成纯函数，便于测试退避策略。
/// 连续失败时按 1→2→4→8→最大 15 秒退避，成功后恢复基础间隔；
/// 隐藏到托盘时基础间隔至少 10 秒。
pub fn next_delay(base_secs: u64, hidden: bool, consecutive_failures: u32) -> Duration {
    let base = base_secs.clamp(1, 30);
    let effective = if hidden { base.max(10) } else { base };
    if consecutive_failures == 0 {
        return Duration::from_secs(effective);
    }
    // 第 1 次失败仍按基础间隔，第 2 次起 2→4→8→15 秒。
    let exponent = consecutive_failures.saturating_sub(1).min(4);
    let backoff = 1u64.checked_shl(exponent).unwrap_or(u64::MAX).min(15);
    Duration::from_secs(backoff.max(effective.min(1)).max(effective))
}

/// 后台轮询线程句柄：主线程保留 `Sender<Command>`，线程退出时释放。
pub struct PollerHandle {
    pub commands: Sender<Command>,
    pub stop: Arc<AtomicBool>,
    pub join: Option<std::thread::JoinHandle<()>>,
}

impl PollerHandle {
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.commands.send(Command::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// 启动后台轮询线程（1 条）。退出时由 `Command::Stop` 或 `stop` 标志干净结束。
pub fn spawn_poller(
    config: AppConfig,
    core_tx: Sender<CoreUpdate>,
    detail_tx: Sender<DetailUpdate>,
) -> PollerHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = stop.clone();
    let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();
    let join = std::thread::Builder::new()
        .name("zteflow-poller".into())
        .spawn(move || poller_loop(config, cmd_rx, core_tx, detail_tx, stop_thread))
        .ok();
    PollerHandle {
        commands: cmd_tx,
        stop,
        join,
    }
}

/// 核心轮询线程状态机（纯同步；可被 mock 测试驱动）。
struct Poller {
    config: AppConfig,
    client: DeviceClient,
    core_tx: Sender<CoreUpdate>,
    detail_tx: Sender<DetailUpdate>,
    stop: Arc<AtomicBool>,
    hidden: bool,
    failures: u32,
    need_login: bool,
    force_refresh: bool,
    manual_refresh: bool,
    details_expanded: bool,
    last_details: Option<Instant>,
    pending: Vec<Command>,
}

impl Poller {
    fn new(
        config: AppConfig,
        core_tx: Sender<CoreUpdate>,
        detail_tx: Sender<DetailUpdate>,
        stop: Arc<AtomicBool>,
    ) -> Self {
        let config = config.normalized();
        let client = DeviceClient::new(&config.base, &config.password, config.mode);
        Self {
            config,
            client,
            core_tx,
            detail_tx,
            stop,
            hidden: false,
            failures: 0,
            need_login: true,
            force_refresh: false,
            manual_refresh: false,
            details_expanded: false,
            last_details: None,
            pending: Vec::new(),
        }
    }

    fn apply(&mut self, command: Command) -> bool {
        match command {
            Command::Stop => return true,
            Command::SetConfig {
                base,
                password,
                mode,
                interval_secs,
            } => {
                self.config = AppConfig {
                    base,
                    password,
                    mode,
                    interval_secs,
                }
                .normalized();
                self.client =
                    DeviceClient::new(&self.config.base, &self.config.password, self.config.mode);
                self.need_login = true;
                self.force_refresh = true;
            }
            Command::SetHidden(value) => self.hidden = value,
            Command::SetDetailsExpanded(value) => {
                self.details_expanded = value;
                if value {
                    self.force_refresh = true;
                } else {
                    self.last_details = None;
                }
            }
            Command::RefreshNow => {
                self.force_refresh = true;
                self.manual_refresh = true;
            }
        }
        false
    }

    fn drain(&mut self, commands: &Receiver<Command>) -> bool {
        for command in std::mem::take(&mut self.pending) {
            if self.apply(command) {
                return true;
            }
        }
        loop {
            match commands.try_recv() {
                Ok(command) => {
                    if self.apply(command) {
                        return true;
                    }
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => return true,
            }
        }
    }

    fn wait(&mut self, commands: &Receiver<Command>, delay: Duration) -> bool {
        let deadline = Instant::now() + delay;
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let remaining = deadline - now;
            match commands.recv_timeout(remaining.min(Duration::from_millis(200))) {
                Ok(command) => {
                    self.pending.push(command);
                    return false;
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return true,
            }
        }
    }

    fn fail(&mut self, message: String) {
        let _ = self.core_tx.send(CoreUpdate::Failed(message));
        self.failures = self.failures.saturating_add(1);
    }

    fn tick(&mut self, commands: &Receiver<Command>) -> bool {
        if self.drain(commands) {
            return true;
        }
        if self.stop.load(Ordering::SeqCst) {
            return true;
        }

        if self.need_login {
            match self.client.login() {
                Ok(_) => {
                    self.need_login = false;
                    self.failures = 0;
                }
                Err(e) => {
                    // 密码错误 / 设备锁定才永久停止自动重登；其它失败冷却后继续尝试。
                    if e.is_permanent_auth_failure() {
                        self.need_login = false;
                    }
                    self.fail(e.to_string());
                    let delay = next_delay(self.config.interval_secs, self.hidden, self.failures);
                    return self.wait(commands, delay);
                }
            }
        }

        match self.client.poll_once() {
            Ok(status) => {
                self.failures = 0;
                self.need_login = false;
                self.force_refresh = false;
                self.manual_refresh = false;
                let _ = self.core_tx.send(CoreUpdate::Sample(status));
            }
            Err(e) if e.is_permanent_auth_failure() => {
                self.need_login = false;
                self.fail(e.to_string());
                let delay = next_delay(self.config.interval_secs, self.hidden, self.failures);
                return self.wait(commands, delay);
            }
            Err(e) => {
                if self.manual_refresh {
                    self.client.reset_relogin_budget();
                    self.manual_refresh = false;
                }
                self.fail(e.to_string());
                // 会话过期 / 冷却中 / 网络抖动都保留会话，下轮继续自动重登。
            }
        }

        // 折叠区展开时按需拉取；折叠后不再调用 fetch_details
        if self.details_expanded {
            let due = self
                .last_details
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(5));
            if due || self.force_refresh {
                self.last_details = Some(Instant::now());
                let details = self.client.fetch_details();
                let _ = self.detail_tx.send(DetailUpdate::Loaded(details));
            }
        } else {
            self.last_details = None;
        }

        let delay = if self.force_refresh {
            Duration::from_millis(50)
        } else {
            next_delay(self.config.interval_secs, self.hidden, self.failures)
        };
        self.wait(commands, delay)
    }
}
fn poller_loop(
    config: AppConfig,
    commands: Receiver<Command>,
    core_tx: Sender<CoreUpdate>,
    detail_tx: Sender<DetailUpdate>,
    stop: Arc<AtomicBool>,
) {
    let mut poller = Poller::new(config, core_tx, detail_tx, stop);
    loop {
        if poller.tick(&commands) {
            break;
        }
    }
}
/// UI 线程持有的最新状态。
#[derive(Default)]
pub struct AppState {
    pub config: AppConfig,
    pub status: Option<Status>,
    pub chart: RingBuffer,
    pub last_error: Option<String>,
    pub relogin_hint: bool,
    pub details: Details,
    pub details_expanded: bool,
    pub hidden: bool,
    pub show_password: bool,
    pub show_wifi_password: bool,
    pub qrcode_image: Option<Arc<gpui::RenderImage>>,
    pub consecutive_failures: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indicator {
    Online,
    Relogging,
    Offline,
}

impl Indicator {
    pub fn label(self) -> &'static str {
        match self {
            Indicator::Online => "在线",
            Indicator::Relogging => "重登中",
            Indicator::Offline => "离线",
        }
    }
}

impl AppState {
    pub fn indicator(&self) -> Indicator {
        if self.last_error.is_some() {
            return Indicator::Offline;
        }
        match &self.status {
            Some(s) if s.session == SessionState::Ok && s.connected => Indicator::Online,
            Some(s) if s.session == SessionState::Ok => Indicator::Offline,
            _ => Indicator::Relogging,
        }
    }

    pub fn apply_core_update(&mut self, update: CoreUpdate) {
        match update {
            CoreUpdate::Sample(status) => {
                // 图表与数值统一用比特/秒，保证纵轴刻度与上方速率数字同单位。
                self.chart.push(Sample {
                    tx: status.effective_tx_bitrate(),
                    rx: status.effective_rx_bitrate(),
                });
                self.last_error = None;
                self.consecutive_failures = 0;
                self.status = Some(status);
            }
            CoreUpdate::Failed(message) => {
                self.last_error = Some(message);
                self.consecutive_failures = self.consecutive_failures.saturating_add(1);
            }
        }
    }

    pub fn apply_detail_update(&mut self, update: DetailUpdate) {
        match update {
            DetailUpdate::Loaded(details) => self.details = details,
        }
    }

    /// 托盘 tooltip：一行摘要（↑/↓ 速率 + 本次流量）。
    pub fn tooltip(&self) -> String {
        match &self.status {
            Some(s) if self.last_error.is_none() => format!(
                "ZteFlow · {} · ↑ {} ↓ {} · 本次 {}",
                self.indicator().label(),
                format_rate(s.effective_tx_bitrate()),
                format_rate(s.effective_rx_bitrate()),
                format_bytes(s.current_total())
            ),
            _ => format!("ZteFlow · {}", self.indicator().label()),
        }
    }

    /// 托盘 tooltip 用的一行摘要（↑/↓ 速率）。
    pub fn summary(&self) -> String {
        match &self.status {
            Some(s) if self.last_error.is_none() => {
                format!(
                    "↑ {} ↓ {}",
                    format_rate(s.effective_tx_bitrate()),
                    format_rate(s.effective_rx_bitrate())
                )
            }
            _ => String::new(),
        }
    }

    pub fn summary_lines(&self) -> Vec<(&'static str, String)> {
        match &self.status {
            Some(s) => vec![
                ("实时上行", format_rate(s.effective_tx_bitrate())),
                ("实时下行", format_rate(s.effective_rx_bitrate())),
                ("本次流量", format_bytes(s.current_total())),
                ("在线时长", format_duration(s.online_secs)),
                (
                    "本月流量",
                    match &s.limit {
                        Some(limit) => format!(
                            "{} ({:.0}%)",
                            format_bytes(s.monthly_total()),
                            limit.percent
                        ),
                        None => format_bytes(s.monthly_total()),
                    },
                ),
            ],
            None => vec![
                ("实时上行", "--".into()),
                ("实时下行", "--".into()),
                ("本次流量", "--".into()),
                ("在线时长", "--".into()),
                ("本月流量", "--".into()),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_login_password_is_admin() {
        assert_eq!(super::AppConfig::default().password, "admin");
    }
    use super::*;

    #[test]
    fn config_normalization() {
        let c = AppConfig {
            base: " 192.168.1.1/ ".into(),
            password: "x".into(),
            mode: ApiMode::Auto,
            interval_secs: 0,
        }
        .normalized();
        assert_eq!(c.base, "http://192.168.1.1");
        assert_eq!(c.interval_secs, 1);
        let c2 = AppConfig {
            base: "http://192.168.0.1/".into(),
            password: String::new(),
            mode: ApiMode::Goform,
            interval_secs: 99,
        }
        .normalized();
        assert_eq!(c2.base, "http://192.168.0.1");
        assert_eq!(c2.interval_secs, 30);
    }

    #[test]
    fn backoff_sequence_and_hidden_floor() {
        assert_eq!(next_delay(3, false, 0), Duration::from_secs(3));
        assert_eq!(next_delay(3, false, 1), Duration::from_secs(3));
        assert_eq!(next_delay(3, false, 2), Duration::from_secs(3));
        assert_eq!(next_delay(3, false, 3), Duration::from_secs(4));
        assert_eq!(next_delay(3, false, 4), Duration::from_secs(8));
        assert_eq!(next_delay(3, false, 5), Duration::from_secs(15));
        assert_eq!(next_delay(3, false, 6), Duration::from_secs(15));
        assert_eq!(next_delay(3, true, 0), Duration::from_secs(10));
        assert_eq!(next_delay(3, true, 3), Duration::from_secs(10));
    }

    #[test]
    fn indicator_states() {
        let mut state = AppState::default();
        assert_eq!(state.indicator(), Indicator::Relogging);
        let status = crate::parse::parse_status(
            r#"{"loginfo":"ok","ppp_status":"ppp_connected","realtime_tx_thrpt":"1024","realtime_rx_thrpt":"2048","realtime_tx_bytes":"1000","realtime_rx_bytes":"500"}"#,
        )
        .unwrap();
        state.apply_core_update(CoreUpdate::Sample(status));
        assert_eq!(state.indicator(), Indicator::Online);
        assert_eq!(state.chart.len(), 1);
        // 原厂网页把 realtime_*_thrpt（字节/秒）乘以 8 后按比特速率显示：
        // 1024 B/s → 8192 bit/s → 8 Kb/s，2048 B/s → 16 Kb/s。
        assert_eq!(
            state.chart.ordered().next(),
            Some(Sample {
                tx: 8192,
                rx: 16384
            })
        );
        assert!(state.tooltip().contains("↑ 8 Kb/s ↓ 16 Kb/s"));
        assert!(state.tooltip().contains("本次 1.46 KB"));
        let lines = state.summary_lines();
        assert_eq!(lines[0].1, "8 Kb/s");
        assert_eq!(lines[1].1, "16 Kb/s");
        assert_eq!(lines[2].1, "1.46 KB");
        state.apply_core_update(CoreUpdate::Failed("x".into()));
        assert_eq!(state.indicator(), Indicator::Offline);
        assert!(state.tooltip().contains("离线"));
    }

    #[test]
    fn disconnected_is_offline_and_zero_rates() {
        let mut state = AppState::default();
        let status = crate::parse::parse_status(
            r#"{"loginfo":"ok","ppp_status":"ppp_disconnected","realtime_tx_thrpt":"1024","realtime_rx_thrpt":"2048"}"#,
        )
        .unwrap();
        state.apply_core_update(CoreUpdate::Sample(status));
        assert_eq!(state.indicator(), Indicator::Offline);
        assert!(state.tooltip().contains("↑ 0 b/s ↓ 0 b/s"));
        assert_eq!(state.chart.ordered().next(), Some(Sample { tx: 0, rx: 0 }));
    }
}
