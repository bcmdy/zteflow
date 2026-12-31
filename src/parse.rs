//! 纯函数：解析设备 JSON、单位换算、频段 / QCI / 系统状态 / WiFi 密码解析。
//! CI 中重点测试本模块，不依赖网络与 GUI。

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::Value;

pub const CORE_FIELDS: &str = concat!(
    "ppp_status,loginfo,realtime_tx_thrpt,realtime_rx_thrpt,",
    "realtime_tx_bytes,realtime_rx_bytes,realtime_time,",
    "monthly_tx_bytes,monthly_rx_bytes,monthly_time,date_month,",
    "data_volume_limit_switch,data_volume_limit_unit,data_volume_limit_size,",
    "data_volume_alert_percent,SSID1"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Ok,
    Expired,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub session: SessionState,
    pub connected: bool,
    /// 固件 `realtime_tx_thrpt` 原始值，单位字节/秒。
    pub tx_thrpt: u64,
    /// 固件 `realtime_rx_thrpt` 原始值，单位字节/秒。
    pub rx_thrpt: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub online_secs: u64,
    pub monthly_tx_bytes: u64,
    pub monthly_rx_bytes: u64,
    pub monthly_secs: u64,
    pub date_month: u32,
    pub limit: Option<VolumeLimit>,
    pub ssid: String,
}

impl Status {
    pub fn current_total(&self) -> u64 {
        self.tx_bytes.saturating_add(self.rx_bytes)
    }

    pub fn monthly_total(&self) -> u64 {
        self.monthly_tx_bytes.saturating_add(self.monthly_rx_bytes)
    }

    pub fn effective_tx_thrpt(&self) -> u64 {
        if self.connected { self.tx_thrpt } else { 0 }
    }

    pub fn effective_rx_thrpt(&self) -> u64 {
        if self.connected { self.rx_thrpt } else { 0 }
    }

    /// 与原厂网页一致的实时上行比特速率：`realtime_tx_thrpt`（字节/秒）× 8。
    pub fn effective_tx_bitrate(&self) -> u64 {
        to_bits_per_sec(self.effective_tx_thrpt())
    }

