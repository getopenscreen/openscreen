import Foundation
import OpenScreenCoreBridge

// MARK: - ACP Chat Domain Models & Pure Event Reducer

public enum AcpChatRole: String, Codable, Equatable, Sendable {
    case user
    case assistant
}

public enum AcpToolCallStatus: String, Codable, Equatable, Sendable {
    case running
    case completed
    case failed

    public init(acpStatus: String, isError: Bool) {
        if isError {
            self = .failed
            return
        }
        switch acpStatus.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "completed", "complete", "done", "succeeded", "success", "ok":
            self = .completed
        case "failed", "error", "cancelled", "canceled", "rejected", "denied":
            self = .failed
        default:
            self = .running
        }
    }
}

public struct AcpToolCallItem: Identifiable, Equatable, Sendable {
    public let id: String
    public var name: String
    public var title: String
    public var scope: AcpPermissionScopeDTO
    public var status: AcpToolCallStatus
    public var argsSummary: String?
    public var resultSummary: String?
    public var isError: Bool

    public init(
        id: String,
        name: String,
        title: String,
        scope: AcpPermissionScopeDTO,
        status: AcpToolCallStatus = .running,
        argsSummary: String? = nil,
        resultSummary: String? = nil,
        isError: Bool = false
    ) {
        self.id = id
        self.name = name
        self.title = title
        self.scope = scope
        self.status = status
        self.argsSummary = argsSummary
        self.resultSummary = resultSummary
        self.isError = isError
    }
}

public struct AcpChatTurn: Identifiable, Equatable, Sendable {
    public let id: String
    public let role: AcpChatRole
    public var text: String
    public var thinking: String
    public var toolCalls: [AcpToolCallItem]
    public var createdAt: String
    public var isStreaming: Bool

    public init(
        id: String = UUID().uuidString,
        role: AcpChatRole,
        text: String = "",
        thinking: String = "",
        toolCalls: [AcpToolCallItem] = [],
        createdAt: String = ISO8601DateFormatter().string(from: Date()),
        isStreaming: Bool = false
    ) {
        self.id = id
        self.role = role
        self.text = text
        self.thinking = thinking
        self.toolCalls = toolCalls
        self.createdAt = createdAt
        self.isStreaming = isStreaming
    }
}

public enum AcpPermissionBadgeKind: Equatable, Sendable {
    case openScreenRead
    case openScreenEdit
    case paidMedia
    case externalLocal

    public init(scope: AcpPermissionScopeDTO) {
        switch scope {
        case .openScreenMcpRead:
            self = .openScreenRead
        case .openScreenMcpMutation:
            self = .openScreenEdit
        case .openScreenPaidMedia:
            self = .paidMedia
        case .externalLocalAction:
            self = .externalLocal
        }
    }
}

public struct AcpPendingPermission: Identifiable, Equatable, Sendable {
    public var id: String { requestId }
    public let requestId: String
    public let toolName: String
    public let title: String
    public let description: String?
    public let scope: AcpPermissionScopeDTO
    public let options: [AcpPermissionOptionDTO]

    public var badgeKind: AcpPermissionBadgeKind {
        AcpPermissionBadgeKind(scope: scope)
    }

    public var preferredAllowOptionId: String? {
        options.first(where: { $0.kind == .allowOnce })?.optionId
            ?? options.first(where: { $0.kind.isAllow })?.optionId
    }

    public var preferredDenyOptionId: String? {
        options.first(where: { $0.kind == .rejectOnce })?.optionId
            ?? options.first(where: { $0.kind.isReject })?.optionId
    }

    public init(
        requestId: String,
        toolName: String,
        title: String,
        description: String?,
        scope: AcpPermissionScopeDTO,
        options: [AcpPermissionOptionDTO]
    ) {
        self.requestId = requestId
        self.toolName = toolName
        self.title = title
        self.description = description
        self.scope = scope
        self.options = options
    }
}

public struct AcpAuthBanner: Equatable, Sendable {
    public let harnessId: String?
    public let message: String
    public let loginCommand: String?
    public let remediation: String?
    public let authMethods: [AcpAuthMethodDTO]
    public let suggestFalFallback: Bool
    public let isQuotaOrRateLimit: Bool

