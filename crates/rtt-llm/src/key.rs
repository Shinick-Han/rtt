//! API key handling, lookup, and redaction (C-SEC-1, C-SEC-2).
//!
//! All API key access is isolated in this module so keys never appear in `Debug`
//! output, error messages, or logs.

use std::fmt;

use rtt_core::SecretText;

/// Wrapper for an OpenAI-compatible API key whose [`fmt::Debug`] output is always redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey {
    secret: String,
}

impl ApiKey {
    /// Creates an [`ApiKey`] if `raw` is non-empty after trimming whitespace.
    #[must_use]
    pub fn new(raw: impl Into<String>) -> Option<Self> {
        let trimmed = raw.into().trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(Self { secret: trimmed })
        }
    }

    /// Creates an [`ApiKey`] from a validated [`SecretText`].
    #[must_use]
    pub fn from_secret(s: &SecretText) -> ApiKey {
        Self {
            secret: s.expose().to_string(),
        }
    }

    /// Returns the raw key so a `KeyStore` implementation can persist it.
    ///
    /// Use only to hand the key to secure storage; never log, print or format
    /// the returned value (K-2).
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.secret
    }

    /// Returns the last 4 characters, or `"****"` when shorter than 8 characters.
    #[must_use]
    pub fn last4(&self) -> String {
        let chars: Vec<char> = self.secret.chars().collect();
        if chars.len() < 8 {
            "****".to_string()
        } else {
            chars[chars.len() - 4..].iter().collect()
        }
    }

    /// Formats the HTTP `Authorization: Bearer ...` header value.
    pub(crate) fn authorization_header(&self) -> String {
        format!("Bearer {}", self.secret)
    }

    /// Returns the raw secret slice for internal redaction only.
    pub(crate) fn as_secret(&self) -> &str {
        &self.secret
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey([REDACTED])")
    }
}

/// Source from which an [`ApiKey`] is obtained.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum KeySource {
    /// Read `OPENAI_API_KEY` from process environment, falling back to
    /// `HKCU\Environment\OPENAI_API_KEY` on Windows (C-SEC-1).
    #[default]
    System,
    /// Use an explicitly provided API key.
    Static(ApiKey),
    /// Explicitly indicate no API key is configured.
    Missing,
}

impl KeySource {
    /// Resolves the API key according to this source.
    #[must_use]
    pub fn resolve(&self) -> Option<ApiKey> {
        match self {
            Self::System => load_system_key(),
            Self::Static(key) => Some(key.clone()),
            Self::Missing => None,
        }
    }
}

/// Loads `OPENAI_API_KEY` from process environment, then `HKCU\Environment` on Windows.
fn load_system_key() -> Option<ApiKey> {
    if let Ok(val) = std::env::var("OPENAI_API_KEY") {
        if let Some(key) = ApiKey::new(val) {
            return Some(key);
        }
    }
    load_hkcu_environment_key()
}

#[cfg(windows)]
fn load_hkcu_environment_key() -> Option<ApiKey> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = Command::new("reg.exe")
        .args(["query", r"HKCU\Environment", "/v", "OPENAI_API_KEY"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let value = parse_reg_query_value(&stdout, "OPENAI_API_KEY")?;
    ApiKey::new(value)
}

#[cfg(not(windows))]
fn load_hkcu_environment_key() -> Option<ApiKey> {
    None
}

/// Parses `reg.exe query HKCU\Environment /v <name>` output without using `unsafe`.
pub(crate) fn parse_reg_query_value(stdout: &str, value_name: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some(after_name) = strip_prefix_ignore_ascii_case(trimmed, value_name) else {
            continue;
        };
        if !after_name.starts_with(char::is_whitespace) {
            continue;
        }
        let after_ws = after_name.trim_start();
        let after_type = if let Some(rest) = strip_prefix_ignore_ascii_case(after_ws, "REG_SZ") {
            rest
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(after_ws, "REG_EXPAND_SZ") {
            rest
        } else {
            continue;
        };
        if !after_type.starts_with(char::is_whitespace) {
            continue;
        }
        let val = after_type.trim();
        if !val.is_empty() {
            return Some(val.to_string());
        }
    }
    None
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        s.get(prefix.len()..)
    } else {
        None
    }
}

