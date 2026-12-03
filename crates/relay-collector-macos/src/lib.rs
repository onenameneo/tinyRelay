use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, TimeZone, Utc};
use plist::Value as PlistValue;
use relay_core::{
    build_event_id, content_fingerprint, CollectorBatch, CollectorCursor, CollectorError,
    CollectorHealth, CollectorStatus, EventSink, InstalledApp, NotificationCollector,
    NotificationEvent, Platform,
};
use rusqlite::{Connection, OpenFlags};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Seconds between Unix epoch (1970-01-01) and Apple Cocoa reference date (2001-01-01).
pub const APPLE_REFERENCE_OFFSET_SECS: i64 = 978_307_200;
const DEFAULT_BATCH_LIMIT: usize = 100;
const REQUIRED_RECORD_COLUMNS: &[&str] = &["rec_id", "data", "request_date", "delivered_date"];

#[derive(Debug, Clone)]
pub struct MacosCollectorConfig {
    pub db_path: PathBuf,
    pub device_id: String,
    pub poll_interval: Duration,
    pub initial_cursor: Option<CollectorCursor>,
    pub replay_from_zero_if_no_cursor: bool,
}

impl MacosCollectorConfig {
    pub fn default_for_device(device_id: impl Into<String>) -> Self {
        Self {
            db_path: default_usernoted_db_path(),
            device_id: device_id.into(),
            poll_interval: Duration::from_secs(3),
            initial_cursor: None,
            replay_from_zero_if_no_cursor: false,
        }
    }
}

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_ICON_PNG_BYTES: usize = 512 * 1024;
// Preferred ICNS PNG chunk types: 128px/64px retina first for crisp small tiles and small IPC size.
const PREFERRED_ICNS_TAGS: &[[u8; 4]] = &[
    *b"ic12", *b"ic07", *b"icp6", *b"ic11", *b"ic08", *b"ic13", *b"icp5", *b"ic09", *b"ic14",
    *b"ic10",
];

// shortcut: extracts embedded PNG chunks from .icns (or raw .png) only; skips legacy raw ARGB/JP2 .icns and Assets.car-only bundles. Upgrade to NSWorkspace icon rendering if non-PNG apps need icons.
fn extract_png_from_icns(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 8 || &bytes[..4] != b"icns" {
        return None;
    }
    let mut best: Option<(usize, &[u8])> = None;
    let mut offset = 8usize;
    while offset + 8 <= bytes.len() {
        let tag: [u8; 4] = bytes[offset..offset + 4].try_into().ok()?;
        let size = u32::from_be_bytes(bytes[offset + 4..offset + 8].try_into().ok()?) as usize;
        let Some(end) = offset.checked_add(size) else {
            break;
        };
        if size < 8 || end > bytes.len() {
            break;
        }
        let payload = &bytes[offset + 8..end];
        if payload.starts_with(PNG_MAGIC) && payload.len() <= MAX_ICON_PNG_BYTES {
            let rank = PREFERRED_ICNS_TAGS
                .iter()
                .position(|t| *t == tag)
                .unwrap_or(PREFERRED_ICNS_TAGS.len());
            let is_better = match best {
                None => true,
                Some((best_rank, best_bytes)) => {
                    rank < best_rank || (rank == best_rank && payload.len() < best_bytes.len())
                }
            };
            if is_better {
                best = Some((rank, payload));
            }
        }
        offset = end;
    }
    best.map(|(_, data)| data)
}

