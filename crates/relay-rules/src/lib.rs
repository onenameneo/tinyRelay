use chrono::{DateTime, FixedOffset, Timelike, Utc};
use regex::{Regex, RegexBuilder};
use relay_core::{
    is_relay_self_notification, truncate_utf8, AppAllowlistEntry, AppSettings, ChannelConfig,
    DeliveryPayload, NotificationEvent, PayloadPolicy, Rule, RuleConditions, RulePreviewResult,
    TimeWindow,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use uuid::Uuid;

const MAX_TITLE_BYTES: usize = 256;
const MAX_SUBTITLE_BYTES: usize = 256;
const MAX_BODY_BYTES: usize = 2000;

#[derive(Debug, Clone)]
pub struct PlannedDelivery {
    pub delivery_id: String,
    pub channel_id: String,
    pub payload: DeliveryPayload,
}

#[derive(Debug, Clone)]
pub struct EvaluationOutcome {
    pub allowed_by_allowlist: bool,
    pub matched_rule_ids: Vec<String>,
    pub deliveries: Vec<PlannedDelivery>,
    pub block_reason: Option<String>,
}

/// Evaluate a normalized notification event against global allowlist, rules, and enabled channels.
pub fn evaluate_event(
    event: &NotificationEvent,
    allowlist: &[AppAllowlistEntry],
    channels: &[ChannelConfig],
    rules: &[Rule],
    settings: &AppSettings,
) -> EvaluationOutcome {
    if is_relay_self_notification(&event.app_id, &event.app_name) {
        return EvaluationOutcome {
            allowed_by_allowlist: false,
            matched_rule_ids: Vec::new(),
            deliveries: Vec::new(),
            block_reason: Some("ignored Relay self notification to prevent loops".to_string()),
        };
    }

    let is_allowed = allowlist
        .iter()
        .any(|entry| entry.enabled && entry.app_id == event.app_id);
    if !is_allowed {
        return EvaluationOutcome {
            allowed_by_allowlist: false,
            matched_rule_ids: Vec::new(),
            deliveries: Vec::new(),
            block_reason: Some(format!("app '{}' is not in enabled allowlist", event.app_id)),
        };
    }

    let enabled_channels: HashMap<&str, &ChannelConfig> = channels
        .iter()
        .filter(|c| c.enabled)
        .map(|c| (c.id.as_str(), c))
        .collect();

    // Highest priority first; deterministic tie-break by rule ID ascending.
    let mut sorted_rules: Vec<&Rule> = rules.iter().filter(|r| r.enabled).collect();
    sorted_rules.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));

    let mut matched_rule_ids = Vec::new();
    let mut channel_policies: BTreeMap<String, PayloadPolicy> = BTreeMap::new();

    for rule in sorted_rules {
        if !rule_matches_event(rule, event, settings.away_mode_active) {
            continue;
        }
        matched_rule_ids.push(rule.id.clone());
        let clamped_policy = rule.payload_policy.min(settings.max_payload_policy);
        for ch_id in &rule.channel_ids {
            if enabled_channels.contains_key(ch_id.as_str()) {
                // First (highest-priority) rule wins for this channel; never relaxed by lower-priority rules.
                channel_policies.entry(ch_id.clone()).or_insert(clamped_policy);
            }
        }
    }

    if channel_policies.is_empty() {
        let reason = if matched_rule_ids.is_empty() {
            "no enabled rule matched event".to_string()
        } else {
            "matched rules have no enabled target channels".to_string()
        };
        return EvaluationOutcome {
            allowed_by_allowlist: true,
            matched_rule_ids,
            deliveries: Vec::new(),
            block_reason: Some(reason),
        };
    }

    let deliveries = channel_policies
        .into_iter()
        .map(|(channel_id, policy)| {
            let delivery_id = format!("del-{}", Uuid::new_v4());
            let payload = apply_payload_policy(
                event,
                &delivery_id,
                &settings.device_label,
                policy,
                settings.redact_sensitive_patterns,
            );
            PlannedDelivery {
                delivery_id,
                channel_id,
                payload,
            }
        })
        .collect();

    EvaluationOutcome {
        allowed_by_allowlist: true,
        matched_rule_ids,
        deliveries,
        block_reason: None,
    }
}

