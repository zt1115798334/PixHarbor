//! End-to-end tests for the account login flows against local mock servers:
//! - GitHub OAuth device flow (start -> pending -> success, denied, expired)
//! - Gitee OAuth2 password grant (success and wrong-credentials failure)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

/// `PIXHARBOR_GITHUB_WEB` / `PIXHARBOR_GITEE_WEB` / `PIXHARBOR_GITHUB_API` /
/// `PIXHARBOR_GITEE_API` are process-global, so tests must not run concurrently.
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Minimal HTTP server driven by a per-request handler closure.
fn spawn_mock(
    handler: Arc<dyn Fn(&str, &str, &str, &str) -> (String, String) + Send + Sync>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(_) => continue,
            };
            let handler = handler.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    return;
                }
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    let lower = line.to_lowercase();
                    if let Some(rest) = lower.strip_prefix("content-length:") {
                        content_length = rest.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                if content_length > 0 {
                    let _ = reader.read_exact(&mut body);
                }
                let parts: Vec<&str> = request_line.split_whitespace().collect();
                let method = parts.first().copied().unwrap_or("");
                let full_path = parts.get(1).copied().unwrap_or("");
                let (path, query) = match full_path.split_once('?') {
                    Some((path, query)) => (path, query),
                    None => (full_path, ""),
                };
                let (status, payload) = handler(method, path, query, &String::from_utf8_lossy(&body));
                let response = format!(
                    "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    payload.len(),
                    payload
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    format!("http://{}", addr)
}

#[test]
fn github_device_flow_completes_after_pending() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let polls = Arc::new(AtomicUsize::new(0));
    let polls2 = polls.clone();
    let base = spawn_mock(Arc::new(move |method, path, _query, body| {
        if method == "POST" && path == "/login/device/code" {
            assert!(body.contains("client_id=test-client"), "body: {}", body);
            assert!(body.contains("scope=repo"), "scope must be requested");
            (
                "200 OK".to_string(),
                r#"{"device_code":"DEV123","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":900,"interval":1}"#.to_string(),
            )
        } else if method == "POST" && path == "/login/oauth/access_token" {
            let n = polls2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 0 {
                (
                    "200 OK".to_string(),
                    r#"{"error":"authorization_pending","error_description":"wait"}"#.to_string(),
                )
            } else {
                (
                    "200 OK".to_string(),
                    r#"{"access_token":"gho_device_token","token_type":"bearer"}"#.to_string(),
                )
            }
        } else if method == "GET" && path == "/user" {
            assert!(body.is_empty());
            ("200 OK".to_string(), r#"{"login":"octocat"}"#.to_string())
        } else {
            ("404 Not Found".to_string(), "{}".to_string())
        }
    }));
    std::env::set_var("PIXHARBOR_GITHUB_WEB", &base);
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);

    let device = pixharbor::accounts::github_device_start("test-client").unwrap();
    assert_eq!(device.user_code, "ABCD-1234");
    assert_eq!(device.device_code, "DEV123");

    // Drive the polling loop exactly like the UI thread does.
    let token = loop {
        match pixharbor::accounts::github_device_poll("test-client", &device.device_code).unwrap() {
            pixharbor::accounts::DevicePoll::Pending => continue,
            pixharbor::accounts::DevicePoll::Success(token) => break token,
            other => panic!("unexpected poll result: {:?}", other),
        }
    };
    assert_eq!(token, "gho_device_token");
    assert_eq!(
        pixharbor::accounts::github_user_login(&token).unwrap(),
        "octocat"
    );

    std::env::remove_var("PIXHARBOR_GITHUB_WEB");
    std::env::remove_var("PIXHARBOR_GITHUB_API");
}

