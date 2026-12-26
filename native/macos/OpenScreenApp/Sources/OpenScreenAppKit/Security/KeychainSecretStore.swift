import Foundation
import OpenScreenCoreBridge
import Security

public protocol SecretStoreProtocol: Sendable {
    func getSecret(account: String) throws -> String?
    func setSecret(account: String, value: String) throws
    func deleteSecret(account: String) throws
    func listAccounts() throws -> [String]
}

public enum KeychainSecretError: Error, LocalizedError {
    case unexpectedStatus(OSStatus)

    public var errorDescription: String? {
        switch self {
        case let .unexpectedStatus(status):
            let msg = SecCopyErrorMessageString(status, nil) as String? ?? "OSStatus \(status)"
            return "Keychain error: \(msg)"
        }
    }
}

/// Native macOS Keychain secret store matching `openscreen-core` account naming (`openscreen.llm.<provider>`).
public final class KeychainSecretStore: SecretStoreProtocol, @unchecked Sendable {
    public let service: String

    public init(service: String = "com.getopenscreen.OpenScreen") {
        self.service = service
    }

    public func getSecret(account: String) throws -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound {
            return nil
        }
        guard status == errSecSuccess else {
            throw KeychainSecretError.unexpectedStatus(status)
        }
        guard let data = item as? Data, let value = String(data: data, encoding: .utf8) else {
            return nil
        }
        return value
    }

    public func setSecret(account: String, value: String) throws {
        if value.isEmpty {
            try deleteSecret(account: account)
            return
        }
        let encoded = Data(value.utf8)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let attributes: [String: Any] = [
            kSecValueData as String: encoded,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlock,
        ]
        let updateStatus = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if updateStatus == errSecSuccess {
            return
        }
        if updateStatus != errSecItemNotFound {
            throw KeychainSecretError.unexpectedStatus(updateStatus)
        }
        var addQuery = query
        addQuery[kSecValueData as String] = encoded
        addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        guard addStatus == errSecSuccess else {
            throw KeychainSecretError.unexpectedStatus(addStatus)
        }
    }

    public func deleteSecret(account: String) throws {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let status = SecItemDelete(query as CFDictionary)
        if status != errSecSuccess && status != errSecItemNotFound {
            throw KeychainSecretError.unexpectedStatus(status)
        }
    }

    public func listAccounts() throws -> [String] {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecReturnAttributes as String: true,
            kSecMatchLimit as String: kSecMatchLimitAll,
        ]
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound {
            return []
        }
        guard status == errSecSuccess else {
            throw KeychainSecretError.unexpectedStatus(status)
        }
        let items = (result as? [[String: Any]]) ?? []
        return items.compactMap { $0[kSecAttrAccount as String] as? String }.sorted()
    }
}

/// Thread-safe in-memory store used in headless `XCTest` suites without macOS Keychain prompts.
public final class InMemorySecretStore: SecretStoreProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var entries: [String: String] = [:]

    public init() {}

    public func getSecret(account: String) throws -> String? {
        lock.lock()
        defer { lock.unlock() }
        return entries[account]
    }

    public func setSecret(account: String, value: String) throws {
        lock.lock()
        defer { lock.unlock() }
        if value.isEmpty {
            entries.removeValue(forKey: account)
        } else {
            entries[account] = value
        }
    }

    public func deleteSecret(account: String) throws {
        lock.lock()
        defer { lock.unlock() }
        entries.removeValue(forKey: account)
    }

    public func listAccounts() throws -> [String] {
        lock.lock()
        defer { lock.unlock() }
        return entries.keys.sorted()
    }
}

public enum OpenScreenSecretAccounts {
    public static func llmProvider(_ providerId: String) -> String {
        "openscreen.llm.\(providerId)"
    }

    public static let mcpBearerToken = "openscreen.mcp.bearer_token"
    public static let ttsElevenLabs = "openscreen.tts.elevenlabs"
    public static let ttsOpenAI = "openscreen.tts.openai"
    public static let ttsAzure = "openscreen.tts.azure"
    public static let legacyTtsFal = "openscreen.tts.fal"
    public static let heygenApiKey = "openscreen.avatar.heygen"
    public static let falEnvKeys = ["FAL_KEY", "FAL_API_KEY"]