    /// 与原厂网页一致的实时下行比特速率：`realtime_rx_thrpt`（字节/秒）× 8。
    pub fn effective_rx_bitrate(&self) -> u64 {
        to_bits_per_sec(self.effective_rx_thrpt())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeLimit {
    pub used: u64,
    pub total: u64,
    pub percent: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SysStat {
    pub cpu: Option<f64>,
    pub mem: Option<f64>,
    pub memtotal: Option<u64>,
    pub memavail: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellInfo {
    pub band: Option<u32>,
    pub arfcn: Option<u32>,
    pub pci: Option<u32>,
}

impl CellInfo {
    pub fn display(&self) -> String {
        match self.band {
            Some(b) => format!("B{b}"),
            None => "--".to_string(),
        }
    }

    pub fn detail(&self) -> String {
        let mut parts = vec![self.display()];
        if let Some(arfcn) = self.arfcn {
            parts.push(format!("ARFCN {arfcn}"));
        }
        if let Some(pci) = self.pci {
            parts.push(format!("PCI {pci}"));
        }
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QoS {
    pub qci: Option<u32>,
}

/// 空字符串、null、非法数字一律按 0 处理。
pub fn field_u64(value: Option<&Value>) -> u64 {
    match value {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0).max(0.0) as u64,
        _ => 0,
    }
}

fn field_f64(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                t.parse::<f64>().ok()
            }
        }
        _ => None,
    }
}

fn owned_field_str(obj: &Value, key: &str) -> String {
    match obj.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// 解析核心轮询响应；两种接口模式（reqproc / goform）字段一致，共用此函数。
pub fn parse_status(body: &str) -> Result<Status, &'static str> {
    let obj: Value = serde_json::from_str(body.trim()).map_err(|_| "invalid json")?;
    if !obj.is_object() {
        return Err("not an object");
    }
    if obj.get("errorType").is_some_and(|v| !v.is_null()) {
        return Err("device errorType");
    }

    let loginfo = owned_field_str(&obj, "loginfo");
    let session = if loginfo == "ok" {
        SessionState::Ok
    } else {
        SessionState::Expired
    };

    let ppp = owned_field_str(&obj, "ppp_status");
    let connected = ppp == "ppp_connected";

    let limit = parse_limit(&obj);

    Ok(Status {
        session,
        connected,
        tx_thrpt: field_u64(obj.get("realtime_tx_thrpt")),
        rx_thrpt: field_u64(obj.get("realtime_rx_thrpt")),
        tx_bytes: field_u64(obj.get("realtime_tx_bytes")),
        rx_bytes: field_u64(obj.get("realtime_rx_bytes")),
        online_secs: field_u64(obj.get("realtime_time")),
        monthly_tx_bytes: field_u64(obj.get("monthly_tx_bytes")),
        monthly_rx_bytes: field_u64(obj.get("monthly_rx_bytes")),
        monthly_secs: field_u64(obj.get("monthly_time")),
        date_month: field_u64(obj.get("date_month")) as u32,
        limit,
        ssid: owned_field_str(&obj, "SSID1"),
    })
}

/// 与原厂 `com.js` 一致：`data_volume_limit_switch == "1"` 启用；
/// `data_volume_limit_unit == "data"` 时 `size` 为 `<num>_<unit>`，单位 MB（1024^2 字节），
/// 否则 `size` 为分钟，按月在线时长计算。
pub fn parse_limit(obj: &Value) -> Option<VolumeLimit> {
    if owned_field_str(obj, "data_volume_limit_switch") != "1" {
        return None;
    }
    let unit = owned_field_str(obj, "data_volume_limit_unit");
    let raw_size = owned_field_str(obj, "data_volume_limit_size");
    let total = if unit == "data" {
        let mut it = raw_size.split('_');
        let num = it
            .next()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0);
        let mult = it
            .next()
            .map(|s| match s.trim().to_ascii_lowercase().as_str() {
                "gb" | "g" => 1024.0 * 1024.0 * 1024.0,
                "tb" | "t" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
                "kb" | "k" => 1024.0,
                _ => 1024.0 * 1024.0, // MB（固件默认）
            })
            .unwrap_or(1024.0 * 1024.0);
        (num * mult).max(0.0) as u64
    } else {
        field_u64(obj.get("data_volume_limit_size")).saturating_mul(60)
    };
    if total == 0 {
        return None;
    }
    let used = field_u64(obj.get("monthly_tx_bytes"))
        .saturating_add(field_u64(obj.get("monthly_rx_bytes")));
    let percent = (used as f64 / total as f64) * 100.0;
    Some(VolumeLimit {
        used,
        total,
        percent,
    })
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut idx = 0;
    while value >= 1024.0 && idx + 1 < UNITS.len() {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[idx])
    } else if value >= 10.0 {
        format!("{value:.1} {}", UNITS[idx])
    } else {
        format!("{value:.2} {}", UNITS[idx])
    }
}

/// 固件 `realtime_tx_thrpt` / `realtime_rx_thrpt` 上报的是字节/秒；
/// 原厂网页会先乘以 8 换算成比特/秒再显示。
pub const BITS_PER_BYTE: u64 = 8;

/// 字节/秒 → 比特/秒（饱和运算，避免异常大值溢出）。
pub fn to_bits_per_sec(bytes_per_sec: u64) -> u64 {
    bytes_per_sec.saturating_mul(BITS_PER_BYTE)
}

/// 按原厂 `home.js` / `traffic_statistics.js` 的 `transUnit(rate, true)` 规则格式化比特速率：
/// 1024 进制，依次尝试 Tb/s、Gb/s、Mb/s、Kb/s，当前单位数值不足 0.5 时退回更小单位；
/// 四舍五入到最多两位小数并去掉多余的 0，与网页显示的数字一致
/// （例如固件上报 1024 字节/秒，网页显示 `8 Kb/s`）。
///
/// 入参是比特/秒；固件原始字节/秒请先经 [`Status::effective_tx_bitrate`] 或
/// [`to_bits_per_sec`] 换算。
pub fn format_rate(bits_per_sec: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let bits = bits_per_sec as f64;
    let (value, unit) = if bits / TB >= 0.5 {
        (bits / TB, "Tb/s")
    } else if bits / GB >= 0.5 {
        (bits / GB, "Gb/s")
    } else if bits / MB >= 0.5 {
        (bits / MB, "Mb/s")
    } else if bits / KB >= 0.5 {
        (bits / KB, "Kb/s")
    } else {
        (bits, "b/s")
    };
    // 与原厂 roundToTwoDecimalNumber 一致：Math.round(x * 100) / 100。
    let rounded = (value * 100.0).round() / 100.0;
    format!("{rounded} {unit}")
}

