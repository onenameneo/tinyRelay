# TinyRelay

**把你关心的桌面通知，转发到飞书、Lark、企业微信或自己的 Webhook。**

例如，离开电脑时也能在手机上收到构建失败提醒，而邮件和其他应用的通知仍留在本机。TinyRelay 在本地采集和筛选通知，不需要注册账号，也不经过 TinyRelay 的中转服务器。

![TinyRelay 运行概览：采集器状态、初次设置清单和投递统计](assets/screenshots/overview.png)

[功能介绍](#功能介绍) · [快速开始](#快速开始) · [隐私与权限](#隐私与权限) · [开发与验证](#开发与验证)

## 功能介绍

| 功能 | 能做什么 |
| --- | --- |
| 应用白名单 | 默认不转发任何应用。可以从已发现或本机已安装的应用中选择，也可以手动添加应用 ID。 |
| 转发规则 | 按应用、标题或正文关键词、正则、时段筛选，也可以只在手动开启「离开电脑模式」时转发。多条规则命中同一渠道时，只投递一次。 |
| 推送渠道 | 支持飞书 / Lark 自定义机器人、企业微信群机器人和通用 HTTPS Webhook。配置好渠道后，可以先发送一条固定的模拟消息测试连通性。 |
| 内容控制和预览 | 新规则默认仅发送标题；也可选择脱敏正文或完整正文，受全局策略上限限制。模拟预览会显示目标渠道和输出载荷，不会推送。 |
| 队列和投递历史 | 待发消息进入本地加密队列，临时失败会重试。可在投递历史查看结果，也能随时从托盘暂停转发。 |

![TinyRelay 规则预览：示例构建失败通知匹配规则，输出中的正文为空](assets/screenshots/rules-preview.png)

*截图来自桌面界面的浏览器演示模式，使用合成数据，未读取或发送真实通知。*

## 快速开始

下面以 **macOS** 为例，启动桌面 App 并转发一条测试通知。

### 1. 安装并启动

在 [GitHub Releases](https://github.com/onenameneo/tinyRelay/releases) 有构建包时，Apple Silicon 用户可下载 `TinyRelay-v版本号-macos-arm64.zip`。核对同版的 SHA-256 校验文件后，解压并将 `TinyRelay.app` 移到「应用程序」。如果 macOS 提示无法验证开发者，且你确认来源可信，可按 [Apple 的说明](https://support.apple.com/zh-cn/102445) 在「系统设置 → 隐私与安全性」为这个 App 选择「仍要打开」。不要关闭系统保护，也不要忽略恶意软件或文件损坏警告。

也可以从源码构建：

先安装 Git、Rust stable、Node.js 22+ 和 pnpm。macOS 需要 Xcode Command Line Tools（若尚未安装，运行 `xcode-select --install`）。

```bash
git clone https://github.com/onenameneo/tinyRelay.git
cd tinyRelay
pnpm install --frozen-lockfile
pnpm tauri:build
open target/release/bundle/macos/TinyRelay.app
```

### 2. 配置第一条转发规则

1. **授权采集**：打开 TinyRelay 的「快速上手」，前往 macOS **系统设置 → 隐私与安全性 → 完全磁盘访问权限**，添加并启用 `TinyRelay.app`。如果系统要求重新启动应用，先退出再打开；回到 TinyRelay 点击「重新检测并启动」。
2. **允许一个应用**：进入「应用白名单」，从「本机已安装应用」启用 **Script Editor**，或手动添加 `com.apple.ScriptEditor2`。以后可以换成你实际想转发的应用。
3. **添加渠道**：在「推送渠道 → 新增渠道」选择已创建的群机器人或 Webhook 类型，填写地址以及对方要求的签名密钥（如有）。保存后点「发送模拟测试」，确认目标群或服务收到消息。不要把 Webhook 地址贴到 issue 或聊天中。
4. **新建规则**：在「转发规则」选择刚才允许的应用和推送渠道，策略保留「仅标题」，标题关键词填 `TinyRelay 测试`。先在「规则实时模拟预览」中填入同样的应用 ID 和测试标题，确认显示「将触发转发」。

### 3. 发送一条测试通知

保持 TinyRelay 运行，在终端执行：

```bash
osascript -e 'display notification "这是一条合成通知" with title "TinyRelay 测试"'
```

先确认 macOS 显示了系统通知，再去 TinyRelay 的「投递历史」和目标群查看结果。若未转发，先看「概览」的采集器是否就绪，再检查测试通知在「应用白名单」里的来源 ID 是否与规则一致，以及转发是否处于暂停状态。

## 隐私与权限

- **默认拒绝。** 只有获准应用的通知在命中已启用规则后才会发送。验证码和 Token 脱敏是尽力而为；标题也可能含有敏感信息，建议先用模拟预览检查输出。
- **本地处理不等于消息不离开设备。** TinyRelay 不做云端中转；一旦发送，内容对你配置的目标服务及有权查看目标会话的人可见。
- **凭据不以明文写入磁盘。** Webhook 地址和密钥存于系统凭据库；凭据库不可用时使用仅会话内存模式，重启后需重新输入。投递历史保留状态等元数据和脱敏错误，不保存通知正文。
- **macOS 的完全磁盘访问权限范围较广。** TinyRelay 用它只读打开系统通知数据库，不替你绕过或修改系统权限。

## 开发与验证

| 平台 | 当前状态 |
| --- | --- |
| macOS | 上面的源码构建流程面向 macOS。已验证合成通知数据库上的采集测试和无授权时的权限检查；授权后的实机端到端采集尚未完整验证。 |
| Windows / Linux | 已有原生采集适配器，安装、授权和实机转发尚未验证；CI 的合成端到端测试目前有超时。 |

```bash
pnpm dev:desktop    # 浏览器演示，不采集系统通知，不发送 Webhook
pnpm tauri:dev      # 启动原生桌面开发版
pnpm test:desktop   # 前端测试
pnpm build:desktop  # 前端生产构建
cargo test --workspace --locked
cargo run -p relay-cli -- doctor  # 诊断，不输出通知正文或凭据
```

桌面界面在 `apps/desktop/`，诊断 CLI 在 `apps/cli/`，采集、规则、存储和投递等 Rust 模块在 `crates/`。构建与测试进度见 [GitHub Actions](https://github.com/onenameneo/tinyRelay/actions)。

## 版本与构建

- **升级版本**：按 `主版本.次版本.修订号` 更新 `apps/desktop/package.json` 的 `version` 和根 `Cargo.toml` 的 `[workspace.package].version`。运行 `cargo update --workspace` 刷新 `Cargo.lock`，一起提交。桌面界面和 `.app` 都从桌面包读取版本号。
- **本地打包**：在 Apple Silicon Mac 上执行 `pnpm install --frozen-lockfile` 和 `pnpm package:macos`。在 `target/release-assets/` 获得带版本号的 `.zip` 和对应的 `.zip.sha256`。在该目录运行 `shasum -a 256 -c *.zip.sha256` 可验证完整性。
- **GitHub 构建**：可以先从 Actions 手动运行 **Build macOS package** 验证；准备发版时，对已推送且版本一致的提交打标签并推送，例如 `git tag -a v0.1.0 -m 'TinyRelay v0.1.0'`、`git push origin v0.1.0`。标签和两个清单的版本不一致时，构建会停止。
- **发布**：检查 Actions 的 ZIP 和校验文件后，再手动附到对应标签的 GitHub Release，写明变更和已知限制。ZIP 内的 App 使用 ad-hoc（临时）签名，不需要 Apple 开发者账户或 GitHub Secrets；它没有 Developer ID 签名或 Apple 公证，适合作为预览包。当前流程不生成 Intel Mac、Windows 或 Linux 安装包。
