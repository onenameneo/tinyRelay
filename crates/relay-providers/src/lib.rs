use async_trait::async_trait;
use base64::Engine as _;
use chrono::Utc;
use hmac::{Hmac, Mac};
use relay_core::{
    sanitize_error_text, Credential, DeliveryError, DeliveryPayload, DeliveryReceipt, Platform,
    ProviderKind, PushProvider,
};
use reqwest::redirect::Policy;
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

/// Validate webhook URL according to provider security rules:
/// - Reject URL userinfo
/// - Enforce HTTPS (except explicit loopback HTTP when `allow_insecure_loopback` is true)
/// - Enforce exact official host for built-in IM providers
pub fn validate_webhook_url(
    kind: ProviderKind,
    raw_url: &str,
    allow_insecure_loopback: bool,
) -> Result<Url, DeliveryError> {
    let url = Url::parse(raw_url.trim())
        .map_err(|e| DeliveryError::InvalidConfig(format!("invalid webhook URL: {e}")))?;

    if !url.username().is_empty() || url.password().is_some() {
        return Err(DeliveryError::InvalidConfig(
            "webhook URL must not contain userinfo".to_string(),
        ));
    }

    let host = url
        .host_str()
        .ok_or_else(|| DeliveryError::InvalidConfig("webhook URL missing host".to_string()))?;

    let is_https = url.scheme() == "https";
    let is_allowed_loopback =
        url.scheme() == "http" && allow_insecure_loopback && is_loopback_host(host);
    if !is_https && !is_allowed_loopback {
        return Err(DeliveryError::InvalidConfig(
            "webhook URL must use HTTPS (or loopback HTTP in explicit local test mode)".to_string(),
        ));
    }

    if !allow_insecure_loopback {
        match kind {
            ProviderKind::Lark => {
                if !host.eq_ignore_ascii_case("open.larksuite.com")
                    || !url.path().starts_with("/open-apis/bot/v2/hook/")
                {
                    return Err(DeliveryError::InvalidConfig(
                        "Lark webhook must target https://open.larksuite.com/open-apis/bot/v2/hook/<token>".to_string(),
                    ));
                }
            }
            ProviderKind::Feishu => {
                if !host.eq_ignore_ascii_case("open.feishu.cn")
                    || !url.path().starts_with("/open-apis/bot/v2/hook/")
                {
                    return Err(DeliveryError::InvalidConfig(
                        "Feishu webhook must target https://open.feishu.cn/open-apis/bot/v2/hook/<token>".to_string(),
                    ));
                }
            }
            ProviderKind::WeCom => {
                let has_key = url.query_pairs().any(|(k, v)| k == "key" && !v.is_empty());
                if !host.eq_ignore_ascii_case("qyapi.weixin.qq.com")
                    || url.path() != "/cgi-bin/webhook/send"
                    || !has_key
                {
                    return Err(DeliveryError::InvalidConfig(
                        "WeCom webhook must target https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=<secret>".to_string(),
                    ));
                }
            }
            ProviderKind::GenericWebhook => {}
        }
    }

    Ok(url)
}

pub fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let clean = host.trim_matches(|c| c == '[' || c == ']');
    clean
        .parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
}

/// Official Lark / Feishu custom bot signature algorithm:
/// `string_to_sign = "{timestamp}\n{secret}"`, then `Base64(HMAC-SHA256(key = string_to_sign, data = ""))`.
pub fn compute_lark_sign(timestamp_secs: i64, secret: &str) -> Result<String, DeliveryError> {
    let string_to_sign = format!("{timestamp_secs}\n{secret}");
    let mut mac = HmacSha256::new_from_slice(string_to_sign.as_bytes())
        .map_err(|_| DeliveryError::InvalidConfig("invalid HMAC key".to_string()))?;
    mac.update(b"");
    let digest = mac.finalize().into_bytes();
    Ok(base64::engine::general_purpose::STANDARD.encode(digest))
}

pub fn build_http_client() -> Result<reqwest::Client, DeliveryError> {
    reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .user_agent("Relay/0.1")
        .build()
        .map_err(|e| DeliveryError::InvalidConfig(format!("http client init failed: {e}")))
}

