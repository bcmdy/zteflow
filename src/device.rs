//! HTTP 客户端：两种接口模式、登录与会话维持、折叠区按需字段。
//! 使用 ureq 3.6 阻塞式单线程请求，不引入 tokio / reqwest / TLS。

use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde_json::Value;
use ureq::Agent;

use crate::hash::{md5_hex_lower, sha256_hex_upper};
use crate::parse::{
    CORE_FIELDS, CellInfo, LoginResult, QOS_AT_COMMANDS, QoS, SessionState, Status, SysStat,
    field_u64, format_percent, is_logged_in, parse_cell, parse_login_result, parse_qci,
    parse_status, parse_sysstat, parse_wifi_password,
};

/// `SHA256(Base64(password))` 方案的标记。
const SCHEME_SHA256_B64: &str = "__sha256_b64__";

pub const DEFAULT_BASE: &str = "http://192.168.0.1";
pub const DEFAULT_INTERVAL_SECS: u64 = 3;
pub const MIN_INTERVAL_SECS: u64 = 1;
pub const MAX_INTERVAL_SECS: u64 = 30;
pub const MAX_AUTO_RELOGIN: u32 = 2;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_TEXT_BYTES: u64 = 64 * 1024;
const MAX_QR_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiMode {
    Auto,
    Reqproc,
    Goform,
}

impl ApiMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ApiMode::Auto => "自动",
            ApiMode::Reqproc => "reqproc",
            ApiMode::Goform => "goform",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedMode {
    Reqproc,
    Goform,
}

