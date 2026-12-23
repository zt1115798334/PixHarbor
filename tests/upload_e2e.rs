//! End-to-end upload test against a local mock of the GitHub Contents API.
//!
//! This reproduces the "clicked upload but nothing happened" scenario: it
//! verifies that `services::upload_paths` really performs the GET (existence
//! check) and PUT (commit) round-trips and reports progress callbacks.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use image::{ImageBuffer, Rgb};
use pixharbor::database::RepositoryInput;
use pixharbor::services::{self, UploadObserver};
use pixharbor::services::FileSignature;

/// `PIXHARBOR_GITHUB_API` is process-global, so the mock-server tests must not
/// run concurrently.
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Records every progress callback so the test can assert the UI would update.
struct Recorder(Arc<Mutex<Vec<(String, String, String)>>>);

impl UploadObserver for Recorder {
    fn progress(&self, _index: usize, _total: usize, path: &str, state: &str, message: &str) {
        self.0
            .lock()
            .unwrap()
            .push((path.to_string(), state.to_string(), message.to_string()));
    }
}

/// Minimal HTTP/1.1 server emulating GitHub's Contents API.
/// GET  /repos/o/r/contents/<path> -> 404 for anything not yet committed
/// PUT  /repos/o/r/contents/<path> -> 200 with a commit body
fn spawn_mock() -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<Mutex<HashMap<String, Vec<u8>>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let gets = Arc::new(AtomicUsize::new(0));
    let puts = Arc::new(AtomicUsize::new(0));
    let stored: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));

    let g = gets.clone();
    let p = puts.clone();
    let s = stored.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(_) => continue,
            };
            let g = g.clone();
            let p = p.clone();
            let s = s.clone();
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
                    use std::io::Read;
                    let _ = reader.read_exact(&mut body);
                }

                let parts: Vec<&str> = request_line.split_whitespace().collect();
                let method = parts.first().copied().unwrap_or("");
                // Requests carry a `?ref=main` query, so key on the bare path.
                let path = parts
                    .get(1)
                    .copied()
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("");

                let (status, payload) = if method == "GET" {
                    g.fetch_add(1, Ordering::SeqCst);
                    if s.lock().unwrap().contains_key(path) {
                        (
                            "200 OK",
                            r#"{"encoding":"base64","content":"","sha":"blob-1"}"#.to_string(),
                        )
                    } else {
                        ("404 Not Found", r#"{"message":"Not Found"}"#.to_string())
                    }
                } else if method == "PUT" {
                    p.fetch_add(1, Ordering::SeqCst);
                    s.lock().unwrap().insert(path.to_string(), body.clone());
                    (
                        "200 OK",
                        r#"{"commit":{"sha":"commit-1"},"content":{"sha":"blob-2"}}"#.to_string(),
                    )
                } else {
                    ("200 OK", "{}".to_string())
                };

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

    (format!("http://{}", addr), gets, puts, stored)
}

fn png_bytes() -> Vec<u8> {
    let image: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_fn(12, 8, |_, _| Rgb([20, 120, 200]));
    let mut bytes = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

#[test]
fn upload_paths_really_commits_files() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (base, gets, puts, stored) = spawn_mock();
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);

    let root = std::env::temp_dir().join(format!("pixharbor-e2e-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let a = root.join("a.png");
    let b = root.join("b.png");
    std::fs::write(&a, png_bytes()).unwrap();
    std::fs::write(&b, png_bytes()).unwrap();

    let mut signatures = HashMap::new();
    for path in [&a, &b] {
        let metadata = std::fs::metadata(path).unwrap();
        signatures.insert(
            path.to_string_lossy().to_string(),
            FileSignature {
                size: metadata.len(),
                mtime_ns: metadata
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0),
            },
        );
    }

    let repository = RepositoryInput {
        name: "test".to_string(),
        platform: "github".to_string(),
        owner: "acme".to_string(),
        repo: "pics".to_string(),
        branch: "main".to_string(),
        base_path: "images".to_string(),
    };
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorder = Recorder(recorded.clone());

    let results = services::upload_paths(
        &repository,
        "token",
        &[a.clone(), b.clone()],
        "skip",
        "GitNest upload",
        "summer",
        None,
        Some(&recorder),
        None,
        2,
        Some(&signatures),
    )
    .expect("upload_paths should succeed");

    assert_eq!(results.len(), 2, "every selected file must be reported");
    for (_, state, message) in &results {
        assert_eq!(*state, "uploaded", "unexpected state: {}", message);
    }
    assert_eq!(puts.load(Ordering::SeqCst), 2, "two PUT commits expected");
    assert!(gets.load(Ordering::SeqCst) >= 2, "existence checks expected");

    let committed: Vec<String> = stored.lock().unwrap().keys().cloned().collect();
    assert!(
        committed
            .iter()
            .any(|path| path.contains("/contents/images/summer/a.png")),
        "remote subpath not honoured: {:?}",
        committed
    );

    // The observer must have emitted an "uploading" then an "uploaded" event
    // per file, which is what drives the progress bar and card overlays.
    let events = recorded.lock().unwrap();
    let uploading = events.iter().filter(|(_, state, _)| state == "uploading").count();
    let uploaded = events.iter().filter(|(_, state, _)| state == "uploaded").count();
    assert!(uploading >= 2, "missing 'uploading' progress events: {:?}", *events);
    assert_eq!(uploaded, 2, "missing 'uploaded' progress events: {:?}", *events);

    std::env::remove_var("PIXHARBOR_GITHUB_API");
    let _: PathBuf = root;
}