/// Preview what a specific rule (or full rule set) would produce on a synthetic sample event.
pub fn preview_rule(
    sample_event: &NotificationEvent,
    allowlist: &[AppAllowlistEntry],
    channels: &[ChannelConfig],
    rules: &[Rule],
    settings: &AppSettings,
) -> RulePreviewResult {
    let outcome = evaluate_event(sample_event, allowlist, channels, rules, settings);
    let target_channel_ids: Vec<String> = outcome
        .deliveries
        .iter()
        .map(|d| d.channel_id.clone())
        .collect();
    let preview_payload = outcome.deliveries.first().map(|d| d.payload.clone());
    let effective_policy = if preview_payload
        .as_ref()
        .and_then(|p| p.body.as_ref())
        .is_some()
    {
        settings.max_payload_policy.max(PayloadPolicy::RedactedBody)
    } else {
        PayloadPolicy::TitleOnly
    };

    RulePreviewResult {
        allowed_by_global_allowlist: outcome.allowed_by_allowlist,
        matched_rule_ids: outcome.matched_rule_ids,
        target_channel_ids,
        effective_policy,
        preview_payload,
        block_reason: outcome.block_reason,
    }
}

pub fn rule_matches_event(rule: &Rule, event: &NotificationEvent, away_active: bool) -> bool {
    if !rule.app_ids.is_empty() && !rule.app_ids.iter().any(|id| id == &event.app_id) {
        return false;
    }
    conditions_match(&rule.conditions, event, away_active)
}

fn conditions_match(cond: &RuleConditions, event: &NotificationEvent, away_active: bool) -> bool {
    if cond.require_away && !away_active {
        return false;
    }

    if let Some(expected_title) = &cond.title_equals {
        if event.title != *expected_title {
            return false;
        }
    }

    if !cond.title_contains_any.is_empty() {
        let title_lower = event.title.to_lowercase();
        let any_hit = cond
            .title_contains_any
            .iter()
            .filter(|k| !k.is_empty())
            .any(|k| title_lower.contains(&k.to_lowercase()));
        if !any_hit {
            return false;
        }
    }

    if !cond.body_contains_any.is_empty() {
        let body_lower = event.body.as_deref().unwrap_or("").to_lowercase();
        let any_hit = cond
            .body_contains_any
            .iter()
            .filter(|k| !k.is_empty())
            .any(|k| body_lower.contains(&k.to_lowercase()));
        if !any_hit {
            return false;
        }
    }

    if let Some(pattern) = cond.regex_pattern.as_deref().filter(|p| !p.is_empty()) {
        let Ok(re) = RegexBuilder::new(pattern).size_limit(64 * 1024).build() else {
            return false;
        };
        let body_text = event.body.as_deref().unwrap_or("");
        if !re.is_match(&event.title) && !re.is_match(body_text) {
            return false;
        }
    }

    if let Some(win) = &cond.time_window {
        if !is_within_time_window(event.occurred_at, win) {
            return false;
        }
    }

    true
}

pub fn is_within_time_window(ts: DateTime<Utc>, win: &TimeWindow) -> bool {
    let Some(start_min) = parse_hhmm(&win.start_hhmm) else {
        return false;
    };
    let Some(end_min) = parse_hhmm(&win.end_hhmm) else {
        return false;
    };
    let offset = FixedOffset::east_opt(win.utc_offset_minutes * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
    let local_dt = ts.with_timezone(&offset);
    let now_min = local_dt.hour() * 60 + local_dt.minute();

    if start_min <= end_min {
        now_min >= start_min && now_min <= end_min
    } else {
        // Crosses midnight (e.g. 22:00 -> 06:00)
        now_min >= start_min || now_min <= end_min
    }
}

fn parse_hhmm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.parse().ok()?;
    if hh < 24 && mm < 60 {
        Some(hh * 60 + mm)
    } else {
        None
    }
}

