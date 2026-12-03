import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  AppWindow,
  BellRing,
  History,
  Languages,
  Moon,
  Pause,
  Play,
  Power,
  Settings as SettingsIcon,
  Sliders,
  Sun,
  Webhook,
} from "lucide-react";
import { Toaster, toast } from "sonner";
import { version } from "../package.json";
import { AppsPage } from "./components/pages/AppsPage";
import { ChannelsPage } from "./components/pages/ChannelsPage";
import { HistoryPage } from "./components/pages/HistoryPage";
import { OnboardingPage } from "./components/pages/OnboardingPage";
import { OverviewPage, type PageId } from "./components/pages/OverviewPage";
import { RulesPage } from "./components/pages/RulesPage";
import { SettingsPage } from "./components/pages/SettingsPage";
import { Button } from "./components/ui/button";
import { I18nProvider, useI18n } from "./lib/i18n";
import { ipc } from "./lib/ipc";
import type {
  AppLanguage,
  AppSettings,
  ChannelView,
  DeliveryHistoryEntry,
  DiscoveredApp,
  Rule,
  RuntimeStatus,
} from "./lib/types";

export default function App() {
  const [lang, setLang] = useState<AppLanguage>("zh-CN");
  return (
    <I18nProvider lang={lang} setLang={setLang}>
      <RelayShell />
    </I18nProvider>
  );
}