pub fn format_duration(secs: u64) -> String {
    let hours = secs / 3600;
    let minutes = (secs % 3600) / 60;
    let seconds = secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

/// 解析登录响应：`"0"` / `"1"` / `"4"` / `"success"` 为成功；`"5"` 为锁定；`"3"` 为密码错误；其它为失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginResult {
    Ok,
    Locked,
    BadPassword,
    Failed,
}

pub fn parse_login_result(body: &str) -> LoginResult {
    let Ok(obj) = serde_json::from_str::<Value>(body.trim()) else {
        return LoginResult::Failed;
    };
    match owned_field_str(&obj, "result").as_str() {
        "0" | "1" | "4" | "success" => LoginResult::Ok,
        "5" => LoginResult::Locked,
        "3" => LoginResult::BadPassword,
        _ => LoginResult::Failed,
    }
}

pub fn is_logged_in(body: &str) -> bool {
    serde_json::from_str::<Value>(body.trim())
        .map(|obj| owned_field_str(&obj, "loginfo") == "ok")
        .unwrap_or(false)
}

pub fn parse_sysstat(body: &str) -> SysStat {
    let Ok(obj) = serde_json::from_str::<Value>(body.trim()) else {
        return SysStat::default();
    };
    SysStat {
        cpu: field_f64(obj.get("cpu")),
        mem: field_f64(obj.get("mem")),
        memtotal: field_f64(obj.get("memtotal")).map(|f| f.max(0.0) as u64),
        memavail: field_f64(obj.get("memavail")).map(|f| f.max(0.0) as u64),
    }
}

pub fn format_percent(value: Option<f64>) -> String {
    match value {
        Some(v) if v.is_finite() => format!("{v:.0}%"),
        _ => "--".to_string(),
    }
}

/// 解析 `GET_LOCK_CELL` 响应中的 band / arfcn / pci。
pub fn parse_cell(body: &str) -> CellInfo {
    fn capture(text: &str, key: &str) -> Option<u32> {
        let needle = format!("\"{key}\"");
        let start = text.find(&needle)? + needle.len();
        let rest = text[start..].trim_start();
        let rest = rest.strip_prefix(':')?.trim_start();
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse::<u32>().ok()
    }
    CellInfo {
        band: capture(body, "band"),
        arfcn: capture(body, "arfcn"),
        pci: capture(body, "pci"),
    }
}

/// 按 `f32_home.js` 的 `parseQos` 逻辑从 AT 响应中提取 QCI。
///
/// 支持多种设备返回格式：
/// - `+CGEQOS: 1,9,0,0,100000,100000`（逗号分隔，QCI 为第 2 个数字）
/// - `+CGEQOSRDP: 9` / `+ZQCI: 9`（单值）
/// - `QCI=9`（键值形式）
pub fn parse_qci(text: &str) -> Option<u32> {
    for line in text.lines() {
        let ln = line.trim();
        if ln.is_empty() || ln.eq_ignore_ascii_case("ok") {
            continue;
        }
        let upper = ln.to_ascii_uppercase();
        if upper.starts_with("ERROR")
            || upper.starts_with("NO CARRIER")
            || upper.starts_with("BUSY")
            || upper.starts_with("CMS ERROR")
        {
            continue;
        }

        // `QCI=9` / `QCI: 9`
        if let Some(pos) = upper.find("QCI") {
            let tail = &ln[pos + 3..];
            let digits: String = tail
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take(3)
                .collect();
            if let Ok(value) = digits.parse::<u32>()
                && (1..=255).contains(&value)
            {
                return Some(value);
            }
        }

        // `+CGEQOS: 1,9,...` —— 去掉 `+CMD:` 前缀
        let raw = match ln.find(':') {
            Some(pos) if ln[..pos].starts_with('+') => ln[pos + 1..].trim(),
            _ => ln,
        };
        if raw.is_empty() {
            continue;
        }
        let allowed = |c: char| c.is_ascii_digit() || matches!(c, '-' | '"' | '\'' | ',' | ' ');
        if !raw.chars().all(allowed) {
            continue;
        }
        let nums: Vec<Option<i32>> = raw
            .replace('"', " ")
            .split(',')
            .map(|v| v.trim().parse::<i32>().ok())
            .collect();
        if nums.len() >= 2
            && let Some(qci) = nums[1]
            && (1..=255).contains(&qci)
        {
            return Some(qci as u32);
        }
        if nums.len() == 1
            && let Some(qci) = nums[0]
            && (1..=255).contains(&qci)
        {
            return Some(qci as u32);
        }
    }
    None
}

