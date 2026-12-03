# Relay (`tinyRelay`)

Local-first cross-platform desktop notification gateway built with Rust, Tauri 2, and React.

Relay collects system notifications after explicit user authorization, filters and redacts them locally against a default-deny allowlist and rule engine, queues them in an AEAD-encrypted SQLite outbox, and dispatches them to Lark, Feishu, WeCom, or Generic HTTPS Webhooks.

## Workspace Layout

- `apps/cli` — `relay doctor` and `relay capture` diagnostic CLI
- `apps/desktop` — Tauri 2 + React + Tailwind desktop app & system tray
- `crates/relay-core` — Domain models, traits, error taxonomy, sanitization
- `crates/relay-collector-macos` — Read-only SQLite + binary plist collector (`usernoted`)
- `crates/relay-collector-windows` — WinRT `UserNotificationListener` collector & normalizer
- `crates/relay-collector-linux` — Session D-Bus `BecomeMonitor` collector & normalizer
- `crates/relay-storage` — SQLite WAL outbox, ChaCha20-Poly1305 AEAD, OS keyring store
- `crates/relay-rules` — Default-deny allowlist, rule priority/windows, redaction, preview
- `crates/relay-providers` — Lark/Feishu, WeCom, Generic Webhook HTTP clients
- `crates/relay-dispatcher` — Bounded concurrency, per-channel rate limiting, backoff, leases
- `crates/relay-runtime` — Lifecycle orchestration and IPC backend

## Quick Commands

```bash
# Diagnostics (never outputs secrets or notification bodies)
cargo run -p relay-cli -- doctor

# Controlled capture for a single app ID (metadata only by default)
cargo run -p relay-cli -- capture --app-id com.example.agent --duration 30

# Run Rust tests
cargo test --workspace --locked

# Run frontend tests & build
pnpm install
pnpm test:desktop
pnpm build:desktop

# Build standalone macOS TinyRelay.app bundle (recommended for granting Full Disk Access directly to TinyRelay.app)
pnpm tauri:build
# Output: target/release/bundle/macos/TinyRelay.app
```

## Security Defaults

- Global allowlist is **empty by default** (denies all notifications).
- Default payload policy is **`title_only`** with best-effort OTP/token redaction.
- Webhook URLs and secrets are kept in the OS credential store; if unavailable, Relay switches to explicit session-only memory mode instead of writing plaintext secrets to disk.