fn extract_bundle_icon_data_url(
    bundle_path: &Path,
    dict: &plist::Dictionary,
) -> Option<String> {
    let icon_name = dict
        .get("CFBundleIconFile")
        .or_else(|| dict.get("CFBundleIconName"))
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('/') && !s.contains(".."))?;

    let resources = bundle_path.join("Contents").join("Resources");
    let direct = resources.join(icon_name);
    let icon_path = if direct.is_file() {
        direct
    } else if !icon_name.ends_with(".icns") {
        let with_ext = resources.join(format!("{icon_name}.icns"));
        if with_ext.is_file() {
            with_ext
        } else {
            return None;
        }
    } else {
        return None;
    };

    static ICON_CACHE: OnceLock<Mutex<HashMap<PathBuf, Option<String>>>> = OnceLock::new();
    let cache = ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&icon_path) {
            return cached.clone();
        }
    }

    let bytes = std::fs::read(&icon_path).ok()?;
    let png = if bytes.starts_with(PNG_MAGIC) && bytes.len() <= MAX_ICON_PNG_BYTES {
        Some(bytes.as_slice())
    } else {
        extract_png_from_icns(&bytes)
    };
    let result = png.map(|data| {
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        format!("data:image/png;base64,{encoded}")
    });

    if let Ok(mut guard) = cache.lock() {
        guard.insert(icon_path, result.clone());
    }
    result
}

/// Discover installed macOS `.app` bundles by reading `Contents/Info.plist` (read-only).
pub fn discover_installed_macos_apps() -> Vec<InstalledApp> {
    scan_installed_macos_apps(true)
}

fn scan_installed_macos_apps(include_icons: bool) -> Vec<InstalledApp> {
    let mut dirs = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }

    let mut seen = HashMap::<String, (String, Option<String>)>::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("app") {
                continue;
            }
            let plist_path = path.join("Contents").join("Info.plist");
            let Ok(val) = PlistValue::from_file(&plist_path) else {
                continue;
            };
            let Some(dict) = val.as_dictionary() else {
                continue;
            };
            let Some(bundle_id) = dict
                .get("CFBundleIdentifier")
                .and_then(|v| v.as_string())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let fallback_name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(bundle_id);
            let display_name = dict
                .get("CFBundleDisplayName")
                .or_else(|| dict.get("CFBundleName"))
                .and_then(|v| v.as_string())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_name);
            seen.entry(bundle_id.to_string()).or_insert_with(|| {
                let icon = if include_icons {
                    extract_bundle_icon_data_url(&path, dict)
                } else {
                    None
                };
                (display_name.to_string(), icon)
            });
        }
    }

    let mut apps: Vec<InstalledApp> = seen
        .into_iter()
        .map(|(app_id, (display_name, icon_data_url))| InstalledApp {
            app_id,
            display_name,
            platform: Platform::Macos,
            icon_data_url,
        })
        .collect();
    apps.sort_by(|a, b| {
        a.display_name
            .to_lowercase()
            .cmp(&b.display_name.to_lowercase())
            .then_with(|| a.app_id.cmp(&b.app_id))
    });
    apps
}

fn resolve_display_name(app_id: &str) -> String {
    static CACHE: OnceLock<HashMap<String, String>> = OnceLock::new();
    let map = CACHE.get_or_init(|| {
        scan_installed_macos_apps(false)
            .into_iter()
            .map(|a| (a.app_id, a.display_name))
            .collect()
    });
    map.get(app_id)
        .cloned()
        .unwrap_or_else(|| app_id.to_string())
}

pub fn default_usernoted_db_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    home.join("Library")
        .join("Group Containers")
        .join("group.com.apple.usernoted")
        .join("db2")
        .join("db")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPlistNotification {
    pub app_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub body: Option<String>,
}

/// Parse an Apple `usernoted` `record.data` binary plist blob safely.
pub fn parse_usernoted_plist(data: &[u8]) -> Result<ParsedPlistNotification, CollectorError> {
    let value = PlistValue::from_reader(Cursor::new(data))
        .map_err(|e| CollectorError::ParseError(format!("invalid binary plist: {e}")))?;
    let dict = value
        .as_dictionary()
        .ok_or_else(|| CollectorError::ParseError("plist root is not a dictionary".to_string()))?;

    let app_id = dict
        .get("app")
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("unknown.app")
        .to_string();

    let req_dict = dict.get("req").and_then(|v| v.as_dictionary());
    let title = req_dict
        .and_then(|r| r.get("titl"))
        .and_then(|v| v.as_string())
        .unwrap_or("")
        .to_string();
    let subtitle = req_dict
        .and_then(|r| r.get("subt"))
        .and_then(|v| v.as_string())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let body = req_dict
        .and_then(|r| r.get("body"))
        .and_then(|v| v.as_string())
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(ParsedPlistNotification {
        app_id,
        title,
        subtitle,
        body,
    })
}

