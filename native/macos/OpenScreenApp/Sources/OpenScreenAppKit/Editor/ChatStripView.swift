import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public enum ChatRole: String, Codable, Sendable {
    case user
    case assistant
}

public struct AgentExecutionStep: Identifiable, Equatable, Sendable {
    public enum Status: String, Sendable {
        case running
        case succeeded
        case failed
    }

    public let id: String
    public let title: String
    public var status: Status
}

public struct ChatMessageModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let role: ChatRole
    public var content: String
    public let createdAt: Date
    public var steps: [AgentExecutionStep]

    public init(
        id: String = UUID().uuidString,
        role: ChatRole,
        content: String,
        createdAt: Date = Date(),
        steps: [AgentExecutionStep] = []
    ) {
        self.id = id
        self.role = role
        self.content = content
        self.createdAt = createdAt
        self.steps = steps
    }
}

public struct AiEditUndoEntry: Identifiable, Equatable, Sendable {
    public let id: String
    public let messageId: String
    public let summary: String
    public let snapshot: AxcutDocumentModel

    public init(
        id: String = UUID().uuidString,
        messageId: String,
        summary: String,
        snapshot: AxcutDocumentModel
    ) {
        self.id = id
        self.messageId = messageId
        self.summary = summary
        self.snapshot = snapshot
    }
}

public struct ParsedToolCall: Equatable, Sendable {
    public let id: String
    public let name: String
    public let argumentsJSON: String
}

public enum SSEStreamEvent: Equatable, Sendable {
    case textDelta(String)
    case toolCallReady(ParsedToolCall)
    case done
}

/// Pure incremental SSE parser supporting both OpenAI (`data: {choices:[delta]}`) and
/// Anthropic (`content_block_delta` / `content_block_start`) wire protocols.
public final class SSEStreamParser {
    public let protocolKind: WireProtocolDTO
    private var openAIToolAccumulators: [Int: (id: String, name: String, args: String)] = [:]
    private var anthropicToolBlock: (id: String, name: String, args: String)?

    public init(protocolKind: WireProtocolDTO) {
        self.protocolKind = protocolKind
    }

    public func feedLine(_ rawLine: String) -> [SSEStreamEvent] {
        let line = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
        guard line.hasPrefix("data:") else { return [] }
        let payload = String(line.dropFirst(5)).trimmingCharacters(in: .whitespaces)
        if payload == "[DONE]" {
            return flushOpenAITools() + [.done]
        }
        guard let data = payload.data(using: .utf8),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return []
        }

        switch protocolKind {
        case .openAi:
            return parseOpenAIJSON(json)
        case .anthropic:
            return parseAnthropicJSON(json)
        }
    }

    private func parseOpenAIJSON(_ json: [String: Any]) -> [SSEStreamEvent] {
        var events: [SSEStreamEvent] = []
        guard let choices = json["choices"] as? [[String: Any]], let first = choices.first else {
            return []
        }
        if let delta = first["delta"] as? [String: Any] {
            if let text = delta["content"] as? String, !text.isEmpty {
                events.append(.textDelta(text))
            }
            if let tcs = delta["tool_calls"] as? [[String: Any]] {
                for tc in tcs {
                    let idx = tc["index"] as? Int ?? 0
                    var acc = openAIToolAccumulators[idx] ?? (id: "tc_\(idx)", name: "", args: "")
                    if let id = tc["id"] as? String, !id.isEmpty { acc.id = id }
                    if let fn = tc["function"] as? [String: Any] {
                        if let name = fn["name"] as? String, !name.isEmpty { acc.name = name }
                        if let args = fn["arguments"] as? String { acc.args += args }
                    }
                    openAIToolAccumulators[idx] = acc
                }
            }
        }
        if let finish = first["finish_reason"] as? String, finish == "tool_calls" || finish == "stop" {
            events.append(contentsOf: flushOpenAITools())
        }
        return events
    }

    private func flushOpenAITools() -> [SSEStreamEvent] {
        let sortedKeys = openAIToolAccumulators.keys.sorted()
        var out: [SSEStreamEvent] = []
        for k in sortedKeys {
            if let acc = openAIToolAccumulators[k], !acc.name.isEmpty {
                out.append(.toolCallReady(ParsedToolCall(id: acc.id, name: acc.name, argumentsJSON: acc.args)))
            }
        }
        openAIToolAccumulators.removeAll()
        return out
    }

    private func parseAnthropicJSON(_ json: [String: Any]) -> [SSEStreamEvent] {
        let type = json["type"] as? String ?? ""
        switch type {
        case "content_block_start":
            if let block = json["content_block"] as? [String: Any],
               (block["type"] as? String) == "tool_use" {
                anthropicToolBlock = (
                    id: block["id"] as? String ?? "tool_\(UUID().uuidString.prefix(6))",
                    name: block["name"] as? String ?? "",
                    args: ""
                )
            }
            return []
        case "content_block_delta":
            if let delta = json["delta"] as? [String: Any] {
                if (delta["type"] as? String) == "text_delta", let text = delta["text"] as? String {
                    return [.textDelta(text)]
                }
                if (delta["type"] as? String) == "input_json_delta", let partial = delta["partial_json"] as? String {
                    anthropicToolBlock?.args += partial
                }
            }
            return []
        case "content_block_stop":
            if let blk = anthropicToolBlock, !blk.name.isEmpty {
                anthropicToolBlock = nil
                return [.toolCallReady(ParsedToolCall(id: blk.id, name: blk.name, argumentsJSON: blk.args))]
            }
            return []
        case "message_stop":
            return [.done]
        default:
            return []
        }
    }
}