#[test]
fn upload_reports_skipped_for_existing_remote_file() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (base, _gets, puts, stored) = spawn_mock();
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);

    // Pretend the remote file already exists.
    stored.lock().unwrap().insert(
        "/repos/acme/pics/contents/images/a.png".to_string(),
        b"old".to_vec(),
    );

    let root = std::env::temp_dir().join(format!("pixharbor-skip-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let a = root.join("a.png");
    std::fs::write(&a, png_bytes()).unwrap();

    let repository = RepositoryInput {
        name: "test".to_string(),
        platform: "github".to_string(),
        owner: "acme".to_string(),
        repo: "pics".to_string(),
        branch: "main".to_string(),
        base_path: "images".to_string(),
    };

    let results = services::upload_paths(
        &repository,
        "token",
        &[a],
        "skip",
        "msg",
        "",
        None,
        None,
        None,
        1,
        None,
    )
    .expect("upload_paths should succeed");

    assert_eq!(results[0].1, "skipped");
    assert_eq!(puts.load(Ordering::SeqCst), 0, "no commit for a skipped file");
    std::env::remove_var("PIXHARBOR_GITHUB_API");
}

/// Emulates GitHub's >1 MB contents response: the JSON header carries the SHA
/// but no base64 `content`, and the raw body lives behind a `download_url`.
/// The raw endpoint counts hits so tests can assert the SHA-only paths never
/// pull multi-megabyte bodies through a proxy.
fn spawn_large_file_mock() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{}", addr);
    let downloads = Arc::new(AtomicUsize::new(0));
    let d = downloads.clone();
    let base_for_thread = base.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(_) => continue,
            };
            let d = d.clone();
            let base = base_for_thread.clone();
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
                    use std::io::Read;
                    let _ = reader.read_exact(&mut body);
                }
                let _ = body;
                let parts: Vec<&str> = request_line.split_whitespace().collect();
                let method = parts.first().copied().unwrap_or("");
                let path = parts
                    .get(1)
                    .copied()
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("");

                let (status, payload) = if method == "GET" && path.contains("/contents/") {
                    (
                        "200 OK",
                        format!(
                            r#"{{"name":"big.jpg","path":"images/tse/big.jpg","sha":"blob-1","size":25000000,"type":"file","content":"","encoding":null,"download_url":"{}/raw/images/tse/big.jpg"}}"#,
                            base
                        ),
                    )
                } else if method == "GET" && path.starts_with("/raw/") {
                    d.fetch_add(1, Ordering::SeqCst);
                    ("200 OK", "RAW-BYTES-THAT-NOBODY-SHOULD-FETCH".to_string())
                } else {
                    ("404 Not Found", r#"{"message":"Not Found"}"#.to_string())
                };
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
    (base, downloads)
}

fn large_file_repository() -> RepositoryInput {
    RepositoryInput {
        name: "test".to_string(),
        platform: "github".to_string(),
        owner: "acme".to_string(),
        repo: "pics".to_string(),
        branch: "main".to_string(),
        base_path: "images".to_string(),
    }
}

/// get_file_sha reads the SHA straight from the contents JSON header and must
/// never follow download_url — that is the whole point of the optimization.
#[test]
fn get_file_sha_never_fetches_the_raw_body() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (base, downloads) = spawn_large_file_mock();
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);

    let mut provider =
        pixharbor::providers::create_provider(&large_file_repository(), "token").unwrap();
    let sha = provider
        .get_file_sha("images/tse/big.jpg")
        .expect("sha lookup should succeed");
    assert_eq!(sha.as_deref(), Some("blob-1"));
    assert_eq!(
        downloads.load(Ordering::SeqCst),
        0,
        "get_file_sha must not download the raw body"
    );
    std::env::remove_var("PIXHARBOR_GITHUB_API");
}

/// The skip strategy on an existing >1 MB file must be answered from the
/// contents JSON header alone — no raw-body download, no commit.
#[test]
fn skip_conflict_on_large_file_never_downloads_the_body() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (base, downloads) = spawn_large_file_mock();
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);

    let root = std::env::temp_dir().join(format!("pixharbor-sha-skip-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let a = root.join("big.png");
    std::fs::write(&a, png_bytes()).unwrap();

    let results = services::upload_paths(
        &large_file_repository(),
        "token",
        &[a],
        "skip",
        "msg",
        "tse",
        None,
        None,
        None,
        1,
        None,
    )
    .expect("upload_paths should succeed");

    assert_eq!(results[0].1, "skipped");
    assert_eq!(
        downloads.load(Ordering::SeqCst),
        0,
        "skipping an existing large file must not download its raw body"
    );
    std::env::remove_var("PIXHARBOR_GITHUB_API");
}
