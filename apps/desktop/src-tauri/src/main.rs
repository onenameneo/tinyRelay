#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use chrono::Utc;
use relay_core::{
    AppSettings, CollectorStatus, DeliveryHistoryEntry, DeliveryReceipt, DiagnosticReport,
    DiscoveredApp, InstalledApp, NotificationEvent, Platform, Rule, RulePreviewResult,
    RuntimeStatus,
};
use relay_runtime::{ChannelSaveInput, ChannelView, RelayRuntime, SanitizedConfigExport};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{CheckMenuItem, MenuBuilder, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};

struct AppState {
    runtime: Arc<RelayRuntime>,
}

struct TrayMenuItems {
    status: MenuItem<tauri::Wry>,
    stats: MenuItem<tauri::Wry>,
    open: MenuItem<tauri::Wry>,
    away: CheckMenuItem<tauri::Wry>,
    pause: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

fn default_db_path() -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(".local").join("share").join("relay").join("relay.db")
}

#[tauri::command]
async fn get_runtime_status(state: State<'_, AppState>) -> Result<RuntimeStatus, String> {
    Ok(state.runtime.get_runtime_status().await)
}

#[tauri::command]
async fn restart_collector(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RuntimeStatus, String> {
    let status = state
        .runtime
        .restart_collector()
        .await
        .map_err(|e| e.to_string())?;
    sync_tray_menu(&app, &state.runtime).await;
    Ok(status)
}

#[tauri::command]
async fn request_collector_permission(state: State<'_, AppState>) -> Result<String, String> {
    let status = state.runtime.get_runtime_status().await;
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles")
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "ms-settings:privacy-notifications"])
            .spawn();
    }
    Ok(status
        .collector_health
        .guidance
        .unwrap_or(status.collector_health.detail))
}