pub fn apply_payload_policy(
    event: &NotificationEvent,
    delivery_id: &str,
    device_label: &str,
    policy: PayloadPolicy,
    redact_sensitive: bool,
) -> DeliveryPayload {
    let raw_title = if redact_sensitive {
        redact_sensitive_text(&event.title)
    } else {
        event.title.clone()
    };
    let title = truncate_utf8(&raw_title, MAX_TITLE_BYTES);

    let (subtitle, body) = match policy {
        PayloadPolicy::TitleOnly => (None, None),
        PayloadPolicy::RedactedBody => {
            let sub = event
                .subtitle
                .as_deref()
                .map(redact_sensitive_text)
                .map(|s| truncate_utf8(&s, MAX_SUBTITLE_BYTES));
            let b = event
                .body
                .as_deref()
                .map(redact_sensitive_text)
                .map(|s| truncate_utf8(&s, MAX_BODY_BYTES));
            (sub, b)
        }
        PayloadPolicy::FullBody => {
            let sub = event.subtitle.as_deref().map(|s| {
                let text = if redact_sensitive {
                    redact_sensitive_text(s)
                } else {
                    s.to_string()
                };
                truncate_utf8(&text, MAX_SUBTITLE_BYTES)
            });
            let b = event.body.as_deref().map(|s| {
                let text = if redact_sensitive {
                    redact_sensitive_text(s)
                } else {
                    s.to_string()
                };
                truncate_utf8(&text, MAX_BODY_BYTES)
            });
            (sub, b)
        }
    };

    DeliveryPayload {
        schema_version: 1,
        event_id: event.event_id.clone(),
        delivery_id: delivery_id.to_string(),
        platform: event.platform,
        device_label: device_label.to_string(),
        app_id: event.app_id.clone(),
        app_name: event.app_name.clone(),
        title,
        subtitle,
        body,
        occurred_at: event.occurred_at,
    }
}