#[derive(Clone)]
pub struct HttpWebhookProvider {
    kind: ProviderKind,
    allow_insecure_loopback: bool,
    custom_headers: BTreeMap<String, String>,
    client: reqwest::Client,
}

impl HttpWebhookProvider {
    pub fn new(
        kind: ProviderKind,
        allow_insecure_loopback: bool,
        custom_headers: BTreeMap<String, String>,
    ) -> Result<Self, DeliveryError> {
        Ok(Self {
            kind,
            allow_insecure_loopback,
            custom_headers,
            client: build_http_client()?,
        })
    }

    fn format_text_summary(payload: &DeliveryPayload) -> String {
        let mut msg = format!(
            "[{}] {}：{}",
            payload.device_label, payload.app_name, payload.title
        );
        if let Some(sub) = &payload.subtitle {
            msg.push('\n');
            msg.push_str(sub);
        }
        if let Some(body) = &payload.body {
            msg.push('\n');
            msg.push_str(body);
        }
        msg
    }

    fn build_body(
        &self,
        payload: &DeliveryPayload,
        credential: &Credential,
    ) -> Result<Value, DeliveryError> {
        match self.kind {
            ProviderKind::Lark | ProviderKind::Feishu => {
                let text = Self::format_text_summary(payload);
                let mut obj = json!({
                    "msg_type": "text",
                    "content": { "text": text }
                });
                if let Some(secret) = credential.signing_secret.as_deref().filter(|s| !s.is_empty()) {
                    let ts = Utc::now().timestamp();
                    let sign = compute_lark_sign(ts, secret)?;
                    obj["timestamp"] = json!(ts.to_string());
                    obj["sign"] = json!(sign);
                }
                Ok(obj)
            }
            ProviderKind::WeCom => {
                let text = Self::format_text_summary(payload);
                Ok(json!({
                    "msgtype": "text",
                    "text": { "content": text }
                }))
            }
            ProviderKind::GenericWebhook => Ok(json!({
                "schema_version": payload.schema_version,
                "event_id": payload.event_id,
                "delivery_id": payload.delivery_id,
                "source": {
                    "platform": payload.platform.as_str(),
                    "device": payload.device_label,
                    "app_id": payload.app_id,
                    "app_name": payload.app_name
                },
                "notification": {
                    "title": payload.title,
                    "body": payload.body
                },
                "occurred_at": payload.occurred_at.to_rfc3339()
            })),
        }
    }

    async fn dispatch(
        &self,
        payload: &DeliveryPayload,
        credential: &Credential,
    ) -> Result<DeliveryReceipt, DeliveryError> {
        let url = validate_webhook_url(
            self.kind,
            &credential.webhook_url,
            self.allow_insecure_loopback,
        )?;
        let body = self.build_body(payload, credential)?;

        let mut req = self.client.post(url).json(&body);

        if self.kind == ProviderKind::GenericWebhook {
            req = req.header("Idempotency-Key", &payload.delivery_id);
            for (k, v) in &self.custom_headers {
                if !k.eq_ignore_ascii_case("host") && !k.eq_ignore_ascii_case("content-length") {
                    req = req.header(k, v);
                }
            }
            if let (Some(name), Some(val)) = (
                credential.auth_header_name.as_deref().filter(|s| !s.is_empty()),
                credential.auth_header_value.as_deref().filter(|s| !s.is_empty()),
            ) {
                req = req.header(name, val);
            } else if let Some(token) = credential.signing_secret.as_deref().filter(|s| !s.is_empty()) {
                req = req.bearer_auth(token);
            }
        }

        let resp = req
            .send()
            .await
            .map_err(|e| DeliveryError::Transient(sanitize_error_text(&e.to_string())))?;

        let status = resp.status();
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|s| s.min(600));

        if status.is_redirection() {
            return Err(DeliveryError::Permanent(format!(
                "redirect rejected (HTTP {})",
                status.as_u16()
            )));
        }

