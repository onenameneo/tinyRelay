import { useEffect, useMemo, useState } from "react";
import { Plus, Search } from "lucide-react";
import { toast } from "sonner";
import { useI18n } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import type { DiscoveredApp, InstalledApp, Platform } from "../../lib/types";
import { cn } from "../../lib/utils";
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
import { FieldLabel, Input } from "../ui/input";
import { Switch } from "../ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "../ui/tabs";

const FALLBACK_TONES = [
  "bg-indigo-50 text-indigo-700 border-indigo-200/80 dark:bg-indigo-950/60 dark:text-indigo-300 dark:border-indigo-800/70",
  "bg-sky-50 text-sky-700 border-sky-200/80 dark:bg-sky-950/60 dark:text-sky-300 dark:border-sky-800/70",
  "bg-emerald-50 text-emerald-700 border-emerald-200/80 dark:bg-emerald-950/60 dark:text-emerald-300 dark:border-emerald-800/70",
  "bg-amber-50 text-amber-700 border-amber-200/80 dark:bg-amber-950/60 dark:text-amber-300 dark:border-amber-800/70",
  "bg-rose-50 text-rose-700 border-rose-200/80 dark:bg-rose-950/60 dark:text-rose-300 dark:border-rose-800/70",
  "bg-violet-50 text-violet-700 border-violet-200/80 dark:bg-violet-950/60 dark:text-violet-300 dark:border-violet-800/70",
];

function toneForApp(appId: string): string {
  let hash = 0;
  for (let i = 0; i < appId.length; i++) {
    hash = (hash * 31 + appId.charCodeAt(i)) >>> 0;
  }
  return FALLBACK_TONES[hash % FALLBACK_TONES.length];
}

function AppIcon({
  appId,
  name,
  iconUrl,
}: {
  appId: string;
  name: string;
  iconUrl?: string | null;
}) {
  const [failedUrl, setFailedUrl] = useState<string | null>(null);
  const showImg = Boolean(iconUrl) && failedUrl !== iconUrl;

  if (showImg && iconUrl) {
    return (
      <img
        src={iconUrl}
        alt=""
        aria-hidden="true"
        loading="lazy"
        decoding="async"
        draggable={false}
        onError={() => setFailedUrl(iconUrl)}
        className="h-10 w-10 shrink-0 rounded-[10px] object-contain drop-shadow-[0_1px_2px_rgba(0,0,0,0.14)]"
      />
    );
  }

  const initial = (name.trim() || appId).charAt(0).toUpperCase();
  return (
    <div
      aria-hidden="true"
      className={cn(
        "flex h-10 w-10 shrink-0 items-center justify-center rounded-[10px] border text-sm font-semibold select-none",
        toneForApp(appId)
      )}
    >
      {initial}
    </div>
  );
}

function AppTile({
  appId,
  displayName,
  iconUrl,
  allowed,
  badgeLabel,
  onToggle,
}: {
  appId: string;
  displayName: string;
  iconUrl?: string | null;
  allowed: boolean;
  badgeLabel?: string;
  onToggle: (checked: boolean) => void;
}) {
  return (
    <div
      className={cn(
        "group flex items-center gap-3 rounded-xl border p-3 transition-colors",
        allowed
          ? "border-emerald-500/40 bg-emerald-50/40 dark:border-emerald-500/30 dark:bg-emerald-950/20"
          : "border-zinc-200/80 bg-white hover:border-zinc-300 hover:bg-zinc-50/60 dark:border-zinc-800/80 dark:bg-zinc-900/90 dark:hover:border-zinc-700 dark:hover:bg-zinc-800/50"
      )}
    >
      <AppIcon appId={appId} name={displayName} iconUrl={iconUrl} />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-1.5">
          <span className="truncate text-sm font-medium text-zinc-900 dark:text-zinc-100">
            {displayName}
          </span>
          {badgeLabel && (
            <Badge variant={allowed ? "success" : "secondary"} className="shrink-0">
              {badgeLabel}
            </Badge>
          )}
        </div>
        <div
          title={appId}
          className="mt-0.5 truncate font-mono text-[11px] text-zinc-500 dark:text-zinc-400"
        >
          {appId}
        </div>
      </div>
      <Switch
        aria-label={displayName}
        checked={allowed}
        onCheckedChange={onToggle}
        className="shrink-0"
      />
    </div>
  );
}

