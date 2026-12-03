use async_trait::async_trait;
use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use relay_collector_linux::{LinuxCollector, LinuxCollectorConfig};
use relay_collector_macos::{MacosCollector, MacosCollectorConfig};
use relay_collector_windows::{WindowsCollector, WindowsCollectorConfig};
use relay_core::{
    CollectorBatch, CollectorError, CollectorHealth, EventSink, NotificationCollector,
    NotificationEvent, Platform, SinkAck,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(name = "relay", version, about = "Relay desktop notification gateway CLI")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Diagnose OS collector availability and permissions (never prints secrets or bodies)
    Doctor {
        /// Optional override for macOS notification database path (useful for synthetic fixtures)
        #[arg(long)]
        db: Option<PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Controlled capture of notifications for a single explicitly specified app ID
    Capture {
        /// Target bundle ID / AUMID / desktop-entry to capture
        #[arg(long)]
        app_id: String,
        /// Duration in seconds to listen
        #[arg(long, default_value_t = 60)]
        duration: u64,
        /// Optional override for macOS notification database path (synthetic fixture testing)
        #[arg(long)]
        db: Option<PathBuf>,
        /// Include notification title/body text (metadata-only by default)
        #[arg(long, default_value_t = false)]
        include_body: bool,
        /// On synthetic fixture DBs, start cursor at 0 instead of MAX(rec_id)
        #[arg(long, default_value_t = false)]
        replay_from_zero: bool,
    },
}

#[derive(Serialize)]
struct DoctorReport {
    host_platform: Platform,
    current: CollectorHealth,
    collectors: Vec<CollectorHealth>,
}

#[derive(Serialize)]
struct CaptureLine<'a> {
    schema_version: u16,
    event_id: &'a str,
    platform: Platform,
    source_epoch: &'a str,
    native_id: Option<&'a str>,
    app_id: &'a str,
    app_name: &'a str,
    occurred_at: DateTime<Utc>,
    observed_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<&'a str>,
}

struct CaptureStdoutSink {
    target_app_id: String,
    include_body: bool,
}

#[async_trait]
impl EventSink for CaptureStdoutSink {
    async fn emit_batch(&self, batch: CollectorBatch) -> Result<SinkAck, CollectorError> {
        let received = batch.events.len();
        let mut emitted = 0usize;
        let mut dropped = 0usize;
        for ev in &batch.events {
            if ev.app_id != self.target_app_id {
                dropped += 1;
                continue;
            }
            emit_jsonl_line(ev, self.include_body);
            emitted += 1;
        }
        Ok(SinkAck {
            received,
            enqueued: emitted,
            deduplicated: 0,
            dropped_by_policy: dropped,
        })
    }
}

fn emit_jsonl_line(ev: &NotificationEvent, include_body: bool) {
    let line = CaptureLine {
        schema_version: ev.schema_version,
        event_id: &ev.event_id,
        platform: ev.platform,
        source_epoch: &ev.source_epoch,
        native_id: ev.native_id.as_deref(),
        app_id: &ev.app_id,
        app_name: &ev.app_name,
        occurred_at: ev.occurred_at,
        observed_at: ev.observed_at,
        title: if include_body { Some(&ev.title) } else { None },
        body: if include_body { ev.body.as_deref() } else { None },
    };
    if let Ok(json) = serde_json::to_string(&line) {
        println!("{json}");
    }
}

fn build_current_collector(
    db_override: Option<PathBuf>,
    replay_from_zero: bool,
) -> Arc<dyn NotificationCollector> {
    match Platform::current() {
        Platform::Macos => {
            let mut cfg = MacosCollectorConfig::default_for_device("cli-local");
            if let Some(p) = db_override {
                cfg.db_path = p;
            }
            cfg.replay_from_zero_if_no_cursor = replay_from_zero;
            Arc::new(MacosCollector::new(cfg))
        }
        Platform::Windows => Arc::new(WindowsCollector::new(
            WindowsCollectorConfig::default_for_device("cli-local"),
        )),
        Platform::Linux => Arc::new(LinuxCollector::new(
            LinuxCollectorConfig::default_for_device("cli-local"),
        )),
    }
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    match cli.command {
        Commands::Doctor { db, json } => {
            let mut mac_cfg = MacosCollectorConfig::default_for_device("cli-doctor");
            if let Some(p) = db {
                mac_cfg.db_path = p;
            }
            let mac = MacosCollector::new(mac_cfg);
            let win = WindowsCollector::new(WindowsCollectorConfig::default_for_device("cli-doctor"));
            let lin = LinuxCollector::new(LinuxCollectorConfig::default_for_device("cli-doctor"));

            let collectors = vec![
                mac.health().await.unwrap(),
                win.health().await.unwrap(),
                lin.health().await.unwrap(),
            ];
            let host = Platform::current();
            let current = collectors
                .iter()
                .find(|c| c.platform == host)
                .cloned()
                .expect("current platform collector present");

            let report = DoctorReport {
                host_platform: host,
                current,
                collectors,
            };

            if json {
                println!("{}", serde_json::to_string_pretty(&report).unwrap());
            } else {
                println!("Relay Doctor (host: {})", report.host_platform.as_str());
                for c in &report.collectors {
                    println!(
                        "- [{}] status={:?} os={} detail={}",
                        c.platform.as_str(),
                        c.status,
                        c.os_version,
                        c.detail
                    );
                    if let Some(g) = &c.guidance {
                        println!("  guidance: {g}");
                    }
                }
            }
        }
        Commands::Capture {
            app_id,
            duration,
            db,
            include_body,
            replay_from_zero,
        } => {
            let collector = build_current_collector(db, replay_from_zero);
            let sink = Arc::new(CaptureStdoutSink {
                target_app_id: app_id,
                include_body,
            });
            let cancel = CancellationToken::new();
            let cancel_timer = cancel.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(duration)).await;
                cancel_timer.cancel();
            });
            if let Err(err) = collector.start(sink, cancel).await {
                eprintln!("capture stopped with error: {err}");
                std::process::exit(1);
            }
        }
    }
}