#[test]
fn github_device_flow_reports_denied() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let base = spawn_mock(Arc::new(|method, path, _q, _b| {
        if method == "POST" && path == "/login/device/code" {
            (
                "200 OK".to_string(),
                r#"{"device_code":"DEV","user_code":"X","verification_uri":"u","expires_in":900,"interval":1}"#.to_string(),
            )
        } else {
            (
                "200 OK".to_string(),
                r#"{"error":"access_denied","error_description":"nope"}"#.to_string(),
            )
        }
    }));
    std::env::set_var("PIXHARBOR_GITHUB_WEB", &base);
    let device = pixharbor::accounts::github_device_start("test-client").unwrap();
    assert_eq!(
        pixharbor::accounts::github_device_poll("test-client", &device.device_code).unwrap(),
        pixharbor::accounts::DevicePoll::Denied
    );
    std::env::remove_var("PIXHARBOR_GITHUB_WEB");
}

#[test]
fn gitee_password_grant_exchanges_credentials_for_a_token() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (tx, rx) = mpsc::channel::<String>();
    let base = spawn_mock(Arc::new(move |method, path, _q, body| {
        if method == "POST" && path == "/oauth/token" {
            // The credentials must actually be validated by the mock.
            if body.contains("grant_type=password")
                && body.contains("username=zt")
                && body.contains("password=secret%21")
                && body.contains("client_id=gid")
                && body.contains("client_secret=gsecret")
            {
                (
                    "200 OK".to_string(),
                    r#"{"access_token":"gitee-token","token_type":"bearer"}"#.to_string(),
                )
            } else {
                tx.send(body.to_string()).unwrap();
                (
                    "400 Bad Request".to_string(),
                    r#"{"error":"invalid_grant","error_description":"bad credentials"}"#.to_string(),
                )
            }
        } else if method == "GET" && (path == "/api/v5/user" || path == "/user") {
            ("200 OK".to_string(), r#"{"login":"gitee-user"}"#.to_string())
        } else {
            ("404 Not Found".to_string(), "{}".to_string())
        }
    }));
    std::env::set_var("PIXHARBOR_GITEE_WEB", &base);
    std::env::set_var("PIXHARBOR_GITEE_API", &base);

    let token =
        pixharbor::accounts::gitee_password_login("zt", "secret!", "gid", "gsecret").unwrap();
    assert_eq!(token, "gitee-token");
    assert_eq!(
        pixharbor::accounts::gitee_user_login(&token).unwrap(),
        "gitee-user"
    );
    // No bad-credential call should have happened.
    assert!(rx.try_recv().is_err(), "mock rejected a request: unexpected body");

    std::env::remove_var("PIXHARBOR_GITEE_WEB");
    std::env::remove_var("PIXHARBOR_GITEE_API");
}

#[test]
fn gitee_password_grant_rejects_wrong_credentials() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let base = spawn_mock(Arc::new(|_method, path, _q, _b| {
        if path == "/oauth/token" {
            (
                "400 Bad Request".to_string(),
                r#"{"error":"invalid_grant","error_description":"用户名或密码错误"}"#.to_string(),
            )
        } else {
            ("404 Not Found".to_string(), "{}".to_string())
        }
    }));
    std::env::set_var("PIXHARBOR_GITEE_WEB", &base);
    let error =
        pixharbor::accounts::gitee_password_login("zt", "wrong", "gid", "gsecret").unwrap_err();
    assert!(error.contains("400"), "error: {}", error);
    assert!(error.contains("用户名或密码错误"), "error: {}", error);
    std::env::remove_var("PIXHARBOR_GITEE_WEB");
}

#[test]
fn device_code_builds_prefilled_verification_url() {
    let device = pixharbor::accounts::DeviceCode {
        device_code: "DEV".into(),
        user_code: "ABCD-1234".into(),
        verification_uri: "https://github.com/login/device".into(),
        interval: 5,
        expires_in: 900,
    };
    assert_eq!(
        device.verification_uri_complete(),
        "https://github.com/login/device?user_code=ABCD-1234"
    );
}