/// Convert Apple CFAbsoluteTime (seconds since 2001-01-01) to UTC DateTime.
pub fn apple_timestamp_to_utc(apple_secs: Option<f64>, fallback: DateTime<Utc>) -> DateTime<Utc> {
    let Some(secs) = apple_secs else {
        return fallback;
    };
    if !secs.is_finite() {
        return fallback;
    }
    let unix_secs_f = secs + APPLE_REFERENCE_OFFSET_SECS as f64;
    let whole_secs = unix_secs_f.floor() as i64;
    let nanos = ((unix_secs_f - whole_secs as f64) * 1_000_000_000.0).clamp(0.0, 999_999_999.0)
        as u32;
    Utc.timestamp_opt(whole_secs, nanos)
        .single()
        .unwrap_or(fallback)
}

pub struct MacosCollector {
    config: MacosCollectorConfig,
}

impl MacosCollector {
    pub fn new(config: MacosCollectorConfig) -> Self {
        Self { config }
    }

    fn open_readonly(&self) -> Result<Connection, CollectorError> {
        let path = &self.config.db_path;
        if !path.exists() {
            // Distinguish missing DB vs unreadable parent directory if possible.
            if let Err(err) = std::fs::metadata(path) {
                if err.kind() == std::io::ErrorKind::PermissionDenied {
                    return Err(CollectorError::PermissionDenied(
                        "Full Disk Access required to inspect macOS notification database"
                            .to_string(),
                    ));
                }
            }
            return Err(CollectorError::Unavailable(format!(
                "notification database not found at {}",
                path.display()
            )));
        }

        // Probe read permission on file before SQLite open so EACCES maps cleanly.
        if let Err(err) = std::fs::File::open(path) {
            if err.kind() == std::io::ErrorKind::PermissionDenied {
                return Err(CollectorError::PermissionDenied(
                    "Full Disk Access required to read macOS notification database".to_string(),
                ));
            }
            return Err(CollectorError::Unavailable(format!(
                "cannot open notification database: {err}"
            )));
        }

        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(map_sqlite_open_error)?;
        let _ = conn.busy_timeout(Duration::from_millis(1500));
        verify_record_schema(&conn)?;
        Ok(conn)
    }

    /// Initialize cursor baseline at current MAX(rec_id) if no prior cursor exists,
    /// or return the existing cursor. Prevents historical flooding on first launch.
    pub fn ensure_cursor(&self, existing: Option<CollectorCursor>) -> Result<CollectorCursor, CollectorError> {
        if let Some(c) = existing {
            return Ok(c);
        }
        let conn = self.open_readonly()?;
        let max_id = if self.config.replay_from_zero_if_no_cursor {
            0
        } else {
            query_max_rec_id(&conn)?
        };
        Ok(CollectorCursor {
            collector_id: "macos-usernoted".to_string(),
            source_epoch: format!("macos-{}", Uuid::new_v4()),
            last_rec_id: Some(max_id),
            last_delivered_at_unix_ms: None,
            updated_at: Utc::now(),
        })
    }

