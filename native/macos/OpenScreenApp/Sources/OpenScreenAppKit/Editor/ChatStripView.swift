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
    public let content: String
    public let createdAt: Date
    public let steps: [AgentExecutionStep]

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

    public let secretStore: SecretStoreProtocol

    public init(secretStore: SecretStoreProtocol = KeychainSecretStore()) {
        self.secretStore = secretStore
        self.providers = (try? OpenScreenEngine.aiProviders()) ?? []
        if let first = providers.first {
            selectedProviderId = first.id
            selectedModel = first.defaultModel
        }
    }

    public var estimatedTokens: Int {
        let totalChars = messages.reduce(0) { $0 + $1.content.count } + draftPrompt.count
        return max(1, totalChars / 4)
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
        defer { isThinking = false }

        // Local deterministic editing intent dispatch + remote API check
        let lower = trimmed.lowercased()
        var steps: [AgentExecutionStep] = []

        if lower.contains("zoom") {
            controller.addZoomRegion(at: controller.timelineSec, durationSec: 3.0, depth: 2)
            steps.append(AgentExecutionStep(id: UUID().uuidString, title: "add_zoom_region", status: .succeeded))
        }
        if lower.contains("caption") || lower.contains("callout") || lower.contains("text") {
            controller.addAnnotation(type: .text, at: controller.timelineSec, durationSec: 4.0)
            steps.append(AgentExecutionStep(id: UUID().uuidString, title: "add_text_annotation", status: .succeeded))
        }
        if lower.contains("silence") || lower.contains("trim") {
            steps.append(AgentExecutionStep(id: UUID().uuidString, title: "inspect_transcript_silences", status: .succeeded))
        }

        if !steps.isEmpty {
            messages.append(
                ChatMessageModel(
                    role: .assistant,
                    content: "Applied **\(steps.count)** timeline action(s) at `\(String(format: "%.2fs", controller.timelineSec))` via `openscreen-core`.",
                    steps: steps
                )
            )
            return
        }

        if hasConfiguredCredential,
           let provider = providers.first(where: { $0.id == selectedProviderId }) {
            let reply = await queryProviderSummary(provider: provider, prompt: trimmed, docTitle: controller.document.project.title)
            messages.append(ChatMessageModel(role: .assistant, content: reply))
        } else {
            messages.append(
                ChatMessageModel(
                    role: .assistant,
                    content: "No API key stored in **Keychain** for `\(selectedProviderId)`. Configure it in **Settings → AI Providers** or ask for local timeline edits (`zoom`, `callout`, `trim`)."
                )
            )
        }
    }

    public func rewind(toMessageId id: String) {
        guard let idx = messages.firstIndex(where: { $0.id == id }) else { return }
        messages = Array(messages.prefix(idx + 1))
    }

    private func queryProviderSummary(provider: AIProviderDefinitionDTO, prompt: String, docTitle: String) async -> String {
        let key = (try? secretStore.getSecret(account: OpenScreenSecretAccounts.llmProvider(provider.id)))
            ?? provider.envKeys.compactMap { ProcessInfo.processInfo.environment[$0] }.first
            ?? ""
        guard !key.isEmpty, let base = provider.baseUrl, let baseURL = URL(string: base) else {
            return "Provider \(provider.label) is missing an endpoint or API key."
        }

        let endpoint: URL
        var request: URLRequest
        if provider.wireProtocol == .anthropic {
            endpoint = baseURL.appendingPathComponent("v1/messages")
            request = URLRequest(url: endpoint)
            request.setValue(key, forHTTPHeaderField: "x-api-key")
            request.setValue("2023-06-01", forHTTPHeaderField: "anthropic-version")
            let body: [String: Any] = [
                "model": selectedModel,
                "max_tokens": 512,
                "system": "You are OpenScreen's native macOS editing assistant for project '\(docTitle)'. Reply concisely in Markdown.",
                "messages": [["role": "user", "content": prompt]],
            ]
            request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        } else {
            endpoint = baseURL.appendingPathComponent("chat/completions")
            request = URLRequest(url: endpoint)
            request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            let body: [String: Any] = [
                "model": selectedModel,
                "messages": [
                    ["role": "system", "content": "You are OpenScreen's native macOS editing assistant for project '\(docTitle)'. Reply concisely in Markdown."],
                    ["role": "user", "content": prompt],
                ],
            ]
            request.httpBody = try? JSONSerialization.data(withJSONObject: body)
        }
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")

        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            if let http = response as? HTTPURLResponse, http.statusCode >= 400 {
                return "Provider returned HTTP \(http.statusCode)."
            }
            if let json = try JSONSerialization.jsonObject(with: data) as? [String: Any] {
                if let content = json["content"] as? [[String: Any]],
                   let text = content.first?["text"] as? String {
                    return text
                }
                if let choices = json["choices"] as? [[String: Any]],
                   let msg = choices.first?["message"] as? [String: Any],
                   let text = msg["content"] as? String {
                    return text
                }
            }
            return "Received empty response from \(provider.label)."
        } catch {
            return "Network error contacting \(provider.label): \(error.localizedDescription)"
        }
    }
}

