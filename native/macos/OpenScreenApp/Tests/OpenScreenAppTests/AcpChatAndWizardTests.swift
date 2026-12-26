import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import XCTest
@testable import OpenScreenAppKit

@MainActor
final class AcpChatAndWizardTests: XCTestCase {

    // MARK: - 1. ACP Event Reducer (Streaming, Thinking, Tools, Permissions, Plan, Auth/Quota, TurnComplete)

    func testAcpEventReducerHandlesFullStreamingTurnAndPermissions() {
        var state = AcpChatTimelineState()

        // 1. Initialize & SessionReady
        state.apply(
            event: .initialized(
                agentName: "OpenCode",
                agentVersion: "1.2.3",
                supportsSystemPrompt: true,
                supportsLoadSession: true,
                models: [
                    AcpModelOptionDTO(id: "google/gemini-4-hydrogen", name: "Gemini 4 Hydrogen", description: nil),
                    AcpModelOptionDTO(id: "anthropic/claude-sonnet-5.5", name: "Claude Sonnet 5.5", description: nil),
                ],
                modes: [
                    AcpModeOptionDTO(id: "edit", name: "Edit", description: nil),
                    AcpModeOptionDTO(id: "plan", name: "Plan", description: nil),
                ],
                authMethods: []
            ),
            activeHarnessId: "opencode",
            defaultLoginCommand: "opencode auth login"
        )
        XCTAssertEqual(state.activeAgentName, "OpenCode")
        XCTAssertEqual(state.activeAgentVersion, "1.2.3")
        XCTAssertEqual(state.availableModels.count, 2)
        XCTAssertEqual(state.selectedModelId, "google/gemini-4-hydrogen")
        XCTAssertEqual(state.availableModes.count, 2)
        XCTAssertEqual(state.selectedModeId, "edit")

        state.apply(event: .sessionReady(sessionId: "sess_001", resumed: false))
        XCTAssertEqual(state.activeSessionId, "sess_001")

        // 2. Begin user prompt + ThoughtDelta + PlanUpdate + ToolCallStart/Update + TextDelta
        let turnId = state.beginUserPrompt("Add a zoom on the button click at 3s")
        XCTAssertTrue(state.isStreaming)
        XCTAssertEqual(state.turns.count, 2)
        XCTAssertEqual(state.turns[0].role, .user)
        XCTAssertEqual(state.turns[1].id, turnId)
        XCTAssertTrue(state.turns[1].isStreaming)

        state.apply(event: .thoughtDelta(text: "Inspecting project timeline "))
        state.apply(event: .thoughtDelta(text: "to locate click cluster."))
        XCTAssertEqual(state.turns[1].thinking, "Inspecting project timeline to locate click cluster.")

        state.apply(event: .planUpdate(entries: [
            AcpPlanEntryDTO(content: "Read timeline", priority: "high", status: "completed"),
            AcpPlanEntryDTO(content: "Add 2x zoom at 3s", priority: "high", status: "in_progress"),
        ]))
        XCTAssertEqual(state.planEntries.count, 2)

        state.apply(event: .toolCallStart(
            id: "tc_1",
            name: "mcp__openscreen__addZoom",
            title: "Add zoom",
            scope: .openScreenMcpMutation,
            argsSummary: "startSec=3.0, depth=2"
        ))
        XCTAssertEqual(state.turns[1].toolCalls.count, 1)
        XCTAssertEqual(state.turns[1].toolCalls[0].status, .running)
        XCTAssertEqual(state.turns[1].toolCalls[0].scope, .openScreenMcpMutation)

        // 3. PermissionRequest scope distinction (OpenScreen edit vs Paid fal.ai vs External local shell)
        let editPermEffect = state.apply(event: .permissionRequest(
            requestId: "req_edit",
            toolName: "mcp__openscreen__addZoom",
            title: "Add zoom region",
            description: "Adds a 2x zoom at 3s",
            scope: .openScreenMcpMutation,
            options: [
                AcpPermissionOptionDTO(optionId: "allow_once", name: "Allow once", kind: .allowOnce),
                AcpPermissionOptionDTO(optionId: "reject_once", name: "Deny", kind: .rejectOnce),
            ]
        ))
        if case let .permissionRequested(p) = editPermEffect {
            XCTAssertEqual(p.badgeKind, .openScreenEdit)
            XCTAssertEqual(p.preferredAllowOptionId, "allow_once")
            XCTAssertEqual(p.preferredDenyOptionId, "reject_once")
        } else {
            XCTFail("Expected .permissionRequested")
        }

        state.apply(event: .permissionRequest(
            requestId: "req_paid",
            toolName: "mcp__openscreen__generateAvatarClip",
            title: "Generate avatar video",
            description: "Uses fal.ai credits",
            scope: .openScreenPaidMedia,
            options: [
                AcpPermissionOptionDTO(optionId: "opt_allow", name: "Allow", kind: .allowOnce),
                AcpPermissionOptionDTO(optionId: "opt_deny", name: "Deny", kind: .rejectOnce),
            ]
        ))
        state.apply(event: .permissionRequest(
            requestId: "req_ext",
            toolName: "bash",
            title: "Run shell command",
            description: "rm -rf /tmp/foo",
            scope: .externalLocalAction,
            options: [
                AcpPermissionOptionDTO(optionId: "ext_allow", name: "Allow", kind: .allowOnce),
                AcpPermissionOptionDTO(optionId: "ext_deny", name: "Deny", kind: .rejectOnce),
            ]
        ))
        XCTAssertEqual(state.pendingPermissions.map(\.badgeKind), [.openScreenEdit, .paidMedia, .externalLocal])

        // Auto-approval policy: paid media & external actions MUST NEVER auto-approve even when allowOpenscreenEdits is true
        XCTAssertFalse(AcpWizardHelper.isAutoApprovable(scope: .openScreenMcpMutation, allowOpenscreenEdits: false))
        XCTAssertTrue(AcpWizardHelper.isAutoApprovable(scope: .openScreenMcpRead, allowOpenscreenEdits: true))
        XCTAssertTrue(AcpWizardHelper.isAutoApprovable(scope: .openScreenMcpMutation, allowOpenscreenEdits: true))
        XCTAssertFalse(AcpWizardHelper.isAutoApprovable(scope: .openScreenPaidMedia, allowOpenscreenEdits: true))
        XCTAssertFalse(AcpWizardHelper.isAutoApprovable(scope: .externalLocalAction, allowOpenscreenEdits: true))

        state.resolvePendingPermission(requestId: "req_edit")
        XCTAssertEqual(state.pendingPermissions.count, 2)

        // 4. Tool completion + streamed text deltas + turn complete
        state.apply(event: .toolCallUpdate(
            id: "tc_1",
            status: "completed",
            resultSummary: "Zoom region created",
            isError: false
        ))
        XCTAssertEqual(state.turns[1].toolCalls[0].status, .completed)
        XCTAssertEqual(state.turns[1].toolCalls[0].resultSummary, "Zoom region created")

        state.apply(event: .textDelta(text: "Done! "))
        state.apply(event: .textDelta(text: "Added a 2x zoom at 3.0s."))
        XCTAssertEqual(state.turns[1].text, "Done! Added a 2x zoom at 3.0s.")

        let finishEffect = state.apply(event: .turnComplete(stopReason: "end_turn"))
        XCTAssertEqual(finishEffect, .turnFinished(stopReason: "end_turn"))
        XCTAssertFalse(state.isStreaming)
        XCTAssertFalse(state.turns[1].isStreaming)
        XCTAssertTrue(state.pendingPermissions.isEmpty)
    }