    public init(
        harnessId: String?,
        message: String,
        loginCommand: String?,
        remediation: String? = nil,
        authMethods: [AcpAuthMethodDTO] = [],
        suggestFalFallback: Bool = true,
        isQuotaOrRateLimit: Bool = false
    ) {
        self.harnessId = harnessId
        self.message = message
        self.loginCommand = loginCommand
        self.remediation = remediation
        self.authMethods = authMethods
        self.suggestFalFallback = suggestFalFallback
        self.isQuotaOrRateLimit = isQuotaOrRateLimit
    }
}

public struct AcpUndoSnapshot: Identifiable, Equatable, Sendable {
    public let id: String
    public let turnId: String
    public let summary: String
    public let snapshot: AxcutDocumentModel

    public init(
        id: String = UUID().uuidString,
        turnId: String,
        summary: String,
        snapshot: AxcutDocumentModel
    ) {
        self.id = id
        self.turnId = turnId
        self.summary = summary
        self.snapshot = snapshot
    }
}

public enum AcpReducerEffect: Equatable, Sendable {
    case none
    case permissionRequested(AcpPendingPermission)
    case turnFinished(stopReason: String)
    case authOrQuotaFailed
}

/// Pure, deterministic ACP chat state & event reducer.
public struct AcpChatTimelineState: Equatable, Sendable {
    public var turns: [AcpChatTurn] = []
    public var pendingPermissions: [AcpPendingPermission] = []
    public var planEntries: [AcpPlanEntryDTO] = []
    public var authBanner: AcpAuthBanner?
    public var lastError: String?
    public var isStreaming: Bool = false
    public var availableModels: [AcpModelOptionDTO] = []
    public var availableModes: [AcpModeOptionDTO] = []
    public var selectedModelId: String?
    public var selectedModeId: String?
    public var activeSessionId: String?
    public var activeAgentName: String?
    public var activeAgentVersion: String?
    public var aiEditUndoStack: [AcpUndoSnapshot] = []

    public init() {}

    public var canUndoLastAiEdit: Bool {
        !aiEditUndoStack.isEmpty
    }

    public func hasUndoSnapshot(forTurnId turnId: String) -> Bool {
        aiEditUndoStack.contains { $0.turnId == turnId }
    }

    /// Start a new user + streaming assistant turn pair. Returns the assistant turn id.
    @discardableResult
    public mutating func beginUserPrompt(_ prompt: String, createdAt: String = ISO8601DateFormatter().string(from: Date())) -> String {
        authBanner = nil
        lastError = nil
        planEntries = []
        turns.append(AcpChatTurn(role: .user, text: prompt, createdAt: createdAt, isStreaming: false))
        let assistantTurn = AcpChatTurn(role: .assistant, text: "", thinking: "", toolCalls: [], createdAt: createdAt, isStreaming: true)
        turns.append(assistantTurn)
        isStreaming = true
        return assistantTurn.id
    }

