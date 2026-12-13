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
            let count = controller.document.transcript?.words.count ?? 0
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

    public let secretStore: SecretStoreProtocol
    public let services: AppServicesStore

    public init(secretStore: SecretStoreProtocol = KeychainSecretStore(), services: AppServicesStore = .shared) {
        self.secretStore = secretStore
        self.services = services
        self.providers = (try? OpenScreenEngine.aiProviders()) ?? []
        self.selectedProviderId = services.settings.llmConfig.provider
        self.selectedModel = services.settings.llmConfig.model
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
        compactionBanner = nil
    }

    public func selectSession(id: String) {
        guard let sess = services.chatStore.sessions.first(where: { $0.id == id }) else { return }
        services.chatStore.activeSessionId = id
        services.saveChatStore()
        messages = sess.messages.map {
            ChatMessageModel(id: $0.id, role: $0.role == "user" ? .user : .assistant, content: $0.content)
        }
        compactionBanner = nil
    }

    public func deleteSession(id: String) {
        if services.chatStore.sessions.count <= 1 {
            services.chatStore.sessions[0].messages = []
            messages = []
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
        let account = OpenScreenSecretAccounts.llmProvider(selectedProviderId)
        if let key = try? secretStore.getSecret(account: account), !key.isEmpty {
            return true
        }
        if let def = providers.first(where: { $0.id == selectedProviderId }) {
            return def.envKeys.contains { !(ProcessInfo.processInfo.environment[$0] ?? "").isEmpty }
        }
        return false
    }

    public func sendPrompt(controller: AppDocumentController) async {
        let trimmed = draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !isThinking else { return }

        messages.append(ChatMessageModel(role: .user, content: trimmed))
        draftPrompt = ""
        isThinking = true
        defer {
            isThinking = false
            persistMessagesToRustStore()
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

    public func rewind(toMessageId id: String) {
        guard let idx = messages.firstIndex(where: { $0.id == id }) else { return }
        messages = Array(messages.prefix(idx + 1))
        persistMessagesToRustStore()
    }

    private func streamProviderResponse(
        provider: AIProviderDefinitionDTO,
        prompt: String,
        controller: AppDocumentController
    ) async {
        let key = (try? secretStore.getSecret(account: OpenScreenSecretAccounts.llmProvider(provider.id)))
            ?? provider.envKeys.compactMap { ProcessInfo.processInfo.environment[$0] }.first
            ?? ""
        guard !key.isEmpty, let base = provider.baseUrl, let baseURL = URL(string: base) else {
            messages.append(ChatMessageModel(role: .assistant, content: "Provider \(provider.label) is missing an endpoint or API key."))
            return
        }

        var request: URLRequest
        if provider.wireProtocol == .anthropic {
            request = URLRequest(url: baseURL.appendingPathComponent("v1/messages"))
            request.setValue(key, forHTTPHeaderField: "x-api-key")
            request.setValue("2023-06-01", forHTTPHeaderField: "anthropic-version")
            let body: [String: Any] = [
                "model": selectedModel,
                "max_tokens": 1024,
                "stream": true,
                "system": "You are OpenScreen's native macOS editing assistant for project '\(controller.document.project.title)'.",
                "messages": [["role": "user", "content": prompt]],
            ]
            request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        } else {
            request = URLRequest(url: baseURL.appendingPathComponent("chat/completions"))
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            let body: [String: Any] = [
                "model": selectedModel,
                "stream": true,
                "tools": AgentToolExecutor.toolSchemasOpenAI(),
                "messages": [
                    ["role": "system", "content": "You are OpenScreen's native macOS editing assistant for project '\(controller.document.project.title)'."],
                    ["role": "user", "content": prompt],
                ],
            ]
            request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")

        let assistantMsg = ChatMessageModel(role: .assistant, content: "")
        messages.append(assistantMsg)
        let msgIndex = messages.count - 1

        if (provider.baseUrl ?? "").hasPrefix("http://127.0.0.1") || (provider.baseUrl ?? "").hasPrefix("http://localhost") {
            let coreReq = AiChatTurnRequestDTO(
                provider: provider.id,
                model: selectedModel,
                apiKey: key,
                baseUrl: provider.baseUrl,
                prompt: prompt,
                allowAgentEdits: true,
                history: messages.dropLast().map { AiChatMessageDTO(role: $0.role.rawValue, content: $0.content) },
                maxTurns: 6
            )
            if let result = controller.runCoreAiTurn(request: coreReq) {
                messages[msgIndex].content = result.answer
                if result.mutated {
                    messages[msgIndex].steps.append(
                        AgentExecutionStep(id: UUID().uuidString, title: "os_ai_chat_turn_json (\(result.turns) turn)", status: .succeeded)
                    )
                }
                return
            }
        }

        do {
            let (bytes, response) = try await URLSession.shared.bytes(for: request)
            if let http = response as? HTTPURLResponse, http.statusCode >= 400 {
                messages[msgIndex].content = "Provider returned HTTP \(http.statusCode)."
                return
            }
            let parser = SSEStreamParser(protocolKind: provider.wireProtocol)
            for try await line in bytes.lines {
                for event in parser.feedLine(line) {
                    switch event {
                    case let .textDelta(delta):
                        messages[msgIndex].content += delta
                    case let .toolCallReady(call):
                        _ = AgentToolExecutor.execute(call, on: controller)
                        messages[msgIndex].steps.append(
                            AgentExecutionStep(id: call.id, title: call.name, status: .succeeded)
                        )
                    case .done:
                        break
                    }
                }
            }
            if messages[msgIndex].content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !messages[msgIndex].steps.isEmpty {
                messages[msgIndex].content = "Executed \(messages[msgIndex].steps.count) timeline tool call(s)."
            }
        } catch {
            messages[msgIndex].content = "SSE network error contacting \(provider.label): \(error.localizedDescription)"
        }
    }
}

/// Docked Left AI Chat panel matching v2.5.0 `06_chat_panel.png` (`392px` width, context budget pill,
/// compaction, session history, Welcome CTA, and composer footer).
public struct ChatStripView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var viewModel: ChatAgentViewModel
    @ObservedObject var services: AppServicesStore
    public var onOpenProviderSettings: () -> Void

    @State private var showHistoryPopover = false

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        viewModel: ChatAgentViewModel,
        services: AppServicesStore = .shared,
        onOpenProviderSettings: @escaping () -> Void
    ) {
        self.controller = controller
        self.i18n = i18n
        self.viewModel = viewModel
        self.services = services
        self.onOpenProviderSettings = onOpenProviderSettings
    }

    private var showWelcomeState: Bool {
        !viewModel.hasConfiguredCredential && !viewModel.messages.contains(where: { $0.role == .user })
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            // Header strip: Context budget pill + Compact / Settings / History / New chat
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

                // Compact conversation (`os_app_chat_compact_json`)
                Button {
                    viewModel.compactActiveSession()
                } label: {
                    Image(systemName: "arrow.down.right.and.arrow.up.left")
                        .font(.system(size: 13))
                        .foregroundStyle(p.muted)
                        .frame(width: 30, height: 30)
                }
                .buttonStyle(.plain)
                .disabled(viewModel.messages.count < 2)
                .help("Compact conversation")

                // AI Settings
                Button(action: onOpenProviderSettings) {
                    LucideIconView("settings", size: 15, strokeWidth: 2.0, fallback: "gearshape")
                        .foregroundStyle(p.muted)
                        .frame(width: 30, height: 30)
                }
                .buttonStyle(.plain)
                .help("AI settings")

                // Chat history popover
                Button {
                    showHistoryPopover.toggle()
                } label: {
                    LucideIconView("clock", size: 15, strokeWidth: 2.0, fallback: "clock")
                        .foregroundStyle(p.muted)
                        .frame(width: 30, height: 30)
                }
                .buttonStyle(.plain)
                .help("Chat history")
                .popover(isPresented: $showHistoryPopover) {
                    chatHistoryPopover(palette: p)
                }

                // New chat session
                Button {
                    viewModel.createNewSession()
                } label: {
                    LucideIconView("message-square", size: 15, strokeWidth: 2.0, fallback: "plus.bubble")
                        .foregroundStyle(p.muted)
                        .frame(width: 30, height: 30)
                }
                .buttonStyle(.plain)
                .help("New chat")
            }
            .padding(.horizontal, 14)
            .frame(height: 47)

            Divider().overlay(p.borderSoft)

            if let banner = viewModel.compactionBanner {
                Text(banner)
                    .font(.caption2)
                    .foregroundStyle(p.brand)
                    .padding(.vertical, 4)
            }

            if showWelcomeState {
                chatWelcomeView(palette: p)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        ForEach(viewModel.messages) { msg in
                            messageCard(msg, palette: p)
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
                .padding(.vertical, 9)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
                .onSubmit {
                    Task { await viewModel.sendPrompt(controller: controller) }
                }

                HStack {
                    Button(action: onOpenProviderSettings) {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(viewModel.hasConfiguredCredential ? p.brand : p.muted)
                                .frame(width: 6, height: 6)
                            Text(viewModel.hasConfiguredCredential ? viewModel.selectedModel : "Configure AI Model")
                                .font(.system(size: 11.5, design: .monospaced))
                                .foregroundStyle(p.fg2)
                                .lineLimit(1)
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(p.surface2, in: Capsule())
                    }
                    .buttonStyle(.plain)

                    Spacer()

                    let canSend = !viewModel.isThinking && !viewModel.draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    Button {
                        Task { await viewModel.sendPrompt(controller: controller) }
                    } label: {
                        Image(systemName: "arrow.up")
                            .font(.system(size: 13, weight: .bold))
                            .foregroundStyle(canSend ? p.accentOn : p.muted)
                            .frame(width: 32, height: 32)
                            .background(canSend ? p.brand : p.surface2, in: Circle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!canSend)
                }
            }
            .padding(14)
        }
        .frame(width: p.chatW)
        .background(p.surface)
    }

    private func chatWelcomeView(palette p: ResolvedThemePalette) -> some View {
        VStack(spacing: 16) {
            Spacer()
            VStack(spacing: 8) {
                LucideIconView("sparkles", size: 24, strokeWidth: 2.0, fallback: "sparkles")
                    .foregroundStyle(p.brand)
                Text("Bring your own AI")
                    .font(.system(size: 14.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Text("Connect Claude, OpenAI, Gemini, or another provider to edit with natural language.")
                    .font(.system(size: 12))
                    .foregroundStyle(p.muted)
                    .multilineTextAlignment(.center)
            }

            VStack(alignment: .leading, spacing: 8) {
                bulletRow("Add zooms, cuts, speed ramps & annotations", palette: p)
                bulletRow("Refine transcript wording & generate captions", palette: p)
                bulletRow("Adjust backgrounds, frames & camera layouts", palette: p)
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(p.fg.opacity(0.05), in: RoundedRectangle(cornerRadius: 12))

            Button(action: onOpenProviderSettings) {
                HStack(spacing: 6) {
                    Text("Set up a provider")
                        .font(.system(size: 13, weight: .semibold))
                    Image(systemName: "arrow.right")
                        .font(.system(size: 12, weight: .semibold))
                }
                .foregroundStyle(p.accentOn)
                .frame(maxWidth: .infinity, minHeight: 36)
                .background(p.brand, in: RoundedRectangle(cornerRadius: 10))
            }
            .buttonStyle(.plain)

            HStack(alignment: .top, spacing: 6) {
                LucideIconView("info", size: 13, strokeWidth: 2.0, fallback: "info.circle")
                    .foregroundStyle(p.muted)
                Text("Your API keys stay on this computer and go directly to the provider you choose.")
                    .font(.system(size: 11))
                    .foregroundStyle(p.muted)
            }
            Spacer()
        }
        .padding(.horizontal, 22)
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
                    .buttonStyle(.plain)

                    Button {
                        viewModel.deleteSession(id: sess.id)
                    } label: {
                        LucideIconView("trash-2", size: 13, strokeWidth: 2.0, fallback: "trash")
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.plain)
                }
                .padding(6)
                .background(active ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 7))
            }
        }
        .padding(10)
        .frame(width: 240)
        .background(p.surface1)
    }

    private func messageCard(_ msg: ChatMessageModel, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(msg.role == .user ? "You" : "OpenScreen")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(msg.role == .user ? p.muted : p.brand)
                Spacer()
                if msg.role == .user {
                    Button {
                        viewModel.rewind(toMessageId: msg.id)
                    } label: {
                        Image(systemName: "arrow.uturn.backward")
                            .font(.caption2)
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.plain)
                    .help("Rewind here")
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
            } else {
                Text(msg.content)
                    .font(.system(size: 12.5))
                    .foregroundStyle(p.fg)
            }

            if !msg.steps.isEmpty {
                ForEach(msg.steps) { step in
                    HStack(spacing: 4) {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(p.brand)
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