    func testAuthRequiredAndQuotaErrorPopulateFallbackBanner() {
        var state = AcpChatTimelineState()
        _ = state.beginUserPrompt("Polish my cuts")

        let authEffect = state.apply(
            event: .authRequired(
                harnessId: "claude-code",
                message: "Please log in to Claude Code first.",
                loginCommand: "claude login",
                authMethods: [AcpAuthMethodDTO(id: "oauth", name: "OAuth", description: nil)],
                suggestFalFallback: true
            ),
            activeHarnessId: "claude-code",
            defaultLoginCommand: "claude login"
        )
        XCTAssertEqual(authEffect, .authOrQuotaFailed)
        XCTAssertFalse(state.isStreaming)
        XCTAssertEqual(state.authBanner?.loginCommand, "claude login")
        XCTAssertEqual(state.authBanner?.suggestFalFallback, true)
        XCTAssertEqual(state.authBanner?.isQuotaOrRateLimit, false)

        // Quota exceeded error also surfaces banner with fal fallback + default login command
        _ = state.beginUserPrompt("Try again")
        let quotaEffect = state.apply(
            event: .error(
                code: .quotaExceeded,
                message: "Daily quota exceeded for Codex.",
                remediation: "Switch to OpenCode + fal.ai or wait for quota reset.",
                suggestFalFallback: true
            ),
            activeHarnessId: "codex",
            defaultLoginCommand: "codex login"
        )
        XCTAssertEqual(quotaEffect, .authOrQuotaFailed)
        XCTAssertEqual(state.authBanner?.isQuotaOrRateLimit, true)
        XCTAssertEqual(state.authBanner?.loginCommand, "codex login")
        XCTAssertEqual(state.authBanner?.suggestFalFallback, true)
        XCTAssertEqual(state.authBanner?.remediation, "Switch to OpenCode + fal.ai or wait for quota reset.")
    }

