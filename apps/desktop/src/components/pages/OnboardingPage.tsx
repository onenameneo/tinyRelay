import { useState } from "react";
import {
  CheckCircle2,
  Copy,
  ExternalLink,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Terminal,
} from "lucide-react";
import { toast } from "sonner";
import { useI18n } from "../../lib/i18n";
import { ipc } from "../../lib/ipc";
import type { DiagnosticReport } from "../../lib/types";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "../ui/card";
import type { PageId } from "./OverviewPage";

const TEST_NOTIFY_CMD = `osascript -e 'display notification "12 tests passed (OTP 123456)" with title "TinyRelay 实机测试"'`;

export function OnboardingPage({
  onNavigate,
  onRefresh,
}: {
  onNavigate: (page: PageId) => void;
  onRefresh: () => Promise<void>;
}) {
  const { t } = useI18n();
  const [diag, setDiag] = useState<DiagnosticReport | null>(null);
  const [busy, setBusy] = useState(false);

  async function handleRunDiag() {
    setBusy(true);
    try {
      const report = await ipc.runDiagnostics();
      setDiag(report);
    } finally {
      setBusy(false);
    }
  }

  async function handleRecheck() {
    const st = await ipc.restartCollector();
    await onRefresh();
    if (st.collector_health.status === "ready") {
      toast.success(t.overview.recheckedReady);
    } else {
      toast.warning(t.overview.recheckedNotReady);
    }
  }

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(TEST_NOTIFY_CMD);
      toast.success(t.onboarding.copied);
    } catch {
      toast.info(TEST_NOTIFY_CMD);
    }
  }

  return (
    <div className="space-y-5 max-w-3xl">
      <div>
        <h2 className="text-lg font-semibold tracking-tight">{t.onboarding.title}</h2>
        <p className="text-xs text-zinc-500 dark:text-zinc-400 mt-0.5">{t.onboarding.subtitle}</p>
      </div>

      <Card className="border-indigo-200/70 dark:border-indigo-900/60 bg-indigo-50/40 dark:bg-indigo-950/20">
        <CardHeader>
          <CardTitle className="flex items-center gap-2 text-indigo-800 dark:text-indigo-300">
            <ShieldCheck className="h-4 w-4" />
            {t.onboarding.disclosureTitle}
          </CardTitle>
        </CardHeader>
        <CardContent className="space-y-2 text-xs text-zinc-700 dark:text-zinc-300 leading-relaxed">
          <p>• {t.onboarding.disclosure1}</p>
          <p>• {t.onboarding.disclosure2}</p>
          <p>• {t.onboarding.disclosure3}</p>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.onboarding.step1Title}</CardTitle>
          <CardDescription>{t.onboarding.step1Desc}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-wrap gap-2">
          <Button
            size="sm"
            onClick={async () => {
              const msg = await ipc.requestCollectorPermission();
              toast.info(msg);
            }}
          >
            <ExternalLink className="h-3.5 w-3.5" />
            {t.overview.openPermission}
          </Button>
          <Button variant="outline" size="sm" onClick={() => void handleRecheck()}>
            <RefreshCw className="h-3.5 w-3.5" />
            {t.overview.recheckStart}
          </Button>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>{t.onboarding.step2Title}</CardTitle>
          <CardDescription>{t.onboarding.step2Desc}</CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          <Button variant="outline" size="sm" disabled={busy} onClick={() => void handleRunDiag()}>
            {t.onboarding.runDiag}
          </Button>
          {diag && (
            <div className="space-y-2 rounded-lg border border-zinc-200 dark:border-zinc-800 bg-zinc-50 dark:bg-zinc-950 p-3">
              {diag.items.map((item) => (
                <div key={item.check} className="flex items-start gap-2 text-xs">
                  {item.ok ? (
                    <CheckCircle2 className="h-4 w-4 text-emerald-500 shrink-0 mt-0.5" />
                  ) : (
                    <ShieldAlert className="h-4 w-4 text-amber-500 shrink-0 mt-0.5" />
                  )}
                  <div>
                    <span className="font-mono font-medium">{item.check}</span>
                    <p className="text-zinc-500 dark:text-zinc-400">{item.message}</p>
                  </div>
                </div>
              ))}
            </div>
          )}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <Terminal className="h-4 w-4 text-indigo-600 dark:text-indigo-400" />
            {t.onboarding.step3Title}
          </CardTitle>
          <CardDescription>{t.onboarding.step3Desc}</CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          <div className="flex items-center justify-between gap-2 rounded-lg border border-zinc-200 dark:border-zinc-800 bg-zinc-950 text-zinc-100 px-3 py-2.5">
            <code className="text-[11px] font-mono break-all">{TEST_NOTIFY_CMD}</code>
            <Button
              variant="secondary"
              size="sm"
              className="shrink-0"
              onClick={() => void handleCopy()}
            >
              <Copy className="h-3 w-3" />
              {t.onboarding.copyCmd}
            </Button>
          </div>
          <div className="flex flex-wrap gap-2 pt-1">
            <Button size="sm" onClick={() => onNavigate("apps")}>
              {t.onboarding.nextApps}
            </Button>
            <Button variant="outline" size="sm" onClick={() => onNavigate("channels")}>
              {t.onboarding.nextChannels}
            </Button>
            <Badge variant="outline" className="ml-auto">
              com.apple.ScriptEditor2
            </Badge>
          </div>
        </CardContent>
      </Card>
    </div>
  );
}