    /// Apply one `AcpEventDTO` received from `OpenScreenAcpRuntime.pollEvents()`.
    @discardableResult
    public mutating func apply(
        event: AcpEventDTO,
        activeHarnessId: String? = nil,
        defaultLoginCommand: String? = nil
    ) -> AcpReducerEffect {
        switch event {
        case let .initialized(agentName, agentVersion, _, _, models, modes, _):
            activeAgentName = agentName
            activeAgentVersion = agentVersion
            if !models.isEmpty {
                availableModels = models
                if selectedModelId == nil || !models.contains(where: { $0.id == selectedModelId }) {
                    selectedModelId = models.first?.id
                }
            }
            if !modes.isEmpty {
                availableModes = modes
                if selectedModeId == nil || !modes.contains(where: { $0.id == selectedModeId }) {
                    selectedModeId = modes.first?.id
                }
            }
            return .none

        case let .sessionReady(sessionId, _):
            activeSessionId = sessionId
            return .none

        case let .textDelta(text):
            guard !text.isEmpty else { return .none }
            let idx = ensureStreamingAssistantTurnIndex()
            turns[idx].text += text
            isStreaming = true
            return .none

        case let .thoughtDelta(text):
            guard !text.isEmpty else { return .none }
            let idx = ensureStreamingAssistantTurnIndex()
            turns[idx].thinking += text
            isStreaming = true
            return .none

        case let .toolCallStart(id, name, title, scope, argsSummary):
            let idx = ensureStreamingAssistantTurnIndex()
            let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? name : title
            if let existingIdx = turns[idx].toolCalls.firstIndex(where: { $0.id == id }) {
                turns[idx].toolCalls[existingIdx].name = name
                turns[idx].toolCalls[existingIdx].title = cleanTitle
                turns[idx].toolCalls[existingIdx].scope = scope
                turns[idx].toolCalls[existingIdx].status = .running
                if let argsSummary, !argsSummary.isEmpty {
                    turns[idx].toolCalls[existingIdx].argsSummary = argsSummary
                }
            } else {
                turns[idx].toolCalls.append(
                    AcpToolCallItem(
                        id: id,
                        name: name,
                        title: cleanTitle,
                        scope: scope,
                        status: .running,
                        argsSummary: argsSummary,
                        resultSummary: nil,
                        isError: false
                    )
                )
            }
            isStreaming = true
            return .none

        case let .toolCallUpdate(id, status, resultSummary, isError):
            let resolvedStatus = AcpToolCallStatus(acpStatus: status, isError: isError)
            for turnIdx in turns.indices.reversed() {
                if let tcIdx = turns[turnIdx].toolCalls.firstIndex(where: { $0.id == id }) {
                    turns[turnIdx].toolCalls[tcIdx].status = resolvedStatus
                    turns[turnIdx].toolCalls[tcIdx].isError = isError || resolvedStatus == .failed
                    if let resultSummary, !resultSummary.isEmpty {
                        turns[turnIdx].toolCalls[tcIdx].resultSummary = resultSummary
                    }
                    return .none
                }
            }
            let idx = ensureStreamingAssistantTurnIndex()
            turns[idx].toolCalls.append(
                AcpToolCallItem(
                    id: id,
                    name: id,
                    title: id,
                    scope: .openScreenMcpRead,
                    status: resolvedStatus,
                    argsSummary: nil,
                    resultSummary: resultSummary,
                    isError: isError || resolvedStatus == .failed
                )
            )
            return .none

        case let .permissionRequest(requestId, toolName, title, description, scope, options):
            let cleanTitle = title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? toolName : title
            let pending = AcpPendingPermission(
                requestId: requestId,
                toolName: toolName,
                title: cleanTitle,
                description: description,
                scope: scope,
                options: options
            )
            if let existingIdx = pendingPermissions.firstIndex(where: { $0.requestId == requestId }) {
                pendingPermissions[existingIdx] = pending
            } else {
                pendingPermissions.append(pending)
            }
            return .permissionRequested(pending)

        case let .planUpdate(entries):
            planEntries = entries
            return .none

        case let .turnComplete(stopReason):
            isStreaming = false
            pendingPermissions.removeAll()
            if let lastIdx = turns.indices.last, turns[lastIdx].role == .assistant {
                turns[lastIdx].isStreaming = false
                for tcIdx in turns[lastIdx].toolCalls.indices where turns[lastIdx].toolCalls[tcIdx].status == .running {
                    turns[lastIdx].toolCalls[tcIdx].status = .completed
                }
            }
            return .turnFinished(stopReason: stopReason)

        case let .authRequired(harnessId, message, loginCommand, authMethods, suggestFalFallback):
            isStreaming = false
            finishActiveStreamingTurn(markRunningToolsFailed: true)
            authBanner = AcpAuthBanner(
                harnessId: harnessId ?? activeHarnessId,
                message: message,
                loginCommand: loginCommand ?? defaultLoginCommand,
                remediation: nil,
                authMethods: authMethods,
                suggestFalFallback: suggestFalFallback,
                isQuotaOrRateLimit: false
            )
            return .authOrQuotaFailed

        case let .error(code, message, remediation, suggestFalFallback):
            isStreaming = false
            finishActiveStreamingTurn(markRunningToolsFailed: true)
            let isAuthOrQuota = code == .authRequired || code == .quotaExceeded || code == .rateLimited || suggestFalFallback
            if isAuthOrQuota {
                authBanner = AcpAuthBanner(
                    harnessId: activeHarnessId,
                    message: message,
                    loginCommand: defaultLoginCommand,
                    remediation: remediation,
                    authMethods: [],
                    suggestFalFallback: true,
                    isQuotaOrRateLimit: code == .quotaExceeded || code == .rateLimited
                )
                return .authOrQuotaFailed
            }
            lastError = [message, remediation]
                .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
                .joined(separator: " — ")
            if let lastIdx = turns.indices.last, turns[lastIdx].role == .assistant,
               turns[lastIdx].text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                turns[lastIdx].text = lastError ?? message
            }
            return .none
        }
    }

    public mutating func resolvePendingPermission(requestId: String) {
        pendingPermissions.removeAll { $0.requestId == requestId }
    }

    public mutating func markCancelled(stoppedLabel: String) {
        isStreaming = false
        pendingPermissions.removeAll()
        if let lastIdx = turns.indices.last, turns[lastIdx].role == .assistant {
            turns[lastIdx].isStreaming = false
            for tcIdx in turns[lastIdx].toolCalls.indices where turns[lastIdx].toolCalls[tcIdx].status == .running {
                turns[lastIdx].toolCalls[tcIdx].status = .failed
            }
            if turns[lastIdx].text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && turns[lastIdx].toolCalls.isEmpty {
                turns[lastIdx].text = stoppedLabel
            }
        }
    }

    public mutating func recordUndoSnapshotIfMutated(
        turnId: String,
        summary: String,
        before: AxcutDocumentModel,
        after: AxcutDocumentModel
    ) {
        guard before != after else { return }
        aiEditUndoStack.append(
            AcpUndoSnapshot(
                turnId: turnId,
                summary: String(summary.prefix(48)),
                snapshot: before
            )
        )
    }

    public mutating func popLastUndoSnapshot() -> AcpUndoSnapshot? {
        aiEditUndoStack.popLast()
    }

    public mutating func popUndoSnapshot(forTurnId turnId: String) -> AcpUndoSnapshot? {
        guard let idx = aiEditUndoStack.lastIndex(where: { $0.turnId == turnId }) else { return nil }
        let entry = aiEditUndoStack[idx]
        aiEditUndoStack.removeSubrange(idx...)
        return entry
    }

    /// Rewind conversation to `turnId` (keeping `turnId` and discarding subsequent turns).
    /// Returns the earliest undone document snapshot to restore if any discarded turn mutated the document.
    public mutating func rewind(toTurnId turnId: String) -> AxcutDocumentModel? {
        guard let idx = turns.firstIndex(where: { $0.id == turnId }) else { return nil }
        turns = Array(turns.prefix(idx + 1))
        pendingPermissions.removeAll()
        planEntries.removeAll()
        isStreaming = false
        let remainingIds = Set(turns.map(\.id))
        let earliestDiscarded = aiEditUndoStack.first { !remainingIds.contains($0.turnId) }
        aiEditUndoStack.removeAll { !remainingIds.contains($0.turnId) }
        return earliestDiscarded?.snapshot
    }

    private mutating func ensureStreamingAssistantTurnIndex() -> Int {
        if let lastIdx = turns.indices.last, turns[lastIdx].role == .assistant, turns[lastIdx].isStreaming {
            return lastIdx
        }
        turns.append(AcpChatTurn(role: .assistant, isStreaming: true))
        return turns.count - 1
    }

    private mutating func finishActiveStreamingTurn(markRunningToolsFailed: Bool) {
        if let lastIdx = turns.indices.last, turns[lastIdx].role == .assistant {
            turns[lastIdx].isStreaming = false
            if markRunningToolsFailed {
                for tcIdx in turns[lastIdx].toolCalls.indices where turns[lastIdx].toolCalls[tcIdx].status == .running {
                    turns[lastIdx].toolCalls[tcIdx].status = .failed
                }
            }
        }
    }

    // MARK: - Persistence Mapping (`ChatSessionRecordDTO` / `PersistedChatEntryDTO`)

    private static let maxPersistedEntries = 200
    private static let maxTextChars = 4_000
    private static let maxSummaryChars = 512

    private static func truncate(_ raw: String, limit: Int) -> String {
        guard raw.count > limit else { return raw }
        return String(raw.prefix(max(1, limit - 1))) + "…"
    }

    public func toPersistedUiEntries() -> [PersistedChatEntryDTO] {
        var entries: [PersistedChatEntryDTO] = []
        for turn in turns {
            switch turn.role {
            case .user:
                let clean = turn.text.trimmingCharacters(in: .whitespacesAndNewlines)
                if !clean.isEmpty {
                    entries.append(.text(role: "user", text: Self.truncate(clean, limit: Self.maxTextChars), createdAt: turn.createdAt))
                }
            case .assistant:
                let cleanThinking = turn.thinking.trimmingCharacters(in: .whitespacesAndNewlines)
                if !cleanThinking.isEmpty {
                    entries.append(.thinking(summary: Self.truncate(cleanThinking, limit: Self.maxSummaryChars), collapsed: true))
                }
                for tc in turn.toolCalls {
                    entries.append(
                        .toolCall(
                            id: tc.id,
                            name: tc.name,
                            title: Self.truncate(tc.title, limit: 160),
                            scope: tc.scope,
                            status: tc.status.rawValue,
                            argsSummary: tc.argsSummary.map { Self.truncate($0, limit: Self.maxSummaryChars) },
                            resultSummary: tc.resultSummary.map { Self.truncate($0, limit: Self.maxSummaryChars) },
                            isError: tc.isError
                        )
                    )
                }
                let cleanText = turn.text.trimmingCharacters(in: .whitespacesAndNewlines)
                if !cleanText.isEmpty {
                    entries.append(.text(role: "assistant", text: Self.truncate(cleanText, limit: Self.maxTextChars), createdAt: turn.createdAt))
                }
            }
        }
        if entries.count > Self.maxPersistedEntries {
            entries.removeFirst(entries.count - Self.maxPersistedEntries)
        }
        return entries
    }

    public func toLegacyMessages() -> [ChatSessionMessageDTO] {
        turns.compactMap { turn in
            let clean = turn.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !clean.isEmpty else { return nil }
            return ChatSessionMessageDTO(
                id: turn.id,
                role: turn.role.rawValue,
                content: clean,
                createdAt: turn.createdAt
            )
        }
    }

    public static func hydrateTurns(from record: ChatSessionRecordDTO) -> [AcpChatTurn] {
        if let uiEntries = record.uiEntries, !uiEntries.isEmpty {
            var hydrated: [AcpChatTurn] = []
            var pendingThinking = ""
            var pendingTools: [AcpToolCallItem] = []

            func flushAssistantTurnIfNeeded(text: String = "", createdAt: String? = nil) {
                let hasPending = !pendingThinking.isEmpty || !pendingTools.isEmpty
                let hasText = !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                guard hasPending || hasText else { return }
                hydrated.append(
                    AcpChatTurn(
                        role: .assistant,
                        text: text,
                        thinking: pendingThinking,
                        toolCalls: pendingTools,
                        createdAt: createdAt ?? record.updatedAt,
                        isStreaming: false
                    )
                )
                pendingThinking = ""
                pendingTools = []
            }

            for entry in uiEntries {
                switch entry {
                case let .text(role, text, createdAt):
                    if role == "user" {
                        flushAssistantTurnIfNeeded()
                        hydrated.append(
                            AcpChatTurn(
                                role: .user,
                                text: text,
                                createdAt: createdAt ?? record.updatedAt,
                                isStreaming: false
                            )
                        )
                    } else {
                        flushAssistantTurnIfNeeded(text: text, createdAt: createdAt)
                    }
                case let .thinking(summary, _):
                    if pendingThinking.isEmpty {
                        pendingThinking = summary
                    } else {
                        pendingThinking += "\n" + summary
                    }
                case let .toolCall(id, name, title, scope, status, argsSummary, resultSummary, isError):
                    pendingTools.append(
                        AcpToolCallItem(
                            id: id,
                            name: name,
                            title: title,
                            scope: scope,
                            status: AcpToolCallStatus(acpStatus: status, isError: isError),
                            argsSummary: argsSummary,
                            resultSummary: resultSummary,
                            isError: isError
                        )
                    )
                }
            }
            flushAssistantTurnIfNeeded()
            if !hydrated.isEmpty {
                return hydrated
            }
        }

        return record.messages.map { msg in
            AcpChatTurn(
                id: msg.id,
                role: msg.role == "user" ? .user : .assistant,
                text: msg.content,
                createdAt: msg.createdAt,
                isStreaming: false
            )
        }
    }

    public static func buildResumeSummary(from turns: [AcpChatTurn], maxTurns: Int = 8) -> String? {
        guard maxTurns > 0 else { return nil }
        var lines: [String] = []
        for turn in turns {
            let trimmed = turn.text.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                let roleLabel = turn.role == .user ? "User" : "Assistant"
                let flat = trimmed.replacingOccurrences(of: "\r", with: " ").replacingOccurrences(of: "\n", with: " ")
                lines.append("- \(roleLabel): \(truncate(flat, limit: 240))")
            }
            for tc in turn.toolCalls {
                let detail = tc.resultSummary.map { ": \(truncate($0.replacingOccurrences(of: "\n", with: " "), limit: 120))" } ?? ""
                lines.append("- Tool `\(tc.name)` (\(tc.status.rawValue))\(detail)")
            }
        }
        guard !lines.isEmpty else { return nil }
        let tail = Array(lines.suffix(maxTurns))
        let turnWord = tail.count == 1 ? "turn" : "turns"
        let joined = "[Previous conversation context (\(tail.count) recent \(turnWord)):]\n" + tail.joined(separator: "\n")
        return truncate(joined, limit: 2_400)
    }
}