    func testUndoAiSnapshotStackAndRewind() {
        var state = AcpChatTimelineState()
        let docV0 = AppDocumentController.makeSampleDemoDocument()
        var docV1 = docV0
        docV1.project.title = "Edited By Turn 1"
        var docV2 = docV1
        docV2.project.title = "Edited By Turn 2"

        let t1 = state.beginUserPrompt("Rename 1")
        state.apply(event: .textDelta(text: "Renamed 1"))
        state.apply(event: .turnComplete(stopReason: "end_turn"))
        state.recordUndoSnapshotIfMutated(turnId: t1, summary: "Rename 1", before: docV0, after: docV1)

        let t2 = state.beginUserPrompt("Rename 2")
        state.apply(event: .textDelta(text: "Renamed 2"))
        state.apply(event: .turnComplete(stopReason: "end_turn"))
        state.recordUndoSnapshotIfMutated(turnId: t2, summary: "Rename 2", before: docV1, after: docV2)

        XCTAssertEqual(state.aiEditUndoStack.count, 2)
        XCTAssertTrue(state.hasUndoSnapshot(forTurnId: t1))
        XCTAssertTrue(state.hasUndoSnapshot(forTurnId: t2))

        // Undoing last pops turn 2 snapshot (docV1)
        let popped = state.popLastUndoSnapshot()
        XCTAssertEqual(popped?.snapshot.project.title, "Edited By Turn 1")
        XCTAssertEqual(state.aiEditUndoStack.count, 1)

        // Rewinding to first user prompt discards turn 1 reply and returns docV0
        let firstUserTurnId = state.turns[0].id
        let rewoundSnapshot = state.rewind(toTurnId: firstUserTurnId)
        XCTAssertEqual(rewoundSnapshot?.project.title, docV0.project.title)
        XCTAssertEqual(state.turns.count, 1)
        XCTAssertTrue(state.aiEditUndoStack.isEmpty)
    }

    // MARK: - 2. Wizard Detection Badge Mapping & OpenCode + fal.ai Toggle Rules

