# ACP harnesses & cloud credentials

In OpenScreen V3, in-app AI Chat **no longer configures 9 direct LLM API providers or runs an in-house SSE agent loop**. Instead, Chat connects to an external or OpenScreen-managed **Agent Client Protocol (ACP)** coding/editing harness over stdio JSON-RPC 2.0, while a single optional `fal.ai` API key powers Voice, Lip-Sync, one-shot Subtitle Translation, and (optionally) 1-click **OpenCode + `fal.ai`** chat.

See [ai-agent.md](ai-agent.md) for the ACP protocol flow, Live MCP auto-binding, and permission model.

## Built-in ACP harnesses

Harnesses appear in the Chat Setup Wizard and **Settings → AI Agent (ACP)** in canonical order (defined in [`crates/openscreen-acp/src/harnesses.rs`](../../crates/openscreen-acp/src/harnesses.rs) and orchestrated by [`crates/openscreen-app/src/acp_runtime.rs`](../../crates/openscreen-app/src/acp_runtime.rs)):

| Order | ID | Display name | Launch command | Notes |
|---|---|---|---|---|
| 1 | `opencode` | **OpenCode** | `opencode acp` | **1st-class zero-Node.js harness.** Supports explicit-click SHA-256 verified managed download to `<configDir>/tools/opencode/` (works even inside sandboxes) and 1-click **`fal.ai` mode** via an isolated OpenScreen config file. |
| 2 | `claude-code` | **Claude Code** | `claude-agent-acp` or `npx -y @agentclientprotocol/claude-agent-acp` | Uses the user's own Claude Code CLI (`claude login`). Prefers native `claude-agent-acp` on PATH; falls back to `npx` when Node.js 20+ is present. |
| 3 | `codex` | **Codex** | `codex-acp` or `npx -y @agentclientprotocol/codex-acp` | Uses the user's own OpenAI Codex CLI (`codex login`). Prefers native `codex-acp` on PATH; falls back to `npx` when Node.js 20+ is present. |
| 4 | `antigravity` | **Antigravity (`agy`)** | `agy acp` | Native CLI harness (`agy login`). Windows discovery explicitly searches `%LOCALAPPDATA%\agy\bin` in addition to `PATH`. |
| 5 | `deepseek-harness` | **DeepSeek Harness (`dsh`)** | `dsh --profile acp` | Native CLI harness (`dsh login`). |
| 6 | `custom` | **Custom ACP Agent** | User command + args | Accepts any ACP-compatible stdio binary, or an entry chosen from the **opt-in** ACP Registry (`https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json`, fetched only on explicit user click). |

## Isolated OpenCode + `fal.ai` mode

Users who already entered a `fal.ai` key for Voice/Lip-Sync/Translation (or want pay-as-you-go multi-model access without installing Node.js or configuring another CLI) can connect **OpenCode + `fal.ai`** in one click:

1. OpenScreen writes an isolated config file at `<configDir>/acp/opencode/opencode.json` (never touching `$HOME/.config/opencode/`).
2. The generated JSON targets `https://fal.run/openrouter/router/openai/v1` with header `"Authorization": "Key {env:FAL_KEY}"` and advertises OpenScreen's curated tool-capable models (`FAL_LLM_DEFAULT_MODELS`, defaulting to `google/gemini-4-hydrogen`).
3. OpenScreen launches `opencode acp` with `OPENCODE_CONFIG=<configDir>/acp/opencode/opencode.json` and injects `FAL_KEY` **only in the child process environment** (`LaunchEnv::set_secret`).
4. The raw `FAL_KEY` value is **never written to `opencode.json`, `acp-config.json`, `<projectId>.chat.json`, or logs**.

## Harness detection & sandbox behavior

GUI-launched desktop apps frequently inherit a minimal `PATH`. `build_enriched_search_paths` probes standard tool locations deterministically before resolving binaries (preferring `.exe` → `.cmd` → `.bat` on Windows so npm `.cmd` shims win over POSIX shims):

- **Managed tools (highest priority):** `<configDir>/tools/opencode`, `<configDir>/tools/bin`, and OS app-data tool folders.
- **macOS:** `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`, `~/.cargo/bin`, `~/.opencode/bin`, `~/.volta/bin`, `~/.asdf/shims`, `~/.mise/shims`, plus `~/.nvm/versions/node/*/bin` and `~/.fnm/node-versions/*/installation/bin` sorted newest semver first.
- **Windows:** `%LOCALAPPDATA%\agy\bin`, `%LOCALAPPDATA%\Programs\*` (and `*\bin`), `%LOCALAPPDATA%\fnm_multishells\*`, `%USERPROFILE%\.{local,cargo,opencode,volta}\bin`, `%APPDATA%\npm`, `%APPDATA%\nvm\*`, `%APPDATA%\fnm\node-versions\*\installation`, `%NVM_SYMLINK%`, `%NVM_HOME%\*`, and `%ProgramFiles%\nodejs`.
- **Linux:** `~/.local/bin`, `~/.cargo/bin`, `~/.opencode/bin`, `~/.volta/bin`, `~/.asdf/shims`, `~/.mise/shims`, nvm/fnm semver-sorted bins, `/usr/local/bin`, `/usr/bin`.