/// Executes `openscreen-core` compatible agent tool calls directly on `AppDocumentController`.
@MainActor
public enum AgentToolExecutor {
    public static func toolSchemasOpenAI() -> [[String: Any]] {
        [
            [
                "type": "function",
                "function": [
                    "name": "getCurrentDocument",
                    "description": "Inspect the current project, clips, trims, zoomRanges, and annotations.",
                    "parameters": ["type": "object", "properties": [:]],
                ],
            ],
            [
                "type": "function",
                "function": [
                    "name": "getTranscript",
                    "description": "Return transcript segments and word timecodes.",
                    "parameters": ["type": "object", "properties": [:]],
                ],
            ],
            [
                "type": "function",
                "function": [
                    "name": "addZoom",
                    "description": "Add a zoom region [startSec, endSec].",
                    "parameters": [
                        "type": "object",
                        "properties": [
                            "startSec": ["type": "number"],
                            "endSec": ["type": "number"],
                            "depth": ["type": "integer"],
                            "cx": ["type": "number"],
                            "cy": ["type": "number"],
                        ],
                        "required": ["startSec", "endSec"],
                    ],
                ],
            ],
            [
                "type": "function",
                "function": [
                    "name": "addTrim",
                    "description": "Cut/trim a virtual timeline span [startSec, endSec].",
                    "parameters": [
                        "type": "object",
                        "properties": [
                            "startSec": ["type": "number"],
                            "endSec": ["type": "number"],
                            "reason": ["type": "string"],
                        ],
                        "required": ["startSec", "endSec"],
                    ],
                ],
            ],
            [
                "type": "function",
                "function": [
                    "name": "removeModifier",
                    "description": "Remove a zoom, trim, or annotation by id.",
                    "parameters": [
                        "type": "object",
                        "properties": ["id": ["type": "string"]],
                        "required": ["id"],
                    ],
                ],
            ],
            [
                "type": "function",
                "function": [
                    "name": "setProjectInfo",
                    "description": "Update project title.",
                    "parameters": [
                        "type": "object",
                        "properties": ["title": ["type": "string"]],
                    ],
                ],
            ],
        ]
    }

    @discardableResult
    public static func execute(_ call: ParsedToolCall, on controller: AppDocumentController) -> String {
        let argsData = call.argumentsJSON.data(using: .utf8) ?? Data()
        let args = (try? JSONSerialization.jsonObject(with: argsData) as? [String: Any]) ?? [:]

        switch call.name {
        case "getCurrentDocument":
            return "Project '\(controller.document.project.title)' · \(controller.document.timeline.clips.count) clips · \(controller.document.zoomRanges.count) zooms · \(controller.document.timeline.trimRanges.count) trims"

        case "getTranscript":
            let count = controller.transcriptWordsFromCore().count
            return "Transcript contains \(count) words."

        case "addZoom":
            let start = args["startSec"] as? Double ?? controller.timelineSec
            let end = args["endSec"] as? Double ?? (start + 3.0)
            let depth = UInt8(min(6, max(1, args["depth"] as? Int ?? 2)))
            controller.addZoomRegion(at: start, durationSec: max(0.5, end - start), depth: depth)
            if let cx = args["cx"] as? Double, let cy = args["cy"] as? Double,
               let lastIdx = controller.document.zoomRanges.indices.last {
                controller.mutate { $0.zoomRanges[lastIdx].focus = ZoomFocusModel(cx: cx, cy: cy) }
            }
            return "Added zoom \(depth)x at \(start)s–\(end)s"

        case "addTrim":
            let start = args["startSec"] as? Double ?? controller.timelineSec
            let end = args["endSec"] as? Double ?? (start + 1.0)
            let reason = args["reason"] as? String ?? "AI Trim"
            controller.addTrimRange(startSec: start, endSec: end, reason: reason)
            return "Added trim at \(start)s–\(end)s"

        case "removeModifier":
            if let id = args["id"] as? String {
                controller.mutate { doc in
                    doc.zoomRanges.removeAll { $0.id == id }
                    doc.timeline.trimRanges.removeAll { $0.id == id }
                    doc.annotations.removeAll { $0.id == id }
                }
                return "Removed modifier \(id)"
            }
            return "Missing modifier id"

        case "setProjectInfo":
            if let title = args["title"] as? String, !title.isEmpty {
                controller.mutate { $0.project.title = title }
                return "Renamed project to '\(title)'"
            }
            return "No changes"

        default:
            return "Unknown tool '\(call.name)'"
        }
    }
}

@MainActor
public final class ChatAgentViewModel: ObservableObject {
    @Published public var messages: [ChatMessageModel] = [
        ChatMessageModel(
            role: .assistant,
            content: "Ready to edit your recording. Ask to **add a zoom**, **add a callout**, or **trim silences**."
        ),
    ]
    @Published public var draftPrompt: String = ""
    @Published public var isThinking: Bool = false
    @Published public var selectedProviderId: String = "anthropic"
    @Published public var selectedModel: String = "claude-haiku-4-5"
    @Published public var reasoningEffort: String = "medium"
    @Published public private(set) var providers: [AIProviderDefinitionDTO] = []
    @Published public var compactionBanner: String?
    @Published public private(set) var aiEditUndoStack: [AiEditUndoEntry] = []
    @Published public private(set) var credentialsRevision: Int = 0

    public let secretStore: SecretStoreProtocol
    public let services: AppServicesStore
    public let environment: [String: String]

    private var activeStreamTask: Task<Void, Never>?
    private var activeTurnNonce: UInt64 = 0

    public var reasoningEffortLevel: ChatReasoningEffort {
        ChatReasoningEffort.normalized(from: reasoningEffort)
    }

    public var canUndoLastAiEdit: Bool {
        !aiEditUndoStack.isEmpty
    }

