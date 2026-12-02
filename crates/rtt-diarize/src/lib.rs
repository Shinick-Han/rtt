#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Speaker embeddings for M3 diarization: `polyvoice` 1.x pure-Rust WeSpeaker ResNet34
//! (`embedder-native`, no ONNX Runtime) behind [`rtt_core::SpeakerEmbedder`].
//!
//! The model file is not bundled. On first use it is downloaded once into
//! `<models_dir>/resnet34_int8.onnx` and checked against a pinned SHA-256.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use polyvoice::{Embedder, ResNet34Native};
use rtt_core::SpeakerEmbedder;
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig};

/// File name of the speaker model inside the models directory.
pub const MODEL_FILE_NAME: &str = "resnet34_int8.onnx";
/// Official download URL of the WeSpeaker ResNet34 INT8 model published by polyvoice.
pub const MODEL_URL: &str =
    "https://github.com/ekhodzitsky/polyvoice/releases/download/models-int8-v2/resnet34_int8.onnx";
/// Lowercase hex SHA-256 of [`MODEL_URL`].
pub const MODEL_SHA256: &str = "24b58559fefb2af624a5d371c43ebae891a9a8ca363b2f9e7c31fd8e440a36b3";
/// Download size shown to the user.
pub const MODEL_DISPLAY_SIZE_MB: &str = "6.5 MB";

const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// The real model is 6.45 MiB; anything far larger is an error page or a wrong file.
const MAX_MODEL_BYTES: u64 = 20 * 1024 * 1024;

/// [`SpeakerEmbedder`] backed by polyvoice's native ResNet34 (256-d embeddings).
pub struct PolyVoiceEmbedder {
    models_dir: PathBuf,
    url: String,
    expected_sha256: String,
    net: OnceLock<ResNet34Native>,
    init_lock: Mutex<()>,
}

impl PolyVoiceEmbedder {
    /// Creates an embedder that keeps the model in `models_dir`, downloading it from
    /// [`MODEL_URL`] on first use.
    pub fn new(models_dir: PathBuf) -> Self {
        Self::with_source(models_dir, MODEL_URL.to_string(), MODEL_SHA256.to_string())
    }

    /// Creates an embedder that downloads the model from `url` and accepts it only when
    /// its SHA-256 equals `expected_sha256` (hex).
    pub fn with_source(models_dir: PathBuf, url: String, expected_sha256: String) -> Self {
        Self {
            models_dir,
            url,
            expected_sha256,
            net: OnceLock::new(),
            init_lock: Mutex::new(()),
        }
    }

    /// Path of the model file: `models_dir/resnet34_int8.onnx`.
    pub fn model_path(&self) -> PathBuf {
        self.models_dir.join(MODEL_FILE_NAME)
    }

    fn net(&self) -> Result<&ResNet34Native, String> {
        if let Some(net) = self.net.get() {
            return Ok(net);
        }
        let _guard = self
            .init_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(net) = self.net.get() {
            return Ok(net);
        }
        let path = self.model_path();
        if !path.is_file() {
            log::info!("downloading speaker model from {}", self.url);
            download_and_verify(&self.url, &self.expected_sha256, &path)?;
        }
        let net = ResNet34Native::from_onnx_path(&path)
            .map_err(|e| format!("cannot load speaker model: {e}"))?;
        Ok(self.net.get_or_init(|| net))
    }
}

impl SpeakerEmbedder for PolyVoiceEmbedder {
    fn warm_up(&self) -> Result<(), String> {
        self.net().map(|_| ())
    }

    fn is_model_cached(&self) -> bool {
        self.model_path().is_file()
    }

    fn embed(&self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String> {
        let embedding = self
            .net()?
            .embed(pcm_16k_mono)
            .map_err(|e| format!("speaker embedding failed: {e}"))?;
        l2_normalized(embedding)
    }
}

fn l2_normalized(mut v: Vec<f32>) -> Result<Vec<f32>, String> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if !(v.iter().all(|x| x.is_finite()) && norm > 1e-12) {
        return Err("speaker embedding is empty or not a number".to_string());
    }
    v.iter_mut().for_each(|x| *x /= norm);
    Ok(v)
}

/// Downloads `url` to `<path>.part`, and renames it to `path` only when its SHA-256
/// matches `expected_sha256`. On any failure the `.part` file is removed.
fn download_and_verify(url: &str, expected_sha256: &str, path: &Path) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);

    let verified = fetch_to(url, &part).and_then(|digest| {
        if digest.eq_ignore_ascii_case(expected_sha256) {
            Ok(())
        } else {
            Err(format!(
                "speaker model checksum mismatch (expected {expected_sha256}, got {digest})"
            ))
        }
    });
    if let Err(e) = verified {
        let _ = fs::remove_file(&part);
        return Err(e);
    }
    // std::fs::rename replaces an existing destination on Windows and Unix.
    fs::rename(&part, path).map_err(|e| format!("cannot save {}: {e}", path.display()))
}

/// Streams `url` into `part` and returns the lowercase hex SHA-256 of the bytes written.
fn fetch_to(url: &str, part: &Path) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(DOWNLOAD_TIMEOUT))
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into();
    let download_failed = |e: &dyn std::fmt::Display| format!("speaker model download failed: {e}");
    let response = agent.get(url).call().map_err(|e| download_failed(&e))?;
    let mut body = response
        .into_body()
        .into_with_config()
        .limit(MAX_MODEL_BYTES)
        .reader();

    let mut file =
        File::create(part).map_err(|e| format!("cannot write {}: {e}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = body.read(&mut buf).map_err(|e| download_failed(&e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])
            .map_err(|e| format!("cannot write {}: {e}", part.display()))?;
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests;
