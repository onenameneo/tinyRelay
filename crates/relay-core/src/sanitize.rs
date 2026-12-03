use crate::model::Platform;
use sha2::{Digest, Sha256};

const RELAY_SELF_APP_IDS: &[&str] = &["dev.relay.desktop", "com.tinyrelay.desktop", "relay"];

/// Truncate UTF-8 string safely without splitting multi-byte characters.
pub fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = input[..end].to_string();
    out.push('…');
    out
}

/// Compute short content fingerprint used only for bounded dedup, never as privacy protection.
pub fn content_fingerprint(title: &str, subtitle: Option<&str>, body: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(title.as_bytes());
    hasher.update(b"\x00");
    if let Some(sub) = subtitle {
        hasher.update(sub.as_bytes());
    }
    hasher.update(b"\x00");
    if let Some(b) = body {
        hasher.update(b.as_bytes());
    }
    let digest = hasher.finalize();
    hex_prefix(&digest, 8)
}

/// Build deterministic event_id within a collector's source epoch.
pub fn build_event_id(
    platform: Platform,
    device_id: &str,
    source_epoch: &str,
    native_id: Option<&str>,
    occurred_at_ms: i64,
    fingerprint: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(platform.as_str().as_bytes());
    hasher.update(b"|");
    hasher.update(device_id.as_bytes());
    hasher.update(b"|");
    hasher.update(source_epoch.as_bytes());
    hasher.update(b"|");
    hasher.update(native_id.unwrap_or("none").as_bytes());
    hasher.update(b"|");
    hasher.update(occurred_at_ms.to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(fingerprint.as_bytes());
    let digest = hasher.finalize();
    format!("{}-{}", platform.as_str(), hex_prefix(&digest, 16))
}

/// Exclude Relay's own notifications to prevent forwarding loops.
pub fn is_relay_self_notification(app_id: &str, app_name: &str) -> bool {
    let id_lower = app_id.trim().to_ascii_lowercase();
    let name_lower = app_name.trim().to_ascii_lowercase();
    RELAY_SELF_APP_IDS
        .iter()
        .any(|known| id_lower == *known || id_lower.ends_with(&format!(".{known}")))
        || name_lower == "relay"
        || name_lower == "tinyrelay"
}

/// Strip URL query parameters, bearer tokens, webhook keys, and truncate overly long error strings.
pub fn sanitize_error_text(raw: &str) -> String {
    let mut sanitized = String::with_capacity(raw.len().min(256));
    for token in raw.split_whitespace() {
        if !sanitized.is_empty() {
            sanitized.push(' ');
        }
        if let Some(scheme_idx) = token.find("://") {
            let after_scheme = &token[scheme_idx + 3..];
            let host_end = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
            let host_part = &after_scheme[..host_end];
            let clean_host = host_part.rsplit('@').next().unwrap_or(host_part);
            sanitized.push_str(&token[..scheme_idx + 3]);
            sanitized.push_str(clean_host);
            sanitized.push_str("/<redacted>");
        } else if token.to_ascii_lowercase().starts_with("bearer")
            || token.contains("key=")
            || token.contains("token=")
            || token.contains("secret=")
        {
            sanitized.push_str("<redacted-secret>");
        } else {
            sanitized.push_str(token);
        }
        if sanitized.len() >= 240 {
            break;
        }
    }
    truncate_utf8(&sanitized, 240)
}

fn hex_prefix(bytes: &[u8], byte_len: usize) -> String {
    let mut s = String::with_capacity(byte_len * 2);
    for b in bytes.iter().take(byte_len) {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NotificationEvent, PayloadPolicy};
    use chrono::Utc;

    #[test]
    fn event_roundtrip_preserves_unicode_and_fields() {
        let now = Utc::now();
        let ev = NotificationEvent {
            schema_version: 1,
            event_id: build_event_id(Platform::Macos, "dev-1", "epoch-1", Some("42"), 1234, "abcd"),
            platform: Platform::Macos,
            device_id: "dev-1".to_string(),
            source_epoch: "epoch-1".to_string(),
            native_id: Some("42".to_string()),
            app_id: "com.example.agent".to_string(),
            app_name: "Coding Agent".to_string(),
            title: "构建完成 🚀 \"ok\"".to_string(),
            subtitle: Some("sub\nline".to_string()),
            body: Some("12 tests passed".to_string()),
            occurred_at: now,
            observed_at: now,
        };
        let json = serde_json::to_string(&ev).unwrap();
        let decoded: NotificationEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(ev, decoded);
    }

    #[test]
    fn sanitize_error_strips_urls_and_tokens() {
        let err = "POST https://user:pass@qyapi.weixin.qq.com/cgi-bin/webhook/send?key=supersecret failed";
        let clean = sanitize_error_text(err);
        assert!(!clean.contains("supersecret"));
        assert!(!clean.contains("user:pass"));
        assert!(clean.contains("qyapi.weixin.qq.com/<redacted>"));
    }

    #[test]
    fn payload_policy_ordering_enforces_strictness() {
        assert!(PayloadPolicy::TitleOnly < PayloadPolicy::RedactedBody);
        assert!(PayloadPolicy::RedactedBody < PayloadPolicy::FullBody);
    }

    #[test]
    fn self_notification_loop_guard_matches_relay() {
        assert!(is_relay_self_notification("dev.relay.desktop", "Relay"));
        assert!(!is_relay_self_notification("com.apple.mail", "Mail"));
    }
}