/// Sanitizes an error or log message by removing any occurrence of the API key
/// or bearer authorization value, and optionally truncating to `max_chars`.
pub(crate) fn sanitize_message(
    raw: &str,
    key: Option<&ApiKey>,
    max_chars: Option<usize>,
) -> String {
    let mut cleaned = raw.to_string();

    if let Some(api_key) = key {
        let secret = api_key.as_secret();
        if !secret.is_empty() && cleaned.contains(secret) {
            cleaned = cleaned.replace(secret, "[REDACTED]");
        }
    }

    cleaned = redact_bearer_tokens(&cleaned);

    if let Some(limit) = max_chars {
        if cleaned.chars().count() > limit {
            cleaned = cleaned.chars().take(limit).collect();
        }
    }

    cleaned
}

fn redact_bearer_tokens(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = "bearer ";
    if !lower.contains(needle) {
        return input.to_string();
    }

    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let bytes = input.as_bytes();
    while i < bytes.len() {
        if let Some(rel) = lower[i..].find(needle) {
            let start = i + rel;
            out.push_str(&input[i..start]);
            out.push_str("Bearer [REDACTED]");
            let mut end = start + needle.len();
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_whitespace()
                    || matches!(b, b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}')
                {
                    break;
                }
                end += 1;
            }
            i = end;
        } else {
            out.push_str(&input[i..]);
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_debug_never_exposes_secret() {
        let key = ApiKey::new("sk-test-secret-9999").expect("non-empty key");
        let dbg = format!("{key:?}");
        assert!(!dbg.contains("sk-test-secret-9999"));
        assert_eq!(dbg, "ApiKey([REDACTED])");

        let source = KeySource::Static(key);
        let src_dbg = format!("{source:?}");
        assert!(!src_dbg.contains("sk-test-secret-9999"));
    }

    #[test]
    fn api_key_rejects_empty_and_whitespace() {
        assert_eq!(ApiKey::new(""), None);
        assert_eq!(ApiKey::new("   \t\r\n  "), None);
        let key = ApiKey::new("  sk-trimmed  ").expect("trimmed key");
        assert_eq!(key.as_secret(), "sk-trimmed");
    }

    #[test]
    fn parses_reg_query_sz_and_expand_sz() {
        let sz = "\r\nHKEY_CURRENT_USER\\Environment\r\n    OPENAI_API_KEY    REG_SZ    sk-fake-12345\r\n";
        assert_eq!(
            parse_reg_query_value(sz, "OPENAI_API_KEY").as_deref(),
            Some("sk-fake-12345")
        );

        let exp =
            "HKEY_CURRENT_USER\\Environment\n    OPENAI_API_KEY    REG_EXPAND_SZ    sk-exp-67890\n";
        assert_eq!(
            parse_reg_query_value(exp, "OPENAI_API_KEY").as_deref(),
            Some("sk-exp-67890")
        );

        assert_eq!(
            parse_reg_query_value("ERROR: The system was unable to find", "OPENAI_API_KEY"),
            None
        );
    }

    #[test]
    fn sanitize_redacts_key_bearer_and_truncates() {
        let key = ApiKey::new("sk-my-fake-key-abc").expect("key");
        let msg = "upstream rejected sk-my-fake-key-abc with header Authorization: Bearer sk-other-token, retry later";
        let sanitized = sanitize_message(msg, Some(&key), Some(300));
        assert!(!sanitized.contains("sk-my-fake-key-abc"));
        assert!(!sanitized.contains("sk-other-token"));
        assert!(sanitized.contains("[REDACTED]"));

        let long_korean = "가".repeat(350);
        let truncated = sanitize_message(&long_korean, Some(&key), Some(300));
        assert_eq!(truncated.chars().count(), 300);
    }
}