// MARK: - Wizard Badge Classification & OpenCode + fal.ai Helpers

public enum AcpWizardBadgeKind: Equatable, Sendable {
    case ready(source: AcpDetectionSourceDTO)
    case missingAdapter(agentBinaryPath: String, missingDetail: String, installHint: String)
    case notInstalled(installSteps: [String], supportsManagedDownload: Bool)
    case sandboxBlocked(reason: String, suggestExternalMcpHttp: Bool)

    public var isReady: Bool {
        if case .ready = self { return true }
        return false
    }
}

public enum AcpWizardHelper {
    public static func badgeKind(for entry: AcpHarnessEntryDTO) -> AcpWizardBadgeKind {
        switch entry.status {
        case let .ready(_, _, _, _, source):
            return .ready(source: source)
        case let .missingAdapter(agentBinaryPath, missingDetail, installHint):
            return .missingAdapter(
                agentBinaryPath: agentBinaryPath,
                missingDetail: missingDetail,
                installHint: installHint
            )
        case let .notInstalled(installStepsForOs, supportsManagedDownload):
            let steps = installStepsForOs.isEmpty ? entry.installCommands : installStepsForOs
            return .notInstalled(installSteps: steps, supportsManagedDownload: supportsManagedDownload)
        case let .sandboxBlocked(reason, suggestExternalMcpHttp):
            return .sandboxBlocked(reason: reason, suggestExternalMcpHttp: suggestExternalMcpHttp)
        }
    }

