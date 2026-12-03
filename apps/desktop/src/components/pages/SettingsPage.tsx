import { useState } from "react";
import { CheckCircle2, Copy, Download, ShieldAlert } from "lucide-react";
import { toast } from "sonner";
import { useI18n } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import type {
  AppLanguage,
  AppSettings,
  DiagnosticReport,
  PayloadPolicy,
} from "../../lib/types";
import { Button } from "../ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "../ui/card";
import { FieldLabel, Input, Select } from "../ui/input";
import { Switch } from "../ui/switch";

export function SettingsPage({
  settings,
  dark,
  onToggleDark,
  onSaveSettings,
}: {
  settings: AppSettings;
  dark: boolean;
  onToggleDark: (next: boolean) => void;
  onSaveSettings: (next: AppSettings) => Promise<void>;
}) {
  const { t, lang, setLang } = useI18n();
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [exportedJson, setExportedJson] = useState<string | null>(null);
  const [diag, setDiag] = useState<DiagnosticReport | null>(null);

  async function handleSave(e: React.FormEvent) {
    e.preventDefault();
    try {
      await onSaveSettings(draft);
      toast.success(t.settings.saved);
    } catch (err) {
      toast.error(String(err));
    }
  }

  async function handleExport() {
    try {
      const data = await ipc.exportSanitizedConfig();
      const json = JSON.stringify(data, null, 2);
      setExportedJson(json);
      toast.success(t.settings.exported);
    } catch (err) {
      toast.error(String(err));
    }
  }

  async function handleDiag() {
    const report = await ipc.runDiagnostics();
    setDiag(report);
  }

  return (
    <div className="space-y-5 max-w-2xl">
      <div>
        <h2 className="text-lg font-semibold tracking-tight">{t.settings.title}</h2>
        <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">{t.settings.subtitle}</p>
      </div>

      <form onSubmit={handleSave} className="space-y-4">
        <Card>
          <CardHeader>
            <CardTitle>{t.settings.appearanceGroup}</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <div className="flex items-center justify-between gap-4">
              <FieldLabel>{t.settings.languageLabel}</FieldLabel>
              <Select
                aria-label={t.settings.languageLabel}
                className="w-40"
                value={lang}
                onChange={(e) => {
                  const nextLang = e.target.value as AppLanguage;
                  setLang(nextLang);
                  const nextDraft = { ...draft, language: nextLang };
                  setDraft(nextDraft);
                  void onSaveSettings(nextDraft);
                }}
              >
                <option value="zh-CN">简体中文</option>
                <option value="en-US">English</option>
              </Select>
            </div>
            <div className="flex items-center justify-between gap-4">
              <FieldLabel>{t.settings.themeLabel}</FieldLabel>
              <Switch checked={dark} onCheckedChange={onToggleDark} />
            </div>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>{t.settings.generalGroup}</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div className="space-y-1">
                <FieldLabel>{t.settings.deviceLabel}</FieldLabel>
                <Input
                  value={draft.device_label}
                  onChange={(e) => setDraft({ ...draft, device_label: e.target.value })}
                />
              </div>
              <div className="space-y-1">
                <FieldLabel>{t.settings.pollInterval}</FieldLabel>
                <Input
                  type="number"
                  min={1}
                  max={60}
                  value={draft.poll_interval_secs}
                  onChange={(e) =>
                    setDraft({ ...draft, poll_interval_secs: Number(e.target.value) || 3 })
                  }
                />
              </div>
            </div>
            <label className="flex items-center justify-between gap-3 pt-1">
              <span className="text-xs text-zinc-700 dark:text-zinc-300">
                {t.settings.awayMode}
              </span>
              <Switch
                checked={draft.away_mode_active}
                onCheckedChange={(checked) => setDraft({ ...draft, away_mode_active: checked })}
              />
            </label>
            <label className="flex items-center justify-between gap-3">
              <span className="text-xs text-zinc-700 dark:text-zinc-300">
                {t.settings.autostart}
              </span>
              <Switch
                checked={draft.autostart_enabled}
                onCheckedChange={(checked) => setDraft({ ...draft, autostart_enabled: checked })}
              />
            </label>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>{t.settings.securityGroup}</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <div className="space-y-1">
              <FieldLabel>{t.settings.maxPolicy}</FieldLabel>
              <Select
                aria-label={t.settings.maxPolicy}
                value={draft.max_payload_policy}
                onChange={(e) =>
                  setDraft({ ...draft, max_payload_policy: e.target.value as PayloadPolicy })
                }
              >
                <option value="title_only">{t.policy.title_only}</option>
                <option value="redacted_body">{t.policy.redacted_body}</option>
                <option value="full_body">{t.policy.full_body}</option>
              </Select>
            </div>

            <label className="flex items-center justify-between gap-3">
              <span className="text-xs text-zinc-700 dark:text-zinc-300">
                {t.settings.redactSensitive}
              </span>
              <Switch
                checked={draft.redact_sensitive_patterns}
                onCheckedChange={(checked) =>
                  setDraft({ ...draft, redact_sensitive_patterns: checked })
                }
              />
            </label>

            <div className="grid grid-cols-3 gap-3">
              <div className="space-y-1">
                <FieldLabel>{t.settings.retentionDays}</FieldLabel>
                <Input
                  type="number"
                  min={1}
                  max={90}
                  value={draft.history_retention_days}
                  onChange={(e) =>
                    setDraft({ ...draft, history_retention_days: Number(e.target.value) || 7 })
                  }
                />
              </div>
              <div className="space-y-1">
                <FieldLabel>{t.settings.outboxTtl}</FieldLabel>
                <Input
                  type="number"
                  min={1}
                  max={168}
                  value={draft.outbox_ttl_hours}
                  onChange={(e) =>
                    setDraft({ ...draft, outbox_ttl_hours: Number(e.target.value) || 24 })
                  }
                />
              </div>
              <div className="space-y-1">
                <FieldLabel>{t.settings.maxPending}</FieldLabel>
                <Input
                  type="number"
                  min={50}
                  max={10000}
                  value={draft.max_pending_deliveries}
                  onChange={(e) =>
                    setDraft({ ...draft, max_pending_deliveries: Number(e.target.value) || 1000 })
                  }
                />
              </div>
            </div>

            <div className="pt-2">
              <Button type="submit">{t.settings.saveBtn}</Button>
            </div>
          </CardContent>
        </Card>
      </form>

      <Card>
        <CardHeader>
          <CardTitle>{t.settings.toolsGroup}</CardTitle>
          <CardDescription>{t.settings.exportDesc}</CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" size="sm" onClick={() => void handleExport()}>
              <Download className="h-3.5 w-3.5" />
              {t.settings.exportBtn}
            </Button>
            <Button variant="outline" size="sm" onClick={() => void handleDiag()}>
              {t.settings.diagBtn}
            </Button>
          </div>

          {diag && (
            <div className="space-y-1.5 rounded-lg border border-zinc-200 dark:border-zinc-800 bg-zinc-50 dark:bg-zinc-950 p-3">
              {diag.items.map((item) => (
                <div key={item.check} className="flex items-start gap-2 text-xs">
                  {item.ok ? (
                    <CheckCircle2 className="h-3.5 w-3.5 text-emerald-500 shrink-0 mt-0.5" />
                  ) : (
                    <ShieldAlert className="h-3.5 w-3.5 text-amber-500 shrink-0 mt-0.5" />
                  )}
                  <span>
                    <strong className="font-mono">{item.check}</strong>: {item.message}
                  </span>
                </div>
              ))}
            </div>
          )}

          {exportedJson && (
            <div className="space-y-2">
              <Button
                variant="secondary"
                size="sm"
                onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(exportedJson);
                    toast.success(t.settings.copiedJson);
                  } catch {
                    toast.info(t.settings.exported);
                  }
                }}
              >
                <Copy className="h-3 w-3" />
                {t.settings.copyJson}
              </Button>
              <pre className="max-h-56 overflow-auto rounded-lg border border-zinc-200 dark:border-zinc-800 bg-zinc-950 text-zinc-100 p-3 text-[11px] font-mono">
                {exportedJson}
              </pre>
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
