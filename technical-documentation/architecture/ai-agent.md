# AI agent

OpenScreen V3 replaces the legacy Electron/LangChain in-house LLM loop with a single pure-Rust **Agent Client Protocol (ACP)** client wired directly to OpenScreen's **Live MCP** server. Every desktop frontend—Windows Win32, macOS SwiftUI, and Linux GTK4—shares the exact same Rust protocol implementation, harness discovery, permission gating, and Live MCP document bridge.

## Architecture overview

The AI editing stack spans four Rust crates plus thin platform UI bindings:

| Component | Path | Responsibility |
|---|---|---|
| ACP protocol & process client | [`crates/openscreen-acp/`](../../crates/openscreen-acp/src/lib.rs) | Pure-Rust, zero-Tokio JSON-RPC 2.0 ACP client (`AcpClientHandle`), harness catalog & enriched PATH discovery, sandbox detection, isolated OpenCode + `fal.ai` config, permission scope & error classifiers, and OS process-tree teardown. |
| Cross-platform ACP orchestrator | [`crates/openscreen-app/src/acp_runtime.rs`](../../crates/openscreen-app/src/acp_runtime.rs) | Persisted `<configDir>/acp-config.json`, sandbox-aware harness detection, explicit-click SHA-256 verified managed OpenCode installer, ephemeral Live MCP auto-start, and `AcpChatController` (also exported over C-ABI `os_app_acp_*` for SwiftUI). |
| Live MCP server & tools | [`crates/openscreen-mcp/`](../../crates/openscreen-mcp/src/lib.rs) | JSON-RPC 2.0 MCP server (`McpServer`, `McpHttpServer`), `LiveEditorHost` / `LiveCaptureHost` traits, schema-validated timeline/narration/perception/shader-effect tools, and embedded Markdown skills (`listSkills` / `getSkill`). |
| Pure shader-effect operations | [`crates/openscreen-core/src/shader_effects.rs`](../../crates/openscreen-core/src/shader_effects.rs) | Pure document-level WGSL shader validation and placement (`checkShaderEffect`, `getEffect`, `addEffect`, `setEffect`, `setEffectDefinition`) backed by the native compositor checker. |
| Platform chat UIs | `crates/openscreen-win/src/acp_ui.rs`, `native/linux/openscreen-linux/src/acp_ui.rs`, `native/macos/OpenScreenApp/` | Setup Wizard, streaming Markdown/thinking/tool-call cards, interactive permission cards, model/mode selectors, and Undo AI / Rewind controls. |

## Ephemeral Live MCP auto-binding

When the user connects an ACP harness inside the editor, `AcpChatController::connect` automatically starts an ephemeral loopback HTTP MCP server (`AcpLiveMcpHandle` in [`crates/openscreen-app/src/mcp_runtime.rs`](../../crates/openscreen-app/src/mcp_runtime.rs)):

- Binds strictly to `127.0.0.1:0` (ephemeral OS-assigned loopback port, never exposed to LAN).
- Generates a fresh 48-hex-character CSPRNG bearer token per session (`BCryptGenRandom` on Windows, `getrandom`/`/dev/urandom` on Unix).
- Wires directly into the running editor's `LiveEditorHost` and `LiveCaptureHost` bridges so MCP calls read and mutate the active in-memory `AxcutDocument` without requiring disk checkpoints.
- Passes the endpoint URL (`http://127.0.0.1:<port>/mcp`) and `Authorization: Bearer <token>` header to the ACP agent in `session/new.mcpServers` (or `session/load.mcpServers`).
- Shuts down deterministically when the controller disconnects or drops.

