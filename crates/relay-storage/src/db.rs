use crate::crypto::OutboxCipher;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use relay_core::{
    AppAllowlistEntry, AppSettings, ChannelConfig, CollectorCursor, DeliveryHistoryEntry,
    DeliveryPayload, DeliveryStatus, DiscoveredApp, PayloadPolicy, Platform, ProviderKind, Rule,
    RuleConditions, RuntimeStats, StorageError,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

const MIGRATION_V1: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_allowlist (
    app_id TEXT PRIMARY KEY,
    platform TEXT NOT NULL,
    display_name TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS discovered_apps (
    app_id TEXT PRIMARY KEY,
    platform TEXT NOT NULL,
    display_name TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS channels (
    id TEXT PRIMARY KEY,
    provider_kind TEXT NOT NULL,
    label TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    credential_ref TEXT NOT NULL,
    target_host TEXT NOT NULL,
    allow_insecure_loopback INTEGER NOT NULL,
    custom_headers_json TEXT NOT NULL,
    rate_limit_per_min INTEGER
);

CREATE TABLE IF NOT EXISTS rules (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL,
    priority INTEGER NOT NULL,
    app_ids_json TEXT NOT NULL,
    conditions_json TEXT NOT NULL,
    channel_refs_json TEXT NOT NULL,
    payload_policy TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS collector_state (
    collector_id TEXT PRIMARY KEY,
    source_epoch TEXT NOT NULL,
    cursor_json TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS event_dedup (
    event_id TEXT PRIMARY KEY,
    observed_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS deliveries (
    id TEXT PRIMARY KEY,
    event_id TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    status TEXT NOT NULL,
    encrypted_payload BLOB,
    nonce BLOB,
    attempt_count INTEGER NOT NULL,
    next_attempt_at TEXT NOT NULL,
    lease_until TEXT,
    expires_at TEXT NOT NULL,
    sanitized_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(event_id, channel_id)
);

CREATE INDEX IF NOT EXISTS idx_deliveries_due
    ON deliveries(status, next_attempt_at);

CREATE TABLE IF NOT EXISTS delivery_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    delivery_id TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    channel_label TEXT NOT NULL,
    app_id TEXT NOT NULL,
    result TEXT NOT NULL,
    attempts INTEGER NOT NULL,
    timestamp TEXT NOT NULL,
    sanitized_error TEXT
);

CREATE TABLE IF NOT EXISTS app_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    settings_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS daily_counters (
    day TEXT PRIMARY KEY,
    allowed_count INTEGER NOT NULL DEFAULT 0,
    blocked_count INTEGER NOT NULL DEFAULT 0,
    dropped_backpressure INTEGER NOT NULL DEFAULT 0
);
"#;

#[derive(Debug, Clone)]
pub struct DiscoveredAppInput {
    pub app_id: String,
    pub platform: Platform,
    pub display_name: String,
    pub seen_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct EnqueueDelivery {
    pub delivery_id: String,
    pub event_id: String,
    pub channel_id: String,
    pub payload: DeliveryPayload,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct ClaimedDelivery {
    pub delivery_id: String,
    pub event_id: String,
    pub channel_id: String,
    pub attempt_count: u32,
    pub payload: DeliveryPayload,
}

type RawDueDeliveryRow = (String, String, String, u32, Option<Vec<u8>>, Option<Vec<u8>>);

#[derive(Debug, Clone, Default)]
pub struct OutboxCommitOutcome {
    pub enqueued: usize,
    pub deduplicated: usize,
    pub dropped_backpressure: usize,
}

pub struct RelayStorage {
    conn: Mutex<Connection>,
    cipher: OutboxCipher,
}

impl RelayStorage {
    pub fn open(path: impl AsRef<Path>, master_key: [u8; 32]) -> Result<Self, StorageError> {
        if let Some(parent) = path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| StorageError::Database(format!("create db dir failed: {e}")))?;
            }
        }
        let conn = Connection::open(path).map_err(map_db_err)?;
        Self::init_conn(conn, master_key)
    }

    pub fn open_in_memory(master_key: [u8; 32]) -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory().map_err(map_db_err)?;
        Self::init_conn(conn, master_key)
    }

    fn init_conn(conn: Connection, master_key: [u8; 32]) -> Result<Self, StorageError> {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=3000;")
            .map_err(map_db_err)?;
        conn.execute_batch(MIGRATION_V1).map_err(map_db_err)?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![now],
        )
        .map_err(map_db_err)?;

        Ok(Self {
            conn: Mutex::new(conn),
            cipher: OutboxCipher::from_bytes(master_key),
        })
    }

    pub fn load_cursor(&self, collector_id: &str) -> Result<Option<CollectorCursor>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let raw: Option<String> = conn
            .query_row(
                "SELECT cursor_json FROM collector_state WHERE collector_id = ?1",
                params![collector_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_db_err)?;
        raw.map(|s| serde_json::from_str(&s).map_err(map_serde_err))
            .transpose()
    }

    pub fn get_settings(&self) -> Result<AppSettings, StorageError> {
        let conn = self.conn.lock().unwrap();
        let raw: Option<String> = conn
            .query_row("SELECT settings_json FROM app_settings WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(map_db_err)?;
        match raw {
            Some(s) => serde_json::from_str(&s).map_err(map_serde_err),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        let json = serde_json::to_string(settings).map_err(map_serde_err)?;
        conn.execute(
            "INSERT INTO app_settings (id, settings_json) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET settings_json = excluded.settings_json",
            params![json],
        )
        .map_err(map_db_err)?;
        Ok(())
    }

    pub fn list_allowlist(&self) -> Result<Vec<AppAllowlistEntry>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT app_id, platform, display_name, enabled, updated_at
                 FROM app_allowlist ORDER BY display_name ASC",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([], |row| {
                let platform_str: String = row.get(1)?;
                let updated_str: String = row.get(4)?;
                Ok((
                    row.get::<_, String>(0)?,
                    platform_str,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)? != 0,
                    updated_str,
                ))
            })
            .map_err(map_db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (app_id, p_str, display_name, enabled, upd_str) = row.map_err(map_db_err)?;
            out.push(AppAllowlistEntry {
                app_id,
                platform: parse_platform(&p_str),
                display_name,
                enabled,
                updated_at: parse_dt(&upd_str)?,
            });
        }
        Ok(out)
    }

    pub fn set_app_allowed(
        &self,
        app_id: &str,
        platform: Platform,
        display_name: &str,
        enabled: bool,
    ) -> Result<(), StorageError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(map_db_err)?;
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "INSERT INTO app_allowlist (app_id, platform, display_name, enabled, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(app_id) DO UPDATE SET
               platform = excluded.platform,
               display_name = excluded.display_name,
               enabled = excluded.enabled,
               updated_at = excluded.updated_at",
            params![app_id, platform.as_str(), display_name, enabled as i64, now],
        )
        .map_err(map_db_err)?;
        // Ensure manually added apps also appear in discovered_apps list immediately.
        tx.execute(
            "INSERT INTO discovered_apps (app_id, platform, display_name, last_seen_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(app_id) DO UPDATE SET
               display_name = CASE WHEN excluded.display_name != '' THEN excluded.display_name ELSE discovered_apps.display_name END",
            params![app_id, platform.as_str(), display_name, now],
        )
        .map_err(map_db_err)?;
        tx.commit().map_err(map_db_err)?;
        Ok(())
    }

    pub fn list_discovered_apps(&self) -> Result<Vec<DiscoveredApp>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT d.app_id, d.platform, d.display_name, d.last_seen_at,
                        COALESCE(a.enabled, 0)
                 FROM discovered_apps d
                 LEFT JOIN app_allowlist a ON a.app_id = d.app_id
                 ORDER BY d.last_seen_at DESC",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)? != 0,
                ))
            })
            .map_err(map_db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (app_id, p_str, display_name, seen_str, allowed) = row.map_err(map_db_err)?;
            out.push(DiscoveredApp {
                app_id,
                platform: parse_platform(&p_str),
                display_name,
                last_seen_at: parse_dt(&seen_str)?,
                allowed,
            });
        }
        Ok(out)
    }

    pub fn list_channels(&self) -> Result<Vec<ChannelConfig>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id, provider_kind, label, enabled, credential_ref, target_host,
                        allow_insecure_loopback, custom_headers_json, rate_limit_per_min
                 FROM channels ORDER BY label ASC",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)? != 0,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)? != 0,
                    row.get::<_, String>(7)?,
                    row.get::<_, Option<u32>>(8)?,
                ))
            })
            .map_err(map_db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, kind_s, label, enabled, cred_ref, host, allow_http, headers_s, rate) =
                row.map_err(map_db_err)?;
            let provider_kind: ProviderKind =
                serde_json::from_str(&format!("\"{kind_s}\"")).map_err(map_serde_err)?;
            let custom_headers: BTreeMap<String, String> =
                serde_json::from_str(&headers_s).map_err(map_serde_err)?;
            out.push(ChannelConfig {
                id,
                provider_kind,
                label,
                enabled,
                credential_ref: cred_ref,
                target_host: host,
                allow_insecure_loopback: allow_http,
                custom_headers,
                rate_limit_per_min: rate,
            });
        }
        Ok(out)
    }

    pub fn save_channel(&self, channel: &ChannelConfig) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        let kind_s = serde_json::to_string(&channel.provider_kind)
            .map_err(map_serde_err)?
            .trim_matches('"')
            .to_string();
        let headers_json = serde_json::to_string(&channel.custom_headers).map_err(map_serde_err)?;
        conn.execute(
            "INSERT INTO channels (id, provider_kind, label, enabled, credential_ref, target_host,
                                   allow_insecure_loopback, custom_headers_json, rate_limit_per_min)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
               provider_kind = excluded.provider_kind,
               label = excluded.label,
               enabled = excluded.enabled,
               credential_ref = excluded.credential_ref,
               target_host = excluded.target_host,
               allow_insecure_loopback = excluded.allow_insecure_loopback,
               custom_headers_json = excluded.custom_headers_json,
               rate_limit_per_min = excluded.rate_limit_per_min",
            params![
                channel.id,
                kind_s,
                channel.label,
                channel.enabled as i64,
                channel.credential_ref,
                channel.target_host,
                channel.allow_insecure_loopback as i64,
                headers_json,
                channel.rate_limit_per_min,
            ],
        )
        .map_err(map_db_err)?;
        Ok(())
    }

    pub fn set_channel_enabled(&self, channel_id: &str, enabled: bool) -> Result<(), StorageError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(map_db_err)?;
        let changed = tx
            .execute(
                "UPDATE channels SET enabled = ?2 WHERE id = ?1",
                params![channel_id, enabled as i64],
            )
            .map_err(map_db_err)?;
        if changed == 0 {
            return Err(StorageError::NotFound(channel_id.to_string()));
        }
        if !enabled {
            let now = Utc::now().to_rfc3339();
            tx.execute(
                "UPDATE deliveries
                 SET status = 'cancelled', encrypted_payload = NULL, nonce = NULL,
                     sanitized_error = 'channel disabled', updated_at = ?2
                 WHERE channel_id = ?1 AND status IN ('pending', 'retry_wait')",
                params![channel_id, now],
            )
            .map_err(map_db_err)?;
        }
        tx.commit().map_err(map_db_err)?;
        Ok(())
    }

    pub fn delete_channel(&self, channel_id: &str) -> Result<(), StorageError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(map_db_err)?;
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "UPDATE deliveries
             SET status = 'cancelled', encrypted_payload = NULL, nonce = NULL,
                 sanitized_error = 'channel removed', updated_at = ?2
             WHERE channel_id = ?1 AND status IN ('pending', 'retry_wait')",
            params![channel_id, now],
        )
        .map_err(map_db_err)?;
        tx.execute("DELETE FROM channels WHERE id = ?1", params![channel_id])
            .map_err(map_db_err)?;
        tx.commit().map_err(map_db_err)?;
        Ok(())
    }

    pub fn list_rules(&self) -> Result<Vec<Rule>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id, name, enabled, priority, app_ids_json, conditions_json,
                        channel_refs_json, payload_policy
                 FROM rules ORDER BY priority DESC, id ASC",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)? != 0,
                    row.get::<_, i32>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })
            .map_err(map_db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, enabled, priority, apps_s, cond_s, chans_s, pol_s) =
                row.map_err(map_db_err)?;
            let app_ids: Vec<String> = serde_json::from_str(&apps_s).map_err(map_serde_err)?;
            let conditions: RuleConditions = serde_json::from_str(&cond_s).map_err(map_serde_err)?;
            let channel_ids: Vec<String> = serde_json::from_str(&chans_s).map_err(map_serde_err)?;
            let payload_policy: PayloadPolicy =
                serde_json::from_str(&format!("\"{pol_s}\"")).map_err(map_serde_err)?;
            out.push(Rule {
                id,
                name,
                enabled,
                priority,
                app_ids,
                conditions,
                channel_ids,
                payload_policy,
            });
        }
        Ok(out)
    }

    pub fn save_rule(&self, rule: &Rule) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        let apps_json = serde_json::to_string(&rule.app_ids).map_err(map_serde_err)?;
        let cond_json = serde_json::to_string(&rule.conditions).map_err(map_serde_err)?;
        let chans_json = serde_json::to_string(&rule.channel_ids).map_err(map_serde_err)?;
        let pol_s = serde_json::to_string(&rule.payload_policy)
            .map_err(map_serde_err)?
            .trim_matches('"')
            .to_string();
        conn.execute(
            "INSERT INTO rules (id, name, enabled, priority, app_ids_json, conditions_json,
                                channel_refs_json, payload_policy)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               enabled = excluded.enabled,
               priority = excluded.priority,
               app_ids_json = excluded.app_ids_json,
               conditions_json = excluded.conditions_json,
               channel_refs_json = excluded.channel_refs_json,
               payload_policy = excluded.payload_policy",
            params![
                rule.id,
                rule.name,
                rule.enabled as i64,
                rule.priority,
                apps_json,
                cond_json,
                chans_json,
                pol_s
            ],
        )
        .map_err(map_db_err)?;
        Ok(())
    }

    pub fn set_rule_enabled(&self, rule_id: &str, enabled: bool) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        let changed = conn
            .execute(
                "UPDATE rules SET enabled = ?2 WHERE id = ?1",
                params![rule_id, enabled as i64],
            )
            .map_err(map_db_err)?;
        if changed == 0 {
            return Err(StorageError::NotFound(rule_id.to_string()));
        }
        Ok(())
    }

    pub fn delete_rule(&self, rule_id: &str) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM rules WHERE id = ?1", params![rule_id])
            .map_err(map_db_err)?;
        Ok(())
    }

    /// Atomically commit discovered metadata, event dedup keys, encrypted outbox deliveries,
    /// daily counters, and collector cursor in a single SQLite transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_batch_and_cursor(
        &self,
        cursor: Option<&CollectorCursor>,
        discovered: &[DiscoveredAppInput],
        seen_events: &[(String, DateTime<Utc>, DateTime<Utc>)],
        deliveries: &[EnqueueDelivery],
        allowed_delta: u64,
        blocked_delta: u64,
        max_pending: usize,
    ) -> Result<OutboxCommitOutcome, StorageError> {
        // Encrypt payloads before taking DB lock to minimize lock hold time.
        let mut encrypted_items = Vec::with_capacity(deliveries.len());
        for d in deliveries {
            let (ct, nonce) = self.cipher.encrypt(&d.delivery_id, &d.payload)?;
            encrypted_items.push((d, ct, nonce));
        }

        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(map_db_err)?;
        let now = Utc::now();
        let now_s = now.to_rfc3339();
        let day_s = now.format("%Y-%m-%d").to_string();

        for app in discovered {
            tx.execute(
                "INSERT INTO discovered_apps (app_id, platform, display_name, last_seen_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(app_id) DO UPDATE SET
                   display_name = excluded.display_name,
                   last_seen_at = excluded.last_seen_at",
                params![
                    app.app_id,
                    app.platform.as_str(),
                    app.display_name,
                    app.seen_at.to_rfc3339()
                ],
            )
            .map_err(map_db_err)?;
        }

        let mut fresh_events = std::collections::HashSet::new();
        for (event_id, observed_at, expires_at) in seen_events {
            let changed = tx
                .execute(
                    "INSERT OR IGNORE INTO event_dedup (event_id, observed_at, expires_at)
                     VALUES (?1, ?2, ?3)",
                    params![event_id, observed_at.to_rfc3339(), expires_at.to_rfc3339()],
                )
                .map_err(map_db_err)?;
            if changed > 0 {
                fresh_events.insert(event_id.as_str());
            }
        }

        let active_pending: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM deliveries WHERE status IN ('pending', 'retry_wait', 'sending')",
                [],
                |row| row.get(0),
            )
            .map_err(map_db_err)?;
        let mut remaining_capacity = max_pending.saturating_sub(active_pending.max(0) as usize);
        let mut outcome = OutboxCommitOutcome::default();

        for (item, ct, nonce) in encrypted_items {
            if !fresh_events.contains(item.event_id.as_str()) {
                outcome.deduplicated += 1;
                continue;
            }
            if remaining_capacity == 0 {
                outcome.dropped_backpressure += 1;
                continue;
            }
            let inserted = tx
                .execute(
                    "INSERT OR IGNORE INTO deliveries (
                        id, event_id, channel_id, status, encrypted_payload, nonce,
                        attempt_count, next_attempt_at, lease_until, expires_at,
                        sanitized_error, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, 'pending', ?4, ?5, 0, ?6, NULL, ?7, NULL, ?6, ?6)",
                    params![
                        item.delivery_id,
                        item.event_id,
                        item.channel_id,
                        ct,
                        nonce.as_slice(),
                        now_s,
                        item.expires_at.to_rfc3339()
                    ],
                )
                .map_err(map_db_err)?;
            if inserted > 0 {
                outcome.enqueued += 1;
                remaining_capacity = remaining_capacity.saturating_sub(1);
            } else {
                outcome.deduplicated += 1;
            }
        }

        tx.execute(
            "INSERT INTO daily_counters (day, allowed_count, blocked_count, dropped_backpressure)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(day) DO UPDATE SET
               allowed_count = daily_counters.allowed_count + excluded.allowed_count,
               blocked_count = daily_counters.blocked_count + excluded.blocked_count,
               dropped_backpressure = daily_counters.dropped_backpressure + excluded.dropped_backpressure",
            params![
                day_s,
                allowed_delta as i64,
                blocked_delta as i64,
                outcome.dropped_backpressure as i64
            ],
        )
        .map_err(map_db_err)?;

        if let Some(c) = cursor {
            let cursor_json = serde_json::to_string(c).map_err(map_serde_err)?;
            tx.execute(
                "INSERT INTO collector_state (collector_id, source_epoch, cursor_json, last_seen_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(collector_id) DO UPDATE SET
                   source_epoch = excluded.source_epoch,
                   cursor_json = excluded.cursor_json,
                   last_seen_at = excluded.last_seen_at",
                params![c.collector_id, c.source_epoch, cursor_json, now_s],
            )
            .map_err(map_db_err)?;
        }

        tx.commit().map_err(map_db_err)?;
        Ok(outcome)
    }

    /// Reclaim expired leases, expire TTL-elapsed deliveries, and claim due pending/retry_wait tasks.
    pub fn claim_due_deliveries(
        &self,
        limit: usize,
        lease_secs: i64,
    ) -> Result<Vec<ClaimedDelivery>, StorageError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(map_db_err)?;
        let now = Utc::now();
        let now_s = now.to_rfc3339();
        let lease_until_s = (now + ChronoDuration::seconds(lease_secs)).to_rfc3339();

        // Recover crashed sending leases back to pending.
        tx.execute(
            "UPDATE deliveries
             SET status = 'pending', lease_until = NULL, updated_at = ?1
             WHERE status = 'sending' AND lease_until IS NOT NULL AND lease_until <= ?1",
            params![now_s],
        )
        .map_err(map_db_err)?;

        // Expire TTL-elapsed deliveries and scrub encrypted payloads.
        tx.execute(
            "UPDATE deliveries
             SET status = 'expired', encrypted_payload = NULL, nonce = NULL,
                 sanitized_error = 'ttl expired', updated_at = ?1
             WHERE status IN ('pending', 'retry_wait') AND expires_at <= ?1",
            params![now_s],
        )
        .map_err(map_db_err)?;

        let mut stmt = tx
            .prepare(
                "SELECT id, event_id, channel_id, attempt_count, encrypted_payload, nonce
                 FROM deliveries
                 WHERE status IN ('pending', 'retry_wait') AND next_attempt_at <= ?1
                 ORDER BY next_attempt_at ASC
                 LIMIT ?2",
            )
            .map_err(map_db_err)?;

        let rows: Vec<RawDueDeliveryRow> = stmt
            .query_map(params![now_s, limit as i64], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .map_err(map_db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_db_err)?;
        drop(stmt);

        let mut claimed = Vec::with_capacity(rows.len());
        for (id, event_id, channel_id, attempt_count, ct_opt, nonce_opt) in rows {
            let (Some(ct), Some(nonce)) = (ct_opt, nonce_opt) else {
                tx.execute(
                    "UPDATE deliveries SET status = 'failed', sanitized_error = 'missing payload', updated_at = ?2 WHERE id = ?1",
                    params![id, now_s],
                )
                .map_err(map_db_err)?;
                continue;
            };
            let payload = match self.cipher.decrypt(&id, 1, &ct, &nonce) {
                Ok(p) => p,
                Err(err) => {
                    tx.execute(
                        "UPDATE deliveries
                         SET status = 'failed', encrypted_payload = NULL, nonce = NULL,
                             sanitized_error = ?2, updated_at = ?3
                         WHERE id = ?1",
                        params![id, err.to_string(), now_s],
                    )
                    .map_err(map_db_err)?;
                    continue;
                }
            };

            tx.execute(
                "UPDATE deliveries
                 SET status = 'sending', lease_until = ?2, attempt_count = attempt_count + 1, updated_at = ?3
                 WHERE id = ?1",
                params![id, lease_until_s, now_s],
            )
            .map_err(map_db_err)?;

            claimed.push(ClaimedDelivery {
                delivery_id: id,
                event_id,
                channel_id,
                attempt_count: attempt_count + 1,
                payload,
            });
        }

        tx.commit().map_err(map_db_err)?;
        Ok(claimed)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mark_delivery_result(
        &self,
        delivery_id: &str,
        channel_id: &str,
        channel_label: &str,
        app_id: &str,
        attempts: u32,
        new_status: DeliveryStatus,
        next_attempt_at: Option<DateTime<Utc>>,
        sanitized_error: Option<&str>,
    ) -> Result<(), StorageError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(map_db_err)?;
        let now_s = Utc::now().to_rfc3339();
        let status_s = status_to_str(new_status);
        let is_terminal = matches!(
            new_status,
            DeliveryStatus::Succeeded
                | DeliveryStatus::Failed
                | DeliveryStatus::Cancelled
                | DeliveryStatus::Expired
        );

        if is_terminal {
            // Delete encrypted payload immediately upon terminal status.
            tx.execute(
                "UPDATE deliveries
                 SET status = ?2, lease_until = NULL, encrypted_payload = NULL, nonce = NULL,
                     sanitized_error = ?3, updated_at = ?4
                 WHERE id = ?1",
                params![delivery_id, status_s, sanitized_error, now_s],
            )
            .map_err(map_db_err)?;
            tx.execute(
                "INSERT INTO delivery_history (
                    delivery_id, channel_id, channel_label, app_id, result, attempts, timestamp, sanitized_error
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    delivery_id,
                    channel_id,
                    channel_label,
                    app_id,
                    status_s,
                    attempts,
                    now_s,
                    sanitized_error
                ],
            )
            .map_err(map_db_err)?;
        } else {
            let next_s = next_attempt_at.unwrap_or_else(Utc::now).to_rfc3339();
            tx.execute(
                "UPDATE deliveries
                 SET status = ?2, lease_until = NULL, next_attempt_at = ?3,
                     sanitized_error = ?4, updated_at = ?5
                 WHERE id = ?1",
                params![delivery_id, status_s, next_s, sanitized_error, now_s],
            )
            .map_err(map_db_err)?;
        }

        tx.commit().map_err(map_db_err)?;
        Ok(())
    }

    pub fn cancel_pending_deliveries(&self, reason: &str) -> Result<usize, StorageError> {
        let conn = self.conn.lock().unwrap();
        let now_s = Utc::now().to_rfc3339();
        let changed = conn
            .execute(
                "UPDATE deliveries
                 SET status = 'cancelled', encrypted_payload = NULL, nonce = NULL,
                     sanitized_error = ?1, updated_at = ?2
                 WHERE status IN ('pending', 'retry_wait')",
                params![reason, now_s],
            )
            .map_err(map_db_err)?;
        Ok(changed)
    }

    pub fn list_delivery_history(&self, limit: usize) -> Result<Vec<DeliveryHistoryEntry>, StorageError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT delivery_id, channel_id, channel_label, app_id, result, attempts, timestamp, sanitized_error
                 FROM delivery_history
                 ORDER BY id DESC
                 LIMIT ?1",
            )
            .map_err(map_db_err)?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, u32>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, Option<String>>(7)?,
                ))
            })
            .map_err(map_db_err)?;
        let mut out = Vec::new();
        for row in rows {
            let (delivery_id, channel_id, channel_label, app_id, res_s, attempts, ts_s, err) =
                row.map_err(map_db_err)?;
            out.push(DeliveryHistoryEntry {
                delivery_id,
                channel_id,
                channel_label,
                app_id,
                result: str_to_status(&res_s),
                attempts,
                timestamp: parse_dt(&ts_s)?,
                sanitized_error: err,
            });
        }
        Ok(out)
    }

    pub fn clear_history(&self) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM delivery_history", [])
            .map_err(map_db_err)?;
        Ok(())
    }

    pub fn prune_expired_metadata(&self, history_retention_days: u32) -> Result<(), StorageError> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now();
        let now_s = now.to_rfc3339();
        let cutoff_s = (now - ChronoDuration::days(history_retention_days as i64)).to_rfc3339();
        conn.execute("DELETE FROM event_dedup WHERE expires_at <= ?1", params![now_s])
            .map_err(map_db_err)?;
        conn.execute("DELETE FROM delivery_history WHERE timestamp <= ?1", params![cutoff_s])
            .map_err(map_db_err)?;
        Ok(())
    }

    pub fn runtime_stats(&self) -> Result<RuntimeStats, StorageError> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now();
        let day_s = now.format("%Y-%m-%d").to_string();
        let (allowed, blocked, dropped) = conn
            .query_row(
                "SELECT allowed_count, blocked_count, dropped_backpressure FROM daily_counters WHERE day = ?1",
                params![day_s],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?)),
            )
            .optional()
            .map_err(map_db_err)?
            .unwrap_or((0, 0, 0));

        let day_prefix = format!("{day_s}%");
        let succeeded: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM delivery_history WHERE result = 'succeeded' AND timestamp LIKE ?1",
                params![day_prefix],
                |row| row.get(0),
            )
            .map_err(map_db_err)?;
        let failed: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM delivery_history WHERE result = 'failed' AND timestamp LIKE ?1",
                params![day_prefix],
                |row| row.get(0),
            )
            .map_err(map_db_err)?;
        let pending_outbox: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM deliveries WHERE status IN ('pending', 'retry_wait', 'sending')",
                [],
                |row| row.get(0),
            )
            .map_err(map_db_err)?;

        Ok(RuntimeStats {
            allowed_today: allowed.max(0) as u64,
            blocked_today: blocked.max(0) as u64,
            succeeded_today: succeeded.max(0) as u64,
            failed_today: failed.max(0) as u64,
            dropped_backpressure: dropped.max(0) as u64,
            pending_outbox: pending_outbox.max(0) as u64,
        })
    }
}