    /// Poll one bounded batch using `cursor`. Returns updated cursor only when new events
    /// or an epoch reset occurred; caller must advance cursor only after persistent sink ack.
    pub fn poll_once(&self, cursor: &CollectorCursor) -> Result<CollectorBatch, CollectorError> {
        let conn = self.open_readonly()?;
        let max_rec_id = query_max_rec_id(&conn)?;
        let mut active_cursor = cursor.clone();
        let mut current_rec_id = active_cursor.last_rec_id.unwrap_or(0);

        if max_rec_id < current_rec_id {
            // Database was recreated or rec_id wrapped/reset; start a new source epoch.
            active_cursor.source_epoch = format!("macos-{}", Uuid::new_v4());
            current_rec_id = 0;
        }

        let mut stmt = conn
            .prepare(
                "SELECT rec_id, data, request_date, delivered_date
                 FROM record
                 WHERE rec_id > ?1
                 ORDER BY rec_id ASC
                 LIMIT ?2",
            )
            .map_err(|e| CollectorError::Unavailable(format!("prepare poll failed: {e}")))?;

        let rows = stmt
            .query_map(rusqlite::params![current_rec_id, DEFAULT_BATCH_LIMIT as i64], |row| {
                let rec_id: i64 = row.get(0)?;
                let data: Vec<u8> = row.get(1)?;
                let request_date: Option<f64> = row.get(2)?;
                let delivered_date: Option<f64> = row.get(3)?;
                Ok((rec_id, data, request_date, delivered_date))
            })
            .map_err(|e| CollectorError::Unavailable(format!("query poll failed: {e}")))?;

        let observed_at = Utc::now();
        let mut events = Vec::new();
        let mut highest_rec_id = current_rec_id;
        let mut last_delivered_ms = active_cursor.last_delivered_at_unix_ms;

        for row_res in rows {
            let (rec_id, data, request_date, delivered_date) =
                row_res.map_err(|e| CollectorError::ParseError(format!("row read error: {e}")))?;
            highest_rec_id = highest_rec_id.max(rec_id);

            let parsed = match parse_usernoted_plist(&data) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let occurred_at = apple_timestamp_to_utc(delivered_date.or(request_date), observed_at);
            let occurred_ms = occurred_at.timestamp_millis();
            last_delivered_ms = Some(occurred_ms);

            let native_id = rec_id.to_string();
            let fp = content_fingerprint(
                &parsed.title,
                parsed.subtitle.as_deref(),
                parsed.body.as_deref(),
            );
            let event_id = build_event_id(
                Platform::Macos,
                &self.config.device_id,
                &active_cursor.source_epoch,
                Some(&native_id),
                occurred_ms,
                &fp,
            );

            events.push(NotificationEvent {
                schema_version: 1,
                event_id,
                platform: Platform::Macos,
                device_id: self.config.device_id.clone(),
                source_epoch: active_cursor.source_epoch.clone(),
                native_id: Some(native_id),
                app_name: resolve_display_name(&parsed.app_id),
                app_id: parsed.app_id,
                title: parsed.title,
                subtitle: parsed.subtitle,
                body: parsed.body,
                occurred_at,
                observed_at,
            });
        }

        let next_cursor = if highest_rec_id != cursor.last_rec_id.unwrap_or(0)
            || active_cursor.source_epoch != cursor.source_epoch
        {
            Some(CollectorCursor {
                collector_id: active_cursor.collector_id,
                source_epoch: active_cursor.source_epoch,
                last_rec_id: Some(highest_rec_id),
                last_delivered_at_unix_ms: last_delivered_ms,
                updated_at: observed_at,
            })
        } else {
            None
        };

        Ok(CollectorBatch {
            events,
            next_cursor,
        })
    }
}