    public init(
        secretStore: SecretStoreProtocol = KeychainSecretStore(),
        services: AppServicesStore = .shared,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) {
        self.secretStore = secretStore
        self.services = services
        self.environment = environment
        self.providers = (try? OpenScreenEngine.aiProviders()) ?? []
        self.selectedProviderId = services.settings.llmConfig.provider
        self.selectedModel = services.settings.llmConfig.model
        self.reasoningEffort = ChatReasoningEffort.normalized(from: services.settings.llmConfig.reasoningEffort).rawValue
        self.credentialsRevision = services.credentialsRevision
        syncMessagesFromRustStoreIfNonEmpty()
    }

    public func syncSettingsFromStore() {
        selectedProviderId = services.settings.llmConfig.provider
        selectedModel = services.settings.llmConfig.model
        reasoningEffort = ChatReasoningEffort.normalized(from: services.settings.llmConfig.reasoningEffort).rawValue
        credentialsRevision = services.credentialsRevision
    }

    public func setReasoningEffort(_ effort: ChatReasoningEffort) {
        reasoningEffort = effort.rawValue
        services.settings.llmConfig.reasoningEffort = effort.rawValue
        services.saveSettings()
    }

    @discardableResult
    public static func copyToPasteboard(_ text: String, pasteboard: NSPasteboard = .general) -> Bool {
        pasteboard.clearContents()
        return pasteboard.setString(text, forType: .string)
    }

    public func hasAiUndoSnapshot(forMessageId messageId: String) -> Bool {
        aiEditUndoStack.contains { $0.messageId == messageId }
    }

    @discardableResult
    public func undoLastAiEdit(controller: AppDocumentController) -> Bool {
        guard let entry = aiEditUndoStack.popLast() else { return false }
        restoreSnapshot(entry.snapshot, onto: controller)
        return true
    }

    @discardableResult
    public func undoAiEdit(forMessageId messageId: String, controller: AppDocumentController) -> Bool {
        guard let idx = aiEditUndoStack.lastIndex(where: { $0.messageId == messageId }) else { return false }
        let entry = aiEditUndoStack[idx]
        aiEditUndoStack.removeSubrange(idx...)
        restoreSnapshot(entry.snapshot, onto: controller)
        return true
    }

    private func restoreSnapshot(_ snapshot: AxcutDocumentModel, onto controller: AppDocumentController) {
        let restoredLegacy = snapshot.legacyEditor
        controller.mutate { doc in
            doc = snapshot
        }
        if controller.document.legacyEditor != restoredLegacy {
            controller.document.legacyEditor = restoredLegacy
            controller.hydrateCompositionFromLegacyEditor()
            controller.syncCoreDocumentFromModel()
        }
        controller.narration.reload(controller)
        controller.selection = nil
    }

    /// Follow the open project: stop its predecessor's turn and show its own conversations.
    public func openProject(id: String) {
        guard id != services.chatProjectId else { return }
        stopStreaming()
        services.openChatStore(projectId: id)
        messages = []
        aiEditUndoStack.removeAll()
        compactionBanner = nil
        syncMessagesFromRustStoreIfNonEmpty()
    }

    private func syncMessagesFromRustStoreIfNonEmpty() {
        let store = services.chatStore
        if let active = store.sessions.first(where: { $0.id == store.activeSessionId }),
           !active.messages.isEmpty {
            messages = active.messages.map {
                ChatMessageModel(id: $0.id, role: $0.role == "user" ? .user : .assistant, content: $0.content)
            }
        }
    }

    private func persistMessagesToRustStore() {
        let activeId = services.chatStore.activeSessionId
        if let idx = services.chatStore.sessions.firstIndex(where: { $0.id == activeId }) {
            let dtoMsgs = messages.map {
                ChatSessionMessageDTO(id: $0.id, role: $0.role.rawValue, content: $0.content)
            }
            services.chatStore.sessions[idx].messages = dtoMsgs
            if let firstUser = messages.first(where: { $0.role == .user }) {
                services.chatStore.sessions[idx].title = String(firstUser.content.prefix(28))
            }
            services.chatStore.sessions[idx].updatedAt = ISO8601DateFormatter().string(from: Date())
            services.saveChatStore()
        }
    }

    public func createNewSession() {
        stopStreaming()
        let idx = services.chatStore.sessions.count + 1
        let rec = ChatSessionRecordDTO(
            id: "chat_\(UUID().uuidString.prefix(8))",
            title: "Session \(idx)",
            updatedAt: ISO8601DateFormatter().string(from: Date()),
            messages: []
        )
        services.chatStore.sessions.append(rec)
        services.chatStore.activeSessionId = rec.id
        services.saveChatStore()
        messages = []
        aiEditUndoStack.removeAll()
        compactionBanner = nil
    }

    public func selectSession(id: String) {
        stopStreaming()
        guard let sess = services.chatStore.sessions.first(where: { $0.id == id }) else { return }
        services.chatStore.activeSessionId = id
        services.saveChatStore()
        messages = sess.messages.map {
            ChatMessageModel(id: $0.id, role: $0.role == "user" ? .user : .assistant, content: $0.content)
        }
        aiEditUndoStack.removeAll()
        compactionBanner = nil
    }

    public func deleteSession(id: String) {
        stopStreaming()
        if services.chatStore.sessions.count <= 1 {
            services.chatStore.sessions[0].messages = []
            services.chatStore.sessions[0].title = "Session 1"
            messages = []
            aiEditUndoStack.removeAll()
        } else {
            services.chatStore.sessions.removeAll { $0.id == id }
            if !services.chatStore.sessions.contains(where: { $0.id == services.chatStore.activeSessionId }) {
                services.chatStore.activeSessionId = services.chatStore.sessions[0].id
            }
            selectSession(id: services.chatStore.activeSessionId)
        }
        services.saveChatStore()
    }

    public func compactActiveSession() {
        persistMessagesToRustStore()
        if let res = services.compactActiveChatSession() {
            syncMessagesFromRustStoreIfNonEmpty()
            compactionBanner = res.reduced
                ? "Compacted \(res.beforeTokens) → \(res.afterTokens) tokens"
                : "Context already compact (\(res.beforeTokens) tok)"
        }
    }