Detection returns one of four granular `HarnessDetectionStatus` states shown directly in the Setup Wizard:

| Status | Meaning | Remediation shown in UI |
|---|---|---|
| `Ready` | Executable (and adapter if required) resolved (`ManagedInstall`, `NativeBinary`, `NpxAdapter`, or `CustomPath`). | Ready to connect. |
| `MissingAdapter` | Base CLI (`claude` or `codex`) is installed, but neither the native ACP adapter binary nor `node` + `npx` was found. | Exact install command (`npm install -g @agentclientprotocol/...` or Node.js 20+). |
| `NotInstalled` | Neither the CLI nor adapter was found. | OS-specific install steps, plus 1-click **Install OpenCode** when `supportsManagedDownload` is true. |
| `SandboxBlocked` | Process is confined in Flatpak, Snap, or macOS App Sandbox (`SandboxKind::blocks_host_harnesses()`). | Suggests managed **OpenCode** (inside OpenScreen's own data dir) or connecting the host CLI externally to OpenScreen's Live MCP HTTP server. |

## Authentication & quota remediation

OpenScreen **never scrapes, copies, or reuses third-party CLI OAuth tokens** (and does not bundle vendor OAuth client IDs). Each external harness owns its own sign-in and billing state.

When an ACP agent returns an authentication or quota/rate-limit failure, `classify_agent_error` ([`crates/openscreen-acp/src/protocol.rs`](../../crates/openscreen-acp/src/protocol.rs)) detects `AuthRequired` vs `QuotaExceeded` and renders:

1. The harness's official interactive login command (`opencode auth login`, `claude login`, `codex login`, `agy login`, or `dsh login`) with a one-click copy button and retry action.
2. A one-click **Switch to OpenCode + `fal.ai`** fallback whenever the user wants pay-as-you-go access without troubleshooting a subscription CLI.

## Credential storage

Non-secret ACP harness preferences (selected `harnessId`, `useFalWithOpencode`, `modelId`, `modeId`, custom command/args, managed OpenCode path, and `allowOpenscreenEdits`) live in `<configDir>/acp-config.json`. **Secrets never land in JSON files on disk.**

All cloud API keys and the persistent external MCP bearer token live exclusively in the OS-sanctioned credential vault via [`crates/openscreen-core/src/secrets.rs`](../../crates/openscreen-core/src/secrets.rs):

- **Windows:** Windows Credential Manager (`CredWriteW` / `CredReadW`).
- **macOS:** macOS Keychain (`SecItemAdd` / `SecItemCopyMatching`).
- **Linux:** Secret Service / `libsecret` (`oo7`).

Key writes fail loudly rather than silently falling back to plaintext storage. Environment variables (such as `FAL_KEY` / `FAL_API_KEY`) take precedence when present. Legacy Electron `safeStorage` migration (`openscreen-cli migrate-keys` / `os_migrate_safestorage_json`) extracts valid `{ apiKey }` entries and ignores retired pre-1.8.0 `codex` / `github-device` / `github-pat` credential rows without failing the read.

## Role of the `fal.ai` key

The `fal.ai` API key is configured in **Settings → Voice, Lip-Sync & Translation** and powers three distinct features:

1. **Voice cloning, speech synthesis & webcam lip-sync / talking avatars** ([`crates/openscreen-app/src/narration_generate.rs`](../../crates/openscreen-app/src/narration_generate.rs)) — Transcript V3 narration generation (`reviewNarration` → explicit user approval → `generateNarration`).
2. **One-shot subtitle translation** ([`crates/openscreen-app/src/transcript_ops.rs`](../../crates/openscreen-app/src/transcript_ops.rs) `translate_segments_via_fal`) — A pure, agent-loop-free one-shot JSON POST via [`crates/openscreen-core/src/ai_http.rs`](../../crates/openscreen-core/src/ai_http.rs) `post_json` (`Authorization: Key <FAL_KEY>`, `stream: false`, zero tools) against `https://fal.run/openrouter/router/openai/v1/chat/completions`.
3. **Optional OpenCode + `fal.ai` ACP Chat** — Reuses the same vault key via in-memory `FAL_KEY` child-environment injection so users who want a single key for voice, lip-sync, translation, and chat need no second credential.
