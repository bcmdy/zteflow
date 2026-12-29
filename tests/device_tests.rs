//! 本地 mock HTTP server 集成测试：覆盖两种接口模式、会话过期自动重登与防锁保护。
//! 不引入 tokio / reqwest，使用 std::net::TcpListener + 阻塞式 ureq。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use zteflow::device::{ApiMode, DeviceClient, DeviceError};
use zteflow::parse::{LoginResult, SessionState};

struct MockServer {
    base: String,
    at_base: String,
    logins: Arc<AtomicUsize>,
    core_gets: Arc<AtomicUsize>,
    details_gets: Arc<AtomicUsize>,
    stop: Arc<AtomicUsize>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockServer {
    fn start(mode: &'static str, expire_first_core: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let at_listener = TcpListener::bind("127.0.0.1:0").expect("bind at port");
        let at_port = at_listener.local_addr().unwrap().port();
        let logins = Arc::new(AtomicUsize::new(0));
        let core_gets = Arc::new(AtomicUsize::new(0));
        let details_gets = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicUsize::new(0));
        let (l2, logins2, core2, details2, stop2) = (
            listener.try_clone().unwrap(),
            logins.clone(),
            core_gets.clone(),
            details_gets.clone(),
            stop.clone(),
        );
        let handle = thread::spawn(move || {
            serve(l2, mode, expire_first_core, logins2, core2, details2, stop2);
        });
        let stop_at = stop.clone();
        thread::spawn(move || {
            serve_at(at_listener, stop_at);
        });
        Self {
            base: format!("http://127.0.0.1:{port}"),
            at_base: format!("http://127.0.0.1:{at_port}"),
            logins,
            core_gets,
            details_gets,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(1, Ordering::SeqCst);
        let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 16 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.lines();
    let request_line = lines.next()?.to_string();
    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }
    while buf.len() < header_end + content_length {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body = String::from_utf8_lossy(&buf[header_end..header_end + content_length]).to_string();
    Some((request_line, head, body))
}

fn respond(stream: &mut TcpStream, body: &str) {
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn core_json(loginfo: &str) -> String {
    format!(
        r#"{{"loginfo":"{loginfo}","ppp_status":"ppp_connected","realtime_tx_thrpt":"1024","realtime_rx_thrpt":"2048","realtime_tx_bytes":"1000","realtime_rx_bytes":"500","realtime_time":"3661","monthly_tx_bytes":"5000","monthly_rx_bytes":"7000","monthly_time":"7200","date_month":"12","SSID1":"MyWiFi_5G"}}"#
    )
}

fn serve(
    listener: TcpListener,
    mode: &'static str,
    expire_first_core: bool,
    logins: Arc<AtomicUsize>,
    core_gets: Arc<AtomicUsize>,
    details_gets: Arc<AtomicUsize>,
    stop: Arc<AtomicUsize>,
) {
    for incoming in listener.incoming() {
        if stop.load(Ordering::SeqCst) == 1 {
            break;
        }
        let Ok(mut stream) = incoming else { break };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        let Some((request_line, _head, body)) = read_request(&mut stream) else {
            continue;
        };
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("");
        let is_post = request_line.starts_with("POST ");
        let login_path = if mode == "reqproc" {
            "/reqproc/proc_post"
        } else {
            "/goform/goform_set_cmd_process"
        };
        let get_path = if mode == "reqproc" {
            "/reqproc/proc_get"
        } else {
            "/goform/goform_get_cmd_process"
        };

        if is_post && path == login_path && body.contains("goformId=LOGIN") {
            logins.fetch_add(1, Ordering::SeqCst);
            respond(&mut stream, r#"{"result":"0"}"#);
        } else if !is_post
            && path == get_path
            && body.is_empty()
            && request_line.contains("multi_data=1")
            && !request_line.contains("cmd=LD")
            && !request_line.contains("cmd=cr_version")
        {
            let count = core_gets.fetch_add(1, Ordering::SeqCst);
            if expire_first_core && count == 0 {
                respond(&mut stream, &core_json(""));
            } else {
                respond(&mut stream, &core_json("ok"));
            }
        } else if !is_post && request_line.contains("cmd=LD") {
            // 模拟老固件：不提供盐值
            respond(&mut stream, r#"{"LD":""}"#);
        } else if !is_post && request_line.contains("cmd=cr_version") {
            respond(&mut stream, r#"{"cr_version":"","wa_inner_version":""}"#);
        } else if !is_post && path == "/sysstat.json" {
            details_gets.fetch_add(1, Ordering::SeqCst);
            respond(&mut stream, r#"{"cpu":12,"mem":46}"#);
        } else {
            respond(&mut stream, r#"{}"#);
        }
    }
}

fn serve_at(listener: TcpListener, stop: Arc<AtomicUsize>) {
    for incoming in listener.incoming() {
        if stop.load(Ordering::SeqCst) == 1 {
            break;
        }
        let Ok(mut stream) = incoming else { break };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
        let Some((request_line, _head, _body)) = read_request(&mut stream) else {
            continue;
        };
        if request_line.contains("GET_LOCK_CELL") {
            respond(&mut stream, r#"{"band":3,"arfcn":1650,"pci":123}"#);
        } else if request_line.contains("EXECUTE_AT_COMMAND") {
            respond(&mut stream, "+CGEQOS: 1,9,0,0,100000,100000\r\nOK");
        } else {
            respond(&mut stream, r#"{}"#);
        }
    }
}

#[test]
fn mode_a_reqproc_login_and_fetch() {
    let server = MockServer::start("reqproc", false);
    let mut client = DeviceClient::new(&server.base, "1234", ApiMode::Reqproc);
    let status = client.poll_once().expect("poll ok");
    assert_eq!(status.session, SessionState::Ok);
    assert_eq!(status.current_total(), 1500);
    assert_eq!(status.monthly_total(), 12000);
    assert_eq!(logins_count(&server), 1);
    assert_eq!(core_gets_count(&server), 1);
}

#[test]
fn mode_b_goform_login_and_fetch() {
    let server = MockServer::start("goform", false);
    let mut client = DeviceClient::new(&server.base, "1234", ApiMode::Goform);
    let status = client.poll_once().expect("poll ok");
    assert_eq!(status.session, SessionState::Ok);
    assert_eq!(status.current_total(), 1500);
    assert_eq!(logins_count(&server), 1);
    assert_eq!(core_gets_count(&server), 1);
}

#[test]
fn expired_session_relogins_once_and_retries() {
    let server = MockServer::start("reqproc", true);
    let mut client = DeviceClient::new(&server.base, "1234", ApiMode::Reqproc);
    let status = client.poll_once().expect("relogin and retry ok");
    assert_eq!(status.session, SessionState::Ok);
    assert_eq!(logins_count(&server), 2);
    assert_eq!(core_gets_count(&server), 2);
}

#[test]
fn failed_login_does_not_loop() {
    struct BadServer {
        base: String,
        logins: Arc<AtomicUsize>,
        stop: Arc<AtomicUsize>,
        handle: Option<thread::JoinHandle<()>>,
    }
    impl Drop for BadServer {
        fn drop(&mut self) {
            self.stop.store(1, Ordering::SeqCst);
            let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let logins = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicUsize::new(0));
    let (l2, logins2, stop2) = (listener.try_clone().unwrap(), logins.clone(), stop.clone());
    let handle = thread::spawn(move || {
        for incoming in l2.incoming() {
            if stop2.load(Ordering::SeqCst) == 1 {
                break;
            }
            let Ok(mut stream) = incoming else { break };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let Some((request_line, _head, _body)) = read_request(&mut stream) else {
                continue;
            };
            if request_line.starts_with("POST ") {
                logins2.fetch_add(1, Ordering::SeqCst);
                respond(&mut stream, r#"{"result":"9"}"#);
            } else {
                respond(&mut stream, &core_json(""));
            }
        }
    });
    let bad = BadServer {
        base: format!("http://127.0.0.1:{port}"),
        logins,
        stop,
        handle: Some(handle),
    };
    let mut client = DeviceClient::new(&bad.base, "wrong", ApiMode::Reqproc);
    let result = client.login();
    assert!(matches!(
        result,
        Err(DeviceError::AuthFailed(LoginResult::Failed))
    ));
    assert_eq!(bad.logins.load(Ordering::SeqCst), 1);
    let poll = client.poll_once();
    assert!(matches!(poll, Err(DeviceError::Cooldown)));
    assert_eq!(bad.logins.load(Ordering::SeqCst), 1);
}

#[test]
fn details_are_fetched_on_demand() {
    let server = MockServer::start("reqproc", false);
    let mut client = DeviceClient::new(&server.base, "1234", ApiMode::Reqproc);
    client.set_at_base(&server.at_base);
    assert_eq!(server.details_gets.load(Ordering::SeqCst), 0);
    let details = client.fetch_details();
    assert_eq!(details.ssid, "MyWiFi_5G");
    assert_eq!(format_percent(details.sys.cpu), "12%");
    assert_eq!(format_percent(details.sys.mem), "46%");
    assert_eq!(details.cell.display(), "B3");
    assert_eq!(details.qci_text(), "9");
    assert_eq!(server.details_gets.load(Ordering::SeqCst), 1);
}

fn logins_count(server: &MockServer) -> usize {
    server.logins.load(Ordering::SeqCst)
}

fn core_gets_count(server: &MockServer) -> usize {
    server.core_gets.load(Ordering::SeqCst)
}

use zteflow::parse::format_percent;

/// 新固件：登录前先取盐值 LD，密码摘要为 SHA256(SHA256(明文) + LD)。
#[test]
fn salted_firmware_uses_sha256_of_password_plus_salt() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(std::sync::Mutex::new(String::new()));

    let (l2, stop2, seen2) = (listener.try_clone().unwrap(), stop.clone(), seen.clone());
    let handle = thread::spawn(move || {
        for incoming in l2.incoming() {
            if stop2.load(Ordering::SeqCst) == 1 {
                break;
            }
            let Ok(mut stream) = incoming else { break };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let Some((request_line, _head, body)) = read_request(&mut stream) else {
                continue;
            };
            if request_line.starts_with("POST ") {
                *seen2.lock().unwrap() = body;
                respond(&mut stream, r#"{"result":"0"}"#);
            } else if request_line.contains("cmd=LD") {
                respond(&mut stream, r#"{"LD":"SALT123"}"#);
            } else {
                respond(&mut stream, r#"{}"#);
            }
        }
    });

    let base = format!("http://127.0.0.1:{port}");
    let mut client = DeviceClient::new(&base, "1234", ApiMode::Reqproc);
    let result = client.login();
    stop.store(1, Ordering::SeqCst);
    let _ = TcpStream::connect(base.trim_start_matches("http://"));
    let _ = handle.join();

    assert!(result.is_ok(), "带盐值固件应登录成功");
    let body = seen.lock().unwrap().clone();
    let expected = zteflow::hash::sha256_hex_upper(&format!(
        "{}{}",
        zteflow::hash::sha256_hex_upper("1234"),
        "SALT123"
    ));
    assert!(
        body.contains(&expected),
        "登录体应包含 SHA256(SHA256(密码)+LD)，实际为 {body}"
    );
}

/// 老固件：LD 为空时退回 Base64(明文密码)。
#[test]
fn legacy_firmware_uses_plain_base64_password() {
    let client = DeviceClient::new("http://127.0.0.1:1", "1234", ApiMode::Reqproc);
    let hash = client.password_hash_for(None);
    assert_eq!(hash, "MTIzNA==");
}

/// 可控的网页模拟服务器：支持定时踢下线、轮换盐值、临时失败与锁定。
struct WebServer {
    base: String,
    stop: Arc<AtomicUsize>,
    logins: Arc<AtomicUsize>,
    index_gets: Arc<AtomicUsize>,
    ld_gets: Arc<AtomicUsize>,
    seen_passwords: Arc<std::sync::Mutex<Vec<String>>>,
    core_gets: Arc<AtomicUsize>,
    handle: Option<thread::JoinHandle<()>>,
}

impl WebServer {
    fn start(state: WebState, ld_seq: Vec<&'static str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicUsize::new(0));
        let logins = Arc::new(AtomicUsize::new(0));
        let index_gets = Arc::new(AtomicUsize::new(0));
        let ld_gets = Arc::new(AtomicUsize::new(0));
        let seen_passwords = Arc::new(std::sync::Mutex::new(Vec::new()));
        let core_gets = Arc::new(AtomicUsize::new(0));
        let ld_seq = Arc::new(ld_seq);
        let (l2, stop2, logins2, index2, ld2, seen2, cores2, ld_seq2) = (
            listener.try_clone().unwrap(),
            stop.clone(),
            logins.clone(),
            index_gets.clone(),
            ld_gets.clone(),
            seen_passwords.clone(),
            core_gets.clone(),
            ld_seq.clone(),
        );
        let handle = thread::spawn(move || {
            for incoming in l2.incoming() {
                if stop2.load(Ordering::SeqCst) == 1 {
                    break;
                }
                let Ok(mut stream) = incoming else { break };
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let Some((request_line, head, body)) = read_request(&mut stream) else {
                    continue;
                };
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("");
                let is_post = request_line.starts_with("POST ");
                let cookie_header = head
                    .lines()
                    .find(|line| line.to_ascii_lowercase().starts_with("cookie:"))
                    .unwrap_or("");
                let login_path = if state.goform {
                    "/goform/goform_set_cmd_process"
                } else {
                    "/reqproc/proc_post"
                };
                let get_path = if state.goform {
                    "/goform/goform_get_cmd_process"
                } else {
                    "/reqproc/proc_get"
                };
                if !is_post && (path == "/index.html" || path == "/") {
                    index2.fetch_add(1, Ordering::SeqCst);
                    let cookie_value = "session=VALID";
                    let html = "<html>index</html>";
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: {cookie_value}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                        html.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                } else if !is_post && path == get_path && request_line.contains("cmd=LD") {
                    let ld_index = ld2.fetch_add(1, Ordering::SeqCst);
                    let salt = ld_seq2
                        .get(ld_index)
                        .copied()
                        .unwrap_or(ld_seq2.last().copied().unwrap_or("SALT_1"));
                    let body = format!(r#"{{"LD":"{salt}"}}"#);
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                } else if is_post && path == login_path && body.contains("goformId=LOGIN") {
                    let n = logins2.fetch_add(1, Ordering::SeqCst);
                    seen2.lock().unwrap().push(body);
                    let result = state.login_result(n);
                    let body = format!(r#"{{"result":"{result}"}}"#);
                    let cookie_value = "session=VALID";
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: {cookie_value}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                } else if !is_post
                    && request_line.contains("multi_data=1")
                    && request_line.contains("ppp_status")
                    && path == get_path
                {
                    let count = cores2.fetch_add(1, Ordering::SeqCst);
                    let valid = cookie_header.contains("session=VALID");
                    if count == state.expire_cookie_after && valid {
                        // 模拟网页定时踢下线：本次查询返回未登录，并下发失效 Cookie。
                        let body = core_json("");
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: session=EXPIRED\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                    } else if valid {
                        respond(&mut stream, &core_json("ok"));
                    } else {
                        respond(&mut stream, &core_json(""));
                    }
                } else if !is_post && request_line.contains("cmd=cr_version") {
                    respond(
                        &mut stream,
                        r#"{"cr_version":"1.0","wa_inner_version":"2.0"}"#,
                    );
                } else {
                    respond(&mut stream, r#"{}"#);
                }
            }
        });
        Self {
            base: format!("http://127.0.0.1:{port}"),
            stop,
            logins,
            index_gets,
            ld_gets,
            seen_passwords,
            core_gets,
            handle: Some(handle),
        }
    }
}

impl Drop for WebServer {
    fn drop(&mut self) {
        self.stop.store(1, Ordering::SeqCst);
        let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Clone)]
struct WebState {
    salt: &'static str,
    expire_cookie_after: usize,
    transient_fail_login: Option<usize>,
    permanent_result: Option<&'static str>,
    goform: bool,
}

impl WebState {
    fn normal() -> Self {
        Self {
            salt: "SALT_1",
            expire_cookie_after: usize::MAX,
            transient_fail_login: None,
            permanent_result: None,
            goform: false,
        }
    }

    fn salt(&self) -> &str {
        self.salt
    }

    fn login_result(&self, n: usize) -> &'static str {
        if let Some(result) = self.permanent_result {
            return result;
        }
        if self.transient_fail_login == Some(n) {
            return "9";
        }
        "0"
    }
}

fn expected_salted_hash(password: &str, salt: &str) -> String {
    zteflow::hash::sha256_hex_upper(&format!(
        "{}{}",
        zteflow::hash::sha256_hex_upper(password),
        salt
    ))
}

/// 网页定时踢下线后：刷新首页 Cookie、重新取 LD、重登成功并继续轮询。
#[test]
fn periodic_web_logout_recovers_automatically() {
    let state = WebState {
        expire_cookie_after: 3,
        ..WebState::normal()
    };
    let server = WebServer::start(state.clone(), vec!["SALT_1", "SALT_1", "SALT_1"]);
    let mut client = DeviceClient::new(&server.base, "1234", ApiMode::Reqproc);
    client.set_relogin_cooldown_for_test(Duration::from_millis(20));

    for _ in 0..3 {
        assert_eq!(client.poll_once().unwrap().session, SessionState::Ok);
    }
    assert_eq!(server.core_gets.load(Ordering::SeqCst), 3);
    assert_eq!(server.logins.load(Ordering::SeqCst), 1);
    let index_before = server.index_gets.load(Ordering::SeqCst);

    // Cookie 失效：本轮轮询触发重登并恢复。
    assert_eq!(client.poll_once().unwrap().session, SessionState::Ok);
    assert_eq!(server.logins.load(Ordering::SeqCst), 2);
    assert!(server.index_gets.load(Ordering::SeqCst) > index_before);
    assert!(server.ld_gets.load(Ordering::SeqCst) >= 2);

    let passwords = server.seen_passwords.lock().unwrap().clone();
    assert_eq!(
        passwords[1],
        format!(
            "isTest=false&goformId=LOGIN&password={}",
            expected_salted_hash("1234", state.salt())
        )
    );

    for _ in 0..3 {
        assert_eq!(client.poll_once().unwrap().session, SessionState::Ok);
    }
    assert_eq!(server.logins.load(Ordering::SeqCst), 2);
}

/// 网页轮换 LD 盐值后，重登使用新盐值而不是缓存旧盐值。
#[test]
fn relogin_fetches_fresh_ld_salt() {
    let state = WebState {
        expire_cookie_after: 1,
        ..WebState::normal()
    };
    let server = WebServer::start(state, vec!["SALT_1", "SALT_2"]);
    let mut client = DeviceClient::new(&server.base, "1234", ApiMode::Reqproc);
    client.set_relogin_cooldown_for_test(Duration::from_millis(20));

    assert_eq!(client.poll_once().unwrap().session, SessionState::Ok);
    assert_eq!(client.poll_once().unwrap().session, SessionState::Ok);
    assert_eq!(server.logins.load(Ordering::SeqCst), 2);
    let passwords = server.seen_passwords.lock().unwrap().clone();
    assert_eq!(
        passwords[0],
        format!(
            "isTest=false&goformId=LOGIN&password={}",
            expected_salted_hash("1234", "SALT_1")
        )
    );
    assert_eq!(
        passwords[1],
        format!(
            "isTest=false&goformId=LOGIN&password={}",
            expected_salted_hash("1234", "SALT_2")
        )
    );
}

/// 瞬时重登失败进入冷却，冷却后成功恢复；期间不发登录请求。
#[test]
fn transient_relogin_failure_cools_down_then_recovers() {
    let state = WebState {
        expire_cookie_after: 1,
        transient_fail_login: Some(1),
        ..WebState::normal()
    };
    let server = WebServer::start(state, vec!["SALT_1", "SALT_1", "SALT_1"]);
    let mut client = DeviceClient::new(&server.base, "1234", ApiMode::Reqproc);
    client.set_relogin_cooldown_for_test(Duration::from_secs(2));

    assert_eq!(client.poll_once().unwrap().session, SessionState::Ok);
    assert!(matches!(
        client.poll_once(),
        Err(DeviceError::AuthFailed(LoginResult::Failed))
    ));
    assert_eq!(server.logins.load(Ordering::SeqCst), 2);

    // 冷却期内不发送新登录请求。
    assert!(matches!(client.poll_once(), Err(DeviceError::Cooldown)));
    assert_eq!(server.logins.load(Ordering::SeqCst), 2);

    client.set_relogin_cooldown_for_test(Duration::ZERO);
    assert_eq!(client.poll_once().unwrap().session, SessionState::Ok);
    assert_eq!(server.logins.load(Ordering::SeqCst), 3);
}

/// 密码错误 / 设备锁定永久停登，避免连续错误触发 300 秒锁定。
#[test]
fn bad_password_or_locked_stops_relogin() {
    for result in ["3", "5"] {
        let state = WebState {
            permanent_result: Some(result),
            ..WebState::normal()
        };
        let server = WebServer::start(state, vec!["SALT_1"]);
        let mut client = DeviceClient::new(&server.base, "wrong", ApiMode::Reqproc);
        client.set_relogin_cooldown_for_test(Duration::ZERO);
        let expected = if result == "3" {
            LoginResult::BadPassword
        } else {
            LoginResult::Locked
        };
        assert!(matches!(
            client.poll_once(),
            Err(DeviceError::AuthFailed(r)) if r == expected
        ));
        for _ in 0..3 {
            assert!(matches!(
                client.poll_once(),
                Err(DeviceError::AuthFailed(r)) if r == expected
            ));
        }
        assert_eq!(server.logins.load(Ordering::SeqCst), 1);
    }
}