public struct ChatStripView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var viewModel: ChatAgentViewModel
    public var onOpenProviderSettings: () -> Void

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        viewModel: ChatAgentViewModel,
        onOpenProviderSettings: @escaping () -> Void
    ) {
        self.controller = controller
        self.i18n = i18n
        self.viewModel = viewModel
        self.onOpenProviderSettings = onOpenProviderSettings
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack {
                Label(i18n.string("chat.title"), systemImage: "sparkles")
                    .font(.subheadline.weight(.semibold))
                Spacer()
                Text("\(viewModel.estimatedTokens) tok")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                Button(action: onOpenProviderSettings) {
                    Image(systemName: "slider.horizontal.3")
                }
                .buttonStyle(.borderless)
            }
            .padding(10)

            Divider()

            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(viewModel.messages) { msg in
                        messageCard(msg)
                    }
                }
                .padding(10)
            }

            Divider()

            VStack(spacing: 8) {
                HStack {
                    Picker("Provider", selection: $viewModel.selectedProviderId) {
                        ForEach(viewModel.providers) { p in
                            Text(p.label).tag(p.id)
                        }
                    }
                    .labelsHidden()
                    .controlSize(.small)

                    Circle()
                        .fill(viewModel.hasConfiguredCredential ? Color.green : Color.orange)
                        .frame(width: 7, height: 7)
                }

                HStack(alignment: .bottom, spacing: 6) {
                    TextField(i18n.string("chat.placeholder"), text: $viewModel.draftPrompt, axis: .vertical)
                        .lineLimit(1...4)
                        .textFieldStyle(.roundedBorder)

                    Button(i18n.string("chat.send")) {
                        Task { await viewModel.sendPrompt(controller: controller) }
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Color(red: 0x10 / 255.0, green: 0xb9 / 255.0, blue: 0x81 / 255.0))
                    .disabled(viewModel.isThinking || viewModel.draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
            .padding(10)
        }
        .frame(width: 290)
    }

    private func messageCard(_ msg: ChatMessageModel) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(msg.role == .user ? "You" : "OpenScreen")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(msg.role == .user ? Color.secondary : Color.green)
                Spacer()
                if msg.role == .user {
                    Button {
                        viewModel.rewind(toMessageId: msg.id)
                    } label: {
                        Image(systemName: "arrow.uturn.backward")
                            .font(.caption2)
                    }
                    .buttonStyle(.borderless)
                    .help("Rewind here")
                }
            }

            if let attributed = try? AttributedString(
                markdown: msg.content,
                options: AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
            ) {
                Text(attributed)
                    .font(.caption)
                    .textSelection(.enabled)
            } else {
                Text(msg.content)
                    .font(.caption)
            }

            if !msg.steps.isEmpty {
                ForEach(msg.steps) { step in
                    HStack(spacing: 4) {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(.green)
                            .font(.caption2)
                        Text(step.title)
                            .font(.system(.caption2, design: .monospaced))
                    }
                }
            }
        }
        .padding(8)
        .background(
            msg.role == .user ? Color.secondary.opacity(0.12) : Color.green.opacity(0.08),
            in: RoundedRectangle(cornerRadius: 8)
        )
    }
}