fn status_to_str(status: DeliveryStatus) -> &'static str {
    match status {
        DeliveryStatus::Pending => "pending",
        DeliveryStatus::Sending => "sending",
        DeliveryStatus::RetryWait => "retry_wait",
        DeliveryStatus::Succeeded => "succeeded",
        DeliveryStatus::Failed => "failed",
        DeliveryStatus::Cancelled => "cancelled",
        DeliveryStatus::Expired => "expired",
    }
}

fn str_to_status(s: &str) -> DeliveryStatus {
    match s {
        "pending" => DeliveryStatus::Pending,
        "sending" => DeliveryStatus::Sending,
        "retry_wait" => DeliveryStatus::RetryWait,
        "succeeded" => DeliveryStatus::Succeeded,
        "failed" => DeliveryStatus::Failed,
        "cancelled" => DeliveryStatus::Cancelled,
        "expired" => DeliveryStatus::Expired,
        _ => DeliveryStatus::Failed,
    }
}

fn parse_platform(s: &str) -> Platform {
    match s {
        "macos" => Platform::Macos,
        "windows" => Platform::Windows,
        _ => Platform::Linux,
    }
}

fn parse_dt(s: &str) -> Result<DateTime<Utc>, StorageError> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| StorageError::Database(format!("invalid timestamp '{s}': {e}")))
}

