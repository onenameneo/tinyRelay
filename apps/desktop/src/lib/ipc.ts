import { version } from "../../package.json";
import type {
  AppSettings,
  ChannelSaveInput,
  ChannelView,
  DeliveryHistoryEntry,
  DeliveryReceipt,
  DiagnosticReport,
  DiscoveredApp,
  InstalledApp,
  Platform,
  Rule,
  RulePreviewResult,
  RuntimeStatus,
  SanitizedConfigExport,
} from "./types";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
}

async function callIpc<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (isTauriRuntime()) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<T>(cmd, args);
  }
  return mockIpc<T>(cmd, args);
}

// Browser/Vitest preview state (never persists real secrets)
const mockState = {
  paused: false,
  apps: [
    {
      app_id: "com.example.agent",
      platform: "macos" as Platform,
      display_name: "Coding Agent",
      last_seen_at: new Date().toISOString(),
      allowed: false,
    },
  ] as DiscoveredApp[],
  installed: [
    { app_id: "com.apple.mail", display_name: "Mail", platform: "macos" as Platform },
    { app_id: "com.microsoft.VSCode", display_name: "Visual Studio Code", platform: "macos" as Platform },
    { app_id: "com.apple.ScriptEditor2", display_name: "Script Editor", platform: "macos" as Platform },
  ] as InstalledApp[],
  channels: [] as ChannelView[],
  rules: [] as Rule[],
  history: [] as DeliveryHistoryEntry[],
  settings: {
    device_label: "My Mac",
    poll_interval_secs: 3,
    max_payload_policy: "redacted_body",
    redact_sensitive_patterns: true,
    history_retention_days: 7,
    outbox_ttl_hours: 24,
    max_pending_deliveries: 1000,
    autostart_enabled: false,
    away_mode_active: false,
    language: "zh-CN",
  } as AppSettings,
};

async function mockIpc<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  switch (cmd) {
    case "get_runtime_status":
    case "restart_collector":
      return {
        running: true,
        paused: mockState.paused,
        credential_store_available: true,
        session_only_mode: false,
        collector_health: {
          platform: "macos",
          collector_version: version,
          status: "permission_denied",
          os_version: "macOS (preview)",
          desktop_env: "Aqua",
          detail: "Full Disk Access required to read macOS notification database",
          guidance:
            "Grant Full Disk Access in System Settings -> Privacy & Security -> Full Disk Access.",
        },
        stats: {
          allowed_today: 0,
          blocked_today: 0,
          succeeded_today: 0,
          failed_today: 0,
          dropped_backpressure: 0,
          pending_outbox: 0,
        },
      } as T;
    case "request_collector_permission":
      return "Grant Full Disk Access in System Settings -> Privacy & Security -> Full Disk Access." as T;
    case "list_discovered_apps":
      return [...mockState.apps] as T;
    case "list_installed_apps":
      return [...mockState.installed] as T;
    case "set_app_allowed": {
      const appId = String(args.appId ?? "");
      const displayName = String(args.displayName ?? appId);
      const platform = (args.platform as Platform) ?? "macos";
      const enabled = Boolean(args.enabled);
      const exists = mockState.apps.some((a) => a.app_id === appId);
      if (exists) {
        mockState.apps = mockState.apps.map((a) =>
          a.app_id === appId ? { ...a, display_name: displayName, allowed: enabled } : a
        );
      } else {
        mockState.apps = [
          {
            app_id: appId,
            platform,
            display_name: displayName,
            last_seen_at: new Date().toISOString(),
            allowed: enabled,
          },
          ...mockState.apps,
        ];
      }
      return undefined as T;
    }
    case "list_channels":
      return [...mockState.channels] as T;
    case "save_channel": {
      const input = args.input as ChannelSaveInput;
      const existing = input.id ? mockState.channels.find((c) => c.id === input.id) : undefined;
      const id = input.id ?? `ch-${mockState.channels.length + 1}`;
      let host = existing?.target_host ?? "open.larksuite.com";
      if (input.webhook_url) {
        try {
          host = new URL(input.webhook_url).host;
        } catch {
          throw new Error("Invalid webhook URL");
        }
      }
      const view: ChannelView = {
        id,
        provider_kind: input.provider_kind,
        label: input.label,
        enabled: input.enabled,
        target_host: host,
        allow_insecure_loopback: input.allow_insecure_loopback,
        has_signing_secret: Boolean(input.signing_secret) || Boolean(existing?.has_signing_secret),
        has_auth_header: Boolean(input.auth_header_value) || Boolean(existing?.has_auth_header),
        custom_headers: input.custom_headers ?? {},
        rate_limit_per_min: input.rate_limit_per_min ?? null,
      };
      mockState.channels = [...mockState.channels.filter((c) => c.id !== id), view];
      return view as T;
    }
    case "set_channel_enabled": {
      const channelId = String(args.channelId ?? "");
      const enabled = Boolean(args.enabled);
      mockState.channels = mockState.channels.map((c) =>
        c.id === channelId ? { ...c, enabled } : c
      );
      return undefined as T;
    }
    case "test_channel":
      return {
        provider_kind: "lark",
        status_code: 200,
        remote_code: "0",
        accepted_at: new Date().toISOString(),
      } as DeliveryReceipt as T;
    case "delete_channel":
      mockState.channels = mockState.channels.filter((c) => c.id !== args.channelId);
      return undefined as T;
    case "list_rules":
      return [...mockState.rules] as T;
    case "save_rule": {
      const rule = args.rule as Rule;
      mockState.rules = [...mockState.rules.filter((r) => r.id !== rule.id), rule];
      return undefined as T;
    }
    case "set_rule_enabled": {
      const ruleId = String(args.ruleId ?? "");
      const enabled = Boolean(args.enabled);
      mockState.rules = mockState.rules.map((r) =>
        r.id === ruleId ? { ...r, enabled } : r
      );
      return undefined as T;
    }
    case "delete_rule":
      mockState.rules = mockState.rules.filter((r) => r.id !== args.ruleId);
      return undefined as T;
    case "preview_rule": {
      const sample = args.sample as { app_id: string; app_name: string; title: string; body?: string };
      const allowed = mockState.apps.some((a) => a.app_id === sample.app_id && a.allowed);
      const matched = allowed
        ? mockState.rules.filter(
            (r) => r.enabled && (r.app_ids.length === 0 || r.app_ids.includes(sample.app_id))
          )
        : [];
      return {
        allowed_by_global_allowlist: allowed,
        matched_rule_ids: matched.map((m) => m.id),
        target_channel_ids: [...new Set(matched.flatMap((m) => m.channel_ids))],
        effective_policy: matched[0]?.payload_policy ?? "title_only",
        preview_payload:
          allowed && matched.length > 0
            ? {
                schema_version: 1,
                event_id: "preview-event",
                delivery_id: "preview-delivery",
                platform: "macos",
                device_label: mockState.settings.device_label,
                app_id: sample.app_id,
                app_name: sample.app_name,
                title: sample.title,
                subtitle: null,
                body: matched[0].payload_policy === "title_only" ? null : sample.body ?? null,
                occurred_at: new Date().toISOString(),
              }
            : null,
        block_reason: !allowed
          ? `app '${sample.app_id}' is not in enabled allowlist`
          : matched.length === 0
            ? "no enabled rule matched event"
            : null,
      } as RulePreviewResult as T;
    }
    case "list_delivery_history":
      return [...mockState.history] as T;
    case "set_paused":
      mockState.paused = Boolean(args.paused);
      return mockState.paused as T;
    case "get_settings":
      return { ...mockState.settings } as T;
    case "update_settings":
      mockState.settings = { ...(args.settings as AppSettings) };
      return undefined as T;
    case "clear_history":
      mockState.history = [];
      return undefined as T;
    case "run_diagnostics":
      return {
        generated_at: new Date().toISOString(),
        collector: (await mockIpc<RuntimeStatus>("get_runtime_status")).collector_health,
        items: [
          {
            check: "collector_permission",
            ok: false,
            message: "Full Disk Access required to read macOS notification database",
          },
          {
            check: "credential_store",
            ok: true,
            message: "OS credential store available",
          },
          {
            check: "allowlist_configured",
            ok: mockState.apps.some((a) => a.allowed),
            message: "Default-deny allowlist requires at least one explicitly enabled app",
          },
        ],
      } as DiagnosticReport as T;
    case "export_sanitized_config":
      return {
        schema_version: 1,
        exported_at: new Date().toISOString(),
        settings: { ...mockState.settings },
        allowlist: mockState.apps.map((a) => ({
          app_id: a.app_id,
          platform: a.platform,
          display_name: a.display_name,
          enabled: a.allowed,
          updated_at: a.last_seen_at,
        })),
        channels: [...mockState.channels],
        rules: [...mockState.rules],
      } as SanitizedConfigExport as T;
    case "quit_app":
      return undefined as T;
    default:
      throw new Error(`Unknown IPC command: ${cmd}`);
  }
}