    /// Resolves a saved `fal.ai` key across env (`FAL_KEY` / `FAL_API_KEY`),
    /// unified vault account (`openscreen.llm.fal`), and legacy `openscreen.tts.fal`.
    public static func resolveFalKey(
        in secretStore: SecretStoreProtocol,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> (key: String, fromEnv: Bool)? {
        for envKey in falEnvKeys {
            if let val = environment[envKey]?.trimmingCharacters(in: .whitespacesAndNewlines),
               !val.isEmpty {
                return (val, true)
            }
        }
        if let raw = try? secretStore.getSecret(account: llmProvider("fal")) {
            let key = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !key.isEmpty {
                return (key, false)
            }
        }
        if let raw = try? secretStore.getSecret(account: legacyTtsFal) {
            let legacy = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if !legacy.isEmpty {
                return (legacy, false)
            }
        }
        return nil
    }

    public static func maskedPreview(_ secret: String?) -> String {
        guard let secret, !secret.isEmpty else { return "" }
        if secret.count <= 8 { return "***" }
        return "\(secret.prefix(4))…\(secret.suffix(4))"
    }
}

public struct SafeStorageHandoffImport: Codable {
    public var llmCredentials: [String: CredentialEntry]?
    public var mcpToken: String?

    public enum CredentialEntry: Codable {
        case plain(String)
        case typed(kind: String?, apiKey: String?)

        public init(from decoder: Decoder) throws {
            let single = try decoder.singleValueContainer()
            if let s = try? single.decode(String.self) {
                self = .plain(s)
                return
            }
            struct Obj: Decodable {
                let kind: String?
                let apiKey: String?
            }
            let obj = try single.decode(Obj.self)
            self = .typed(kind: obj.kind, apiKey: obj.apiKey)
        }

        public func encode(to encoder: Encoder) throws {
            var single = encoder.singleValueContainer()
            switch self {
            case let .plain(s): try single.encode(s)
            case let .typed(kind, apiKey):
                try single.encode(["kind": kind, "apiKey": apiKey])
            }
        }

        var usableKey: String? {
            switch self {
            case let .plain(s):
                let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
                return trimmed.isEmpty ? nil : trimmed
            case let .typed(_, apiKey):
                let trimmed = apiKey?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                return trimmed.isEmpty ? nil : trimmed
            }
        }
    }
}

/// Bridges `openscreen_core`'s `os_migrate_safestorage_json` assistant with macOS Keychain storage.
public final class SafeStorageMigrationAssistant {
    private let secretStore: SecretStoreProtocol

    public init(secretStore: SecretStoreProtocol) {
        self.secretStore = secretStore
    }

    public static var defaultElectronUserDataDirectory: URL {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support", isDirectory: true)
        return appSupport.appendingPathComponent("OpenScreen", isDirectory: true)
    }

    public func inspectOrMigrate(
        userDataDirectory: URL = SafeStorageMigrationAssistant.defaultElectronUserDataDirectory,
        handoffJSON: String? = nil,
        dryRun: Bool
    ) throws -> SafeStorageMigrationReportDTO {
        let report = try OpenScreenEngine.migrateSafeStorage(
            userDataDirectory: userDataDirectory,
            handoffJSON: handoffJSON,
            dryRun: dryRun
        )
        if !dryRun, let handoffJSON, let data = handoffJSON.data(using: .utf8),
           let parsed = try? JSONDecoder().decode(SafeStorageHandoffImport.self, from: data) {
            if let creds = parsed.llmCredentials {
                for (provider, entry) in creds {
                    if let key = entry.usableKey {
                        try secretStore.setSecret(
                            account: OpenScreenSecretAccounts.llmProvider(provider),
                            value: key
                        )
                    }
                }
            }
            if let mcpToken = parsed.mcpToken?.trimmingCharacters(in: .whitespacesAndNewlines),
               !mcpToken.isEmpty {
                try secretStore.setSecret(
                    account: OpenScreenSecretAccounts.mcpBearerToken,
                    value: mcpToken
                )
            }
        }
        return report
    }
}