fn map_db_err(err: rusqlite::Error) -> StorageError {
    StorageError::Database(err.to_string())
}

fn map_serde_err(err: serde_json::Error) -> StorageError {
    StorageError::Database(format!("json decode error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_payload(event_id: &str, delivery_id: &str) -> DeliveryPayload {
        DeliveryPayload {
            schema_version: 1,
            event_id: event_id.to_string(),
            delivery_id: delivery_id.to_string(),
            platform: Platform::Macos,
            device_label: "TestMac".to_string(),
            app_id: "com.example.agent".to_string(),
            app_name: "Agent".to_string(),
            title: "Task done".to_string(),
            subtitle: None,
            body: Some("Sensitive test body".to_string()),
            occurred_at: Utc::now(),
        }
    }

    #[test]
    fn atomic_commit_dedup_lease_recovery_and_payload_scrubbing() {
        let storage = RelayStorage::open_in_memory([7u8; 32]).unwrap();
        let now = Utc::now();
        let cursor = CollectorCursor {
            collector_id: "macos-usernoted".to_string(),
            source_epoch: "ep-1".to_string(),
            last_rec_id: Some(42),
            last_delivered_at_unix_ms: Some(now.timestamp_millis()),
            updated_at: now,
        };
        let del = EnqueueDelivery {
            delivery_id: "del-1".to_string(),
            event_id: "ev-1".to_string(),
            channel_id: "ch-1".to_string(),
            payload: sample_payload("ev-1", "del-1"),
            expires_at: now + ChronoDuration::hours(24),
        };

        let out = storage
            .commit_batch_and_cursor(
                Some(&cursor),
                &[DiscoveredAppInput {
                    app_id: "com.example.agent".to_string(),
                    platform: Platform::Macos,
                    display_name: "Agent".to_string(),
                    seen_at: now,
                }],
                &[("ev-1".to_string(), now, now + ChronoDuration::hours(24))],
                &[del.clone()],
                1,
                0,
                1000,
            )
            .unwrap();
        assert_eq!(out.enqueued, 1);
        assert_eq!(storage.load_cursor("macos-usernoted").unwrap().unwrap().last_rec_id, Some(42));

        // Duplicate event is ignored
        let dup_out = storage
            .commit_batch_and_cursor(
                None,
                &[],
                &[("ev-1".to_string(), now, now + ChronoDuration::hours(24))],
                &[del],
                0,
                0,
                1000,
            )
            .unwrap();
        assert_eq!(dup_out.enqueued, 0);
        assert_eq!(dup_out.deduplicated, 1);

        // Claim with 0s lease to simulate crash and verify lease recovery
        let claimed = storage.claim_due_deliveries(10, -1).unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].payload.body.as_deref(), Some("Sensitive test body"));

        let reclaimed = storage.claim_due_deliveries(10, 30).unwrap();
        assert_eq!(reclaimed.len(), 1);
        assert_eq!(reclaimed[0].attempt_count, 2);

        // Mark succeeded and verify payload is scrubbed from deliveries table
        storage
            .mark_delivery_result(
                "del-1",
                "ch-1",
                "Lark Dev",
                "com.example.agent",
                2,
                DeliveryStatus::Succeeded,
                None,
                None,
            )
            .unwrap();

        let conn = storage.conn.lock().unwrap();
        let (status, payload_is_null): (String, bool) = conn
            .query_row(
                "SELECT status, encrypted_payload IS NULL FROM deliveries WHERE id = 'del-1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(status, "succeeded");
        assert!(payload_is_null);
    }

    #[test]
    fn enforces_bounded_outbox_backpressure_and_ttl_expiry() {
        let storage = RelayStorage::open_in_memory([9u8; 32]).unwrap();
        let now = Utc::now();
        let del1 = EnqueueDelivery {
            delivery_id: "del-a".to_string(),
            event_id: "ev-a".to_string(),
            channel_id: "ch-1".to_string(),
            payload: sample_payload("ev-a", "del-a"),
            expires_at: now - ChronoDuration::seconds(10),
        };
        let del2 = EnqueueDelivery {
            delivery_id: "del-b".to_string(),
            event_id: "ev-b".to_string(),
            channel_id: "ch-1".to_string(),
            payload: sample_payload("ev-b", "del-b"),
            expires_at: now + ChronoDuration::hours(1),
        };

        let out = storage
            .commit_batch_and_cursor(
                None,
                &[],
                &[
                    ("ev-a".to_string(), now, now + ChronoDuration::hours(1)),
                    ("ev-b".to_string(), now, now + ChronoDuration::hours(1)),
                ],
                &[del1, del2],
                2,
                0,
                1,
            )
            .unwrap();
        assert_eq!(out.enqueued, 1);
        assert_eq!(out.dropped_backpressure, 1);

        // Claiming expires del-a
        let claimed = storage.claim_due_deliveries(10, 30).unwrap();
        assert!(claimed.is_empty());
        assert_eq!(storage.runtime_stats().unwrap().dropped_backpressure, 1);
    }
}