impl ResolvedMode {
    fn login_path(self) -> &'static str {
        match self {
            ResolvedMode::Reqproc => "/reqproc/proc_post",
            ResolvedMode::Goform => "/goform/goform_set_cmd_process",
        }
    }

    fn get_path(self) -> &'static str {
        match self {
            ResolvedMode::Reqproc => "/reqproc/proc_get",
            ResolvedMode::Goform => "/goform/goform_get_cmd_process",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceError {
    Network(String),
    SessionExpired,
    AuthFailed(LoginResult),
    InvalidResponse,
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceError::Network(msg) => write!(f, "网络错误: {msg}"),
            DeviceError::SessionExpired => write!(f, "会话过期"),
            DeviceError::AuthFailed(result) => match result {
                LoginResult::BadPassword => write!(f, "认证失败：密码错误"),
                LoginResult::Locked => write!(f, "认证失败：连续错误已触发设备锁定，请稍后再试"),
                LoginResult::Ok => write!(f, "认证成功"),
                LoginResult::Failed => {
                    write!(f, "认证失败：设备未返回有效结果（请检查密码与接口模式）")
                }
            },
            DeviceError::InvalidResponse => write!(f, "响应无效"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    pub sys: SysStat,
    pub cell: CellInfo,
    pub qci: QoS,
    pub ssid: String,
    pub wifi_password: Option<String>,
    pub qrcode: Option<Vec<u8>>,
}

impl Details {
    pub fn sys_text(&self) -> String {
        format!(
            "CPU {} / 运存 {}",
            format_percent(self.sys.cpu),
            format_percent(self.sys.mem)
        )
    }

    pub fn cell_text(&self) -> String {
        self.cell.detail()
    }

    pub fn qci_text(&self) -> String {
        match self.qci.qci {
            Some(q) => q.to_string(),
            None => "--".to_string(),
        }
    }
}

pub struct DeviceClient {
    base: String,
    password: String,
    mode: ApiMode,
    resolved: Option<ResolvedMode>,
    at_base_override: Option<String>,
    agent: Agent,
    logged_in: bool,
    auth_failed: bool,
    relogin_count: u32,
    qci_backoff_until: Option<std::time::Instant>,
    qci_cmd: Option<String>,
    /// 新固件登录盐值（cmd=LD）；None 表示尝试旧协议
    ld_salt: Option<String>,
    /// 已确认可用的摘要方案（None = Base64 老协议）
    hash_scheme: Option<Option<String>>,
    /// 固件版本哈希：MD5(wa_inner_version + cr_version)，用于 AD token
    version_hash: Option<String>,
}

impl DeviceClient {
    pub fn new(base: impl Into<String>, password: impl Into<String>, mode: ApiMode) -> Self {
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_global(Some(GLOBAL_TIMEOUT))
            .proxy(None)
            .build()
            .into();
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            password: password.into(),
            mode,
            resolved: match mode {
                ApiMode::Auto => None,
                ApiMode::Reqproc => Some(ResolvedMode::Reqproc),
                ApiMode::Goform => Some(ResolvedMode::Goform),
            },
            at_base_override: None,
            agent,
            logged_in: false,
            auth_failed: false,
            relogin_count: 0,
            qci_backoff_until: None,
            qci_cmd: None,
            ld_salt: None,
            hash_scheme: None,
            version_hash: None,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn mode(&self) -> ApiMode {
        self.mode
    }

    /// 根据已探测到的固件，计算网页登录表单使用的密码摘要。
    ///
    /// 中兴设备至少存在三代登录协议：
    /// - 老固件：直接 `Base64(明文密码)`；
    /// - 部分新固件：`SHA256(Base64(明文密码))`（大写十六进制）；
    /// - 带盐值固件（网页版）：先取 `cmd=LD` 得到盐值，
    ///   再算 `SHA256(SHA256(明文密码) + LD)`（大写十六进制）。
    pub fn password_hash(&self) -> String {
        // `hash_scheme: Option<Option<String>>` —— 外层表示「是否已确认」，内层是盐值。
        let scheme: Option<String> = match &self.hash_scheme {
            Some(fixed) => fixed.clone(),
            None => self.ld_salt.clone(),
        };
        self.password_hash_for(scheme.as_deref())
    }

    /// 按指定方案生成密码摘要。
    pub fn password_hash_for(&self, salt: Option<&str>) -> String {
        let b64 = BASE64.encode(self.password.as_bytes());
        match salt {
            Some(SCHEME_SHA256_B64) => sha256_hex_upper(&b64),
            Some(ld) => sha256_hex_upper(&format!("{}{ld}", sha256_hex_upper(&self.password))),
            None => b64,
        }
    }

    /// 探测固件使用的登录摘要方案。
    ///
    /// 全部用 GET 完成，**不消耗登录次数** —— 设备连续 5 次登录失败会锁定 300 秒，
    /// 所以必须先确定方案再登录。
    fn detect_hash_scheme(&mut self, mode: ResolvedMode) -> Option<String> {
        // 新版网页登录：先取盐值 LD
        if let Ok(body) = self.get_cmd(mode, "LD")
            && let Ok(obj) = serde_json::from_str::<Value>(&body)
            && let Some(ld) = obj.get("LD").and_then(Value::as_str)
            && !ld.is_empty()
        {
            return Some(ld.to_string());
        }

        // 部分固件：LD 为空但有版本信息，网页用 SHA256(Base64(密码))
        if let Ok(body) = self.get_cmd(mode, "cr_version,wa_inner_version")
            && let Ok(obj) = serde_json::from_str::<Value>(&body)
        {
            let has_version =
                obj.get("cr_version").is_some() || obj.get("wa_inner_version").is_some();
            if has_version {
                return Some(SCHEME_SHA256_B64.to_string());
            }
        }

        None
    }

    /// 构造登录表单（模式 B 额外带空 `username`，兼容 U15）。
    pub fn login_body(&self, mode: ResolvedMode) -> String {
        let encoded = self.password_hash();
        let mut body = format!("isTest=false&goformId=LOGIN&password={encoded}");
        if mode == ResolvedMode::Goform {
            body.push_str("&username=");
        }
        body
    }

    /// 探测网页登录所需的信息：先访问首页初始化 Cookie，再取盐值 `LD` 与版本。
    fn probe_login_context(&mut self, mode: ResolvedMode) {
        // 访问首页让设备下发会话 Cookie（ureq 的 cookies 特性自动保存）
        let _ = self.get_text(&format!("{}/index.html", self.base));

        // 探测固件版本，用于写操作所需的 AD token
        if let Ok(body) = self.get_cmd(mode, "cr_version,wa_inner_version")
            && let Ok(obj) = serde_json::from_str::<Value>(&body)
        {
            let wa = obj
                .get("wa_inner_version")
                .and_then(Value::as_str)
                .unwrap_or("");
            let cr = obj.get("cr_version").and_then(Value::as_str).unwrap_or("");
            if !wa.is_empty() || !cr.is_empty() {
                self.version_hash = Some(md5_hex_lower(&format!("{wa}{cr}")));
            }
        }
    }

    /// 写操作所需的 AD token：`MD5(MD5(wa_inner_version + cr_version) + RD)`。
    #[allow(dead_code)]
    fn ad_token(&self, mode: ResolvedMode) -> Option<String> {
        let version_hash = self.version_hash.as_ref()?;
        let body = self.get_cmd(mode, "RD").ok()?;
        let rd = serde_json::from_str::<Value>(&body)
            .ok()?
            .get("RD")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Some(md5_hex_lower(&format!("{version_hash}{rd}")))
    }

    fn get_text(&self, url: &str) -> Result<String, DeviceError> {
        let mut res = self
            .agent
            .get(url)
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Accept", "application/json, text/javascript, */*; q=0.01")
            .call()
            .map_err(|e| DeviceError::Network(e.to_string()))?;
        if res.status().as_u16() == 401 {
            return Err(DeviceError::SessionExpired);
        }
        if !res.status().is_success() {
            return Err(DeviceError::Network(format!(
                "HTTP {}",
                res.status().as_u16()
            )));
        }
        let buf = res
            .body_mut()
            .with_config()
            .limit(MAX_TEXT_BYTES)
            .read_to_vec()
            .map_err(|e| DeviceError::Network(e.to_string()))?;
        String::from_utf8(buf).map_err(|_| DeviceError::InvalidResponse)
    }

    fn get_bytes(&self, url: &str) -> Result<Vec<u8>, DeviceError> {
        let mut res = self
            .agent
            .get(url)
            .call()
            .map_err(|e| DeviceError::Network(e.to_string()))?;
        if res.status().as_u16() == 401 {
            return Err(DeviceError::SessionExpired);
        }
        if !res.status().is_success() {
            return Err(DeviceError::Network(format!(
                "HTTP {}",
                res.status().as_u16()
            )));
        }
        res.body_mut()
            .with_config()
            .limit(MAX_QR_BYTES)
            .read_to_vec()
            .map_err(|e| DeviceError::Network(e.to_string()))
    }

    #[allow(dead_code)]
    fn post_login(&self, mode: ResolvedMode) -> Result<LoginResult, DeviceError> {
        let hash = self.password_hash();
        self.post_login_with_hash(mode, hash)
    }

    fn post_login_with_hash(
        &self,
        mode: ResolvedMode,
        hash: String,
    ) -> Result<LoginResult, DeviceError> {
        let url = format!("{}{}", self.base, mode.login_path());
        let mut body = format!("isTest=false&goformId=LOGIN&password={hash}");
        if mode == ResolvedMode::Goform {
            body.push_str("&username=");
        }
        let mut res = self
            .agent
            .post(&url)
            .content_type("application/x-www-form-urlencoded; charset=UTF-8")
            .header("X-Requested-With", "XMLHttpRequest")
            .header("Accept", "application/json, text/javascript, */*; q=0.01")
            .send(body)
            .map_err(|e| DeviceError::Network(e.to_string()))?;
        let buf = res
            .body_mut()
            .with_config()
            .limit(MAX_TEXT_BYTES)
            .read_to_vec()
            .map_err(|e| DeviceError::Network(e.to_string()))?;
        let text = String::from_utf8_lossy(&buf);
        Ok(parse_login_result(&text))
    }

    fn try_login_mode(&mut self, mode: ResolvedMode) -> Result<LoginResult, DeviceError> {
        // 登录前先用 GET 探测固件的摘要方案（不消耗登录次数）。
        // 设备连续 5 次登录失败会锁定 300 秒，绝不能靠多次试错来猜方案。
        if !self.logged_in && self.hash_scheme.is_none() {
            self.probe_login_context(mode);
            let scheme = self.detect_hash_scheme(mode);
            self.hash_scheme = Some(scheme);
        }

        // 已确定的方案（None = 老固件 Base64）
        let scheme = self.hash_scheme.clone().flatten();
        let hash = self.password_hash_for(scheme.as_deref());
        let result = self.post_login_with_hash(mode, hash);
        match result {
            Ok(LoginResult::Ok) => {
                self.resolved = Some(mode);
                self.logged_in = true;
                self.auth_failed = false;
                self.relogin_count = 0;
                Ok(LoginResult::Ok)
            }
            Ok(LoginResult::Locked) => {
                self.auth_failed = true;
                Err(DeviceError::AuthFailed(LoginResult::Locked))
            }
            Ok(other) => {
                // 登录失败：记住状态，避免连续重试触发设备端的锁定。
                self.auth_failed = true;
                Err(DeviceError::AuthFailed(other))
            }
            Err(e) => Err(e),
        }
    }

    /// 自动模式先试 A（reqproc），失败再试 B（goform）；成功后记住模式。
    pub fn login(&mut self) -> Result<LoginResult, DeviceError> {
        let candidates = match (self.mode, self.resolved) {
            (ApiMode::Auto, Some(m)) => vec![m],
            (ApiMode::Auto, None) => vec![ResolvedMode::Reqproc, ResolvedMode::Goform],
            (ApiMode::Reqproc, _) => vec![ResolvedMode::Reqproc],
            (ApiMode::Goform, _) => vec![ResolvedMode::Goform],
        };
        // 已确认的摘要方案会在各模式间共享，避免重复尝试导致设备锁定。
        let mut first_error = None;
        for mode in candidates {
            match self.try_login_mode(mode) {
                Ok(result) => return Ok(result),
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
            }
        }
        Err(first_error.unwrap_or(DeviceError::AuthFailed(LoginResult::Failed)))
    }

    /// 确保已有可用会话；自动模式在这里完成接口探测与首次登录。
    ///
    /// 登录失败后不再自动重试（设备端连续 5 次失败会锁定 300 秒）。
    fn ensure_session(&mut self) -> Result<ResolvedMode, DeviceError> {
        if self.auth_failed {
            return Err(DeviceError::AuthFailed(LoginResult::Failed));
        }
        let mode = match self.detect_mode() {
            Some(mode) => mode,
            None => {
                // 自动模式：先试 reqproc，再试 goform。
                self.login()?;
                self.resolved
                    .ok_or(DeviceError::AuthFailed(LoginResult::Failed))?
            }
        };
        if !self.logged_in {
            self.try_login_mode(mode)?;
        }
        Ok(mode)
    }

    fn get_cmd(&self, mode: ResolvedMode, cmd: &str) -> Result<String, DeviceError> {
        let url = format!(
            "{}{}?multi_data=1&cmd={}",
            self.base,
            mode.get_path(),
            percent_encode(cmd)
        );
        self.get_text(&url)
    }

    fn fetch_with(&self, mode: ResolvedMode) -> Result<Status, DeviceError> {
        let body = self.get_cmd(mode, CORE_FIELDS)?;
        parse_status(&body).map_err(|_| DeviceError::InvalidResponse)
    }

    /// 当前使用的接口模式；自动模式尚未探测时返回 None。
    fn detect_mode(&mut self) -> Option<ResolvedMode> {
        if let Some(mode) = self.resolved {
            return Some(mode);
        }
        match self.mode {
            ApiMode::Reqproc => {
                self.resolved = Some(ResolvedMode::Reqproc);
                Some(ResolvedMode::Reqproc)
            }
            ApiMode::Goform => {
                self.resolved = Some(ResolvedMode::Goform);
                Some(ResolvedMode::Goform)
            }
            // 自动模式需要先真正登录一次才能确定接口；由 `login()` 负责探测。
            ApiMode::Auto => None,
        }
    }

    /// 单次核心轮询：会话过期时最多自动重登 2 次，登录失败立即停止（防 5 次锁定）。
    pub fn poll_once(&mut self) -> Result<Status, DeviceError> {
        let mode = self.ensure_session()?;

        let mut relogins = 0u32;
        loop {
            match self.fetch_with(mode) {
                Ok(status) if status.session == SessionState::Ok => {
                    self.relogin_count = 0;
                    return Ok(status);
                }
                Ok(_) | Err(DeviceError::SessionExpired) => {
                    if relogins >= MAX_AUTO_RELOGIN {
                        return Err(DeviceError::SessionExpired);
                    }
                    relogins += 1;
                    self.relogin_count = relogins;
                    match self.try_login_mode(mode) {
                        Ok(_) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// 仅在折叠区展开时调用：SSID / WiFi 密码 / CPU / 运存 / 频段 / QCI / 二维码。
    pub fn fetch_details(&mut self) -> Details {
        let mut out = Details::default();
        let Ok(mode) = self.ensure_session() else {
            return out;
        };

        // 主接口一次请求取 SSID1 与 WiFi 密码
        if let Ok(body) = self.get_cmd(mode, "SSID1,WPAPSK1_encode,WPAPSK1")
            && let Ok(obj) = serde_json::from_str::<Value>(&body)
        {
            out.ssid = obj
                .get("SSID1")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            out.wifi_password = parse_wifi_password(&obj);
        }

        // CPU / 运存
        if let Ok(body) = self.get_text(&format!("{}/sysstat.json", self.base)) {
            out.sys = parse_sysstat(&body);
        }

        // AT 桥（:9090）仅用于频段 / QCI，失败降级为 "--"
        let at_base = self.at_base();
        if let Ok(body) = self.get_text(&format!(
            "{}/goform/goform_get_cmd_process?cmd=GET_LOCK_CELL",
            at_base
        )) {
            out.cell = parse_cell(&body);
        }

        let now = std::time::Instant::now();
        if self.qci_backoff_until.is_none_or(|until| now >= until) {
            let commands = match self.qci_cmd.as_deref() {
                Some(cmd) => {
                    let mut list = vec![cmd];
                    list.extend(QOS_AT_COMMANDS.iter().copied());
                    list
                }
                None => QOS_AT_COMMANDS.to_vec(),
            };
            let mut found = None;
            for cmd in commands {
                let url = format!(
                    "{}/goform/goform_set_cmd_process?goformId=EXECUTE_AT_COMMAND&at_cmd={}",
                    at_base,
                    percent_encode(cmd)
                );
                match self.get_text(&url).ok().and_then(|t| parse_qci(&t)) {
                    Some(qci) => {
                        self.qci_cmd = Some(cmd.to_string());
                        self.qci_backoff_until = None;
                        found = Some(qci);
                        break;
                    }
                    None => continue,
                }
            }
            match found {
                Some(qci) => out.qci = QoS { qci: Some(qci) },
                None => {
                    self.qci_cmd = None;
                    self.qci_backoff_until = Some(now + Duration::from_secs(300));
                }
            }
        } else if let Some(cmd) = self.qci_cmd.clone() {
            let url = format!(
                "{}/goform/goform_set_cmd_process?goformId=EXECUTE_AT_COMMAND&at_cmd={}",
                at_base,
                percent_encode(&cmd)
            );
            if let Some(qci) = self.get_text(&url).ok().and_then(|t| parse_qci(&t)) {
                out.qci = QoS { qci: Some(qci) };
            }
        }

        // 二维码图片按需拉取
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        if let Ok(bytes) =
            self.get_bytes(&format!("{}/pic/qrcode_ssid_wifikey.png?_={ts}", self.base))
            && !bytes.is_empty()
        {
            out.qrcode = Some(bytes);
        }
        out
    }

    /// 显式指定 AT 桥地址（默认按主地址推导 :9090）。
    pub fn set_at_base(&mut self, at_base: impl Into<String>) {
        self.at_base_override = Some(at_base.into().trim_end_matches('/').to_string());
    }

    /// AT 桥地址：优先使用显式设置，否则把主地址的端口换成 9090（无端口时追加）。
    fn at_base(&self) -> String {
        if let Some(at_base) = &self.at_base_override {
            return at_base.clone();
        }
        let base = self.base.trim_end_matches('/');
        // 只在最后一个 '/' 之后查找 ':'，避免把 "http://" 中的冒号当成端口。
        let (scheme, rest) = match base.split_once("://") {
            Some((scheme, rest)) => (format!("{scheme}://"), rest),
            None => (String::new(), base),
        };
        match rest.rsplit_once(':') {
            Some((host, port)) if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
                format!("{scheme}{host}:9090")
            }
            _ => format!("{scheme}{rest}:9090"),
        }
    }
}

/// 仅编码表单 / query 参数中的特殊字符，避免引入 url crate。
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 给定的 JSON 响应是否处于登录态（供测试与诊断）。
pub fn response_logged_in(body: &str) -> bool {
    is_logged_in(body)
}

/// 把限额与月流量转成展示文本。
pub fn limit_text(status: &Status) -> Option<String> {
    status
        .limit
        .as_ref()
        .map(|l| format!("{}%", l.percent.round() as u32))
}

/// 从 `/sysstat.json` 之外的主接口 JSON 中读取可选限额提示百分比（兼容测试）。
pub fn alert_percent(body: &str) -> Option<u64> {
    let obj: Value = serde_json::from_str(body).ok()?;
    if field_u64(obj.get("data_volume_limit_switch")) != 1 {
        return None;
    }
    let p = field_u64(obj.get("data_volume_alert_percent"));
    (p > 0).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_body_base64_and_goform_username() {
        let reqproc = DeviceClient::new(DEFAULT_BASE, "1234", ApiMode::Reqproc);
        assert_eq!(
            reqproc.login_body(ResolvedMode::Reqproc),
            format!(
                "isTest=false&goformId=LOGIN&password={}",
                BASE64.encode("1234")
            )
        );
        let goform = DeviceClient::new(DEFAULT_BASE, "1234", ApiMode::Goform);
        assert_eq!(
            goform.login_body(ResolvedMode::Goform),
            format!(
                "isTest=false&goformId=LOGIN&password={}&username=",
                BASE64.encode("1234")
            )
        );
    }

    #[test]
    fn percent_encode_special_chars() {
        assert_eq!(percent_encode("AT+CGEQOSRDP=1"), "AT%2BCGEQOSRDP%3D1");
        assert_eq!(
            percent_encode("isTest=false&goformId=LOGIN"),
            "isTest%3Dfalse%26goformId%3DLOGIN"
        );
    }

    #[test]
    fn at_base_swaps_port() {
        assert_eq!(
            DeviceClient::new("http://192.168.0.1", "", ApiMode::Auto).at_base(),
            "http://192.168.0.1:9090"
        );
        assert_eq!(
            DeviceClient::new("http://192.168.1.1:8080/", "", ApiMode::Auto).at_base(),
            "http://192.168.1.1:9090"
        );
    }

    #[test]
    fn core_query_is_compact() {
        let q = format!("multi_data=1&cmd={}", percent_encode(CORE_FIELDS));
        assert!(q.starts_with("multi_data=1&cmd="));
        assert!(q.contains("realtime_tx_thrpt"));
        assert!(q.contains("SSID1"));
    }

    #[test]
    fn alert_percent_helper() {
        assert_eq!(
            alert_percent(r#"{"data_volume_limit_switch":"1","data_volume_alert_percent":"80"}"#),
            Some(80)
        );
        assert_eq!(alert_percent(r#"{"data_volume_limit_switch":"0"}"#), None);
    }

    #[test]
    fn mode_labels() {
        assert_eq!(ApiMode::Auto.as_str(), "自动");
        assert_eq!(ApiMode::Reqproc.as_str(), "reqproc");
        assert_eq!(ApiMode::Goform.as_str(), "goform");
    }
}
