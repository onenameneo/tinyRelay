import { useState } from "react";
import { KeyRound, Pencil, Plus, Send, Trash2, Webhook } from "lucide-react";
import { toast } from "sonner";
import { useI18n } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import type { ChannelView, ProviderKind } from "../../lib/types";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Card } from "../ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "../ui/dialog";
import { FieldLabel, Input, Select } from "../ui/input";
import { Switch } from "../ui/switch";

export function ChannelsPage({
  channels,
  onRefresh,
}: {
  channels: ChannelView[];
  onRefresh: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<ChannelView | null>(null);
  const [provider, setProvider] = useState<ProviderKind>("feishu");
  const [label, setLabel] = useState("");
  const [webhookUrl, setWebhookUrl] = useState("");
  const [secret, setSecret] = useState("");
  const [authHeaderName, setAuthHeaderName] = useState("");
  const [authHeaderValue, setAuthHeaderValue] = useState("");
  const [rateLimit, setRateLimit] = useState("");
  const [loopback, setLoopback] = useState(false);
  const [testingId, setTestingId] = useState<string | null>(null);

  function openCreate() {
    setEditing(null);
    setProvider("feishu");
    setLabel("");
    setWebhookUrl("");
    setSecret("");
    setAuthHeaderName("");
    setAuthHeaderValue("");
    setRateLimit("");
    setLoopback(false);
    setOpen(true);
  }

  function openEdit(ch: ChannelView) {
    setEditing(ch);
    setProvider(ch.provider_kind);
    setLabel(ch.label);
    setWebhookUrl("");
    setSecret("");
    setAuthHeaderName("");
    setAuthHeaderValue("");
    setRateLimit(ch.rate_limit_per_min ? String(ch.rate_limit_per_min) : "");
    setLoopback(ch.allow_insecure_loopback);
    setOpen(true);
  }

  function urlPlaceholder(): string {
    switch (provider) {
      case "lark":
        return t.channels.urlPlaceholderLark;
      case "feishu":
        return t.channels.urlPlaceholderFeishu;
      case "we_com":
        return t.channels.urlPlaceholderWecom;
      default:
        return t.channels.urlPlaceholderGeneric;
    }
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    try {
      await ipc.saveChannel({
        id: editing?.id ?? null,
        provider_kind: provider,
        label: label.trim() || t.provider[provider],
        enabled: editing?.enabled ?? true,
        webhook_url: webhookUrl.trim() || null,
        signing_secret: secret.trim() || null,
        auth_header_name: authHeaderName.trim() || null,
        auth_header_value: authHeaderValue.trim() || null,
        allow_insecure_loopback: loopback,
        custom_headers: editing?.custom_headers ?? {},
        rate_limit_per_min: rateLimit.trim() ? Number(rateLimit) : null,
      });
      setOpen(false);
      await onRefresh();
      toast.success(t.channels.saved);
    } catch (err) {
      toast.error(String(err));
    }
  }

  async function handleTest(ch: ChannelView) {
    setTestingId(ch.id);
    try {
      const receipt = await ipc.testChannel(ch.id);
      toast.success(
        `${t.channels.testOk} (HTTP ${receipt.status_code}${
          receipt.remote_code ? `, code ${receipt.remote_code}` : ""
        })`
      );
    } catch (err) {
      toast.error(`${t.channels.testFail}: ${String(err)}`);
    } finally {
      setTestingId(null);
    }
  }

  return (
    <div className="space-y-4">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight">{t.channels.title}</h2>
          <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">{t.channels.subtitle}</p>
        </div>
        <Button size="sm" onClick={openCreate}>
          <Plus className="h-3.5 w-3.5" />
          {t.channels.addChannel}
        </Button>
      </div>

      {channels.length === 0 ? (
        <Card className="p-8 text-center space-y-3">
          <Webhook className="h-8 w-8 mx-auto text-zinc-300 dark:text-zinc-600" />
          <p className="text-xs text-zinc-500 max-w-md mx-auto">{t.channels.empty}</p>
          <Button size="sm" onClick={openCreate}>
            <Plus className="h-3.5 w-3.5" />
            {t.channels.addChannel}
          </Button>
        </Card>
      ) : (
        <div className="space-y-2.5">
          {channels.map((ch) => (
            <Card key={ch.id} className="p-4 flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 space-y-1">
                <div className="flex items-center gap-2 flex-wrap">
                  <span className="text-sm font-semibold">{ch.label}</span>
                  <Badge variant="default">{t.provider[ch.provider_kind]}</Badge>
                  {ch.has_signing_secret && (
                    <Badge variant="outline">
                      <KeyRound className="h-2.5 w-2.5" />
                      {t.channels.secretSet}
                    </Badge>
                  )}
                  {ch.has_auth_header && (
                    <Badge variant="outline">{t.channels.authHeaderSet}</Badge>
                  )}
                </div>
                <div className="text-xs font-mono text-zinc-500">
                  {ch.target_host}
                  {ch.rate_limit_per_min ? ` · ${ch.rate_limit_per_min}/min` : ""}
                </div>
              </div>

              <div className="flex items-center gap-2">
                <Switch
                  aria-label={`Toggle ${ch.label}`}
                  checked={ch.enabled}
                  onCheckedChange={async (checked) => {
                    await ipc.setChannelEnabled(ch.id, checked);
                    await onRefresh();
                  }}
                />
                <Button
                  variant="outline"
                  size="sm"
                  disabled={testingId === ch.id}
                  title={t.channels.testNotice}
                  onClick={() => void handleTest(ch)}
                >
                  <Send className="h-3 w-3" />
                  {t.channels.testBtn}
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  aria-label={`${t.common.edit} ${ch.label}`}
                  onClick={() => openEdit(ch)}
                >
                  <Pencil className="h-3.5 w-3.5" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  className="hover:text-red-600"
                  aria-label={`${t.common.delete} ${ch.label}`}
                  onClick={async () => {
                    await ipc.deleteChannel(ch.id);
                    await onRefresh();
                    toast.success(t.channels.deleted);
                  }}
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </Button>
              </div>
            </Card>
          ))}
        </div>
      )}

      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{editing ? t.channels.editChannel : t.channels.addChannel}</DialogTitle>
            <DialogDescription>{t.channels.testNotice}</DialogDescription>
          </DialogHeader>
          <form onSubmit={handleSubmit} className="space-y-3">
            <div className="grid grid-cols-2 gap-3">
              <div className="space-y-1">
                <FieldLabel>{t.channels.providerLabel}</FieldLabel>
                <Select
                  aria-label={t.channels.providerLabel}
                  value={provider}
                  onChange={(e) => setProvider(e.target.value as ProviderKind)}
                >
                  <option value="feishu">{t.provider.feishu}</option>
                  <option value="lark">{t.provider.lark}</option>
                  <option value="we_com">{t.provider.we_com}</option>
                  <option value="generic_webhook">{t.provider.generic_webhook}</option>
                </Select>
              </div>
              <div className="space-y-1">
                <FieldLabel>{t.channels.nameLabel}</FieldLabel>
                <Input
                  value={label}
                  onChange={(e) => setLabel(e.target.value)}
                  placeholder={t.channels.namePlaceholder}
                />
              </div>
            </div>

            <div className="space-y-1">
              <FieldLabel>{t.channels.urlLabel}</FieldLabel>
              <Input
                type="password"
                required={!editing}
                value={webhookUrl}
                onChange={(e) => setWebhookUrl(e.target.value)}
                placeholder={editing ? t.channels.urlEditHint : urlPlaceholder()}
              />
            </div>

            <div className="space-y-1">
              <FieldLabel>{t.channels.secretLabel}</FieldLabel>
              <Input
                type="password"
                value={secret}
                onChange={(e) => setSecret(e.target.value)}
                placeholder={editing ? t.channels.secretEditHint : "••••••••"}
              />
            </div>

            {provider === "generic_webhook" && (
              <div className="grid grid-cols-2 gap-3">
                <div className="space-y-1">
                  <FieldLabel>{t.channels.authHeaderName}</FieldLabel>
                  <Input
                    value={authHeaderName}
                    onChange={(e) => setAuthHeaderName(e.target.value)}
                    placeholder="X-Relay-Token"
                  />
                </div>
                <div className="space-y-1">
                  <FieldLabel>{t.channels.authHeaderValue}</FieldLabel>
                  <Input
                    type="password"
                    value={authHeaderValue}
                    onChange={(e) => setAuthHeaderValue(e.target.value)}
                    placeholder="••••••••"
                  />
                </div>
              </div>
            )}

            <div className="space-y-1">
              <FieldLabel>{t.channels.rateLimitLabel}</FieldLabel>
              <Input
                type="number"
                min={1}
                max={300}
                value={rateLimit}
                onChange={(e) => setRateLimit(e.target.value)}
                placeholder="60"
              />
            </div>

            <label className="flex items-center gap-2 text-xs text-zinc-600 dark:text-zinc-400 pt-1">
              <Switch checked={loopback} onCheckedChange={setLoopback} />
              <span>{t.channels.loopbackLabel}</span>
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