function RelayShell() {
  const { t, lang, setLang } = useI18n();
  const [page, setPage] = useState<PageId>("overview");
  const [dark, setDark] = useState(false);
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [apps, setApps] = useState<DiscoveredApp[]>([]);
  const [channels, setChannels] = useState<ChannelView[]>([]);
  const [rules, setRules] = useState<Rule[]>([]);
  const [history, setHistory] = useState<DeliveryHistoryEntry[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);

  const refreshAll = useCallback(async () => {
    try {
      const [st, ap, ch, ru, hi, se] = await Promise.all([
        ipc.getRuntimeStatus(),
        ipc.listDiscoveredApps(),
        ipc.listChannels(),
        ipc.listRules(),
        ipc.listDeliveryHistory(200),
        ipc.getSettings(),
      ]);
      setStatus(st);
      setApps(ap);
      setChannels(ch);
      setRules(ru);
      setHistory(hi);
      setSettings(se);
      if (se.language === "zh-CN" || se.language === "en-US") {
        setLang(se.language);
      }
    } catch (err) {
      toast.error(String(err));
    }
  }, [setLang]);

  useEffect(() => {
    void refreshAll();
    const timer = window.setInterval(() => {
      void ipc
        .getRuntimeStatus()
        .then(setStatus)
        .catch(() => {});
      void ipc
        .listDeliveryHistory(200)
        .then(setHistory)
        .catch(() => {});
    }, 5000);
    return () => window.clearInterval(timer);
  }, [refreshAll]);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
  }, [dark]);

  async function handleSaveSettings(next: AppSettings) {
    await ipc.updateSettings(next);
    setSettings(next);
    if (next.language === "zh-CN" || next.language === "en-US") {
      setLang(next.language);
    }
    await refreshAll();
  }

  async function handleQuickLangToggle() {
    const nextLang: AppLanguage = lang === "zh-CN" ? "en-US" : "zh-CN";
    setLang(nextLang);
    if (settings) {
      const nextSettings = { ...settings, language: nextLang };
      setSettings(nextSettings);
      await ipc.updateSettings(nextSettings);
    }
  }

  async function handleTogglePause() {
    if (!status) return;
    const next = await ipc.setPaused(!status.paused);
    setStatus({ ...status, paused: next });
    toast.info(next ? t.sidebar.paused : t.sidebar.running);
  }

  const allowedCount = apps.filter((a) => a.allowed).length;
  const collectorReady = status?.collector_health.status === "ready";
  const primaryNav: { id: PageId; label: string; icon: typeof Activity; badge?: number }[] = [
    { id: "overview", label: t.nav.overview, icon: Activity },
    { id: "apps", label: t.nav.apps, icon: AppWindow, badge: allowedCount },
    { id: "channels", label: t.nav.channels, icon: Webhook, badge: channels.length },
    { id: "rules", label: t.nav.rules, icon: Sliders, badge: rules.length },
    { id: "history", label: t.nav.history, icon: History },
  ];
  const secondaryNav: { id: PageId; label: string; icon: typeof Activity; dot?: boolean }[] = [
    { id: "onboarding", label: t.nav.onboarding, icon: BellRing, dot: !collectorReady },
    { id: "settings", label: t.nav.settings, icon: SettingsIcon },
  ];

  const isLive = status?.running && !status.paused && collectorReady;
  const statusText = status?.paused
    ? t.sidebar.paused
    : isLive
      ? t.sidebar.running
      : status
        ? t.status[status.collector_health.status]
        : t.sidebar.paused;

  return (
    <div className="h-screen flex overflow-hidden bg-zinc-50 dark:bg-zinc-950 text-zinc-900 dark:text-zinc-100">
      <Toaster richColors position="bottom-right" theme={dark ? "dark" : "light"} />

      {/* Sidebar */}
      <aside className="w-56 shrink-0 border-r border-zinc-200/80 dark:border-zinc-800/80 bg-white/95 dark:bg-zinc-900/95 backdrop-blur-md p-3 flex flex-col justify-between">
        <div className="space-y-4">
          {/* Brand header */}
          <div className="flex items-center gap-2.5 px-2 pt-1">
            <div className="h-8 w-8 shrink-0 rounded-xl bg-gradient-to-br from-blue-500 via-indigo-600 to-indigo-800 text-white flex items-center justify-center shadow-xs ring-1 ring-inset ring-white/20">
              <svg viewBox="0 0 24 24" className="h-4.5 w-4.5" aria-hidden="true">
                <rect x="3.5" y="7.5" width="13" height="10.5" rx="2.5" fill="currentColor" fillOpacity="0.92" />
                <circle cx="17.5" cy="7.5" r="4.5" fill="#2563EB" stroke="white" strokeWidth="1.2" />
                <path
                  d="M15.8 9.2 L19.1 5.9 M16.6 5.8 H19.2 V8.4"
                  fill="none"
                  stroke="white"
                  strokeWidth="1.5"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                />
              </svg>
            </div>
            <div className="min-w-0">
              <h1 className="text-sm font-semibold tracking-tight truncate">{t.appName}</h1>
              <p className="text-[11px] text-zinc-500 dark:text-zinc-400 truncate">
                {t.appTagline}
              </p>
            </div>
          </div>

          {/* Primary Navigation */}
          <nav className="space-y-0.5">
            {primaryNav.map((item) => {
              const Icon = item.icon;
              const active = page === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setPage(item.id)}
                  className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-lg text-[13px] font-medium transition-colors cursor-pointer ${
                    active
                      ? "bg-indigo-600/10 text-indigo-700 dark:bg-indigo-500/15 dark:text-indigo-300"
                      : "text-zinc-600 dark:text-zinc-400 hover:bg-zinc-100/90 dark:hover:bg-zinc-800/70 hover:text-zinc-900 dark:hover:text-zinc-100"
                  }`}
                >
                  <span className="flex items-center gap-2.5">
                    <Icon className="h-4 w-4 shrink-0" />
                    {item.label}
                  </span>
                  {typeof item.badge === "number" && item.badge > 0 && (
                    <span
                      className={`text-[11px] tabular-nums ${
                        active
                          ? "text-indigo-600 dark:text-indigo-300 font-semibold"
                          : "text-zinc-400 dark:text-zinc-500"
                      }`}
                    >
                      {item.badge}
                    </span>
                  )}
                </button>
              );
            })}
          </nav>

          {/* Secondary Navigation */}
          <div className="pt-2 border-t border-zinc-200/70 dark:border-zinc-800/70">
            <nav className="space-y-0.5">
              {secondaryNav.map((item) => {
                const Icon = item.icon;
                const active = page === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => setPage(item.id)}
                    className={`w-full flex items-center justify-between px-2.5 py-1.5 rounded-lg text-[13px] font-medium transition-colors cursor-pointer ${
                      active
                        ? "bg-indigo-600/10 text-indigo-700 dark:bg-indigo-500/15 dark:text-indigo-300"
                        : "text-zinc-600 dark:text-zinc-400 hover:bg-zinc-100/90 dark:hover:bg-zinc-800/70 hover:text-zinc-900 dark:hover:text-zinc-100"
                    }`}
                  >
                    <span className="flex items-center gap-2.5">
                      <Icon className="h-4 w-4 shrink-0" />
                      {item.label}
                    </span>
                    {item.dot && <span className="h-1.5 w-1.5 rounded-full bg-amber-500" />}
                  </button>
                );
              })}
            </nav>
          </div>
        </div>

        {/* Footer: compact status pill + utility row */}
        <div className="space-y-2 pt-3 border-t border-zinc-200/80 dark:border-zinc-800/80">
          <div className="flex items-center justify-between gap-2 rounded-lg border border-zinc-200/80 dark:border-zinc-800 bg-zinc-50/90 dark:bg-zinc-950/60 px-2.5 py-2">
            <div className="flex items-center gap-2 min-w-0">
              <span
                className={`h-2 w-2 shrink-0 rounded-full ${
                  status?.paused
                    ? "bg-amber-500"
                    : isLive
                      ? "bg-emerald-500 animate-pulse"
                      : "bg-zinc-400 dark:bg-zinc-600"
                }`}
              />
              <span className="text-xs font-medium truncate text-zinc-700 dark:text-zinc-200">
                {statusText}
              </span>
            </div>
            <Button
              variant={status?.paused ? "default" : "ghost"}
              size="icon"
              className="h-6 w-6 shrink-0"
              aria-label={status?.paused ? t.sidebar.resume : t.sidebar.pause}
              title={status?.paused ? t.sidebar.resume : t.sidebar.pause}
              onClick={() => void handleTogglePause()}
            >
              {status?.paused ? <Play className="h-3 w-3" /> : <Pause className="h-3 w-3" />}
            </Button>
          </div>

          <div className="flex items-center justify-between px-1">
            <span className="text-[11px] font-mono text-zinc-400 dark:text-zinc-500">v{version}</span>
            <div className="flex items-center gap-0.5">
              <Button
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-[11px] text-zinc-500"
                aria-label={t.sidebar.switchLang}
                title={t.sidebar.switchLang}
                onClick={() => void handleQuickLangToggle()}
              >
                <Languages className="h-3.5 w-3.5" />
                {lang === "zh-CN" ? "EN" : "中文"}
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="h-7 w-7 text-zinc-500"
                aria-label={t.sidebar.toggleTheme}
                title={t.sidebar.toggleTheme}
                onClick={() => setDark((d) => !d)}
              >
                {dark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
              </Button>
              <Button
                variant="ghost"
                size="icon"
                className="h-7 w-7 text-zinc-400 hover:text-red-600 dark:hover:text-red-400"
                aria-label={t.sidebar.quit}
                title={t.sidebar.quit}
                onClick={() => void ipc.quitApp()}
              >
                <Power className="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
        </div>
      </aside>

      {/* Main Content */}
      <main className="flex-1 overflow-y-auto p-6">
        <div className="mx-auto max-w-5xl space-y-5">
        {status?.session_only_mode && (
          <div className="rounded-xl border border-amber-200 bg-amber-50/90 px-4 py-2.5 text-xs text-amber-800 dark:border-amber-900/60 dark:bg-amber-950/40 dark:text-amber-200">
            {t.common.sessionOnlyWarning}
          </div>
        )}

        {page === "overview" && status && (
          <OverviewPage
            status={status}
            apps={apps}
            channels={channels}
            rules={rules}
            history={history}
            onNavigate={setPage}
            onRefresh={refreshAll}
          />
        )}

        {page === "onboarding" && (
          <OnboardingPage onNavigate={setPage} onRefresh={refreshAll} />
        )}

        {page === "apps" && (
          <AppsPage
            apps={apps}
            platform={status?.collector_health.platform ?? "macos"}
            onRefresh={refreshAll}
          />
        )}

        {page === "channels" && (
          <ChannelsPage channels={channels} onRefresh={refreshAll} />
        )}

        {page === "rules" && (
          <RulesPage rules={rules} apps={apps} channels={channels} onRefresh={refreshAll} />
        )}

        {page === "history" && (
          <HistoryPage history={history} channels={channels} onRefresh={refreshAll} />
        )}

        {page === "settings" && settings && (
          <SettingsPage
            settings={settings}
            dark={dark}
            onToggleDark={setDark}
            onSaveSettings={handleSaveSettings}
          />
        )}
        </div>
      </main>
    </div>
  );
}