    public var estimatedTokens: Int {
        let totalChars = messages.reduce(0) { $0 + $1.content.count } + draftPrompt.count
        return max(0, totalChars / 4)
    }

    public var contextUsagePercent: Int {
        min(100, Int((Double(estimatedTokens) / 16_000.0) * 100.0))
    }

    public var hasConfiguredCredential: Bool {
        if selectedProviderId == "openai-compatible",
           let rawUrl = services.settings.llmConfig.baseUrl?.trimmingCharacters(in: .whitespacesAndNewlines),
           rawUrl.lowercased().hasPrefix("http://127.0.0.1") || rawUrl.lowercased().hasPrefix("http://localhost") {
            return true
        }
        if selectedProviderId == "fal" {
            return OpenScreenSecretAccounts.resolveFalKey(in: secretStore, environment: environment) != nil
        }
        let account = OpenScreenSecretAccounts.llmProvider(selectedProviderId)
        if let key = try? secretStore.getSecret(account: account),
           !key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return true
        }
        if let def = providers.first(where: { $0.id == selectedProviderId }) {
            return def.envKeys.contains {
                !(environment[$0]?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
            }
        }
        return false
    }

    public var hasSavedFalKey: Bool {
        OpenScreenSecretAccounts.resolveFalKey(in: secretStore, environment: environment) != nil
    }

    public var canOfferSavedFalForChat: Bool {
        !hasConfiguredCredential && hasSavedFalKey
    }

    public func activateSavedFalForChat() {
        let defaultModel = SettingsViewModel.featuredFalProvider.defaultModel
        services.settings.llmConfig = LlmConfigDTO(
            provider: "fal",
            model: defaultModel,
            baseUrl: nil,
            reasoningEffort: services.settings.llmConfig.reasoningEffort,
            allowAgentEdits: services.settings.llmConfig.allowAgentEdits ?? true
        )
        services.saveSettings()
        services.notifyCredentialsChanged()
        syncSettingsFromStore()
    }

    public func startPrompt(controller: AppDocumentController) {
        let trimmed = draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isThinking else { return }
        activeStreamTask?.cancel()
        activeStreamTask = Task { @MainActor [weak self] in
            guard let self else { return }
            await self.sendPrompt(controller: controller)
        }
    }