#[tauri::command]
async fn list_discovered_apps(state: State<'_, AppState>) -> Result<Vec<DiscoveredApp>, String> {
    state.runtime.list_discovered_apps().map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_installed_apps(state: State<'_, AppState>) -> Result<Vec<InstalledApp>, String> {
    let runtime = state.runtime.clone();
    tokio::task::spawn_blocking(move || runtime.list_installed_apps())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_app_allowed(
    state: State<'_, AppState>,
    app_id: String,
    platform: Platform,
    display_name: String,
    enabled: bool,
) -> Result<(), String> {
    state
        .runtime
        .set_app_allowed(&app_id, platform, &display_name, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_channels(state: State<'_, AppState>) -> Result<Vec<ChannelView>, String> {
    state.runtime.list_channels().map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_channel(
    state: State<'_, AppState>,
    input: ChannelSaveInput,
) -> Result<ChannelView, String> {
    state.runtime.save_channel(input).map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_channel_enabled(
    state: State<'_, AppState>,
    channel_id: String,
    enabled: bool,
) -> Result<(), String> {
    state
        .runtime
        .set_channel_enabled(&channel_id, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn test_channel(
    state: State<'_, AppState>,
    channel_id: String,
) -> Result<DeliveryReceipt, String> {
    state
        .runtime
        .test_channel(&channel_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_channel(state: State<'_, AppState>, channel_id: String) -> Result<(), String> {
    state
        .runtime
        .delete_channel(&channel_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_rules(state: State<'_, AppState>) -> Result<Vec<Rule>, String> {
    state.runtime.list_rules().map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_rule(state: State<'_, AppState>, rule: Rule) -> Result<(), String> {
    state.runtime.save_rule(&rule).map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_rule_enabled(
    state: State<'_, AppState>,
    rule_id: String,
    enabled: bool,
) -> Result<(), String> {
    state
        .runtime
        .set_rule_enabled(&rule_id, enabled)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_rule(state: State<'_, AppState>, rule_id: String) -> Result<(), String> {
    state.runtime.delete_rule(&rule_id).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
struct SampleEventInput {
    app_id: String,
    app_name: String,
    title: String,
    subtitle: Option<String>,
    body: Option<String>,
}

#[tauri::command]
async fn preview_rule(
    state: State<'_, AppState>,
    sample: SampleEventInput,
) -> Result<RulePreviewResult, String> {
    let now = Utc::now();
    let ev = NotificationEvent {
        schema_version: 1,
        event_id: "preview-event".to_string(),
        platform: Platform::current(),
        device_id: "preview".to_string(),
        source_epoch: "preview".to_string(),
        native_id: None,
        app_id: sample.app_id,
        app_name: sample.app_name,
        title: sample.title,
        subtitle: sample.subtitle,
        body: sample.body,
        occurred_at: now,
        observed_at: now,
    };
    state.runtime.preview_rule(&ev).map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_delivery_history(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<DeliveryHistoryEntry>, String> {
    state
        .runtime
        .list_delivery_history(limit.unwrap_or(200))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_paused(
    app: AppHandle,
    state: State<'_, AppState>,
    paused: bool,
) -> Result<bool, String> {
    let next = state.runtime.set_paused(paused).map_err(|e| e.to_string())?;
    sync_tray_menu(&app, &state.runtime).await;
    Ok(next)
}

#[tauri::command]
async fn get_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    state.runtime.get_settings().map_err(|e| e.to_string())
}

#[tauri::command]
async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<(), String> {
    state
        .runtime
        .update_settings(&settings)
        .map_err(|e| e.to_string())?;
    let _ = state.runtime.restart_collector().await;
    sync_tray_menu(&app, &state.runtime).await;
    Ok(())
}

#[tauri::command]
async fn clear_history(state: State<'_, AppState>) -> Result<(), String> {
    state.runtime.clear_history().map_err(|e| e.to_string())
}

#[tauri::command]
async fn run_diagnostics(state: State<'_, AppState>) -> Result<DiagnosticReport, String> {
    Ok(state.runtime.run_diagnostics().await)
}

#[tauri::command]
async fn export_sanitized_config(
    state: State<'_, AppState>,
) -> Result<SanitizedConfigExport, String> {
    state
        .runtime
        .export_sanitized_config()
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn quit_app(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.runtime.shutdown().await;
    app.exit(0);
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn format_tray_status(status: &RuntimeStatus, is_en: bool) -> (String, String) {
    let state_line = if status.paused {
        if is_en { "◐ Paused" } else { "◐ 已暂停" }
    } else {
        match status.collector_health.status {
            CollectorStatus::Ready => {
                if is_en { "● Running" } else { "● 运行中" }
            }
            CollectorStatus::PermissionDenied => {
                if is_en { "▲ Permission Required" } else { "▲ 需要系统通知权限" }
            }
            CollectorStatus::Unsupported | CollectorStatus::Unavailable => {
                if is_en { "○ Collector Unavailable" } else { "○ 采集器未就绪" }
            }
        }
    };
    let stats_line = if is_en {
        format!(
            "Today: {} sent · {} pending",
            status.stats.succeeded_today, status.stats.pending_outbox
        )
    } else {
        format!(
            "今日送达 {} · 待发 {}",
            status.stats.succeeded_today, status.stats.pending_outbox
        )
    };
    (state_line.to_string(), stats_line)
}

async fn sync_tray_menu(app: &AppHandle, runtime: &RelayRuntime) {
    let Some(items) = app.try_state::<TrayMenuItems>() else {
        return;
    };
    let status = runtime.get_runtime_status().await;
    let settings = runtime.get_settings().unwrap_or_default();
    let is_en = settings.language == "en-US";
    let (status_text, stats_text) = format_tray_status(&status, is_en);

    let _ = items.status.set_text(status_text);
    let _ = items.stats.set_text(stats_text);
    let _ = items
        .open
        .set_text(if is_en { "Open TinyRelay" } else { "打开 TinyRelay" });
    let _ = items
        .away
        .set_text(if is_en { "Away Mode" } else { "离开电脑模式" });
    let _ = items.away.set_checked(settings.away_mode_active);
    let _ = items.pause.set_text(match (is_en, status.paused) {
        (true, true) => "Resume Forwarding",
        (true, false) => "Pause Forwarding",
        (false, true) => "恢复转发",
        (false, false) => "暂停转发",
    });
    let _ = items
        .quit
        .set_text(if is_en { "Quit TinyRelay" } else { "退出 TinyRelay" });
}

fn sanitize_macos_dyld_env() {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;
        let has_dyld = std::env::var_os("DYLD_LIBRARY_PATH").is_some()
            || std::env::var_os("DYLD_FALLBACK_LIBRARY_PATH").is_some();
        if has_dyld && std::env::var_os("RELAY_DYLD_CLEANED").is_none() {
            if let Ok(exe) = std::env::current_exe() {
                let err = std::process::Command::new(exe)
                    .args(std::env::args_os().skip(1))
                    .env_remove("DYLD_LIBRARY_PATH")
                    .env_remove("DYLD_FALLBACK_LIBRARY_PATH")
                    .env("RELAY_DYLD_CLEANED", "1")
                    .exec();
                eprintln!("warning: failed to re-exec without DYLD_LIBRARY_PATH: {err}");
            }
        }
    }
}

fn main() {
    sanitize_macos_dyld_env();
    let runtime = Arc::new(
        RelayRuntime::open(default_db_path()).expect("failed to initialize RelayRuntime storage"),
    );

    let rt_start = runtime.clone();
    tauri::Builder::default()
        .manage(AppState {
            runtime: runtime.clone(),
        })
        .setup(move |app| {
            let init_settings = rt_start.get_settings().unwrap_or_default();
            let is_en = init_settings.language == "en-US";

            let status_item = MenuItem::with_id(
                app,
                "status",
                if is_en { "○ Starting…" } else { "○ 启动中…" },
                false,
                None::<&str>,
            )?;
            let stats_item = MenuItem::with_id(
                app,
                "stats",
                if is_en {
                    "Today: 0 sent · 0 pending"
                } else {
                    "今日送达 0 · 待发 0"
                },
                false,
                None::<&str>,
            )?;
            let open_item = MenuItem::with_id(
                app,
                "open",
                if is_en { "Open TinyRelay" } else { "打开 TinyRelay" },
                true,
                Some("CmdOrCtrl+O"),
            )?;
            let away_item = CheckMenuItem::with_id(
                app,
                "toggle_away",
                if is_en { "Away Mode" } else { "离开电脑模式" },
                true,
                init_settings.away_mode_active,
                None::<&str>,
            )?;
            let pause_item = MenuItem::with_id(
                app,
                "toggle_pause",
                if is_en { "Pause Forwarding" } else { "暂停转发" },
                true,
                None::<&str>,
            )?;
            let quit_item = MenuItem::with_id(
                app,
                "quit",
                if is_en { "Quit TinyRelay" } else { "退出 TinyRelay" },
                true,
                Some("CmdOrCtrl+Q"),
            )?;

            let menu = MenuBuilder::new(app)
                .item(&status_item)
                .item(&stats_item)
                .separator()
                .item(&open_item)
                .separator()
                .item(&away_item)
                .item(&pause_item)
                .separator()
                .item(&quit_item)
                .build()?;

            app.manage(TrayMenuItems {
                status: status_item,
                stats: stats_item,
                open: open_item,
                away: away_item,
                pause: pause_item,
                quit: quit_item,
            });

            let rt_bg = rt_start.clone();
            let app_bg = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let _ = rt_bg.start().await;
                sync_tray_menu(&app_bg, &rt_bg).await;
            });

            let rt_menu = rt_start.clone();
            let rt_click = rt_start.clone();
            #[cfg(target_os = "macos")]
            let tray_icon = tauri::include_image!("icons/tray-template.png");
            #[cfg(not(target_os = "macos"))]
            let tray_icon = app.default_window_icon().cloned().unwrap();

            let _tray = TrayIconBuilder::new()
                .icon(tray_icon)
                .icon_as_template(cfg!(target_os = "macos"))
                .tooltip("TinyRelay")
                .menu(&menu)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "open" => show_main_window(app),
                    "toggle_away" => {
                        let rt_away = rt_menu.clone();
                        let app_handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Ok(mut settings) = rt_away.get_settings() {
                                settings.away_mode_active = !settings.away_mode_active;
                                let _ = rt_away.update_settings(&settings);
                            }
                            sync_tray_menu(&app_handle, &rt_away).await;
                        });
                    }
                    "toggle_pause" => {
                        let rt_toggle = rt_menu.clone();
                        let app_handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let st = rt_toggle.get_runtime_status().await;
                            let _ = rt_toggle.set_paused(!st.paused);
                            sync_tray_menu(&app_handle, &rt_toggle).await;
                        });
                    }
                    "quit" => {
                        let rt_exit = rt_menu.clone();
                        let app_handle = app.clone();
                        tauri::async_runtime::spawn(async move {
                            rt_exit.shutdown().await;
                            app_handle.exit(0);
                        });
                    }
                    _ => {}
                })
                .on_tray_icon_event(move |tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state,
                        ..
                    } = event
                    {
                        if button_state == MouseButtonState::Down {
                            let rt_sync = rt_click.clone();
                            let app_handle = tray.app_handle().clone();
                            tauri::async_runtime::spawn(async move {
                                sync_tray_menu(&app_handle, &rt_sync).await;
                            });
                        }
                        #[cfg(not(target_os = "macos"))]
                        if button_state == MouseButtonState::Up {
                            show_main_window(tray.app_handle());
                        }
                    }
                })
                .build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_status,
            restart_collector,
            request_collector_permission,
            list_discovered_apps,
            list_installed_apps,
            set_app_allowed,
            list_channels,
            save_channel,
            set_channel_enabled,
            test_channel,
            delete_channel,
            list_rules,
            save_rule,
            set_rule_enabled,
            delete_rule,
            preview_rule,
            list_delivery_history,
            set_paused,
            get_settings,
            update_settings,
            clear_history,
            run_diagnostics,
            export_sanitized_config,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Relay desktop application");
}