#[async_trait]
impl NotificationCollector for MacosCollector {
    async fn health(&self) -> Result<CollectorHealth, CollectorError> {
        let os_version = read_macos_version();
        let collector_version = env!("CARGO_PKG_VERSION").to_string();
        match self.open_readonly() {
            Ok(_) => Ok(CollectorHealth {
                platform: Platform::Macos,
                collector_version,
                status: CollectorStatus::Ready,
                os_version,
                desktop_env: Some("Aqua".to_string()),
                detail: format!(
                    "Read-only access verified for {}",
                    describe_db_path(&self.config.db_path)
                ),
                guidance: None,
            }),
            Err(CollectorError::PermissionDenied(msg)) => Ok(CollectorHealth {
                platform: Platform::Macos,
                collector_version,
                status: CollectorStatus::PermissionDenied,
                os_version,
                desktop_env: Some("Aqua".to_string()),
                detail: msg,
                guidance: Some(
                    "Grant Full Disk Access to Relay in System Settings -> Privacy & Security -> Full Disk Access."
                        .to_string(),
                ),
            }),
            Err(CollectorError::Unsupported(msg)) => Ok(CollectorHealth {
                platform: Platform::Macos,
                collector_version,
                status: CollectorStatus::Unsupported,
                os_version,
                desktop_env: Some("Aqua".to_string()),
                detail: msg,
                guidance: Some(
                    "Apple usernoted database schema differs from expected record table."
                        .to_string(),
                ),
            }),
            Err(err) => Ok(CollectorHealth {
                platform: Platform::Macos,
                collector_version,
                status: CollectorStatus::Unavailable,
                os_version,
                desktop_env: Some("Aqua".to_string()),
                detail: err.to_string(),
                guidance: None,
            }),
        }
    }

