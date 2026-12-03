import { useState } from "react";
import {
  AlertTriangle,
  Pencil,
  Play,
  Plus,
  Sliders,
  Trash2,
} from "lucide-react";
import { toast } from "sonner";
import { useI18n } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import type {
  ChannelView,
  DiscoveredApp,
  PayloadPolicy,
  Rule,
  RulePreviewResult,
} from "../../lib/types";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "../ui/card";
import {
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "../ui/dialog";
import { FieldLabel, Input, Select } from "../ui/input";
import { Switch } from "../ui/switch";

export function RulesPage({
  rules,
  apps,
  channels,
  onRefresh,
}: {
  rules: Rule[];
  apps: DiscoveredApp[];
  channels: ChannelView[];
  onRefresh: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<Rule | null>(null);

  const [name, setName] = useState("");
  const [priority, setPriority] = useState(100);
  const [selectedApps, setSelectedApps] = useState<string[]>([]);
  const [selectedChannels, setSelectedChannels] = useState<string[]>([]);
  const [policy, setPolicy] = useState<PayloadPolicy>("title_only");
  const [titleKw, setTitleKw] = useState("");
  const [bodyKw, setBodyKw] = useState("");
  const [titleEq, setTitleEq] = useState("");
  const [regex, setRegex] = useState("");
  const [winStart, setWinStart] = useState("");
  const [winEnd, setWinEnd] = useState("");
  const [awayOnly, setAwayOnly] = useState(false);

  const [previewAppId, setPreviewAppId] = useState("com.example.agent");
  const [previewTitle, setPreviewTitle] = useState("构建任务完成");
  const [previewBody, setPreviewBody] = useState("12 项测试通过，验证码: 123456");
  const [previewOut, setPreviewOut] = useState<RulePreviewResult | null>(null);

  const allowedApps = apps.filter((a) => a.allowed);
  const channelMap = new Map(channels.map((c) => [c.id, c.label]));

  function openCreate() {
    setEditing(null);
    setName("");
    setPriority(100);
    setSelectedApps([]);
    setSelectedChannels(channels.length === 1 ? [channels[0].id] : []);
    setPolicy("title_only");
    setTitleKw("");
    setBodyKw("");
    setTitleEq("");
    setRegex("");
    setWinStart("");
    setWinEnd("");
    setAwayOnly(false);
    setOpen(true);
  }

  function openEdit(r: Rule) {
    setEditing(r);
    setName(r.name);
    setPriority(r.priority);
    setSelectedApps(r.app_ids);
    setSelectedChannels(r.channel_ids);
    setPolicy(r.payload_policy);
    setTitleKw(r.conditions.title_contains_any.join(", "));
    setBodyKw(r.conditions.body_contains_any.join(", "));
    setTitleEq(r.conditions.title_equals ?? "");
    setRegex(r.conditions.regex_pattern ?? "");
    setWinStart(r.conditions.time_window?.start_hhmm ?? "");
    setWinEnd(r.conditions.time_window?.end_hhmm ?? "");
    setAwayOnly(r.conditions.require_away);
    setOpen(true);
  }

  function toggleSelection(list: string[], setList: (v: string[]) => void, id: string) {
    setList(list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (selectedChannels.length === 0) {
      toast.error(t.rules.needChannel);
      return;
    }
    const utcOffsetMinutes = -new Date().getTimezoneOffset();
    const hasWindow = winStart.trim() && winEnd.trim();
    const rule: Rule = {
      id: editing?.id ?? `rule-${Date.now()}`,
      name: name.trim() || t.rules.addRule,
      enabled: editing?.enabled ?? true,
      priority: Number(priority) || 100,
      app_ids: selectedApps,
      channel_ids: selectedChannels,
      payload_policy: policy,
      conditions: {
        title_contains_any: titleKw
          .split(/[,，]/)
          .map((s) => s.trim())
          .filter(Boolean),
        body_contains_any: bodyKw
          .split(/[,，]/)
          .map((s) => s.trim())
          .filter(Boolean),
        title_equals: titleEq.trim() || null,
        regex_pattern: regex.trim() || null,
        time_window: hasWindow
          ? {
              start_hhmm: winStart.trim(),
              end_hhmm: winEnd.trim(),
              utc_offset_minutes: utcOffsetMinutes,
            }
          : null,
        require_away: awayOnly,
      },
    };
    try {
      await ipc.saveRule(rule);
      setOpen(false);
      await onRefresh();
      toast.success(t.rules.saved);
    } catch (err) {
      toast.error(String(err));
    }
  }

  async function runPreview() {
    try {
      const res = await ipc.previewRule({
        app_id: previewAppId.trim(),
        app_name: previewAppId.trim(),
        title: previewTitle,
        body: previewBody || null,
      });
      setPreviewOut(res);
    } catch (err) {
      toast.error(String(err));
    }
  }

  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight">{t.rules.title}</h2>
          <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">{t.rules.subtitle}</p>
        </div>
        <Button size="sm" onClick={openCreate}>
          <Plus className="h-3.5 w-3.5" />
          {t.rules.addRule}
        </Button>
      </div>

      {rules.length === 0 ? (
        <Card className="p-8 text-center space-y-3">
          <Sliders className="h-8 w-8 mx-auto text-zinc-300 dark:text-zinc-600" />
          <p className="text-xs text-zinc-500 max-w-md mx-auto">{t.rules.empty}</p>
          <Button size="sm" onClick={openCreate}>
            <Plus className="h-3.5 w-3.5" />
            {t.rules.addRule}
          </Button>
        </Card>
      ) : (
        <div className="space-y-2.5">
          {rules.map((r) => (
            <Card key={r.id} className="p-4 flex flex-wrap items-center justify-between gap-3">
              <div className="space-y-1.5 min-w-0">
                <div className="flex items-center gap-2 flex-wrap">
                  <span className="text-sm font-semibold">{r.name}</span>
                  <Badge variant="outline">
                    {t.rules.priorityBadge} {r.priority}
                  </Badge>
                  <Badge variant={r.payload_policy === "full_body" ? "warning" : "default"}>
                    {t.policy[r.payload_policy]}
                  </Badge>
                  {r.conditions.require_away && (
                    <Badge variant="secondary">{t.rules.awayBadge}</Badge>
                  )}
                  {r.conditions.time_window && (
                    <Badge variant="outline">
                      {t.rules.windowBadge} {r.conditions.time_window.start_hhmm}–
                      {r.conditions.time_window.end_hhmm}
                    </Badge>
                  )}
                </div>
                <div className="text-xs text-zinc-500 flex flex-wrap gap-x-3 gap-y-0.5">
                  <span>
                    Apps:{" "}
                    {r.app_ids.length === 0 ? t.rules.allAllowedApps : r.app_ids.join(", ")}
                  </span>
                  <span>
                    →{" "}
                    {r.channel_ids.map((id) => channelMap.get(id) ?? id).join(", ")}
                  </span>
                </div>
              </div>

              <div className="flex items-center gap-2">
                <Switch
                  aria-label={`Toggle ${r.name}`}
                  checked={r.enabled}
                  onCheckedChange={async (checked) => {
                    await ipc.setRuleEnabled(r.id, checked);
                    await onRefresh();
                  }}
                />
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`${t.common.edit} ${r.name}`}
                  onClick={() => openEdit(r)}
                >
                  <Pencil className="h-3.5 w-3.5" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  className="hover:text-red-600"
                  aria-label={`${t.common.delete} ${r.name}`}
                  onClick={async () => {
                    await ipc.deleteRule(r.id);
                    await onRefresh();
                    toast.success(t.rules.deleted);
                  }}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </div>
            </Card>
          ))}
        </div>
      )}

      {/* Simulator */}
      <Card>
        <CardHeader>
          <CardTitle>{t.rules.previewTitle}</CardTitle>
        </CardHeader>
        <CardContent className="space-y-3">
          <div className="grid grid-cols-1 md:grid-cols-3 gap-2.5">
            <div className="space-y-1">
              <FieldLabel>{t.rules.previewApp}</FieldLabel>
              <Input
                value={previewAppId}
                onChange={(e) => setPreviewAppId(e.target.value)}
                list="allowed-app-suggestions"
              />
              <datalist id="allowed-app-suggestions">
                {apps.map((a) => (
                  <option key={a.app_id} value={a.app_id}>
                    {a.display_name}
                  </option>
                ))}
              </datalist>
            </div>
            <div className="space-y-1">
              <FieldLabel>{t.rules.previewMsgTitle}</FieldLabel>
              <Input value={previewTitle} onChange={(e) => setPreviewTitle(e.target.value)} />
            </div>
            <div className="space-y-1">
              <FieldLabel>{t.rules.previewMsgBody}</FieldLabel>
              <Input value={previewBody} onChange={(e) => setPreviewBody(e.target.value)} />
            </div>
          </div>

          <Button variant="outline" size="sm" onClick={() => void runPreview()}>
            <Play className="h-3 w-3" />
            {t.rules.runPreview}
          </Button>

          {previewOut && (
            <div className="rounded-xl border border-zinc-200 dark:border-zinc-800 bg-zinc-50 dark:bg-zinc-950 p-3.5 space-y-2 text-xs">
              <div className="flex items-center gap-2 flex-wrap">
                <Badge variant={previewOut.preview_payload ? "success" : "warning"}>
                  {previewOut.preview_payload ? t.rules.previewPassed : t.rules.previewBlocked}
                </Badge>
                {previewOut.target_channel_ids.length > 0 && (
                  <span className="text-zinc-500">
                    {t.rules.previewChannels}:{" "}
                    {previewOut.target_channel_ids
                      .map((id) => channelMap.get(id) ?? id)
                      .join(", ")}
                  </span>
                )}
                {previewOut.block_reason && (
                  <span className="text-amber-700 dark:text-amber-300">
                    {previewOut.block_reason}
                  </span>
                )}
              </div>
              {previewOut.preview_payload && (
                <pre className="rounded-lg bg-white dark:bg-zinc-900 border border-zinc-200/80 dark:border-zinc-800 p-2.5 text-[11px] font-mono overflow-x-auto">
                  {JSON.stringify(previewOut.preview_payload, null, 2)}
                </pre>
              )}
            </div>
          )}
        </CardContent>
      </Card>

      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="max-w-xl">
          <DialogHeader>
            <DialogTitle>{editing ? t.rules.editRule : t.rules.addRule}</DialogTitle>
          </DialogHeader>
          <form onSubmit={handleSubmit} className="space-y-3.5">
            <div className="grid grid-cols-3 gap-3">
              <div className="col-span-2 space-y-1">
                <FieldLabel>{t.rules.nameLabel}</FieldLabel>
                <Input
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder={t.rules.namePlaceholder}
                />
              </div>
              <div className="space-y-1">
                <FieldLabel>{t.rules.priorityLabel}</FieldLabel>
                <Input
                  type="number"
                  value={priority}
                  onChange={(e) => setPriority(Number(e.target.value))}
                />
              </div>
            </div>

            <div className="space-y-1.5">
              <FieldLabel>{t.rules.channelsLabel}</FieldLabel>
              <div className="flex flex-wrap gap-1.5">
                {channels.map((c) => {
                  const active = selectedChannels.includes(c.id);
                  return (
                    <button
                      key={c.id}
                      type="button"
                      onClick={() => toggleSelection(selectedChannels, setSelectedChannels, c.id)}
                      className={`px-2.5 py-1 rounded-lg text-xs border transition cursor-pointer ${
                        active
                          ? "bg-indigo-600 text-white border-indigo-600 dark:bg-indigo-500 dark:border-indigo-500"
                          : "border-zinc-200 dark:border-zinc-700 hover:bg-zinc-100 dark:hover:bg-zinc-800"
                      }`}
                    >
                      {c.label}
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="space-y-1.5">
              <FieldLabel>{t.rules.appsLabel}</FieldLabel>
              <div className="flex flex-wrap gap-1.5 max-h-24 overflow-y-auto">
                {allowedApps.map((a) => {
                  const active = selectedApps.includes(a.app_id);
                  return (
                    <button
                      key={a.app_id}
                      type="button"
                      onClick={() => toggleSelection(selectedApps, setSelectedApps, a.app_id)}
                      className={`px-2.5 py-1 rounded-lg text-xs border transition cursor-pointer ${
                        active
                          ? "bg-indigo-600 text-white border-indigo-600 dark:bg-indigo-500 dark:border-indigo-500"
                          : "border-zinc-200 dark:border-zinc-700 hover:bg-zinc-100 dark:hover:bg-zinc-800"
                      }`}
                    >
                      {a.display_name}
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="space-y-1">
              <FieldLabel>{t.rules.policyLabel}</FieldLabel>
              <Select
                aria-label={t.rules.policyLabel}
                value={policy}
                onChange={(e) => setPolicy(e.target.value as PayloadPolicy)}
              >
                <option value="title_only">{t.policy.title_only}</option>
                <option value="redacted_body">{t.policy.redacted_body}</option>
                <option value="full_body">{t.policy.full_body}</option>
              </Select>
              {policy === "full_body" && (
                <div className="flex items-center gap-1.5 text-[11px] text-amber-700 dark:text-amber-300 pt-1">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  <span>{t.rules.fullBodyWarn}</span>
                </div>
              )}
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div className="space-y-1">
                <FieldLabel>{t.rules.titleKeywords}</FieldLabel>
                <Input
                  value={titleKw}
                  onChange={(e) => setTitleKw(e.target.value)}
                  placeholder="完成, 失败, error"
                />
              </div>
              <div className="space-y-1">
                <FieldLabel>{t.rules.bodyKeywords}</FieldLabel>
                <Input value={bodyKw} onChange={(e) => setBodyKw(e.target.value)} />
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div className="space-y-1">
                <FieldLabel>{t.rules.titleEquals}</FieldLabel>
                <Input value={titleEq} onChange={(e) => setTitleEq(e.target.value)} />
              </div>
              <div className="space-y-1">
                <FieldLabel>{t.rules.regexLabel}</FieldLabel>
                <Input value={regex} onChange={(e) => setRegex(e.target.value)} placeholder="BUILD-(OK|FAIL)" />
              </div>
            </div>

            <div className="space-y-1">
              <FieldLabel>{t.rules.timeWindowLabel}</FieldLabel>
              <div className="grid grid-cols-2 gap-3">
                <Input
                  type="time"
                  value={winStart}
                  onChange={(e) => setWinStart(e.target.value)}
                />
                <Input
                  type="time"
                  value={winEnd}
                  onChange={(e) => setWinEnd(e.target.value)}
                />
              </div>
            </div>

            <label className="flex items-center gap-2 text-xs text-zinc-600 dark:text-zinc-400">
              <Switch checked={awayOnly} onCheckedChange={setAwayOnly} />
              <span>{t.rules.awayOnlyLabel}</span>
            </label>

            <DialogFooter>
              <Button variant="outline" onClick={() => setOpen(false)}>
                {t.common.cancel}
              </Button>
              <Button type="submit">{t.common.save}</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