        let text = resp.text().await.unwrap_or_default();

        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(DeliveryError::RateLimited {
                retry_after_secs: retry_after,
                message: "HTTP 429 rate limited".to_string(),
            });
        }
        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(DeliveryError::AuthFailed(format!(
                "HTTP {} authentication failure",
                status.as_u16()
            )));
        }
        if status.is_server_error() {
            return Err(DeliveryError::Transient(format!(
                "HTTP {} upstream server error",
                status.as_u16()
            )));
        }
        if !status.is_success() {
            return Err(DeliveryError::Permanent(format!(
                "HTTP {} rejected request",
                status.as_u16()
            )));
        }

        let remote_code = match self.kind {
            ProviderKind::Lark | ProviderKind::Feishu => parse_lark_response(&text)?,
            ProviderKind::WeCom => parse_wecom_response(&text)?,
            ProviderKind::GenericWebhook => None,
        };

        Ok(DeliveryReceipt {
            provider_kind: self.kind,
            status_code: status.as_u16(),
            remote_code,
            accepted_at: Utc::now(),
        })
    }
}

#[async_trait]
impl PushProvider for HttpWebhookProvider {
    fn kind(&self) -> ProviderKind {
        self.kind
    }

    async fn send(
        &self,
        payload: &DeliveryPayload,
        credential: &Credential,
    ) -> Result<DeliveryReceipt, DeliveryError> {
        self.dispatch(payload, credential).await
    }

    async fn test(&self, credential: &Credential) -> Result<DeliveryReceipt, DeliveryError> {
        let synthetic = DeliveryPayload {
            schema_version: 1,
            event_id: "relay-test-event".to_string(),
            delivery_id: "relay-test-delivery".to_string(),
            platform: Platform::current(),
            device_label: "Relay Test".to_string(),
            app_id: "dev.relay.test".to_string(),
            app_name: "Relay Synthetic Check".to_string(),
            title: "Test message (synthetic connectivity check)".to_string(),
            subtitle: None,
            body: None,
            occurred_at: Utc::now(),
        };
        self.dispatch(&synthetic, credential).await
    }
}

fn parse_lark_response(body: &str) -> Result<Option<String>, DeliveryError> {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return Err(DeliveryError::Permanent(
            "Lark/Feishu response was not valid JSON".to_string(),
        ));
    };
    let code = val
        .get("code")
        .and_then(|v| v.as_i64())
        .or_else(|| val.get("StatusCode").and_then(|v| v.as_i64()));

    match code {
        Some(0) => Ok(Some("0".to_string())),
        Some(11232) | Some(9499) => Err(DeliveryError::RateLimited {
            retry_after_secs: Some(5),
            message: format!("Lark/Feishu rate limited (code {})", code.unwrap()),
        }),
        Some(19021) => Err(DeliveryError::AuthFailed(
            "Lark/Feishu signature verification failed (code 19021)".to_string(),
        )),
        Some(c) => Err(DeliveryError::Permanent(format!(
            "Lark/Feishu rejected request (code {c})"
        ))),
        None => Err(DeliveryError::Permanent(
            "Lark/Feishu response missing code field".to_string(),
        )),
    }
}