    public func stopStreaming() {
        let wasActive = isThinking || activeStreamTask != nil
        activeTurnNonce &+= 1
        activeStreamTask?.cancel()
        activeStreamTask = nil
        if isThinking {
            isThinking = false
        }
        if wasActive, let lastIdx = messages.indices.last, messages[lastIdx].role == .assistant {
            for stepIdx in messages[lastIdx].steps.indices where messages[lastIdx].steps[stepIdx].status == .running {
                messages[lastIdx].steps[stepIdx].status = .failed
            }
            if messages[lastIdx].content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                messages[lastIdx].content = "Stopped."
            }
            persistMessagesToRustStore()
        }
    }

    public func sendPrompt(controller: AppDocumentController) async {
        let trimmed = draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isThinking else { return }

        activeTurnNonce &+= 1
        let turnNonce = activeTurnNonce
        let preEditSnapshot = controller.document
        let projectId = services.chatProjectId
        messages.append(ChatMessageModel(role: .user, content: trimmed))
        draftPrompt = ""
        isThinking = true

        defer {
            // Another project opened during the turn: its messages and undo are not ours.
            if services.chatProjectId == projectId {
                finishTurn(turnNonce, prompt: trimmed, before: preEditSnapshot, controller: controller)
            }
        }

        if hasConfiguredCredential,
           let provider = providers.first(where: { $0.id == selectedProviderId }) {
            await streamProviderResponse(provider: provider, prompt: trimmed, controller: controller)
            return
        }

        // Local deterministic tool dispatch when offline without API key
        let lower = trimmed.lowercased()
        var steps: [AgentExecutionStep] = []

        if lower.contains("zoom") {
            let call = ParsedToolCall(id: "local_zoom", name: "addZoom", argumentsJSON: "{\"startSec\":\(controller.timelineSec),\"endSec\":\(controller.timelineSec + 3.0),\"depth\":2}")
            _ = AgentToolExecutor.execute(call, on: controller)
            steps.append(AgentExecutionStep(id: UUID().uuidString, title: "addZoom", status: .succeeded))
        }
        if lower.contains("caption") || lower.contains("callout") || lower.contains("text") {
            controller.addAnnotation(type: .text, at: controller.timelineSec, durationSec: 4.0)
            steps.append(AgentExecutionStep(id: UUID().uuidString, title: "addTextAnnotation", status: .succeeded))
        }
        if lower.contains("trim") || lower.contains("cut") {
            let call = ParsedToolCall(id: "local_trim", name: "addTrim", argumentsJSON: "{\"startSec\":\(controller.timelineSec),\"endSec\":\(controller.timelineSec + 1.0)}")
            _ = AgentToolExecutor.execute(call, on: controller)
            steps.append(AgentExecutionStep(id: UUID().uuidString, title: "addTrim", status: .succeeded))
        }

        if !steps.isEmpty {
            messages.append(
                ChatMessageModel(
                    role: .assistant,
                    content: "Applied **\(steps.count)** timeline action(s) at `\(String(format: "%.2fs", controller.timelineSec))` via `openscreen-core`.",
                    steps: steps
                )
            )
        } else {
            messages.append(
                ChatMessageModel(
                    role: .assistant,
                    content: "No API key stored in **Keychain** for `\(selectedProviderId)`. Configure it in **AI settings** or ask for local timeline edits (`zoom`, `callout`, `trim`)."
                )
            )
        }
    }

    private func finishTurn(
        _ turnNonce: UInt64,
        prompt: String,
        before snapshot: AxcutDocumentModel,
        controller: AppDocumentController
    ) {
        if controller.document != snapshot {
            aiEditUndoStack.append(
                AiEditUndoEntry(
                    messageId: messages.last(where: { $0.role == .assistant })?.id ?? UUID().uuidString,
                    summary: String(prompt.prefix(48)),
                    snapshot: snapshot
                )
            )
        }
        if activeTurnNonce == turnNonce {
            isThinking = false
            activeStreamTask = nil
        }
        persistMessagesToRustStore()
    }

    /// Forget what follows a message, and undo the edits that the forgotten replies made.
    public func rewind(toMessageId id: String, controller: AppDocumentController) {
        stopStreaming()
        guard let idx = messages.firstIndex(where: { $0.id == id }) else { return }
        messages = Array(messages.prefix(idx + 1))
        let remainingIds = Set(messages.map(\.id))
        let undone = aiEditUndoStack.first { !remainingIds.contains($0.messageId) }
        aiEditUndoStack.removeAll { !remainingIds.contains($0.messageId) }
        if let undone { restoreSnapshot(undone.snapshot, onto: controller) }
        persistMessagesToRustStore()
    }

    private func streamProviderResponse(
        provider: AIProviderDefinitionDTO,
        prompt: String,
        controller: AppDocumentController
    ) async {
        let key = ((try? secretStore.getSecret(account: OpenScreenSecretAccounts.llmProvider(provider.id)))
            ?? provider.envKeys.compactMap { ProcessInfo.processInfo.environment[$0] }.first
            ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let falKeyRaw = ((try? secretStore.getSecret(account: OpenScreenSecretAccounts.llmProvider("fal")))
            ?? ProcessInfo.processInfo.environment["FAL_KEY"]
            ?? ProcessInfo.processInfo.environment["FAL_API_KEY"]
            ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let customBaseUrl = services.settings.llmConfig.baseUrl?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let effectiveBaseUrl: String? = (provider.requiresBaseUrl || provider.baseUrl == nil)
            ? ((customBaseUrl?.isEmpty == false) ? customBaseUrl : provider.baseUrl)
            : provider.baseUrl
        let isLocalLoopback = (effectiveBaseUrl ?? "").hasPrefix("http://127.0.0.1")
            || (effectiveBaseUrl ?? "").hasPrefix("http://localhost")
        guard (!key.isEmpty || isLocalLoopback), let resolvedBase = effectiveBaseUrl, !resolvedBase.isEmpty else {
            messages.append(ChatMessageModel(role: .assistant, content: "Provider \(provider.label) is missing an endpoint or API key."))
            return
        }

        // Prior conversation history before the user prompt that `sendPrompt` just appended.
        // Drop any leading placeholder assistant greeting so Anthropic `/v1/messages` always
        // begins with a `user` turn.
        let priorMessages = messages.dropLast()
        let firstUserIdx = priorMessages.firstIndex(where: { $0.role == .user })
        let historySlice = firstUserIdx.map { priorMessages[$0...] } ?? priorMessages[priorMessages.endIndex...]
        let historyMessages: [AiChatMessageDTO] = historySlice
            .filter { !$0.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            .map { AiChatMessageDTO(role: $0.role.rawValue, content: $0.content) }

        controller.syncCoreDocumentFromModel()
        guard let documentJson = try? controller.makeSnapshot() else {
            messages.append(ChatMessageModel(role: .assistant, content: "Unable to serialize current project document."))
            return
        }

        let assistantMsg = ChatMessageModel(role: .assistant, content: "")
        messages.append(assistantMsg)
        let msgIndex = messages.count - 1

        let effort = reasoningEffortLevel
        let request = AppAiChatTurnRequestDTO(
            configDir: services.configDir.path,
            documentJson: documentJson,
            provider: provider.id,
            model: selectedModel,
            apiKey: key,
            falApiKey: falKeyRaw.isEmpty ? nil : falKeyRaw,
            baseUrl: resolvedBase,
            prompt: prompt,
            allowAgentEdits: services.settings.llmConfig.allowAgentEdits ?? true,
            reasoningEffort: provider.supportsReasoningEffort ? effort.rawValue : nil,
            history: historyMessages,
            maxTurns: 12
        )

        do {
            let result = try await Task.detached(priority: .userInitiated) {
                try OpenScreenAppServices.runAiChatTurn(request: request)
            }.value
            if Task.isCancelled { return }
            guard messages.indices.contains(msgIndex) else { return }

            messages[msgIndex].steps = result.wireCalls.map { call in
                AgentExecutionStep(
                    id: call.toolCallId.isEmpty ? UUID().uuidString : call.toolCallId,
                    title: call.name,
                    status: call.ok ? .succeeded : .failed
                )
            }
            if result.mutated, let updatedJson = result.documentJson {
                try controller.applyAgentDocumentJSON(updatedJson)
            }
            let trimmedAnswer = result.answer.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmedAnswer.isEmpty {
                messages[msgIndex].content = result.answer
            } else if !result.wireCalls.isEmpty {
                messages[msgIndex].content = "Executed \(result.wireCalls.count) tool call(s) across \(result.turns) turn(s)."
            }
        } catch {
            if Task.isCancelled { return }
            if messages.indices.contains(msgIndex) {
                messages[msgIndex].content = "AI error contacting \(provider.label): \(error.localizedDescription)"
            }
        }
    }
}

/// Docked Left AI Chat panel matching v2.5.0 `06_chat_panel.png` (`392px` width, context budget pill,
/// Undo AI, compaction, session history, Welcome CTA, message Copy/Rewind, and composer footer with
/// Reasoning effort selector and live Stop Streaming control).
public struct ChatStripView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var viewModel: ChatAgentViewModel
    @ObservedObject var services: AppServicesStore
    public var panelWidth: CGFloat?
    public var onOpenProviderSettings: () -> Void

    @State private var showHistoryPopover = false
    @State private var sessionPendingDelete: ChatSessionRecordDTO?
    @State private var messagePendingRewind: ChatMessageModel?
    @State private var copiedMessageId: String?

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        viewModel: ChatAgentViewModel,
        services: AppServicesStore = .shared,
        panelWidth: CGFloat? = nil,
        onOpenProviderSettings: @escaping () -> Void
    ) {
        self.controller = controller
        self.i18n = i18n
        self.viewModel = viewModel
        self.services = services
        self.panelWidth = panelWidth
        self.onOpenProviderSettings = onOpenProviderSettings
    }

    private var showWelcomeState: Bool {
        !viewModel.hasConfiguredCredential && !viewModel.messages.contains(where: { $0.role == .user })
    }

    public var body: some View {
        let p = services.palette
        let fr = i18n.currentLocale.hasPrefix("fr")

        VStack(spacing: 0) {
            // Header strip: Context budget pill + Undo AI / Compact / Settings / History / New chat
            HStack(spacing: 6) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(viewModel.contextUsagePercent > 80 ? p.warn : p.brand)
                        .frame(width: 5, height: 5)
                    Text("\(viewModel.contextUsagePercent)% context")
                        .font(.system(size: 12, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(viewModel.contextUsagePercent > 80 ? p.warn : p.brand)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(p.accentSoft, in: Capsule())

                Spacer()

                // Undo AI button (reverts last AI edit snapshot via AppDocumentController)
                Button {
                    _ = viewModel.undoLastAiEdit(controller: controller)
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "arrow.uturn.backward")
                            .font(.system(size: 11, weight: .semibold))
                        Text(fr ? "Annuler IA" : "Undo AI")
                            .font(.system(size: 11, weight: .semibold))
                    }
                    .foregroundStyle(viewModel.canUndoLastAiEdit ? p.brand : p.muted.opacity(0.45))
                    .padding(.horizontal, 8)
                    .frame(height: 26)
                    .background(viewModel.canUndoLastAiEdit ? p.accentSoft : p.surface2, in: Capsule())
                    .overlay(
                        Capsule()
                            .stroke(viewModel.canUndoLastAiEdit ? p.accentBorder : p.borderSoft, lineWidth: 0.8)
                    )
                }
                .buttonStyle(.osPlain)
                .disabled(!viewModel.canUndoLastAiEdit || viewModel.isThinking)
                .help(osNative: fr ? "Annuler la dernière modification IA" : "Undo last AI edit")

                // Compact conversation (`os_app_chat_compact_json`)
                Button {
                    viewModel.compactActiveSession()
                } label: {
                    Image(systemName: "arrow.down.right.and.arrow.up.left")
                        .font(.system(size: 13))
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.osPlain)
                .disabled(viewModel.messages.count < 2 || viewModel.isThinking)
                .help(osNative: "Compact conversation")

                // AI Settings
                Button(action: onOpenProviderSettings) {
                    LucideIconView("settings", size: 15, strokeWidth: 2.0, fallback: "gearshape")
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.osPlain)
                .help(osNative: "AI settings")

                // Chat history popover
                Button {
                    showHistoryPopover.toggle()
                } label: {
                    LucideIconView("clock", size: 15, strokeWidth: 2.0, fallback: "clock")
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.osPlain)
                .help(osNative: "Chat history")
                .popover(isPresented: $showHistoryPopover) {
                    chatHistoryPopover(palette: p)
                }
                .alert(
                    i18n.currentLocale.hasPrefix("fr")
                        ? "Supprimer « \(sessionPendingDelete?.title ?? "") » ?"
                        : "Delete \"\(sessionPendingDelete?.title ?? "")\"?",
                    isPresented: Binding(
                        get: { sessionPendingDelete != nil },
                        set: { if !$0 { sessionPendingDelete = nil } }
                    ),
                    presenting: sessionPendingDelete
                ) { sess in
                    Button(i18n.string("settings.cancel"), role: .cancel) {}
                    Button(i18n.string("presets.delete"), role: .destructive) {
                        viewModel.deleteSession(id: sess.id)
                    }
                }
                .alert(
                    i18n.string("editor.chat.rewindConfirmTitle"),
                    isPresented: Binding(
                        get: { messagePendingRewind != nil },
                        set: { if !$0 { messagePendingRewind = nil } }
                    ),
                    presenting: messagePendingRewind
                ) { msg in
                    Button(i18n.string("settings.cancel"), role: .cancel) {}
                    Button(i18n.string("editor.chat.rewindConfirm"), role: .destructive) {
                        viewModel.rewind(toMessageId: msg.id, controller: controller)
                    }
                } message: { _ in
                    Text(i18n.string("editor.chat.rewindConfirmBody"))
                }

                // New chat session
                Button {
                    viewModel.createNewSession()
                } label: {
                    LucideIconView("message-square", size: 15, strokeWidth: 2.0, fallback: "plus.bubble")
                        .foregroundStyle(p.muted)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.osPlain)
                .help(osNative: "New chat")
            }
            .padding(.horizontal, 12)
            .frame(height: 47)

            Divider().overlay(p.borderSoft)

            if let banner = viewModel.compactionBanner {
                Text(banner)
                    .font(.caption2)
                    .foregroundStyle(p.brand)
                    .padding(.vertical, 4)
            }

            if showWelcomeState {
                ScrollView(showsIndicators: false) {
                    chatWelcomeView(palette: p)
                }
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        ForEach(viewModel.messages) { msg in
                            messageCard(msg, palette: p, isFrench: fr)
                        }
                    }
                    .padding(14)
                }
            }

            Divider().overlay(p.borderSoft)

            // Composer footer
            VStack(spacing: 8) {
                TextField(
                    viewModel.hasConfiguredCredential ? "Ask OpenScreen to edit your video…" : "Set up a provider to start chatting.",
                    text: $viewModel.draftPrompt,
                    axis: .vertical
                )
                .lineLimit(1...4)
                .textFieldStyle(.plain)
                .font(.system(size: 13))
                .foregroundStyle(p.fg)
                .padding(.horizontal, 12)
                .padding(.top, 10)
                .padding(.bottom, 26)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
                .osTextCursor()
                .onSubmit {
                    viewModel.startPrompt(controller: controller)
                }

                HStack(spacing: 6) {
                    // Model selector chip
                    Button(action: onOpenProviderSettings) {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(viewModel.hasConfiguredCredential ? p.brand : p.muted)
                                .frame(width: 6, height: 6)
                            Text(viewModel.hasConfiguredCredential ? viewModel.selectedModel : "Configure AI Model")
                                .font(.system(size: 11.5, design: .monospaced))
                                .foregroundStyle(p.fg2)
                                .lineLimit(1)
                                .truncationMode(.tail)
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(p.surface2, in: Capsule())
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: fr ? "Configurer le modèle IA" : "Configure AI Model")

                    // Reasoning effort selector (`Off` / `Low` / `Medium` / `High`)
                    Menu {
                        ForEach(ChatReasoningEffort.allCases) { effort in
                            Button {
                                viewModel.setReasoningEffort(effort)
                            } label: {
                                if viewModel.reasoningEffortLevel == effort {
                                    Label(effort.localizedLabel(isFrench: fr), systemImage: "checkmark")
                                } else {
                                    Text(effort.localizedLabel(isFrench: fr))
                                }
                            }
                        }
                    } label: {
                        let effort = viewModel.reasoningEffortLevel
                        HStack(spacing: 4) {
                            Image(systemName: effort == .off ? "sparkles" : "brain")
                                .font(.system(size: 10.5, weight: .semibold))
                                .foregroundStyle(effort == .off ? p.muted : p.brand)
                            Text(effort.localizedLabel(isFrench: fr))
                                .font(.system(size: 11, weight: .medium))
                                .foregroundStyle(effort == .off ? p.muted : p.fg2)
                                .lineLimit(1)
                            Image(systemName: "chevron.down")
                                .font(.system(size: 8.5, weight: .semibold))
                                .foregroundStyle(p.muted)
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                        .background(effort == .off ? p.surface2 : p.accentSoft, in: Capsule())
                        .overlay(
                            Capsule()
                                .stroke(effort == .off ? p.borderSoft : p.accentBorder, lineWidth: 0.8)
                        )
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()
                    .osInteractiveCursor()
                    .help(osNative: i18n.string("settings.reasoningEffort"))

                    Spacer(minLength: 4)

                    // Live Stop Streaming button while thinking, otherwise Send button
                    if viewModel.isThinking {
                        Button {
                            viewModel.stopStreaming()
                        } label: {
                            Image(systemName: "stop.fill")
                                .font(.system(size: 11, weight: .bold))
                                .foregroundStyle(Color.white)
                                .frame(width: 32, height: 32)
                                .background(p.danger, in: Circle())
                        }
                        .buttonStyle(.osPlain)
                        .help(osNative: fr ? "Arrêter le streaming" : "Stop streaming")
                    } else {
                        let canSend = !viewModel.draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        Button {
                            viewModel.startPrompt(controller: controller)
                        } label: {
                            Image(systemName: "arrow.up")
                                .font(.system(size: 13, weight: .bold))
                                .foregroundStyle(canSend ? p.accentOn : p.muted)
                                .frame(width: 32, height: 32)
                                .background(canSend ? p.brand : p.surface2, in: Circle())
                        }
                        .buttonStyle(.osPlain)
                        .disabled(!canSend)
                        .help(osNative: i18n.string("chat.send"))
                    }
                }
            }
            .padding(14)
        }
        .frame(width: panelWidth ?? p.chatW)
        .background(p.bg)
        .osDefaultCursor()
        .onAppear {
            viewModel.syncSettingsFromStore()
        }
        .onChange(of: services.settings.llmConfig) { _ in
            viewModel.syncSettingsFromStore()
        }
        .onChange(of: services.credentialsRevision) { _ in
            viewModel.syncSettingsFromStore()
        }
    }

    private func chatWelcomeView(palette p: ResolvedThemePalette) -> some View {
        let _ = services.credentialsRevision
        return VStack(spacing: 14) {
            if viewModel.canOfferSavedFalForChat {
                VStack(spacing: 12) {
                    VStack(spacing: 8) {
                        Text(i18n.string("chat.falSavedTitle"))
                            .font(.system(size: 14.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(i18n.string("chat.falSavedExplain"))
                            .font(.system(size: 12))
                            .foregroundStyle(p.muted)
                            .multilineTextAlignment(.center)
                            .lineSpacing(3)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    Button {
                        viewModel.activateSavedFalForChat()
                    } label: {
                        Text(i18n.string("chat.useFalForChat"))
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(p.accentOn)
                            .frame(maxWidth: .infinity, minHeight: 38)
                            .background(p.brand, in: RoundedRectangle(cornerRadius: 10))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)

                    Button(action: onOpenProviderSettings) {
                        Text(i18n.string("chat.chooseAnotherProvider"))
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .frame(maxWidth: .infinity, minHeight: 34)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 10))
                            .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.osPlain)
                }
                .padding(14)
                .frame(maxWidth: .infinity)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.borderSoft, lineWidth: 1))
                .padding(.top, 12)
            } else {
                VStack(spacing: 8) {
                    Text("Bring your own AI")
                        .font(.system(size: 14.5, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text("The chat edits your video by talking to a language model. Pick a provider you trust and connect an API key to get started.")
                        .font(.system(size: 12))
                        .foregroundStyle(p.muted)
                        .multilineTextAlignment(.center)
                        .lineSpacing(3)
                        .frame(maxWidth: 272)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.top, 12)

                VStack(alignment: .leading, spacing: 9) {
                    bulletRow("Cut silences, tighten pauses, drop filler words", palette: p)
                    bulletRow("Add captions, zoom on the camera, generate a title", palette: p)
                    bulletRow("Rewrite a section, rephrase, or rearrange clips on request", palette: p)
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.borderSoft, lineWidth: 1))

                Button(action: onOpenProviderSettings) {
                    HStack(spacing: 6) {
                        Text("Set up a provider")
                            .font(.system(size: 13, weight: .semibold))
                        Image(systemName: "arrow.right")
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .foregroundStyle(p.accentOn)
                    .frame(maxWidth: .infinity, minHeight: 38)
                    .background(p.brand, in: RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.osPlain)
            }

            Spacer(minLength: 4)
        }
        .padding(.horizontal, 16)
    }

    private func bulletRow(_ text: String, palette p: ResolvedThemePalette) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Circle()
                .fill(p.brand)
                .frame(width: 5, height: 5)
                .padding(.top, 5)
            Text(text)
                .font(.system(size: 12))
                .foregroundStyle(p.fg2)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func chatHistoryPopover(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Chat History")
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(p.fgEmphasis)
                .padding(.horizontal, 6)
            Divider().overlay(p.border)
            ForEach(services.chatStore.sessions) { sess in
                let active = sess.id == services.chatStore.activeSessionId
                HStack {
                    Button {
                        viewModel.selectSession(id: sess.id)
                        showHistoryPopover = false
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(sess.title)
                                .font(.system(size: 12.5, weight: active ? .semibold : .regular))
                                .foregroundStyle(active ? p.brand : p.fg)
                                .lineLimit(1)
                            Text("\(sess.messages.count) messages")
                                .font(.caption2)
                                .foregroundStyle(p.muted)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .buttonStyle(.osPlain)

                    Button {
                        showHistoryPopover = false
                        sessionPendingDelete = sess
                    } label: {
                        LucideIconView("trash-2", size: 13, strokeWidth: 2.0, fallback: "trash")
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.currentLocale.hasPrefix("fr") ? "Supprimer la conversation" : "Delete chat")
                }
                .padding(6)
                .background(active ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 7))
            }
        }
        .padding(10)
        .frame(width: 240)
        .background(p.surface1)
    }

    private func messageCard(_ msg: ChatMessageModel, palette p: ResolvedThemePalette, isFrench: Bool) -> some View {
        let isCopied = copiedMessageId == msg.id
        let canUndoThisEdit = msg.role == .assistant && viewModel.hasAiUndoSnapshot(forMessageId: msg.id)

        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(msg.role == .user ? "You" : "OpenScreen")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(msg.role == .user ? p.muted : p.brand)
                Spacer()

                if canUndoThisEdit {
                    Button {
                        _ = viewModel.undoAiEdit(forMessageId: msg.id, controller: controller)
                    } label: {
                        HStack(spacing: 3) {
                            Image(systemName: "arrow.uturn.backward")
                                .font(.system(size: 9.5, weight: .semibold))
                            Text(isFrench ? "Annuler" : "Undo AI")
                                .font(.system(size: 10, weight: .semibold))
                        }
                        .foregroundStyle(p.brand)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(p.accentSoft, in: Capsule())
                    }
                    .buttonStyle(.osPlain)
                    .disabled(viewModel.isThinking)
                    .help(osNative: isFrench ? "Revenir avant cette modification IA" : "Revert changes from this AI reply")
                }

                // Copy message to macOS pasteboard
                Button {
                    _ = ChatAgentViewModel.copyToPasteboard(msg.content)
                    copiedMessageId = msg.id
                    let targetId = msg.id
                    Task { @MainActor in
                        try? await Task.sleep(nanoseconds: 1_500_000_000)
                        if copiedMessageId == targetId {
                            copiedMessageId = nil
                        }
                    }
                } label: {
                    Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                        .font(.caption2)
                        .foregroundStyle(isCopied ? p.brand : p.muted)
                }
                .buttonStyle(.osPlain)
                .help(osNative: isFrench ? "Copier le message" : "Copy message")

                if msg.role == .user {
                    Button {
                        messagePendingRewind = msg
                    } label: {
                        Image(systemName: "arrow.uturn.backward")
                            .font(.caption2)
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: isFrench ? "Revenir ici" : "Rewind here")
                }
            }

            if let attributed = try? AttributedString(
                markdown: msg.content,
                options: AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
            ) {
                Text(attributed)
                    .font(.system(size: 12.5))
                    .foregroundStyle(p.fg)
                    .textSelection(.enabled)
                    .osTextCursor()
            } else {
                Text(msg.content)
                    .font(.system(size: 12.5))
                    .foregroundStyle(p.fg)
            }

            if !msg.steps.isEmpty {
                ForEach(msg.steps) { step in
                    let stepSymbol: String = {
                        switch step.status {
                        case .running: return "clock.fill"
                        case .succeeded: return "checkmark.circle.fill"
                        case .failed: return "xmark.circle.fill"
                        }
                    }()
                    let stepColor: Color = {
                        switch step.status {
                        case .running: return p.warn
                        case .succeeded: return p.brand
                        case .failed: return p.danger
                        }
                    }()
                    HStack(spacing: 4) {
                        Image(systemName: stepSymbol)
                            .foregroundStyle(stepColor)
                            .font(.caption2)
                        Text(step.title)
                            .font(.system(.caption2, design: .monospaced))
                            .foregroundStyle(p.fg2)
                    }
                }
            }
        }
        .padding(10)
        .background(
            msg.role == .user ? p.accentSoft : p.surface1,
            in: RoundedRectangle(cornerRadius: 10)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(msg.role == .user ? p.accentBorder : p.border, lineWidth: 1)
        )
    }
}