export function AppsPage({
  apps,
  platform,
  onRefresh,
}: {
  apps: DiscoveredApp[];
  platform: Platform;
  onRefresh: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const [installed, setInstalled] = useState<InstalledApp[]>([]);
  const [installedLoading, setInstalledLoading] = useState(true);
  const [manualOpen, setManualOpen] = useState(false);
  const [manualId, setManualId] = useState("");
  const [manualName, setManualName] = useState("");

  useEffect(() => {
    let active = true;
    void ipc
      .listInstalledApps()
      .then((list) => {
        if (active) setInstalled(list);
      })
      .catch(() => {
        if (active) setInstalled([]);
      })
      .finally(() => {
        if (active) setInstalledLoading(false);
      });
    return () => {
      active = false;
    };
  }, []);

  const allowedSet = useMemo(
    () => new Set(apps.filter((a) => a.allowed).map((a) => a.app_id)),
    [apps]
  );

  const iconMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const app of installed) {
      if (app.icon_data_url) {
        map.set(app.app_id, app.icon_data_url);
      }
    }
    return map;
  }, [installed]);

  const filteredDiscovered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = q
      ? apps.filter(
          (a) => a.app_id.toLowerCase().includes(q) || a.display_name.toLowerCase().includes(q)
        )
      : [...apps];
    return list.sort((a, b) => {
      if (a.allowed !== b.allowed) return a.allowed ? -1 : 1;
      return a.display_name.localeCompare(b.display_name);
    });
  }, [apps, query]);

  const filteredInstalled = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = q
      ? installed.filter(
          (a) => a.app_id.toLowerCase().includes(q) || a.display_name.toLowerCase().includes(q)
        )
      : [...installed];
    return list.sort((a, b) => {
      const aAllowed = allowedSet.has(a.app_id);
      const bAllowed = allowedSet.has(b.app_id);
      if (aAllowed !== bAllowed) return aAllowed ? -1 : 1;
      return a.display_name.localeCompare(b.display_name);
    });
  }, [installed, query, allowedSet]);

  async function toggleApp(appId: string, appPlatform: Platform, displayName: string, next: boolean) {
    try {
      await ipc.setAppAllowed(appId, appPlatform, displayName, next);
      await onRefresh();
      toast.success(`${displayName}: ${next ? t.apps.toggledOn : t.apps.toggledOff}`);
    } catch (err) {
      toast.error(String(err));
    }
  }

  async function handleManualSubmit(e: React.FormEvent) {
    e.preventDefault();
    const id = manualId.trim();
    if (!id) return;
    const name = manualName.trim() || id;
    await ipc.setAppAllowed(id, platform, name, true);
    setManualId("");
    setManualName("");
    setManualOpen(false);
    await onRefresh();
    toast.success(t.apps.addedManual);
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-lg font-semibold tracking-tight">{t.apps.title}</h2>
          <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">{t.apps.subtitle}</p>
        </div>
        <div className="flex items-center gap-2">
          <Badge variant={allowedSet.size > 0 ? "success" : "warning"}>
            {t.apps.allowedCount}: {allowedSet.size}
          </Badge>
          <Button size="sm" onClick={() => setManualOpen(true)}>
            <Plus className="h-3.5 w-3.5" />
            {t.apps.addManual}
          </Button>
        </div>
      </div>

      <Tabs defaultValue="discovered" className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <TabsList>
            <TabsTrigger value="discovered">
              {t.apps.tabDiscovered} ({apps.length})
            </TabsTrigger>
            <TabsTrigger value="installed">
              {t.apps.tabInstalled} ({installed.length})
            </TabsTrigger>
          </TabsList>

          <div className="relative w-64">
            <Search className="pointer-events-none absolute left-2.5 top-2 h-3.5 w-3.5 text-zinc-400" />
            <Input
              type="search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t.apps.searchPlaceholder}
              className="pl-8"
            />
          </div>
        </div>

        <TabsContent value="discovered">
          {filteredDiscovered.length === 0 ? (
            <Card>
              <p className="p-8 text-center text-xs text-zinc-500">{t.apps.emptyDiscovered}</p>
            </Card>
          ) : (
            <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
              {filteredDiscovered.map((app) => (
                <AppTile
                  key={app.app_id}
                  appId={app.app_id}
                  displayName={app.display_name}
                  iconUrl={iconMap.get(app.app_id)}
                  allowed={app.allowed}
                  badgeLabel={app.allowed ? t.common.allowed : t.common.blocked}
                  onToggle={(checked) =>
                    void toggleApp(app.app_id, app.platform, app.display_name, checked)
                  }
                />
              ))}
            </div>
          )}
        </TabsContent>

        <TabsContent value="installed" className="space-y-2.5">
          <p className="text-[11px] text-zinc-500">{t.apps.installedHint}</p>
          {installedLoading ? (
            <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
              {Array.from({ length: 6 }).map((_, i) => (
                <div
                  key={i}
                  className="flex h-[66px] animate-pulse items-center gap-3 rounded-xl border border-zinc-200/80 bg-white p-3 dark:border-zinc-800/80 dark:bg-zinc-900/90"
                >
                  <div className="h-10 w-10 shrink-0 rounded-[10px] bg-zinc-200/70 dark:bg-zinc-800" />
                  <div className="flex-1 space-y-1.5">
                    <div className="h-3.5 w-28 rounded bg-zinc-200/70 dark:bg-zinc-800" />
                    <div className="h-2.5 w-40 rounded bg-zinc-100 dark:bg-zinc-800/60" />
                  </div>
                </div>
              ))}
            </div>
          ) : filteredInstalled.length === 0 ? (
            <Card>
              <p className="p-8 text-center text-xs text-zinc-500">{t.apps.emptyInstalled}</p>
            </Card>
          ) : (
            <div className="grid max-h-[60vh] grid-cols-1 gap-2.5 overflow-y-auto pr-1 md:grid-cols-2">
              {filteredInstalled.map((app) => {
                const isAllowed = allowedSet.has(app.app_id);
                return (
                  <AppTile
                    key={app.app_id}
                    appId={app.app_id}
                    displayName={app.display_name}
                    iconUrl={app.icon_data_url}
                    allowed={isAllowed}
                    badgeLabel={isAllowed ? t.common.allowed : undefined}
                    onToggle={(checked) =>
                      void toggleApp(app.app_id, app.platform, app.display_name, checked)
                    }
                  />
                );
              })}
            </div>
          )}
        </TabsContent>
      </Tabs>

      <Dialog open={manualOpen} onOpenChange={setManualOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{t.apps.manualTitle}</DialogTitle>
            <DialogDescription>{t.apps.manualDesc}</DialogDescription>
          </DialogHeader>
          <form onSubmit={handleManualSubmit} className="space-y-3">
            <div className="space-y-1">
              <FieldLabel>Bundle ID / AUMID</FieldLabel>
              <Input
                required
                value={manualId}
                onChange={(e) => setManualId(e.target.value)}
                placeholder={t.apps.bundleIdPlaceholder}
              />
            </div>
            <div className="space-y-1">
              <FieldLabel>{t.apps.displayNamePlaceholder}</FieldLabel>
              <Input
                value={manualName}
                onChange={(e) => setManualName(e.target.value)}
                placeholder={t.apps.displayNamePlaceholder}
              />
            </div>
            <DialogFooter>
              <Button variant="outline" onClick={() => setManualOpen(false)}>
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