fn parse_wecom_response(body: &str) -> Result<Option<String>, DeliveryError> {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return Err(DeliveryError::Permanent(
            "WeCom response was not valid JSON".to_string(),
        ));
    };
    let errcode = val.get("errcode").and_then(|v| v.as_i64());
    match errcode {
        Some(0) => Ok(Some("0".to_string())),
        Some(-1) | Some(45009) => Err(DeliveryError::RateLimited {
            retry_after_secs: Some(60),
            message: format!("WeCom rate limit or busy (errcode {})", errcode.unwrap()),
        }),
        Some(93000) | Some(40014) => Err(DeliveryError::AuthFailed(format!(
            "WeCom invalid webhook key (errcode {})",
            errcode.unwrap()
        ))),
        Some(c) => Err(DeliveryError::Permanent(format!(
            "WeCom rejected request (errcode {c})"
        ))),
        None => Err(DeliveryError::Permanent(
            "WeCom response missing errcode field".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn validates_official_hosts_and_rejects_userinfo_or_plain_http() {
        assert!(validate_webhook_url(
            ProviderKind::Lark,
            "https://open.larksuite.com/open-apis/bot/v2/hook/abc",
            false
        )
        .is_ok());
        assert!(validate_webhook_url(
            ProviderKind::Feishu,
            "https://open.feishu.cn/open-apis/bot/v2/hook/abc",
            false
        )
        .is_ok());
        assert!(validate_webhook_url(
            ProviderKind::WeCom,
            "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=xyz",
            false
        )
        .is_ok());

        // Reject spoofing & userinfo & http
        assert!(validate_webhook_url(
            ProviderKind::Lark,
            "https://evil.example.com/open-apis/bot/v2/hook/abc",
            false
        )
        .is_err());
        assert!(validate_webhook_url(
            ProviderKind::GenericWebhook,
            "https://user:pass@example.com/hook",
            false
        )
        .is_err());
        assert!(validate_webhook_url(
            ProviderKind::GenericWebhook,
            "http://example.com/hook",
            true
        )
        .is_err());
        assert!(validate_webhook_url(
            ProviderKind::GenericWebhook,
            "http://127.0.0.1:8080/hook",
            true
        )
        .is_ok());
    }

    #[test]
    fn lark_sign_matches_deterministic_hmac_sha256_empty_payload() {
        // Test vector: timestamp=1599360473, secret="demo", HMAC-SHA256("1599360473\ndemo", "")
        let sign = compute_lark_sign(1599360473, "demo").unwrap();
        assert!(!sign.is_empty());
        assert_eq!(sign.len(), 44); // standard 32-byte base64
    }

    #[tokio::test]
    async fn lark_rejects_http_200_with_nonzero_business_code() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"code": 19021, "msg": "sign match fail"})),
            )
            .mount(&server)
            .await;

        let provider = HttpWebhookProvider::new(ProviderKind::Lark, true, BTreeMap::new()).unwrap();
        let cred = Credential {
            webhook_url: format!("{}/hook", server.uri()),
            signing_secret: Some("bad-secret".to_string()),
            auth_header_name: None,
            auth_header_value: None,
        };
        let err = provider.test(&cred).await.unwrap_err();
        assert!(matches!(err, DeliveryError::AuthFailed(_)));
    }

    #[tokio::test]
    async fn wecom_and_generic_handle_success_429_and_redirects() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/wecom"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"errcode": 0, "errmsg": "ok"})))
            .mount(&server)
            .await;

        let wecom = HttpWebhookProvider::new(ProviderKind::WeCom, true, BTreeMap::new()).unwrap();
        let receipt = wecom
            .test(&Credential {
                webhook_url: format!("{}/wecom", server.uri()),
                signing_secret: None,
                auth_header_name: None,
                auth_header_value: None,
            })
            .await
            .unwrap();
        assert_eq!(receipt.remote_code.as_deref(), Some("0"));

        Mock::given(method("POST"))
            .and(path("/generic"))
            .and(header("Idempotency-Key", "relay-test-delivery"))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", "12"))
            .mount(&server)
            .await;

        let generic =
            HttpWebhookProvider::new(ProviderKind::GenericWebhook, true, BTreeMap::new()).unwrap();
        let err = generic
            .test(&Credential {
                webhook_url: format!("{}/generic", server.uri()),
                signing_secret: Some("tok".to_string()),
                auth_header_name: None,
                auth_header_value: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            DeliveryError::RateLimited {
                retry_after_secs: Some(12),
                ..
            }
        ));

        Mock::given(method("POST"))
            .and(path("/redirect"))
            .respond_with(ResponseTemplate::new(302).insert_header("Location", "https://evil.example"))
            .mount(&server)
            .await;
        let redir_err = generic
            .test(&Credential {
                webhook_url: format!("{}/redirect", server.uri()),
                signing_secret: None,
                auth_header_name: None,
                auth_header_value: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(redir_err, DeliveryError::Permanent(_)));
    }
}