/// Best-effort redaction of common secret/token/OTP patterns.
/// Never promises catching every secret; combined with default `TitleOnly` & allowlist.
pub fn redact_sensitive_text(input: &str) -> String {
    static PATTERNS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let patterns = PATTERNS.get_or_init(|| {
        vec![
            (
                Regex::new(r"(?i)\b(bearer\s+)[a-z0-9._\-+/=]{8,}").unwrap(),
                "${1}[REDACTED]",
            ),
            (
                Regex::new(r"\b(?:sk|pk|ghp|gho|xoxb|xoxp|AKIA)[-_A-Za-z0-9]{10,}\b").unwrap(),
                "[REDACTED_TOKEN]",
            ),
            (
                Regex::new(r"(?i)(?:验证码|校验码|动态码|otp|code|pin)\s*[:：是为]?\s*\b\d{4,8}\b")
                    .unwrap(),
                "[REDACTED_OTP]",
            ),
            (
                Regex::new(r"(?i)([?&](?:key|token|secret|password|auth)=)[^&\s]+").unwrap(),
                "${1}[REDACTED]",
            ),
        ]
    });

    let mut out = input.to_string();
    for (re, repl) in patterns {
        out = re.replace_all(&out, *repl).into_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use relay_core::{Platform, ProviderKind};

    fn sample_event(app_id: &str, title: &str, body: Option<&str>) -> NotificationEvent {
        let ts = Utc.with_ymd_and_hms(2026, 12, 3, 15, 30, 0).unwrap();
        NotificationEvent {
            schema_version: 1,
            event_id: "ev-1".to_string(),
            platform: Platform::Macos,
            device_id: "dev-1".to_string(),
            source_epoch: "ep-1".to_string(),
            native_id: Some("1".to_string()),
            app_id: app_id.to_string(),
            app_name: "Test App".to_string(),
            title: title.to_string(),
            subtitle: Some("sub".to_string()),
            body: body.map(str::to_string),
            occurred_at: ts,
            observed_at: ts,
        }
    }

    fn channel(id: &str, enabled: bool) -> ChannelConfig {
        ChannelConfig {
            id: id.to_string(),
            provider_kind: ProviderKind::Lark,
            label: id.to_string(),
            enabled,
            credential_ref: format!("cred-{id}"),
            target_host: "open.larksuite.com".to_string(),
            allow_insecure_loopback: false,
            custom_headers: BTreeMap::new(),
            rate_limit_per_min: None,
        }
    }

    #[test]
    fn empty_allowlist_denies_all_events() {
        let ev = sample_event("com.example.agent", "Build ok", Some("done"));
        let out = evaluate_event(&ev, &[], &[channel("ch-1", true)], &[], &AppSettings::default());
        assert!(!out.allowed_by_allowlist);
        assert!(out.deliveries.is_empty());
    }

    #[test]
    fn priority_dedup_and_global_policy_cap_apply() {
        let ev = sample_event(
            "com.example.agent",
            "任务完成",
            Some("验证码: 123456 token sk-abcdefghijklmno"),
        );
        let allowlist = vec![AppAllowlistEntry {
            app_id: "com.example.agent".to_string(),
            platform: Platform::Macos,
            display_name: "Agent".to_string(),
            enabled: true,
            updated_at: Utc::now(),
        }];
        let rules = vec![
            Rule {
                id: "r-low".to_string(),
                name: "Low".to_string(),
                enabled: true,
                priority: 10,
                app_ids: vec!["com.example.agent".to_string()],
                conditions: RuleConditions::default(),
                channel_ids: vec!["ch-1".to_string(), "ch-2".to_string()],
                payload_policy: PayloadPolicy::FullBody,
            },
            Rule {
                id: "r-high".to_string(),
                name: "High".to_string(),
                enabled: true,
                priority: 100,
                app_ids: vec!["com.example.agent".to_string()],
                conditions: RuleConditions {
                    title_contains_any: vec!["完成".to_string()],
                    ..Default::default()
                },
                channel_ids: vec!["ch-1".to_string()],
                payload_policy: PayloadPolicy::TitleOnly,
            },
        ];

        let settings = AppSettings {
            max_payload_policy: PayloadPolicy::RedactedBody,
            ..Default::default()
        };

        let out = evaluate_event(
            &ev,
            &allowlist,
            &[channel("ch-1", true), channel("ch-2", true)],
            &rules,
            &settings,
        );
        assert_eq!(out.deliveries.len(), 2);
        // ch-1 governed by high priority TitleOnly
        let d1 = out.deliveries.iter().find(|d| d.channel_id == "ch-1").unwrap();
        assert_eq!(d1.payload.body, None);
        // ch-2 governed by low priority FullBody, clamped to RedactedBody
        let d2 = out.deliveries.iter().find(|d| d.channel_id == "ch-2").unwrap();
        let body2 = d2.payload.body.as_deref().unwrap();
        assert!(!body2.contains("123456"));
        assert!(!body2.contains("sk-abcdefghijklmno"));
    }

    #[test]
    fn time_window_crosses_midnight_and_away_gate_blocks_when_false() {
        let ts_23_30 = Utc.with_ymd_and_hms(2026, 12, 3, 23, 30, 0).unwrap();
        let ts_05_30 = Utc.with_ymd_and_hms(2026, 12, 3, 5, 30, 0).unwrap();
        let ts_12_00 = Utc.with_ymd_and_hms(2026, 12, 3, 12, 0, 0).unwrap();
        let win = TimeWindow {
            start_hhmm: "22:00".to_string(),
            end_hhmm: "06:00".to_string(),
            utc_offset_minutes: 0,
        };
        assert!(is_within_time_window(ts_23_30, &win));
        assert!(is_within_time_window(ts_05_30, &win));
        assert!(!is_within_time_window(ts_12_00, &win));

        let ev = sample_event("com.example.agent", "Alert", None);
        let rule = Rule {
            id: "r-away".to_string(),
            name: "Away".to_string(),
            enabled: true,
            priority: 1,
            app_ids: vec![],
            conditions: RuleConditions {
                require_away: true,
                ..Default::default()
            },
            channel_ids: vec!["ch-1".to_string()],
            payload_policy: PayloadPolicy::TitleOnly,
        };
        assert!(!rule_matches_event(&rule, &ev, false));
        assert!(rule_matches_event(&rule, &ev, true));
    }
}
