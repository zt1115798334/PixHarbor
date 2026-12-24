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

/// Mock emulating GitHub's Git Data API for batch commits:
/// GET  /git/ref/heads/<branch>       -> {object:{sha}}
/// GET  /git/commits/<sha>            -> {tree:{sha}}
/// POST /git/blobs                    -> {sha}          (counts blobs)
/// POST /git/trees                    -> {sha}          (counts trees)
/// POST /git/commits                  -> {sha}          (counts commits)
/// PATCH /git/refs/heads/<branch>     -> 200 or 409 (first `conflicts` times)
fn spawn_gitdata_mock(conflicts: usize) -> (String, Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let blobs = Arc::new(AtomicUsize::new(0));
    let trees = Arc::new(AtomicUsize::new(0));
    let commits = Arc::new(AtomicUsize::new(0));
    let ref_conflicts = Arc::new(AtomicUsize::new(0));
    let (b, t, c, r) = (blobs.clone(), trees.clone(), commits.clone(), ref_conflicts.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(_) => continue,
            };
            let (b, t, c, r) = (b.clone(), t.clone(), c.clone(), r.clone());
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
                let body = String::from_utf8_lossy(&body).to_string();
                let parts: Vec<&str> = request_line.split_whitespace().collect();
                let method = parts.first().copied().unwrap_or("");
                let path = parts
                    .get(1)
                    .copied()
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("")
                    .to_string();

                let (status, payload) = if method == "GET" && path.contains("/git/ref/heads/") {
                    ("200 OK", r#"{"ref":"refs/heads/main","object":{"sha":"head-commit-1","type":"commit"}}"#.to_string())
                } else if method == "GET" && path.contains("/git/commits/") {
                    ("200 OK", r#"{"sha":"head-commit-1","tree":{"sha":"base-tree-1"}}"#.to_string())
                } else if method == "POST" && path.contains("/git/blobs") {
                    b.fetch_add(1, Ordering::SeqCst);
                    let n = b.load(Ordering::SeqCst);
                    ("200 OK", format!(r#"{{"sha":"blob-{n}"}}"#))
                } else if method == "POST" && path.contains("/git/trees") {
                    t.fetch_add(1, Ordering::SeqCst);
                    assert!(body.contains("base-tree-1"), "tree must build on the base: {}", body);
                    ("200 OK", r#"{"sha":"new-tree-1"}"#.to_string())
                } else if method == "POST" && path.contains("/git/commits") {
                    c.fetch_add(1, Ordering::SeqCst);
                    assert!(body.contains("new-tree-1"), "commit must reference the new tree: {}", body);
                    assert!(body.contains("head-commit-1"), "commit must have the head as parent: {}", body);
                    ("200 OK", r#"{"sha":"new-commit-1"}"#.to_string())
                } else if method == "PATCH" && path.contains("/git/refs/heads/") {
                    if r.fetch_add(1, Ordering::SeqCst) < conflicts {
                        ("409 Conflict", r#"{"message":"update is not a fast forward"}"#.to_string())
                    } else {
                        ("200 OK", r#"{"object":{"sha":"new-commit-1"}}"#.to_string())
                    }
                } else {
                    ("404 Not Found", r#"{"message":"unexpected endpoint"}"#.to_string())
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
    (format!("http://{}", addr), blobs, trees, commits)
}

/// Batch upload must produce exactly one tree, one commit and one ref update
/// for N files — instead of N contents-API commits.
#[test]
fn batch_upload_creates_a_single_commit() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (base, blobs, trees, commits) = spawn_gitdata_mock(0);
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);

    let root = std::env::temp_dir().join(format!("pixharbor-batch-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let a = root.join("a.png");
    let b = root.join("b.png");
    std::fs::write(&a, png_bytes()).unwrap();
    std::fs::write(&b, png_bytes()).unwrap();

    let repository = RepositoryInput {
        name: "test".to_string(),
        platform: "github".to_string(),
        owner: "acme".to_string(),
        repo: "pics".to_string(),
        branch: "main".to_string(),
        base_path: "images".to_string(),
    };

    let results = services::upload_paths_batch(
        &repository,
        "token",
        &[a, b],
        "skip",
        "msg",
        "tse",
        None,
        None,
        None,
        2,
        None,
    )
    .expect("batch upload should succeed");

    assert_eq!(results.len(), 2);
    for (_, state, message) in &results {
        assert_eq!(state, "uploaded");
        assert!(message.contains("合并提交"), "{}", message);
    }
    assert_eq!(blobs.load(Ordering::SeqCst), 2, "one blob per file");
    assert_eq!(trees.load(Ordering::SeqCst), 1, "one tree total");
    assert_eq!(commits.load(Ordering::SeqCst), 1, "one commit total");
    std::env::remove_var("PIXHARBOR_GITHUB_API");
}

/// A concurrent ref move (409) must retry the tree/commit/ref chain from a
/// fresh head, and blobs must not be recreated.
#[test]
fn batch_upload_retries_on_concurrent_ref_conflict() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (base, blobs, _trees, commits) = spawn_gitdata_mock(1);
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);

    let root = std::env::temp_dir().join(format!("pixharbor-batch-409-{}", std::process::id()));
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

    let results = services::upload_paths_batch(
        &repository,
        "token",
        &[a],
        "overwrite",
        "msg",
        "tse",
        None,
        None,
        None,
        1,
        None,
    )
    .expect("batch upload should succeed");
    assert_eq!(results[0].1, "uploaded");
    assert_eq!(blobs.load(Ordering::SeqCst), 1, "blobs are not recreated on ref conflict");
    // The tree/commit/ref chain re-runs from a fresh head after the 409, so
    // two trees/commits/PATCHes were attempted; the orphaned first commit is
    // an unreferenced git object and harmless.
    assert_eq!(commits.load(Ordering::SeqCst), 2, "chain retried once after the ref conflict");
    std::env::remove_var("PIXHARBOR_GITHUB_API");
}

/// GitHub returns 403 with X-RateLimit-Remaining: 0 and X-RateLimit-Reset
/// when the API quota is exhausted. The provider must surface an actionable
/// Chinese message with the wait time instead of a raw JSON error.
#[test]
fn rate_limit_reports_wait_time() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{}", addr);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(stream) => stream,
                Err(_) => continue,
            };
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0
                        || header == "\r\n"
                        || header == "\n"
                    {
                        break;
                    }
                }
                let payload = r#"{"message":"API rate limit exceeded"}"#;
                let response = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs()
                        + 600,
                    payload.len(),
                    payload
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    std::env::set_var("PIXHARBOR_GITHUB_API", &base);
    let repo = RepositoryInput {
        name: "test".into(),
        platform: "github".into(),
        owner: "acme".into(),
        repo: "pics".into(),
        branch: "main".into(),
        base_path: "images".into(),
    };
    let mut provider = pixharbor::providers::create_provider(&repo, "token").unwrap();
    let error = provider.list_path("images").unwrap_err();
    assert!(error.message.contains("速率限制"), "{}", error.message);
    assert!(error.message.contains("分钟"), "{}", error.message);
    std::env::remove_var("PIXHARBOR_GITHUB_API");
}