```mermaid
sequenceDiagram
    actor User
    participant UI as Native Chat UI (Win32 / SwiftUI / GTK4)
    participant Ctrl as AcpChatController (openscreen-app)
    participant Agent as ACP Agent Child (stdio JSON-RPC 2.0)
    participant MCP as Ephemeral Live MCP (127.0.0.1:0)
    participant Doc as LiveEditorHost (AxcutDocument + Undo)

    User->>UI: Connect harness & send prompt
    UI->>Ctrl: connect(harnessId, projectContext)
    Ctrl->>MCP: Bind 127.0.0.1:0 + CSPRNG bearer token
    Ctrl->>Agent: Spawn child + initialize (fs=false, terminal=false)
    Ctrl->>Agent: session/new (mcpServers=[Live MCP], systemPrompt?)
    Agent->>MCP: MCP initialize + tools/list (Bearer token)
    MCP-->>Agent: Enriched instructions + tool schemas + listSkills/getSkill
    UI->>Ctrl: prompt(userText) [+ first-turn project header]
    Ctrl->>Agent: session/prompt
    loop Streaming updates
        Agent-->>Ctrl: session/update (thought, text, plan, tool_call)
        opt Interactive approval needed
            Agent->>Ctrl: session/request_permission
            Ctrl-->>UI: Show scoped permission card
            User->>UI: Allow / Deny
            UI->>Ctrl: respond_permission
            Ctrl-->>Agent: PermissionResponse
        end
        Agent->>MCP: tools/call (e.g. getCurrentDocument, addZoom)
        MCP->>Doc: snapshot() / apply(expectedRevision, nextDoc, summary)
        Doc-->>MCP: Applied (1 atomic Ctrl+Z / Cmd+Z undo step)
        MCP-->>Agent: Validated JSON / image result
    end
    Agent-->>Ctrl: prompt completed
    Ctrl-->>UI: Final turn state persisted to <projectId>.chat.json
```

## Double defense: self-sufficient MCP

Because ACP harnesses vary in whether they support `session/new.systemPrompt` and run without host filesystem permissions inside OpenScreen, OpenScreen uses a three-layer "self-sufficient MCP" strategy:

1. **Enriched `initialize.instructions`** ([`crates/openscreen-mcp/src/lib.rs`](../../crates/openscreen-mcp/src/lib.rs)): Every MCP handshake returns concise operational instructions covering Live Mode vs Closed-Project Mode, visual/audio perception tools (`getFrames`, `getContactSheet`, `getBeforeAfter`, `getCursorTrack`, `getAudioReport`), Transcript V3's mandatory paid-provider approval flow (`getNarration` → `editNarration` → `reviewNarration` → `generateNarration`), and the embedded skill catalog.
2. **Compile-time embedded skills (`listSkills` / `getSkill`)** ([`crates/openscreen-mcp/src/tools/skills.rs`](../../crates/openscreen-mcp/src/tools/skills.rs)): All **9 Markdown guides** are compiled directly into `openscreen-mcp` (`openscreen-demo`, `openscreen-capture`, `openscreen-motion`, `openscreen-effects` plus its `references/cookbook.md` WGSL reference, `openscreen-sound`, `openscreen-review`, `openscreen-deliver`, and `openscreen-avatar`). Any ACP or external MCP agent can fetch domain rules and validated WGSL recipes with zero disk access.
3. **System prompt + first-turn project context header** ([`crates/openscreen-acp/src/harnesses.rs`](../../crates/openscreen-acp/src/harnesses.rs)): When the agent advertises `supportsSystemPrompt`, `session/new` passes `build_openscreen_system_prompt`. As double defense—and for agents that do not support `systemPrompt`—`compose_prompt_text` prepends `build_first_turn_context_header` on turn 1 with the active project title, duration, clip/track counts, transcript status, and edit-permission state.

## Tool model and document safety

The agent never free-writes project JSON. Every edit goes through `openscreen-mcp`'s schema-validated tool set operating on the shared [document model](document-model.md) and [timeline model](timeline-model.md):

- **Inspection & perception:** `getCurrentDocument`, `getProjectSummary`, `getNarration`, `getCursorTrack`, `getAudioReport`, `getFrames`, `getContactSheet`, `getBeforeAfter`, `listSkills`, `getSkill`, `validateDocument`, `buildScene`.
- **Timeline & layout editing:** `addTrim`, `addTrims`, `setTrim`, `removeTrim`, `removeWords`, `addZoom`, `addZooms`, `addAutoZooms`, `setZoom`, `addSpeed`, `setSpeed`, `addAnnotation`, `setAnnotation`, `addLayoutChange`, `setLayoutPreset`, `moveLayoutBoundary`, `setClipRange`, `moveClip`, `duplicateClip`, `removeClip`, `replaceTimeline`, `addAudio`, `setAudio`, `setAspectRatio`, `setEditorSettings`, `listStylePresets`, `applyStylePreset`, `removeModifier`, `setProjectInfo`.
- **Off-Menu WGSL shader effects:** `checkShaderEffect`, `getEffect`, `addEffect`, `setEffect`, `setEffectDefinition` (see [docs/shader-effects.md](../../docs/shader-effects.md)).
- **Transcript V3 & voice/lip-sync:** `getNarration`, `editNarration`, `reviewNarration`, `generateNarration` (see [transcript-v3.md](transcript-v3.md)).

