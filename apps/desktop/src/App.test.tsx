import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { version } from "../package.json";
import App from "./App";

describe("Relay Desktop UI (zh-CN + en-US)", () => {
  it("defaults to Chinese UI, switches language, allows app, saves masked channel, and previews rules", async () => {
    render(<App />);

    // Default Chinese overview & readiness checklist
    await waitFor(() => {
      expect(screen.getByText("运行概览")).toBeInTheDocument();
      expect(screen.getByText("启用前检查清单")).toBeInTheDocument();
      expect(screen.getByText(`v${version}`)).toBeInTheDocument();
    });

    // Navigate to Apps (应用白名单) and allow Coding Agent via Radix Switch
    fireEvent.click(screen.getByRole("button", { name: /应用白名单/ }));
    await waitFor(() => {
      expect(screen.getByText("Coding Agent")).toBeInTheDocument();
    });
    const appSwitch = screen.getByRole("switch", { name: "Coding Agent" });
    fireEvent.click(appSwitch);
    await waitFor(() => {
      expect(appSwitch).toHaveAttribute("data-state", "checked");
    });

    // Navigate to Channels (推送渠道), open create dialog, save masked webhook
    fireEvent.click(screen.getByRole("button", { name: /推送渠道/ }));
    fireEvent.click(screen.getAllByRole("button", { name: /新增渠道/ })[0]);
    fireEvent.change(screen.getByPlaceholderText(/例如：研发告警群/), {
      target: { value: "飞书研发群" },
    });
    fireEvent.change(screen.getByPlaceholderText(/open\.feishu\.cn/), {
      target: { value: "https://open.feishu.cn/open-apis/bot/v2/hook/secret-token-xyz" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      expect(screen.getByText("飞书研发群")).toBeInTheDocument();
    });
    expect(screen.queryByText(/secret-token-xyz/)).not.toBeInTheDocument();

    // Navigate to Rules (转发规则), create rule, run live preview
    fireEvent.click(screen.getByRole("button", { name: /转发规则/ }));
    fireEvent.click(screen.getAllByRole("button", { name: /新增规则/ })[0]);
    fireEvent.change(screen.getByPlaceholderText(/Coding Agent 构建提醒/), {
      target: { value: "研发构建提醒" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    await waitFor(() => {
      expect(screen.getByText("研发构建提醒")).toBeInTheDocument();
    });

    fireEvent.click(screen.getByRole("button", { name: /运行模拟预览/ }));
    await waitFor(() => {
      expect(screen.getByText("将触发转发")).toBeInTheDocument();
    });

    // Switch language to English and confirm UI updates immediately
    fireEvent.click(screen.getByRole("button", { name: "切换语言" }));
    await waitFor(() => {
      expect(screen.getByText("Routing Rules & Preview")).toBeInTheDocument();
    });
  });
});