    async fn start(
        &self,
        sink: Arc<dyn EventSink>,
        cancel: CancellationToken,
    ) -> Result<(), CollectorError> {
        let mut cursor = self.ensure_cursor(self.config.initial_cursor.clone())?;
        let mut interval = tokio::time::interval(self.config.poll_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = interval.tick() => {
                    let batch = self.poll_once(&cursor)?;
                    let next_cursor = batch.next_cursor.clone();
                    if !batch.events.is_empty() || next_cursor.is_some() {
                        sink.emit_batch(batch).await?;
                        if let Some(nc) = next_cursor {
                            cursor = nc;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn describe_db_path(path: &Path) -> String {
    if path == default_usernoted_db_path() {
        "~/Library/Group Containers/group.com.apple.usernoted/db2/db".to_string()
    } else {
        path.display().to_string()
    }
}

fn verify_record_schema(conn: &Connection) -> Result<(), CollectorError> {
    let table_exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='record')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| CollectorError::Unsupported(format!("schema check failed: {e}")))?;
    if !table_exists {
        return Err(CollectorError::Unsupported(
            "missing 'record' table in notification database".to_string(),
        ));
    }

    let mut stmt = conn
        .prepare("PRAGMA table_info(record)")
        .map_err(|e| CollectorError::Unsupported(format!("PRAGMA table_info failed: {e}")))?;
    let cols: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| CollectorError::Unsupported(format!("read columns failed: {e}")))?
        .filter_map(Result::ok)
        .collect();

    for required in REQUIRED_RECORD_COLUMNS {
        if !cols.contains(*required) {
            return Err(CollectorError::Unsupported(format!(
                "missing required column '{required}' in record table"
            )));
        }
    }
    Ok(())
}

fn query_max_rec_id(conn: &Connection) -> Result<i64, CollectorError> {
    conn.query_row("SELECT COALESCE(MAX(rec_id), 0) FROM record", [], |row| {
        row.get(0)
    })
    .map_err(|e| CollectorError::Unavailable(format!("failed to read MAX(rec_id): {e}")))
}

fn map_sqlite_open_error(err: rusqlite::Error) -> CollectorError {
    let msg = err.to_string();
    if msg.contains("authorization") || msg.contains("permission") || msg.contains("unable to open")
    {
        CollectorError::PermissionDenied(format!("unable to open notification database: {msg}"))
    } else {
        CollectorError::Unavailable(format!("sqlite error: {msg}"))
    }
}

fn read_macos_version() -> String {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .map(|s| format!("macOS {}", s.trim()))
            .unwrap_or_else(|| "macOS (unknown)".to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        "non-macOS host".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plist::Dictionary;
    use std::sync::Mutex;
    use tempfile::TempDir;

    fn make_binary_plist(app: &str, title: &str, subtitle: Option<&str>, body: Option<&str>) -> Vec<u8> {
        let mut req = Dictionary::new();
        req.insert("titl".to_string(), PlistValue::String(title.to_string()));
        if let Some(sub) = subtitle {
            req.insert("subt".to_string(), PlistValue::String(sub.to_string()));
        }
        if let Some(b) = body {
            req.insert("body".to_string(), PlistValue::String(b.to_string()));
        }

        let mut root = Dictionary::new();
        root.insert("app".to_string(), PlistValue::String(app.to_string()));
        root.insert("req".to_string(), PlistValue::Dictionary(req));

        let mut buf = Vec::new();
        PlistValue::Dictionary(root).to_writer_binary(&mut buf).unwrap();
        buf
    }

    fn create_synthetic_db(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE record (
                rec_id INTEGER PRIMARY KEY,
                data BLOB NOT NULL,
                request_date REAL,
                delivered_date REAL
            );",
        )
        .unwrap();
        conn
    }

    fn insert_record(conn: &Connection, rec_id: i64, app: &str, title: &str, subtitle: Option<&str>, body: Option<&str>, apple_ts: f64) {
        let blob = make_binary_plist(app, title, subtitle, body);
        conn.execute(
            "INSERT INTO record (rec_id, data, request_date, delivered_date) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![rec_id, blob, apple_ts, apple_ts + 0.5],
        )
        .unwrap();
    }

    #[test]
    fn parses_binary_plist_with_unicode_quotes_newlines_and_missing_fields() {
        let blob = make_binary_plist(
            "com.example.agent",
            "构建成功 🚀 \"prod\"",
            None,
            Some("line1\nline2"),
        );
        let parsed = parse_usernoted_plist(&blob).unwrap();
        assert_eq!(parsed.app_id, "com.example.agent");
        assert_eq!(parsed.title, "构建成功 🚀 \"prod\"");
        assert_eq!(parsed.subtitle, None);
        assert_eq!(parsed.body.as_deref(), Some("line1\nline2"));
    }

    #[test]
    fn baseline_prevents_history_flood_and_captures_20_new_notifications_without_duplicates() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("db");
        let conn = create_synthetic_db(&db_path);
        // Pre-existing historical notification
        insert_record(&conn, 1, "com.apple.mail", "Old mail", None, Some("ignore me"), 786_000_000.0);

        let mut cfg = MacosCollectorConfig::default_for_device("test-mac");
        cfg.db_path = db_path.clone();
        let collector = MacosCollector::new(cfg);

        let mut cursor = collector.ensure_cursor(None).unwrap();
        assert_eq!(cursor.last_rec_id, Some(1));

        // No new events yet
        let empty = collector.poll_once(&cursor).unwrap();
        assert!(empty.events.is_empty());

        // Insert 20 controlled notifications with special characters
        for i in 2..=21 {
            let title = format!("任务 #{i} 🔔 \"quoted\"");
            let body = if i % 2 == 0 { Some("中文\n换行".to_string()) } else { None };
            insert_record(&conn, i, "com.example.agent", &title, Some("sub"), body.as_deref(), 786_000_100.0 + i as f64);
        }

        let batch = collector.poll_once(&cursor).unwrap();
        assert_eq!(batch.events.len(), 20);
        assert_eq!(batch.events[0].native_id.as_deref(), Some("2"));
        assert_eq!(batch.events[19].native_id.as_deref(), Some("21"));
        assert!(batch.events.iter().all(|e| e.schema_version == 1 && e.platform == Platform::Macos));

        // Verify no duplicate emission on subsequent poll after cursor advance
        cursor = batch.next_cursor.unwrap();
        let second_poll = collector.poll_once(&cursor).unwrap();
        assert!(second_poll.events.is_empty());
    }

    #[test]
    fn detects_database_reset_and_starts_new_source_epoch() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("db");
        let conn = create_synthetic_db(&db_path);
        for i in 1..=10 {
            insert_record(&conn, i, "com.example.agent", "init", None, None, 786_000_000.0);
        }

        let mut cfg = MacosCollectorConfig::default_for_device("test-mac");
        cfg.db_path = db_path.clone();
        let collector = MacosCollector::new(cfg);
        let initial_cursor = collector.ensure_cursor(None).unwrap();
        let old_epoch = initial_cursor.source_epoch.clone();
        assert_eq!(initial_cursor.last_rec_id, Some(10));

        // Simulate OS database rebuild where rec_id restarts at 1
        drop(conn);
        std::fs::remove_file(&db_path).unwrap();
        let new_conn = create_synthetic_db(&db_path);
        insert_record(&new_conn, 1, "com.example.agent", "after reset", None, None, 786_001_000.0);

        let batch = collector.poll_once(&initial_cursor).unwrap();
        assert_eq!(batch.events.len(), 1);
        assert_eq!(batch.events[0].title, "after reset");
        assert_ne!(batch.events[0].source_epoch, old_epoch);
        assert_eq!(batch.next_cursor.unwrap().last_rec_id, Some(1));
    }

    #[test]
    fn detects_schema_mismatch_as_unsupported() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute("CREATE TABLE something_else (id INTEGER)", []).unwrap();

        let mut cfg = MacosCollectorConfig::default_for_device("test-mac");
        cfg.db_path = db_path;
        let collector = MacosCollector::new(cfg);

        let rt = tokio::runtime::Runtime::new().unwrap();
        let health = rt.block_on(collector.health()).unwrap();
        assert_eq!(health.status, CollectorStatus::Unsupported);
    }

