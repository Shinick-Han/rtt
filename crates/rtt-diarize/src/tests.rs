use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::*;

fn temp_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt-diarize-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    dir
}

/// Serves one HTTP response on 127.0.0.1 and returns the URL to fetch it from.
fn serve_once(status: &'static str, body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap() > 2 {
            line.clear();
        }
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
    });
    format!("http://{addr}/{MODEL_FILE_NAME}")
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn part_of(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.part", path.display()))
}

#[test]
fn download_with_matching_sha256_writes_model_file() {
    let dir = temp_dir("ok");
    let path = dir.join(MODEL_FILE_NAME);
    let body = b"fake model bytes".to_vec();
    let url = serve_once("200 OK", body.clone());

    download_and_verify(&url, &sha256_hex(&body).to_uppercase(), &path).unwrap();

    assert_eq!(fs::read(&path).unwrap(), body);
    assert!(!part_of(&path).exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn download_with_wrong_sha256_removes_part_file() {
    let dir = temp_dir("mismatch");
    let path = dir.join(MODEL_FILE_NAME);
    let url = serve_once("200 OK", b"<html>proxy error</html>".to_vec());

    let err = download_and_verify(&url, MODEL_SHA256, &path).unwrap_err();

    assert!(err.contains("checksum mismatch"), "{err}");
    assert!(!path.exists());
    assert!(!part_of(&path).exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn download_http_404_is_an_error() {
    let dir = temp_dir("404");
    let path = dir.join(MODEL_FILE_NAME);
    let url = serve_once("404 Not Found", b"missing".to_vec());

    let err = download_and_verify(&url, MODEL_SHA256, &path).unwrap_err();

    assert!(err.contains("404"), "{err}");
    assert!(!path.exists());
    assert!(!part_of(&path).exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn is_model_cached_follows_the_model_file() {
    let dir = temp_dir("cached");
    let embedder = PolyVoiceEmbedder::new(dir.clone());
    assert_eq!(embedder.model_path(), dir.join(MODEL_FILE_NAME));
    assert!(!embedder.is_model_cached());

    fs::create_dir_all(&dir).unwrap();
    fs::write(embedder.model_path(), b"x").unwrap();
    assert!(embedder.is_model_cached());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn corrupt_cached_model_fails_cleanly_without_download() {
    let dir = temp_dir("corrupt");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(MODEL_FILE_NAME), b"not an onnx file").unwrap();
    // An unroutable URL: the test fails loudly if warm_up tries to download.
    let embedder = PolyVoiceEmbedder::with_source(
        dir.clone(),
        "http://127.0.0.1:1/never".to_string(),
        MODEL_SHA256.to_string(),
    );

    let err = embedder.warm_up().unwrap_err();
    assert!(err.starts_with("cannot load speaker model"), "{err}");
    assert!(embedder.embed(&[0.0; 16_000]).is_err());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn l2_normalized_rejects_nan_and_zero_vectors() {
    let v = l2_normalized(vec![3.0, 4.0]).unwrap();
    assert!((v[0] - 0.6).abs() < 1e-6 && (v[1] - 0.8).abs() < 1e-6);
    assert!(l2_normalized(vec![0.0, 0.0]).is_err());
    assert!(l2_normalized(vec![f32::NAN, 1.0]).is_err());
    assert!(l2_normalized(vec![f32::INFINITY, 1.0]).is_err());
}

#[test]
fn embedder_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PolyVoiceEmbedder>();
}

/// Downloads the real model from GitHub and embeds one second of a tone.
/// Run on demand: `cargo test -p rtt-diarize -- --ignored`.
#[test]
#[ignore = "downloads the 6.5 MB model from GitHub"]
fn real_model_downloads_and_embeds() {
    let dir = temp_dir("live");
    let embedder = PolyVoiceEmbedder::new(dir.clone());
    embedder.warm_up().unwrap();
    assert!(embedder.is_model_cached());

    let pcm: Vec<f32> = (0..16_000)
        .map(|i| 0.3 * (i as f32 * 2.0 * std::f32::consts::PI * 150.0 / 16_000.0).sin())
        .collect();
    let v = embedder.embed(&pcm).unwrap();
    assert_eq!(v.len(), 256);
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-4, "{norm}");
    fs::remove_dir_all(&dir).unwrap();
}
