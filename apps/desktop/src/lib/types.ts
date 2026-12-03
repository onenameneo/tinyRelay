export type Platform = "macos" | "windows" | "linux";
export type CollectorStatus = "ready" | "permission_denied" | "unsupported" | "unavailable";
export type ProviderKind = "lark" | "feishu" | "we_com" | "generic_webhook";
export type PayloadPolicy = "title_only" | "redacted_body" | "full_body";
export type DeliveryStatus =
  | "pending"
  | "sending"
  | "retry_wait"
  | "succeeded"
  | "failed"
  | "cancelled"
  | "expired";

export type AppLanguage = "zh-CN" | "en-US";

export interface CollectorHealth {
  platform: Platform;
  collector_version: string;
  status: CollectorStatus;
  os_version: string;
  desktop_env: string | null;
  detail: string;
  guidance: string | null;
}

export interface RuntimeStats {
  allowed_today: number;
  blocked_today: number;
  succeeded_today: number;
  failed_today: number;
  dropped_backpressure: number;
  pending_outbox: number;
}

export interface RuntimeStatus {
  running: boolean;
  paused: boolean;
  credential_store_available: boolean;
  session_only_mode: boolean;
  collector_health: CollectorHealth;
  stats: RuntimeStats;
}

export interface DiscoveredApp {
  app_id: string;
  platform: Platform;
  display_name: string;
  last_seen_at: string;
  allowed: boolean;
}

export interface InstalledApp {
  app_id: string;
  display_name: string;
  platform: Platform;
  icon_data_url?: string | null;
}

export interface ChannelView {
  id: string;
  provider_kind: ProviderKind;
  label: string;
  enabled: boolean;
  target_host: string;
  allow_insecure_loopback: boolean;
  has_signing_secret: boolean;
  has_auth_header: boolean;
  custom_headers: Record<string, string>;
  rate_limit_per_min: number | null;
}

export interface ChannelSaveInput {
  id?: string | null;
  provider_kind: ProviderKind;
  label: string;
  enabled: boolean;
  webhook_url?: string | null;
  signing_secret?: string | null;
  auth_header_name?: string | null;
  auth_header_value?: string | null;
  allow_insecure_loopback: boolean;
  custom_headers: Record<string, string>;
  rate_limit_per_min?: number | null;
}

export interface TimeWindow {
  start_hhmm: string;
  end_hhmm: string;
  utc_offset_minutes: number;
}

export interface RuleConditions {
  title_contains_any: string[];
  body_contains_any: string[];
  title_equals: string | null;
  regex_pattern: string | null;
  time_window: TimeWindow | null;
  require_away: boolean;
}

export interface Rule {
  id: string;
  name: string;
  enabled: boolean;
  priority: number;
  app_ids: string[];
  conditions: RuleConditions;
  channel_ids: string[];
  payload_policy: PayloadPolicy;
}

export interface DeliveryPayload {
  schema_version: number;
  event_id: string;
  delivery_id: string;
  platform: Platform;
  device_label: string;
  app_id: string;
  app_name: string;
  title: string;
  subtitle: string | null;
  body: string | null;
  occurred_at: string;
}

export interface RulePreviewResult {
  allowed_by_global_allowlist: boolean;
  matched_rule_ids: string[];
  target_channel_ids: string[];
  effective_policy: PayloadPolicy;
  preview_payload: DeliveryPayload | null;
  block_reason: string | null;
}

export interface DeliveryReceipt {
  provider_kind: ProviderKind;
  status_code: number;
  remote_code: string | null;
  accepted_at: string;
}

export interface DeliveryHistoryEntry {
  delivery_id: string;
  channel_id: string;
  channel_label: string;
  app_id: string;
  result: DeliveryStatus;
  attempts: number;
  timestamp: string;
  sanitized_error: string | null;
}

export interface AppSettings {
  device_label: string;
  poll_interval_secs: number;
  max_payload_policy: PayloadPolicy;
  redact_sensitive_patterns: boolean;
  history_retention_days: number;
  outbox_ttl_hours: number;
  max_pending_deliveries: number;
  autostart_enabled: boolean;
  away_mode_active: boolean;
  language: string;
}

export interface DiagnosticItem {
  check: string;
  ok: boolean;
  message: string;
}

export interface DiagnosticReport {
  generated_at: string;
  collector: CollectorHealth;
  items: DiagnosticItem[];
}

export interface SanitizedConfigExport {
  schema_version: number;
  exported_at: string;
  settings: AppSettings;
  allowlist: {
    app_id: string;
    platform: Platform;
    display_name: string;
    enabled: boolean;
    updated_at: string;
  }[];
  channels: ChannelView[];
  rules: Rule[];
}