    func testWizardBadgeMappingAndOpenCodeFalToggleRules() {
        let openCodeReady = AcpHarnessEntryDTO(
            id: "opencode",
            label: "OpenCode",
            tagline: "Zero-Node native ACP agent",
            status: .ready(
                command: "/opt/homebrew/bin/opencode",
                args: ["acp"],
                resolvedPath: "/opt/homebrew/bin/opencode",
                adapterPath: nil,
                source: .nativeBinary
            ),
            supportsFalOption: true,
            supportsManagedInstall: true,
            loginCommand: "opencode auth login",
            installCommands: ["brew install anomalyco/tap/opencode"]
        )
        let claudeMissingAdapter = AcpHarnessEntryDTO(
            id: "claude-code",
            label: "Claude Code",
            tagline: "Anthropic Claude Code",
            status: .missingAdapter(
                agentBinaryPath: "/usr/local/bin/claude",
                missingDetail: "claude found, claude-agent-acp / npx missing",
                installHint: "npm install -g @agentclientprotocol/claude-agent-acp"
            ),
            supportsFalOption: false,
            supportsManagedInstall: false,
            loginCommand: "claude login",
            installCommands: []
        )
        let codexNotInstalled = AcpHarnessEntryDTO(
            id: "codex",
            label: "Codex",
            tagline: "OpenAI Codex CLI",
            status: .notInstalled(
                installStepsForOs: ["npm install -g @openai/codex"],
                supportsManagedDownload: false
            ),
            supportsFalOption: false,
            supportsManagedInstall: false,
            loginCommand: "codex login",
            installCommands: ["npm install -g @openai/codex"]
        )
        let sandboxedAgent = AcpHarnessEntryDTO(
            id: "antigravity",
            label: "Antigravity (agy)",
            tagline: "Google Antigravity CLI",
            status: .sandboxBlocked(
                reason: "Blocked by macOS App Sandbox",
                suggestExternalMcpHttp: true
            ),
            supportsFalOption: false,
            supportsManagedInstall: false,
            loginCommand: "agy login",
            installCommands: []
        )

        XCTAssertEqual(AcpWizardHelper.badgeKind(for: openCodeReady), .ready(source: .nativeBinary))
        XCTAssertEqual(
            AcpWizardHelper.badgeKind(for: claudeMissingAdapter),
            .missingAdapter(
                agentBinaryPath: "/usr/local/bin/claude",
                missingDetail: "claude found, claude-agent-acp / npx missing",
                installHint: "npm install -g @agentclientprotocol/claude-agent-acp"
            )
        )
        XCTAssertEqual(
            AcpWizardHelper.badgeKind(for: codexNotInstalled),
            .notInstalled(installSteps: ["npm install -g @openai/codex"], supportsManagedDownload: false)
        )
        XCTAssertEqual(
            AcpWizardHelper.badgeKind(for: sandboxedAgent),
            .sandboxBlocked(reason: "Blocked by macOS App Sandbox", suggestExternalMcpHttp: true)
        )

        // OpenCode + fal.ai toggle rules:
        // - useFalWithOpencode == false -> Ready OpenCode can connect even without fal key
        var cfg = AcpHarnessConfigDTO(harnessId: "opencode", useFalWithOpencode: false)
        XCTAssertTrue(AcpWizardHelper.canConnect(entry: openCodeReady, config: cfg, hasFalKey: false))
        XCTAssertFalse(AcpWizardHelper.shouldShowFalKeyMissingHint(useFalWithOpencode: false, hasFalKey: false))

        // - useFalWithOpencode == true & hasFalKey == false -> Connect blocked + missing key hint shown
        cfg.useFalWithOpencode = true
        XCTAssertFalse(AcpWizardHelper.canConnect(entry: openCodeReady, config: cfg, hasFalKey: false))
        XCTAssertTrue(AcpWizardHelper.shouldShowFalKeyMissingHint(useFalWithOpencode: true, hasFalKey: false))

        // - useFalWithOpencode == true & hasFalKey == true -> Connect enabled + hint hidden
        XCTAssertTrue(AcpWizardHelper.canConnect(entry: openCodeReady, config: cfg, hasFalKey: true))
        XCTAssertFalse(AcpWizardHelper.shouldShowFalKeyMissingHint(useFalWithOpencode: true, hasFalKey: true))

        // Non-ready harnesses cannot connect
        XCTAssertFalse(AcpWizardHelper.canConnect(entry: claudeMissingAdapter, config: cfg, hasFalKey: true))
        XCTAssertFalse(AcpWizardHelper.canConnect(entry: codexNotInstalled, config: cfg, hasFalKey: true))
        XCTAssertFalse(AcpWizardHelper.canConnect(entry: sandboxedAgent, config: cfg, hasFalKey: true))

        // Custom args parsing & MCP HTTP snippet
        XCTAssertEqual(AcpWizardHelper.parseCustomArgs(#"--profile acp --name "My Agent""#), ["--profile", "acp", "--name", "My Agent"])
        let snippet = AcpWizardHelper.mcpHttpConfigSnippet(url: "http://127.0.0.1:47821/mcp", token: "tok_123")
        XCTAssertTrue(snippet.contains("http://127.0.0.1:47821/mcp"))
        XCTAssertTrue(snippet.contains("Bearer tok_123"))
    }

    // MARK: - 3. History Persistence Roundtrip, Resume Summary & Rust FFI Config/Detection

    func testPersistedUiEntriesHydrationAndResumeSummary() {
        var state = AcpChatTimelineState()
        _ = state.beginUserPrompt("Trim silences at the start")
        state.apply(event: .thoughtDelta(text: "Checking audio gaps"))
        state.apply(event: .toolCallStart(
            id: "tc_trim",
            name: "mcp__openscreen__addTrim",
            title: "Add trim",
            scope: .openScreenMcpMutation,
            argsSummary: "0s..1.2s"
        ))
        state.apply(event: .toolCallUpdate(id: "tc_trim", status: "completed", resultSummary: "Trimmed 1.2s", isError: false))
        state.apply(event: .textDelta(text: "Trimmed the 1.2s intro silence."))
        state.apply(event: .turnComplete(stopReason: "end_turn"))

        let uiEntries = state.toPersistedUiEntries()
        XCTAssertEqual(uiEntries.count, 4) // user text + thinking + toolCall + assistant text

        let record = ChatSessionRecordDTO(
            id: "chat_1",
            title: "Trim silences",
            updatedAt: "2026-12-26T12:00:00Z",
            messages: state.toLegacyMessages(),
            harnessId: "opencode",
            acpSessionId: "sess_xyz",
            modelId: "google/gemini-4-hydrogen",
            uiEntries: uiEntries
        )

        let hydrated = AcpChatTimelineState.hydrateTurns(from: record)
        XCTAssertEqual(hydrated.count, 2)
        XCTAssertEqual(hydrated[0].role, .user)
        XCTAssertEqual(hydrated[0].text, "Trim silences at the start")
        XCTAssertEqual(hydrated[1].role, .assistant)
        XCTAssertEqual(hydrated[1].thinking, "Checking audio gaps")
        XCTAssertEqual(hydrated[1].toolCalls.count, 1)
        XCTAssertEqual(hydrated[1].toolCalls[0].name, "mcp__openscreen__addTrim")
        XCTAssertEqual(hydrated[1].text, "Trimmed the 1.2s intro silence.")

        let summary = AcpChatTimelineState.buildResumeSummary(from: hydrated, maxTurns: 6)
        XCTAssertNotNil(summary)
        XCTAssertTrue(summary?.contains("Trim silences at the start") == true)
        XCTAssertTrue(summary?.contains("mcp__openscreen__addTrim") == true)
    }

    func testAppServicesStoreAcpConfigPersistenceAndDetectionBridge() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_acp_store_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let fakeOpenCode = tmpDir.appendingPathComponent("opencode-managed")
        try Data("#!/bin/sh\n".utf8).write(to: fakeOpenCode)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fakeOpenCode.path)

        let secretStore = InMemorySecretStore()
        try secretStore.setSecret(account: OpenScreenSecretAccounts.llmProvider("fal"), value: "fal_acp_test_key")

        let services = AppServicesStore(configDir: tmpDir, secretStore: secretStore, environment: [:])
        services.acpConfig = AcpHarnessConfigDTO(
            harnessId: "opencode",
            useFalWithOpencode: true,
            modelId: "google/gemini-4-hydrogen",
            modeId: "edit",
            customCommand: nil,
            customArgs: [],
            managedOpencodePath: fakeOpenCode.path,
            allowOpenscreenEdits: true
        )
        services.saveAcpConfig()

        let reloaded = try OpenScreenAcpRuntime.loadConfig(configDir: tmpDir)
        XCTAssertEqual(reloaded, services.acpConfig)

        services.refreshAcpDetectionSync()
        let snap = try XCTUnwrap(services.acpDetection)
        XCTAssertTrue(snap.hasFalKey)
        let oc = try XCTUnwrap(snap.harnesses.first(where: { $0.id == "opencode" }))
        XCTAssertTrue(oc.status.isReady, "Managed opencode path should report Ready")
    }

