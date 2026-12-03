import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  Circle,
  ExternalLink,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";
import { toast } from "sonner";
import { useI18n } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import type {
  ChannelView,
  DeliveryHistoryEntry,
  DiscoveredApp,
  Rule,
  RuntimeStatus,
} from "../../lib/types";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "../ui/card";

export type PageId =
  | "overview"
  | "onboarding"
  | "apps"
  | "channels"
  | "rules"
  | "history"
  | "settings";

interface Props {
  status: RuntimeStatus;
  apps: DiscoveredApp[];
  channels: ChannelView[];
  rules: Rule[];
  history: DeliveryHistoryEntry[];
  onNavigate: (page: PageId) => void;
  onRefresh: () => Promise<void>;
}

export function OverviewPage({
  status,
  apps,
  channels,
  rules,
  history,
  onNavigate,
  onRefresh,
}: Props) {
  const { t } = useI18n();
  const collectorReady = status.collector_health.status === "ready";
  const hasAllowedApp = apps.some((a) => a.allowed);
  const hasEnabledChannel = channels.some((c) => c.enabled);
  const hasEnabledRule = rules.some((r) => r.enabled);

  async function handleOpenPermission() {
    const msg = await ipc.requestCollectorPermission();
    toast.info(msg);
  }

  async function handleRecheck() {
    try {
      const next = await ipc.restartCollector();
      await onRefresh();
      if (next.collector_health.status === "ready") {
        toast.success(t.overview.recheckedReady);
      } else {
        toast.warning(t.overview.recheckedNotReady);
      }
    } catch (err) {
      toast.error(String(err));
    }
  }

  const readiness = [
    {
      done: collectorReady,
      label: t.overview.stepPermission,
      action: () => onNavigate("onboarding"),
    },
    {
      done: hasAllowedApp,
      label: t.overview.stepAllowlist,
      action: () => onNavigate("apps"),
    },
    {
      done: hasEnabledChannel,
      label: t.overview.stepChannel,
      action: () => onNavigate("channels"),
    },
    {
      done: hasEnabledRule,
      label: t.overview.stepRule,
      action: () => onNavigate("rules"),
    },
  ];

  const allReady = readiness.every((r) => r.done);

  return (
    <div className="space-y-5">
      <div className="flex items-start justify-between gap-4">
        <div>
          <h2 className="text-lg font-semibold tracking-tight">{t.overview.title}</h2>
          <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">{t.overview.subtitle}</p>
        </div>
        <Button variant="outline" size="sm" onClick={() => void onRefresh()}>
          <RefreshCw className="h-3.5 w-3.5" />
          {t.common.refresh}
        </Button>
      </div>

      {status.paused && (
        <div className="flex items-center gap-2.5 rounded-xl border border-amber-200 bg-amber-50/80 px-4 py-3 text-xs text-amber-800 dark:border-amber-900/60 dark:bg-amber-950/40 dark:text-amber-200">
          <AlertTriangle className="h-4 w-4 shrink-0" />
          <span>{t.overview.pausedNotice}</span>
        </div>
      )}

      {/* Metrics strip */}
      <Card className="grid grid-cols-2 lg:grid-cols-4 divide-y sm:divide-y-0 sm:divide-x divide-zinc-100 dark:divide-zinc-800/80 overflow-hidden">
        <MetricCell label={t.overview.allowedToday} value={status.stats.allowed_today} tone="indigo" />
        <MetricCell label={t.overview.blockedToday} value={status.stats.blocked_today} tone="zinc" />
        <MetricCell
          label={t.overview.succeededToday}
          value={status.stats.succeeded_today}
          tone="emerald"
        />
        <MetricCell
          label={t.overview.pendingOutbox}
          value={status.stats.pending_outbox}
          sub={`${t.overview.failedToday}: ${status.stats.failed_today}`}
          tone={status.stats.failed_today > 0 ? "amber" : "zinc"}
        />
      </Card>

      {/* Collector health */}
      <Card>
        <CardHeader className="flex-row items-center justify-between space-y-0">
          <div className="space-y-0.5">
            <CardTitle className="flex items-center gap-2">
              <ShieldCheck className="h-4 w-4 text-indigo-600 dark:text-indigo-400" />
              {t.overview.collectorCard}
              <Badge variant="outline" className="uppercase">
                {status.collector_health.platform}
              </Badge>
            </CardTitle>
            <CardDescription>{status.collector_health.os_version}</CardDescription>
          </div>
          <Badge variant={collectorReady ? "success" : "warning"}>
            {t.status[status.collector_health.status]}
          </Badge>
        </CardHeader>
        <CardContent className="space-y-3">
          <p className="text-xs text-zinc-600 dark:text-zinc-300">
            {status.collector_health.detail}
          </p>
          {status.collector_health.guidance && (
            <p className="rounded-lg bg-amber-50 dark:bg-amber-950/30 border border-amber-200/70 dark:border-amber-900/50 px-3 py-2 text-xs text-amber-800 dark:text-amber-200">
              {status.collector_health.guidance}
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            {!collectorReady && (
              <Button size="sm" onClick={() => void handleOpenPermission()}>
                <ExternalLink className="h-3.5 w-3.5" />
                {t.overview.openPermission}
              </Button>
            )}
            <Button variant="outline" size="sm" onClick={() => void handleRecheck()}>
              <RefreshCw className="h-3.5 w-3.5" />
              {t.overview.recheckStart}
            </Button>
          </div>
        </CardContent>
      </Card>

      {/* Setup Readiness Checklist */}
      {!allReady && (
        <Card>
          <CardHeader>
            <CardTitle>{t.overview.readinessTitle}</CardTitle>
          </CardHeader>
          <CardContent className="divide-y divide-zinc-100 dark:divide-zinc-800/80">
            {readiness.map((item) => (
              <div
                key={item.label}
                className="flex items-center justify-between py-2.5 first:pt-0 last:pb-0 gap-3"
              >
                <div className="flex items-center gap-2.5 text-xs">
                  {item.done ? (
                    <CheckCircle2 className="h-4 w-4 text-emerald-500 shrink-0" />
                  ) : (
                    <Circle className="h-4 w-4 text-zinc-300 dark:text-zinc-600 shrink-0" />
                  )}
                  <span
                    className={
                      item.done
                        ? "text-zinc-500 line-through"
                        : "text-zinc-800 dark:text-zinc-200 font-medium"
                    }
                  >
                    {item.label}
                  </span>
                </div>
                {item.done ? (
                  <Badge variant="success">{t.overview.done}</Badge>
                ) : (
                  <Button variant="ghost" size="sm" onClick={item.action}>
                    {t.overview.goConfigure}
                    <ArrowRight className="h-3 w-3" />
                  </Button>
                )}
              </div>
            ))}
          </CardContent>
        </Card>
      )}

      {/* Recent Deliveries */}
      <Card>
        <CardHeader className="flex-row items-center justify-between space-y-0">
          <CardTitle>{t.overview.recentDeliveries}</CardTitle>
          {history.length > 0 && (
            <Button variant="ghost" size="sm" onClick={() => onNavigate("history")}>
              {t.nav.history}
              <ArrowRight className="h-3 w-3" />
            </Button>
          )}
        </CardHeader>
        <CardContent>
          {history.length === 0 ? (
            <p className="text-xs text-zinc-500 py-3">{t.overview.noRecent}</p>
          ) : (
            <div className="divide-y divide-zinc-100 dark:divide-zinc-800 -mx-4">
              {history.slice(0, 6).map((item) => (
                <div
                  key={item.delivery_id}
                  className="flex items-center justify-between px-4 py-2.5 text-xs gap-2 hover:bg-zinc-50/80 dark:hover:bg-zinc-800/40 transition-colors"
                >
                  <div className="min-w-0">
                    <div className="text-[13px] font-medium truncate">{item.channel_label}</div>
                    <div className="font-mono text-[11px] text-zinc-500 truncate">
                      {item.app_id} · {new Date(item.timestamp).toLocaleTimeString()}
                    </div>
                  </div>
                  <Badge
                    variant={
                      item.result === "succeeded"
                        ? "success"
                        : item.result === "failed"
                          ? "destructive"
                          : "secondary"
                    }
                  >
                    {t.deliveryStatus[item.result]}
                  </Badge>
                </div>
              ))}
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}

function MetricCell({
  label,
  value,
  sub,
  tone,
}: {
  label: string;
  value: number;
  sub?: string;
  tone: "indigo" | "emerald" | "amber" | "zinc";
}) {
  const accent = {
    indigo: "text-indigo-600 dark:text-indigo-400",
    emerald: "text-emerald-600 dark:text-emerald-400",
    amber: "text-amber-600 dark:text-amber-400",
    zinc: "text-zinc-900 dark:text-zinc-100",
  }[tone];

  return (
    <div className="px-4 py-3">
      <div className="text-[11px] font-medium text-zinc-500 dark:text-zinc-400">{label}</div>
      <div className="flex items-baseline gap-2 mt-1">
        <span className={`text-xl font-semibold tracking-tight tabular-nums ${accent}`}>
          {value}
        </span>
        {sub && <span className="text-[11px] text-zinc-400 tabular-nums">{sub}</span>}
      </div>
    </div>
  );
}