export const ipc = {
  getRuntimeStatus: () => callIpc<RuntimeStatus>("get_runtime_status"),
  restartCollector: () => callIpc<RuntimeStatus>("restart_collector"),
  requestCollectorPermission: () => callIpc<string>("request_collector_permission"),
  listDiscoveredApps: () => callIpc<DiscoveredApp[]>("list_discovered_apps"),
  listInstalledApps: () => callIpc<InstalledApp[]>("list_installed_apps"),
  setAppAllowed: (appId: string, platform: Platform, displayName: string, enabled: boolean) =>
    callIpc<void>("set_app_allowed", { appId, platform, displayName, enabled }),
  listChannels: () => callIpc<ChannelView[]>("list_channels"),
  saveChannel: (input: ChannelSaveInput) => callIpc<ChannelView>("save_channel", { input }),
  setChannelEnabled: (channelId: string, enabled: boolean) =>
    callIpc<void>("set_channel_enabled", { channelId, enabled }),
  testChannel: (channelId: string) => callIpc<DeliveryReceipt>("test_channel", { channelId }),
  deleteChannel: (channelId: string) => callIpc<void>("delete_channel", { channelId }),
  listRules: () => callIpc<Rule[]>("list_rules"),
  saveRule: (rule: Rule) => callIpc<void>("save_rule", { rule }),
  setRuleEnabled: (ruleId: string, enabled: boolean) =>
    callIpc<void>("set_rule_enabled", { ruleId, enabled }),
  deleteRule: (ruleId: string) => callIpc<void>("delete_rule", { ruleId }),
  previewRule: (sample: {
    app_id: string;
    app_name: string;
    title: string;
    subtitle?: string | null;
    body?: string | null;
  }) => callIpc<RulePreviewResult>("preview_rule", { sample }),
  listDeliveryHistory: (limit = 200) =>
    callIpc<DeliveryHistoryEntry[]>("list_delivery_history", { limit }),
  setPaused: (paused: boolean) => callIpc<boolean>("set_paused", { paused }),
  getSettings: () => callIpc<AppSettings>("get_settings"),
  updateSettings: (settings: AppSettings) => callIpc<void>("update_settings", { settings }),
  clearHistory: () => callIpc<void>("clear_history"),
  runDiagnostics: () => callIpc<DiagnosticReport>("run_diagnostics"),
  exportSanitizedConfig: () => callIpc<SanitizedConfigExport>("export_sanitized_config"),
  quitApp: () => callIpc<void>("quit_app"),
};