    // MARK: - 4. fal.ai One-Shot Subtitle Translation Contract

    func testFalOneShotSubtitleTranslationRequestHasKeyAuthAndZeroTools() throws {
        let req = try CaptionLLMTranslationService.buildFalRequest(
            apiKey: "fal_translate_secret_123",
            targetLanguageLabel: "French",
            segments: [TranslatableSegment(id: "seg_1", text: "Hello world")]
        )
        XCTAssertEqual(req.url?.absoluteString, "https://fal.run/openrouter/router/openai/v1/chat/completions")
        XCTAssertEqual(req.value(forHTTPHeaderField: "Authorization"), "Key fal_translate_secret_123")
        let body = try XCTUnwrap(req.httpBody)
        let json = try XCTUnwrap(try JSONSerialization.jsonObject(with: body) as? [String: Any])
        XCTAssertEqual(json["model"] as? String, CaptionLLMTranslationService.defaultFalModel)
        XCTAssertEqual(json["stream"] as? Bool, false)
        XCTAssertNil(json["tools"], "One-shot subtitle translation must pass ZERO tools")

        let parsed = try CaptionLLMTranslationService.parseTranslationMap(
            from: "```json\n{\"seg_1\": \"Bonjour le monde\"}\n```"
        )
        XCTAssertEqual(parsed["seg_1"], "Bonjour le monde")
    }

    // MARK: - 5. Static Hygiene: Zero Legacy Agent Loop Symbols in OpenScreenApp Sources