    public static func canConnect(
        entry: AcpHarnessEntryDTO,
        config: AcpHarnessConfigDTO,
        hasFalKey: Bool
    ) -> Bool {
        if entry.id == "opencode" {
            guard entry.status.isReady else { return false }
            if config.useFalWithOpencode && !hasFalKey {
                return false
            }
            return true
        }
        if entry.id == "custom" {
            if case .sandboxBlocked = entry.status {
                return false
            }
            if entry.status.isReady {
                return true
            }
            return !(config.customCommand?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        }
        return entry.status.isReady
    }

    public static func shouldShowFalKeyMissingHint(
        useFalWithOpencode: Bool,
        hasFalKey: Bool
    ) -> Bool {
        useFalWithOpencode && !hasFalKey
    }

    /// Auto-approval policy for ACP permission prompts.
    /// Paid `fal.ai` media and external local shell/filesystem actions are NEVER auto-approved.
    public static func isAutoApprovable(
        scope: AcpPermissionScopeDTO,
        allowOpenscreenEdits: Bool
    ) -> Bool {
        guard allowOpenscreenEdits else { return false }
        switch scope {
        case .openScreenMcpRead, .openScreenMcpMutation:
            return true
        case .openScreenPaidMedia, .externalLocalAction:
            return false
        }
    }

    public static func parseCustomArgs(_ raw: String) -> [String] {
        var result: [String] = []
        var current = ""
        var inSingle = false
        var inDouble = false
        var escaping = false

        for ch in raw {
            if escaping {
                current.append(ch)
                escaping = false
                continue
            }
            if ch == "\\" && !inSingle {
                escaping = true
                continue
            }
            if ch == "'" && !inDouble {
                inSingle.toggle()
                continue
            }
            if ch == "\"" && !inSingle {
                inDouble.toggle()
                continue
            }
            if ch.isWhitespace && !inSingle && !inDouble {
                if !current.isEmpty {
                    result.append(current)
                    current = ""
                }
                continue
            }
            current.append(ch)
        }
        if !current.isEmpty {
            result.append(current)
        }
        return result
    }

    public static func formatCustomArgs(_ args: [String]) -> String {
        args.map { arg in
            if arg.contains(where: { $0.isWhitespace }) {
                return "\"\(arg.replacingOccurrences(of: "\"", with: "\\\""))\""
            }
            return arg
        }.joined(separator: " ")
    }

    public static func mcpHttpConfigSnippet(url: String, token: String) -> String {
        let safeUrl = url.isEmpty ? "http://127.0.0.1:47821/mcp" : url
        let tokDisplay = token.isEmpty ? "<ENABLE_MCP_IN_SETTINGS>" : token
        return """
        {
          "mcpServers": {
            "openscreen": {
              "type": "http",
              "url": "\(safeUrl)",
              "headers": {
                "Authorization": "Bearer \(tokDisplay)"
              }
            }
          }
        }
        """
    }
}