    struct CaptureSink {
        events: Mutex<Vec<NotificationEvent>>,
    }

    #[async_trait]
    impl EventSink for CaptureSink {
        async fn emit_batch(&self, batch: CollectorBatch) -> Result<relay_core::SinkAck, CollectorError> {
            let count = batch.events.len();
            self.events.lock().unwrap().extend(batch.events);
            Ok(relay_core::SinkAck {
                received: count,
                enqueued: count,
                deduplicated: 0,
                dropped_by_policy: 0,
            })
        }
    }

    #[tokio::test]
    async fn collector_start_and_clean_cancellation() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join("db");
        let conn = create_synthetic_db(&db_path);
        insert_record(&conn, 1, "com.example.app", "baseline", None, None, 786_000_000.0);

        let mut cfg = MacosCollectorConfig::default_for_device("test-mac");
        cfg.db_path = db_path;
        cfg.poll_interval = Duration::from_millis(20);
        let collector = Arc::new(MacosCollector::new(cfg));
        let sink = Arc::new(CaptureSink {
            events: Mutex::new(Vec::new()),
        });
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();

        let handle = tokio::spawn({
            let collector = collector.clone();
            let sink = sink.clone();
            async move { collector.start(sink, cancel_clone).await }
        });

        tokio::time::sleep(Duration::from_millis(35)).await;
        insert_record(&conn, 2, "com.example.app", "live notification", None, Some("hello"), 786_000_010.0);
        tokio::time::sleep(Duration::from_millis(60)).await;
        cancel.cancel();

        handle.await.unwrap().unwrap();
        let captured = sink.events.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].title, "live notification");
    }

    fn make_icns(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (tag, payload) in chunks {
            body.extend_from_slice(*tag);
            body.extend_from_slice(&((8 + payload.len()) as u32).to_be_bytes());
            body.extend_from_slice(payload);
        }
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(b"icns");
        out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn extracts_preferred_png_chunk_from_icns() {
        let big_png = [PNG_MAGIC.as_slice(), b"big-1024"].concat();
        let crisp_png = [PNG_MAGIC.as_slice(), b"crisp-128"].concat();
        let icns = make_icns(&[
            (b"is32", b"not-a-png"),
            (b"ic10", &big_png),
            (b"ic12", &crisp_png),
        ]);
        assert_eq!(extract_png_from_icns(&icns), Some(crisp_png.as_slice()));
        assert_eq!(extract_png_from_icns(b"not-icns"), None);
        assert_eq!(extract_png_from_icns(&make_icns(&[(b"is32", b"raw")])), None);
    }
}
