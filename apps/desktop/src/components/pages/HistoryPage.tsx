import { useMemo, useState } from "react";
import { RefreshCw, Search, Trash2 } from "lucide-react";
import { toast } from "sonner";
import { useI18n } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import type { ChannelView, DeliveryHistoryEntry, DeliveryStatus } from "../../lib/types";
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
import { Input, Select } from "../ui/input";

export function HistoryPage({
  history,
  channels,
  onRefresh,
}: {
  history: DeliveryHistoryEntry[];
  channels: ChannelView[];
  onRefresh: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<"all" | DeliveryStatus>("all");
  const [channelFilter, setChannelFilter] = useState("all");
  const [clearOpen, setClearOpen] = useState(false);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return history.filter((item) => {
      if (statusFilter !== "all" && item.result !== statusFilter) return false;
      if (channelFilter !== "all" && item.channel_id !== channelFilter) return false;
      if (!q) return true;
      return (
        item.app_id.toLowerCase().includes(q) ||
        item.channel_label.toLowerCase().includes(q) ||
        (item.sanitized_error ?? "").toLowerCase().includes(q)
      );
    });
  }, [history, query, statusFilter, channelFilter]);

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight">{t.history.title}</h2>
          <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">{t.history.subtitle}</p>
        </div>
        <div className="flex items-center gap-2">
          <Button variant="outline" size="sm" onClick={() => void onRefresh()}>
            <RefreshCw className="h-3.5 w-3.5" />
            {t.common.refresh}
          </Button>
          <Button
            variant="outline"
            size="sm"
            disabled={history.length === 0}
            onClick={() => setClearOpen(true)}
          >
            <Trash2 className="h-3.5 w-3.5" />
            {t.history.clearBtn}
          </Button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2.5">
        <div className="relative flex-1 min-w-52">
          <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-400" />
          <Input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t.history.searchPlaceholder}
            className="pl-8"
          />
        </div>
        <Select
          aria-label={t.history.filterAll}
          value={statusFilter}
          onChange={(e) => setStatusFilter(e.target.value as "all" | DeliveryStatus)}
          className="w-36"
        >
          <option value="all">{t.history.filterAll}</option>
          <option value="succeeded">{t.deliveryStatus.succeeded}</option>
          <option value="failed">{t.deliveryStatus.failed}</option>
          <option value="cancelled">{t.deliveryStatus.cancelled}</option>
          <option value="expired">{t.deliveryStatus.expired}</option>
        </Select>
        <Select
          aria-label={t.history.allChannels}
          value={channelFilter}
          onChange={(e) => setChannelFilter(e.target.value)}
          className="w-40"
        >
          <option value="all">{t.history.allChannels}</option>
          {channels.map((c) => (
            <option key={c.id} value={c.id}>
              {c.label}
            </option>
          ))}
        </Select>
      </div>

      <Card className="divide-y divide-zinc-100 dark:divide-zinc-800/80 overflow-hidden">
        {filtered.length === 0 ? (
          <p className="p-8 text-center text-xs text-zinc-500">{t.history.empty}</p>
        ) : (
          filtered.map((item) => (
            <div
              key={item.delivery_id}
              className="px-4 py-2.5 flex items-start justify-between gap-3 hover:bg-zinc-50/80 dark:hover:bg-zinc-800/40 transition-colors"
            >
              <div className="min-w-0 space-y-0.5">
                <div className="flex items-center gap-2 flex-wrap">
                  <span className="text-sm font-medium">{item.channel_label}</span>
                  <span className="text-zinc-400 text-xs">←</span>
                  <span className="font-mono text-xs text-zinc-600 dark:text-zinc-300">
                    {item.app_id}
                  </span>
                </div>
                <div className="text-[11px] text-zinc-500">
                  {new Date(item.timestamp).toLocaleString()} · {t.history.attempts}:{" "}
                  {item.attempts}
                </div>
                {item.sanitized_error && (
                  <div className="text-[11px] text-red-600 dark:text-red-400 break-all">
                    {item.sanitized_error}
                  </div>
                )}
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
          ))
        )}
      </Card>

      <Dialog open={clearOpen} onOpenChange={setClearOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t.history.clearConfirmTitle}</DialogTitle>
            <DialogDescription>{t.history.clearConfirmDesc}</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setClearOpen(false)}>
              {t.common.cancel}
            </Button>
            <Button
              variant="destructive"
              onClick={async () => {
                await ipc.clearHistory();
                setClearOpen(false);
                await onRefresh();
                toast.success(t.history.cleared);
              }}
            >
              {t.history.clearBtn}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