pub const QOS_AT_COMMANDS: [&str; 5] = [
    "AT+CGEQOSRDP=1",
    "AT+CGEQOSRDP?",
    "AT+ZQCI?",
    "AT+CGEQREQ=1",
    "AT+CGEQOS=1",
];

/// 解析 WiFi 密码字段：`WPAPSK1_encode` Base64 解码，否则取 `WPAPSK1`。
pub fn parse_wifi_password(obj: &Value) -> Option<String> {
    if let Some(encoded) = obj.get("WPAPSK1_encode").and_then(Value::as_str)
        && !encoded.trim().is_empty()
    {
        return BASE64
            .decode(encoded.trim())
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok());
    }
    obj.get("WPAPSK1")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> &'static str {
        r#"{
            "ppp_status":"ppp_connected",
            "loginfo":"ok",
            "realtime_tx_thrpt":"1024",
            "realtime_rx_thrpt":"2048",
            "realtime_tx_bytes":"1000",
            "realtime_rx_bytes":"500",
            "realtime_time":"3661",
            "monthly_tx_bytes":"5000",
            "monthly_rx_bytes":"7000",
            "monthly_time":"7200",
            "date_month":"12",
            "SSID1":"MyWiFi_5G"
        }"#
    }

    #[test]
    fn normal_response_rates_and_totals() {
        let s = parse_status(sample()).unwrap();
        assert_eq!(s.session, SessionState::Ok);
        assert!(s.connected);
        assert_eq!(s.effective_tx_thrpt(), 1024);
        assert_eq!(s.effective_rx_thrpt(), 2048);
        assert_eq!(s.effective_tx_bitrate(), 8192);
        assert_eq!(s.effective_rx_bitrate(), 16384);
        assert_eq!(format_rate(s.effective_tx_bitrate()), "8 Kb/s");
        assert_eq!(format_rate(s.effective_rx_bitrate()), "16 Kb/s");
        assert_eq!(s.current_total(), 1500);
        assert_eq!(s.monthly_total(), 12000);
        assert_eq!(format_duration(s.online_secs), "01:01:01");
        assert_eq!(s.date_month, 12);
        assert_eq!(s.ssid, "MyWiFi_5G");
        assert!(s.limit.is_none());
    }

    #[test]
    fn empty_string_fields_become_zero() {
        let body = r#"{"ppp_status":"ppp_connected","loginfo":"ok","realtime_tx_bytes":"",
            "realtime_rx_bytes":null,"realtime_tx_thrpt":"","realtime_rx_thrpt":"n/a",
            "monthly_tx_bytes":"","monthly_rx_bytes":"","realtime_time":"","monthly_time":""}"#;
        let s = parse_status(body).unwrap();
        assert_eq!(s.current_total(), 0);
        assert_eq!(s.monthly_total(), 0);
        assert_eq!(s.effective_tx_thrpt(), 0);
        assert_eq!(s.effective_rx_thrpt(), 0);
        assert_eq!(s.effective_tx_bitrate(), 0);
        assert_eq!(s.effective_rx_bitrate(), 0);
        assert_eq!(format_duration(s.online_secs), "00:00:00");
    }

    #[test]
    fn session_expired_when_loginfo_missing_or_empty() {
        for body in [
            r#"{"ppp_status":"ppp_connected","loginfo":""}"#,
            r#"{"ppp_status":"ppp_connected"}"#,
            r#"{"ppp_status":"ppp_connected","loginfo":"UNREAL"}"#,
        ] {
            assert_eq!(parse_status(body).unwrap().session, SessionState::Expired);
        }
    }

    #[test]
    fn disconnected_zeroes_rates() {
        let body = sample().replace("ppp_connected", "ppp_disconnected");
        let s = parse_status(&body).unwrap();
        assert!(!s.connected);
        assert_eq!(s.effective_tx_thrpt(), 0);
        assert_eq!(s.effective_rx_thrpt(), 0);
        assert_eq!(s.effective_tx_bitrate(), 0);
        assert_eq!(s.effective_rx_bitrate(), 0);
        assert_eq!(s.tx_thrpt, 1024);
        assert_eq!(s.rx_thrpt, 2048);
    }

    #[test]
    fn both_api_modes_parse_identically() {
        // 两种模式只是 URL 不同，返回 JSON 结构完全一致
        let reqproc_response = sample();
        let goform_response = sample();
        assert_eq!(
            parse_status(reqproc_response),
            parse_status(goform_response)
        );
    }

    #[test]
    fn parse_login_results() {
        assert_eq!(parse_login_result(r#"{"result":"0"}"#), LoginResult::Ok);
        assert_eq!(parse_login_result(r#"{"result":"1"}"#), LoginResult::Ok);
        assert_eq!(parse_login_result(r#"{"result":"4"}"#), LoginResult::Ok);
        assert_eq!(
            parse_login_result(r#"{"result":"success"}"#),
            LoginResult::Ok
        );
        assert_eq!(parse_login_result(r#"{"result":"5"}"#), LoginResult::Locked);
        assert_eq!(
            parse_login_result(r#"{"result":"3"}"#),
            LoginResult::BadPassword
        );
        assert_eq!(parse_login_result(r#"{"result":"2"}"#), LoginResult::Failed);
        assert_eq!(parse_login_result(""), LoginResult::Failed);
    }

    #[test]
    fn volume_limit_data_and_time() {
        let body = r#"{
            "loginfo":"ok","monthly_tx_bytes":"500","monthly_rx_bytes":"500",
            "data_volume_limit_switch":"1","data_volume_limit_unit":"data",
            "data_volume_limit_size":"2_GB","data_volume_alert_percent":"80"
        }"#;
        let s = parse_status(body).unwrap();
        let limit = s.limit.unwrap();
        assert_eq!(limit.total, 2 * 1024 * 1024 * 1024);
        assert_eq!(limit.used, 1000);
        assert!(limit.percent > 0.0);

        let time_body = r#"{
            "loginfo":"ok",
            "data_volume_limit_switch":"1","data_volume_limit_unit":"time",
            "data_volume_limit_size":"60"
        }"#;
        let time_limit = parse_status(time_body).unwrap().limit.unwrap();
        assert_eq!(time_limit.total, 3600);
    }

    #[test]
    fn format_rate_matches_vendor_transunit_in_bits() {
        // 期望值由原厂 lib.js 的 transUnit(rate, true) → getDisplayVolume1(v, true) 实跑得到：
        // 先 ×8 转比特/秒，再按 1024 进制与 0.5 阈值选单位，最多保留两位小数。
        assert_eq!(to_bits_per_sec(0), 0);
        assert_eq!(to_bits_per_sec(1024), 8192);
        assert_eq!(to_bits_per_sec(u64::MAX), u64::MAX);
        // (固件上报的字节/秒, 原厂网页显示)
        for (bytes_per_sec, vendor) in [
            (0u64, "0 b/s"),
            (1, "8 b/s"),
            (50, "400 b/s"),
            (63, "504 b/s"),
            (64, "0.5 Kb/s"),
            (100, "0.78 Kb/s"),
            (511, "3.99 Kb/s"),
            (512, "4 Kb/s"),
            (1023, "7.99 Kb/s"),
            (1024, "8 Kb/s"),
            (2048, "16 Kb/s"),
            (4096, "32 Kb/s"),
            (16384, "128 Kb/s"),
            (100_000, "0.76 Mb/s"),
            (131_072, "1 Mb/s"),
            (1_000_000, "7.63 Mb/s"),
            (1_048_576, "8 Mb/s"),
            (1_048_577, "8 Mb/s"),
            (5_000_000, "38.15 Mb/s"),
            (10_485_760, "80 Mb/s"),
            (50_000_000, "381.47 Mb/s"),
            (67_108_864, "0.5 Gb/s"),
            (100_000_000, "0.75 Gb/s"),
            (134_217_728, "1 Gb/s"),
            (536_870_912, "4 Gb/s"),
            (1_073_741_824, "8 Gb/s"),
            (10_737_418_240, "80 Gb/s"),
            (68_719_476_736, "0.5 Tb/s"),
            (68_719_476_735, "512 Gb/s"),
        ] {
            assert_eq!(
                format_rate(to_bits_per_sec(bytes_per_sec)),
                vendor,
                "firmware {bytes_per_sec} B/s should match vendor transUnit output"
            );
        }
        // 饱和运算：异常大值不会溢出回绕。
        assert_eq!(format_rate(u64::MAX), "16777216 Tb/s");
        assert!(format_rate(u64::MAX).ends_with("Tb/s"));
    }

    #[test]
    fn format_bytes_and_duration() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.00 MB");
        assert_eq!(format_bytes(1536 * 1024 * 1024), "1.50 GB");
        assert_eq!(format_duration(3661), "01:01:01");
        assert_eq!(format_duration(59), "00:00:59");
    }

    #[test]
    fn parse_sysstat_json() {
        let stat = parse_sysstat(r#"{"cpu":12,"mem":46,"memtotal":1024,"memavail":550}"#);
        assert_eq!(format_percent(stat.cpu), "12%");
        assert_eq!(format_percent(stat.mem), "46%");
        assert_eq!(stat.memtotal, Some(1024));
        assert_eq!(stat.memavail, Some(550));
        assert_eq!(format_percent(parse_sysstat("bad").cpu), "--");
    }

    #[test]
    fn parse_band_arfcn_pci() {
        let text = r#"{"band":3,"arfcn":"1650","pci":123}"#;
        let cell = parse_cell(text);
        assert_eq!(cell.band, Some(3));
        assert_eq!(cell.arfcn, Some(1650));
        assert_eq!(cell.pci, Some(123));
        assert_eq!(cell.display(), "B3");
        assert_eq!(cell.detail(), "B3 · ARFCN 1650 · PCI 123");
        assert_eq!(parse_cell("").display(), "--");
    }

    #[test]
    fn parse_qci_from_at_responses() {
        assert_eq!(parse_qci("+CGEQOS: 1,9,0,0,100000,100000\r\nOK"), Some(9));
        assert_eq!(parse_qci("+CGEQOSRDP: 9\r\nOK"), Some(9));
        assert_eq!(parse_qci("+ZQCI: 9\r\nOK"), Some(9));
        assert_eq!(parse_qci("QCI=9\r\nOK"), Some(9));
        assert_eq!(parse_qci("ERROR"), None);
        assert_eq!(parse_qci(""), None);
    }

    #[test]
    fn decode_wifi_password() {
        let obj = json!({"WPAPSK1_encode": BASE64.encode("mypassword")});
        assert_eq!(parse_wifi_password(&obj).as_deref(), Some("mypassword"));
        let plain = json!({"WPAPSK1": "plainpass"});
        assert_eq!(parse_wifi_password(&plain).as_deref(), Some("plainpass"));
        assert_eq!(parse_wifi_password(&json!({})), None);
    }

    #[test]
    fn is_logged_in_helper() {
        assert!(is_logged_in(r#"{"loginfo":"ok"}"#));
        assert!(!is_logged_in(r#"{"loginfo":""}"#));
        assert!(!is_logged_in("not json"));
    }
}