    func testZeroLegacyAgentLoopReferencesRemainInOpenScreenAppSources() throws {
        let testFileURL = URL(fileURLWithPath: #filePath)
        let packageRoot = testFileURL
            .deletingLastPathComponent() // OpenScreenAppTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // OpenScreenApp
        let sourcesDir = packageRoot.appendingPathComponent("Sources", isDirectory: true)
        XCTAssertTrue(FileManager.default.fileExists(atPath: sourcesDir.path))

        let forbiddenTokens = [
            "SSEStreamParser",
            "AgentToolExecutor",
            "streamProviderResponse",
            "os_app_ai_chat_turn_json",
            "runAiChatTurn",
        ]

        let enumerator = FileManager.default.enumerator(
            at: sourcesDir,
            includingPropertiesForKeys: nil
        )
        var swiftFileCount = 0
        while let fileURL = enumerator?.nextObject() as? URL {
            guard fileURL.pathExtension == "swift" else { continue }
            swiftFileCount += 1
            let content = try String(contentsOf: fileURL, encoding: .utf8)
            for token in forbiddenTokens {
                XCTAssertFalse(
                    content.contains(token),
                    "Forbidden legacy agent symbol '\(token)' found in \(fileURL.lastPathComponent)"
                )
            }
        }
        XCTAssertGreaterThan(swiftFileCount, 10)
    }

    // MARK: - 6. EN & FR Localization Coverage + SwiftUI Offscreen Layout Smoke

    func testAcpLocalizationKeysCompleteInEnglishAndFrench() {
        let en = LocalizationManager(locale: "en")
        let fr = LocalizationManager(locale: "fr")
        let requiredKeys = [
            "settings.tab.acpHarness",
            "settings.tab.voiceLipSync",
            "acp.wizard.title",
            "acp.wizard.subtitle",
            "acp.wizard.checkAgain",
            "acp.wizard.connect",
            "acp.wizard.badge.ready",
            "acp.wizard.badge.missingAdapter",
            "acp.wizard.badge.notInstalled",
            "acp.wizard.badge.sandbox",
            "acp.wizard.useFalKey",
            "acp.wizard.installOpencode",
            "acp.wizard.browseRegistry",
            "acp.wizard.copyMcpSnippet",
            "acp.settings.allowEdits",
            "acp.chat.undoAi",
            "acp.chat.switchHarness",
            "acp.chat.thinking",
            "acp.chat.planTitle",
            "acp.permission.allow",
            "acp.permission.deny",
            "acp.permission.scope.edit",
            "acp.permission.scope.paid",
            "acp.permission.scope.external",
            "acp.auth.title",
            "acp.auth.quotaTitle",
            "acp.auth.switchOpencodeFal",
        ]
        for key in requiredKeys {
            let enVal = en.string(key)
            let frVal = fr.string(key)
            XCTAssertNotEqual(enVal, key, "Missing EN translation for \(key)")
            XCTAssertNotEqual(frVal, key, "Missing FR translation for \(key)")
            XCTAssertFalse(enVal.isEmpty, "Empty EN translation for \(key)")
            XCTAssertFalse(frVal.isEmpty, "Empty FR translation for \(key)")
        }
    }

    func testAcpChatStripAndSettingsViewsLayoutCleanly() throws {
        let tmpDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen_acp_layout_\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let store = InMemorySecretStore()
        let services = AppServicesStore(configDir: tmpDir, secretStore: store, environment: [:])
        services.refreshAcpDetectionSync()
        let controller = AppDocumentController(document: AppDocumentController.makeSampleDemoDocument(), projectsDirectory: tmpDir)
        let i18n = LocalizationManager(locale: "en")

        let wizardView = ChatStripView(
            controller: controller,
            i18n: i18n,
            services: services,
            panelWidth: 392,
            onOpenAcpSettings: {},
            onOpenVoiceSettings: {}
        )
        let wizardHost = NSHostingView(rootView: wizardView)
        wizardHost.frame = NSRect(x: 0, y: 0, width: 392, height: 700)
        wizardHost.layoutSubtreeIfNeeded()
        XCTAssertEqual(wizardHost.bounds.width, 392, accuracy: 1.0)

        let settingsView = SettingsView(
            i18n: i18n,
            services: services,
            secretStore: store,
            initialTab: .acpHarness,
            controller: controller,
            hostSize: CGSize(width: 1024, height: 680)
        )
        let settingsHost = NSHostingView(rootView: settingsView)
        settingsHost.frame = NSRect(x: 0, y: 0, width: 760, height: 632)
        settingsHost.layoutSubtreeIfNeeded()
        XCTAssertLessThanOrEqual(settingsHost.fittingSize.width, 1024 - 48 + 1)
    }
}