Every mutating MCP call re-validates the resulting `AxcutDocument` with `validate_document` before committing. When `allowOpenscreenEdits` is `false`, `openscreen-mcp` refuses every mutating tool with a structured `consent_required` payload while read-only tools remain available.

## Security model

- **Strict client capabilities:** During ACP `initialize`, OpenScreen explicitly declares `fs: { readTextFile: false, writeTextFile: false }` and `terminal: false`. The agent cannot request host file reads/writes or shell execution through OpenScreen's ACP client.
- **Scoped interactive permissions (`session/request_permission`):** Incoming permission requests are classified by `classify_permission_scope` ([`crates/openscreen-acp/src/protocol.rs`](../../crates/openscreen-acp/src/protocol.rs)) into distinct UI trust tiers:
  - `OpenScreenMcpRead` — read-only OpenScreen MCP inspection.
  - `OpenScreenMcpMutation` — undoable edits against the active OpenScreen project.
  - `OpenScreenPaidGeneration` — paid cloud synthesis (`generateNarration`, voice/lip-sync/avatar generation), highlighting explicit cost consent.
  - `ExternalLocalAction` — any non-OpenScreen shell, filesystem, or external tool action, warned clearly so users can deny out-of-scope actions.
- **Deterministic process-tree teardown:** Every spawned ACP child process (including `npx` wrapper trees) is bound to an OS process-tree guard in [`crates/openscreen-acp/src/client.rs`](../../crates/openscreen-acp/src/client.rs):
  - **Windows:** Win32 Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, plus explicit `TerminateJobObject` on disconnect/drop.
  - **macOS & Linux:** Dedicated process group (`setpgid`/`setsid`), torn down via `SIGTERM` to `-pgid` followed by a bounded grace window and `SIGKILL` to `-pgid`.
- **Zero secret leakage:** `SecretString` never implements `Serialize` and prints `[REDACTED]` in `Debug`/`Display`. Stderr tails captured for diagnostics redact all injected secret values before reaching UI or logs.

## Session persistence, undo, and rewind

Chat sessions persist per project in `<projectId>.chat.json` via [`crates/openscreen-app/src/chat_store.rs`](../../crates/openscreen-app/src/chat_store.rs):

- Each `ChatSessionRecord` stores `id`, `title`, `updatedAt`, `harnessId`, `acpSessionId`, `modelId`, bounded `uiEntries` (capped display text, collapsed thinking blocks, and tool-call badges), and backwards-compatible `messages`. Credentials and bearer tokens are never written to `<projectId>.chat.json`.
- **Reconnection:** When reopening a persisted session with the same harness, `AcpChatController` attempts ACP `session/load` if supported by the agent. If the harness does not support `session/load` (or the agent session has expired), OpenScreen starts a fresh `session/new` and injects a bounded `build_resume_history_summary` excerpt on the next turn.
- **Atomic Undo + Undo AI / Rewind:** Each Live MCP edit executes through `LiveEditorHost::apply(expected_revision, next_doc, summary)`, pushing an atomic undo entry onto the editor's native `Ctrl+Z` / `Cmd+Z` history stack (optimistic revision checks reject stale writes if the user edited simultaneously). In addition, the Chat UI snapshots the document before each user turn so **Undo AI** / **Rewind** can revert an entire multi-tool turn in one click.

## Cancellation

Clicking **Stop** sends ACP `session/cancel` for the active `acpSessionId` and seals the active turn in the UI. Completed Live MCP edits remain cleanly on the undo stack and can be undone normally; cancelling or disconnecting a hung child process triggers deterministic process-tree teardown.

## Headless Live-MCP evaluation

[`crates/openscreen-eval/`](../../crates/openscreen-eval/src/lib.rs) grades recorded agent cassettes directly against a real `openscreen_mcp::McpServer` wired to an in-memory `LiveEditorHost` (`EvalMcpRunner`). Each scenario runs bi-axis checks (`behaviour` + `dsl`, gated by `min(behaviour, dsl)`) verifying consent enforcement, media-bound grounding, clip targeting, and closed-project checkpoint guards. Run it via `openscreen-cli eval` or `cargo test -p openscreen-eval`.
