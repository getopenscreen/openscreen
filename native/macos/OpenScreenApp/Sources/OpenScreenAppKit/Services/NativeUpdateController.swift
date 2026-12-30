import AppKit
import CryptoKit
import Foundation

public struct UpdateTargetAssetDTO: Equatable, Sendable {
    public let url: String
    public let sha256: String
    public let size: UInt64?
    public let fileName: String?

    public init(url: String, sha256: String, size: UInt64? = nil, fileName: String? = nil) {
        self.url = url
        self.sha256 = sha256
        self.size = size
        self.fileName = fileName
    }
}

public enum NativeUpdateBadgeState: String, Equatable, Sendable {
    case available
    case ready
}

public struct PreparedNativeUpdate: Equatable, Sendable {
    public let state: NativeUpdateBadgeState
    public let currentVersion: String
    public let version: String
    public let releaseURL: String
    public let stagedZipPath: URL?
    public let expectedSha256: String?
    public let downloadError: String?
}

public enum ManualUpdateCheckOutcome: Equatable, Sendable {
    case updateAvailable(PreparedNativeUpdate)
    case upToDate
    case failed(String)
    case alreadyChecking
}

public enum ManualUpdateAlertKind: Equatable, Sendable {
    case updateReady(PreparedNativeUpdate)
    case updateReleasePage(PreparedNativeUpdate)
    case upToDate
    case error(String)
    case none
}

/// Native macOS V3 self-updater matching v2.5.0 behavior (`auto-updater.ts` + `background-update.ts`):
/// - Silent background check 60 s after launch, then every 6 h (`OPENSCREEN_UPDATE_FIRST_CHECK_MS` override).
/// - Supports `latest-v3.json` manifest (direct via `OPENSCREEN_UPDATE_URL` or attached to GitHub Release)
///   with graceful fallback to GitHub Release page when no signed `.zip` target is present.
/// - Downloads `.zip` into `~/Library/Caches/openscreen-updater/<version>/`, verifies exact SHA-256
///   (and size) via CryptoKit before marking `.ready`.
/// - Surfaces blue `Update to vX.Y.Z` button in HUD, Editor top bar, and menu-bar tray (hidden while recording).
/// - NEVER installs on app quit — ONLY on explicit user click + confirmation!
/// - Refuses self-replacement outside `/Applications` (App Translocation protection); verifies
///   `codesign --verify --deep --strict` and matching Team ID before launching detached atomic `.app` swap helper.
@MainActor
public final class NativeUpdateController: ObservableObject {
    public static let shared = NativeUpdateController()

    private static let defaultReleasePage = "https://github.com/getopenscreen/openscreen/releases/latest"
    private static let defaultApiEndpoint = "https://api.github.com/repos/getopenscreen/openscreen/releases/latest"
    private static let defaultReleasesListEndpoint = "https://api.github.com/repos/getopenscreen/openscreen/releases?per_page=20"
    private static let v3ManifestFilename = "latest-v3.json"
    private static let defaultFirstCheckMs: UInt64 = 60_000
    private static let intervalMs: UInt64 = 6 * 60 * 60 * 1000

    @Published public private(set) var preparedUpdate: PreparedNativeUpdate?
    @Published public private(set) var isChecking: Bool = false
    @Published public private(set) var isInstalling: Bool = false
    @Published public private(set) var lastCheckFailed: Bool = false
    @Published public private(set) var lastCheckError: String?

    private var backgroundTask: Task<Void, Never>?
    private var checkingPanel: NSPanel?
    private var inFlightCheckContinuations: [CheckedContinuation<ManualUpdateCheckOutcome, Never>] = []

    internal var inFlightCheckWaiterCount: Int {
        inFlightCheckContinuations.count
    }

    public init() {}

    public nonisolated static var currentArchTargetKey: String {
        #if arch(arm64)
        return "macos-arm64-zip"
        #else
        return "macos-x64-zip"
        #endif
    }

    public static var isPackagedApp: Bool {
        if ProcessInfo.processInfo.environment["OPENSCREEN_FORCE_PACKAGED"] == "1" {
            return true
        }
        return Bundle.main.bundleURL.pathExtension == "app"
    }

    /// True when installed through a package-managed channel (Mac App Store, Homebrew Cask, Nix, etc.)
    /// where self-updating must be disabled and update UI hidden.
    public nonisolated static var isManagedChannel: Bool {
        let receiptExists: Bool = {
            guard let url = Bundle.main.appStoreReceiptURL else { return false }
            return FileManager.default.fileExists(atPath: url.path)
        }()
        return detectManagedChannel(
            bundleURL: Bundle.main.bundleURL,
            environment: ProcessInfo.processInfo.environment,
            hasAppStoreReceipt: receiptExists
        )
    }

    public nonisolated var isManagedChannel: Bool {
        Self.isManagedChannel
    }

    public nonisolated static func detectManagedChannel(
        bundleURL: URL,
        environment: [String: String] = ProcessInfo.processInfo.environment,
        hasAppStoreReceipt: Bool = false
    ) -> Bool {
        if let override = environment["OPENSCREEN_MANAGED_CHANNEL"]?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            if override == "1" || override == "true" || override == "yes" { return true }
            if override == "0" || override == "false" || override == "no" { return false }
        }
        if hasAppStoreReceipt {
            return true
        }
        let path = bundleURL.standardizedFileURL.path
        if path.hasPrefix("/nix/store/")
            || path.contains("/Caskroom/")
            || path.contains("/Cellar/") {
            return true
        }
        return false
    }

    /// True only when running from `/Applications/` or `~/Applications/` and NOT App Translocated.
    public static func isInApplicationsFolder(bundleURL: URL = Bundle.main.bundleURL) -> Bool {
        if ProcessInfo.processInfo.environment["OPENSCREEN_UPDATE_ALLOW_ANY_PATH"] == "1" {
            return true
        }
        let path = bundleURL.standardizedFileURL.path
        if path.contains("/AppTranslocation/") {
            return false
        }
        if path.hasPrefix("/Applications/") && path.hasSuffix(".app") {
            return true
        }
        let userApps = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Applications", isDirectory: true).path + "/"
        return path.hasPrefix(userApps) && path.hasSuffix(".app")
    }

    public static func updaterCacheDir() -> URL {
        if let override = ProcessInfo.processInfo.environment["OPENSCREEN_UPDATER_CACHE_DIR"],
           !override.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return URL(fileURLWithPath: override, isDirectory: true)
        }
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        return caches.appendingPathComponent("openscreen-updater", isDirectory: true)
    }

    public static func sha256Hex(ofFile url: URL) throws -> String {
        let fh = try FileHandle(forReadingFrom: url)
        defer { try? fh.close() }
        var hasher = SHA256()
        while true {
            let chunk = try fh.read(upToCount: 64 * 1024) ?? Data()
            if chunk.isEmpty { break }
            hasher.update(data: chunk)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    public static func normalizeSha256(_ raw: String) throws -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "sha256:", with: "")
        guard trimmed.count == 64, trimmed.allSatisfy({ $0.isHexDigit }) else {
            throw NSError(domain: "OpenScreenUpdate", code: 2, userInfo: [
                NSLocalizedDescriptionKey: "Invalid SHA-256 digest in update manifest"
            ])
        }
        return trimmed
    }

    public static func parseFeed(
        currentVersion: String,
        data: Data,
        targetKey: String = currentArchTargetKey
    ) throws -> (result: NativeUpdateCheckResult, target: UpdateTargetAssetDTO?, manifestAssetURL: String?) {
        let root = try JSONSerialization.jsonObject(with: data)
        let obj: [String: Any]
        let payloadData: Data
        if let dict = root as? [String: Any] {
            obj = dict
            payloadData = data
        } else if let list = root as? [[String: Any]] {
            let published = list.filter { ($0["draft"] as? Bool) != true }
            let withManifest = published.first { entry in
                guard let assets = entry["assets"] as? [[String: Any]] else { return false }
                return assets.contains { ($0["name"] as? String) == v3ManifestFilename }
            }
            guard let picked = withManifest ?? published.first else {
                throw NSError(domain: "OpenScreenUpdate", code: 2, userInfo: [
                    NSLocalizedDescriptionKey: "Release list contains no published release"
                ])
            }
            obj = picked
            payloadData = try JSONSerialization.data(withJSONObject: picked)
        } else {
            throw NSError(domain: "OpenScreenUpdate", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "Invalid JSON in update feed"
            ])
        }

        // Case 1: Unified V3 manifest (`latest-v3.json`) directly served.
        if let rawVer = (obj["version"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawVer.isEmpty,
           let targets = obj["targets"] as? [String: Any] {
            let cur = currentVersion.trimmingCharacters(in: CharacterSet(charactersIn: "vV "))
            let latest = rawVer.trimmingCharacters(in: CharacterSet(charactersIn: "vV "))
            let releaseURL = (obj["releaseUrl"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
            let resolvedURL = (releaseURL?.isEmpty == false) ? releaseURL! : defaultReleasePage
            var matchedTarget: UpdateTargetAssetDTO?
            if let entry = targets[targetKey] as? [String: Any],
               let url = entry["url"] as? String,
               let sha = entry["sha256"] as? String {
                let sz = (entry["size"] as? NSNumber)?.uint64Value
                let fname = entry["fileName"] as? String
                matchedTarget = UpdateTargetAssetDTO(url: url, sha256: sha, size: sz, fileName: fname)
            }
            let res = NativeUpdateCheckResult(
                currentVersion: cur,
                latestVersion: latest,
                updateAvailable: NativeUpdateChecker.compareSemver(cur, latest) == .orderedAscending,
                releaseURL: resolvedURL
            )
            return (res, matchedTarget, nil)
        }

        // Case 2: GitHub Releases API JSON (`tag_name`, `html_url`, `assets[]`).
        let res = try NativeUpdateChecker.parseReleasePayload(currentVersion: currentVersion, data: payloadData)
        var manifestURL: String?
        if let assets = obj["assets"] as? [[String: Any]] {
            for asset in assets {
                if (asset["name"] as? String) == v3ManifestFilename,
                   let dl = asset["browser_download_url"] as? String,
                   !dl.isEmpty {
                    manifestURL = dl
                    break
                }
            }
        }
        return (res, nil, manifestURL)
    }

    public func startBackgroundScheduler() {
        guard backgroundTask == nil else { return }
        if Self.isManagedChannel { return }
        let env = ProcessInfo.processInfo.environment
        if env["OPENSCREEN_DISABLE_BACKGROUND_UPDATES"] == "1" { return }
        let hasOverrideURL = env["OPENSCREEN_UPDATE_URL"]?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        guard Self.isPackagedApp || hasOverrideURL else { return }

        let firstMs = env["OPENSCREEN_UPDATE_FIRST_CHECK_MS"].flatMap(UInt64.init) ?? Self.defaultFirstCheckMs
        backgroundTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: firstMs * 1_000_000)
            while !Task.isCancelled {
                if let self {
                    _ = await self.checkAndPrepare(silent: true)
                }
                try? await Task.sleep(nanoseconds: Self.intervalMs * 1_000_000)
            }
        }
    }

    public static func alertKind(
        for outcome: ManualUpdateCheckOutcome,
        isInApplicationsFolder: Bool? = nil
    ) -> ManualUpdateAlertKind {
        let inApplications = isInApplicationsFolder ?? Self.isInApplicationsFolder()
        switch outcome {
        case .updateAvailable(let prepared):
            if prepared.state == .ready && inApplications {
                return .updateReady(prepared)
            }
            return .updateReleasePage(prepared)
        case .upToDate:
            return .upToDate
        case .failed(let message):
            return .error(message)
        case .alreadyChecking:
            return .none
        }
    }

    public func checkAndPrepareOutcome(
        endpointOverride: String? = nil,
        fetcher: ((URL, TimeInterval) async throws -> Data)? = nil
    ) async -> ManualUpdateCheckOutcome {
        guard !isChecking else { return .alreadyChecking }
        isChecking = true
        let outcome = await runCheckAndPrepareOutcome(endpointOverride: endpointOverride, fetcher: fetcher)
        isChecking = false
        let waiters = inFlightCheckContinuations
        inFlightCheckContinuations.removeAll()
        for waiter in waiters {
            waiter.resume(returning: outcome)
        }
        return outcome
    }

    internal func checkOrJoinInFlightOutcome(
        endpointOverride: String? = nil,
        fetcher: ((URL, TimeInterval) async throws -> Data)? = nil
    ) async -> ManualUpdateCheckOutcome {
        if isChecking {
            return await withCheckedContinuation { continuation in
                inFlightCheckContinuations.append(continuation)
            }
        }
        return await checkAndPrepareOutcome(endpointOverride: endpointOverride, fetcher: fetcher)
    }

    private func runCheckAndPrepareOutcome(
        endpointOverride: String? = nil,
        fetcher: ((URL, TimeInterval) async throws -> Data)? = nil
    ) async -> ManualUpdateCheckOutcome {
        lastCheckFailed = false
        lastCheckError = nil

        let envEndpoint = ProcessInfo.processInfo.environment["OPENSCREEN_UPDATE_URL"]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let defaultEndpoint = AppVersion.current.contains("-")
            ? Self.defaultReleasesListEndpoint
            : Self.defaultApiEndpoint
        let rawEndpoint = endpointOverride?.trimmingCharacters(in: .whitespacesAndNewlines)
        let endpoint: String
        if let rawEndpoint, !rawEndpoint.isEmpty {
            endpoint = rawEndpoint
        } else if let envEndpoint, !envEndpoint.isEmpty {
            endpoint = envEndpoint
        } else {
            endpoint = defaultEndpoint
        }
        guard let url = URL(string: endpoint) else {
            let message = "Invalid update endpoint URL"
            lastCheckFailed = true
            lastCheckError = message
            return .failed(message)
        }

        let loadData: (URL, TimeInterval) async throws -> Data = { targetURL, timeout in
            if let fetcher {
                return try await fetcher(targetURL, timeout)
            }
            return try await self.fetchData(url: targetURL, timeout: timeout)
        }

        do {
            let data = try await loadData(url, 12)
            var parsed = try Self.parseFeed(currentVersion: AppVersion.current, data: data)
            // Always fetch an attached `latest-v3.json` even on low-SemVer `0.0.0-native.*` tags.
            if parsed.target == nil, let mURLStr = parsed.manifestAssetURL, let mURL = URL(string: mURLStr) {
                if let mData = try? await loadData(mURL, 12),
                   let mParsed = try? Self.parseFeed(currentVersion: AppVersion.current, data: mData) {
                    parsed = (
                        NativeUpdateCheckResult(
                            currentVersion: mParsed.result.currentVersion,
                            latestVersion: mParsed.result.latestVersion,
                            updateAvailable: mParsed.result.updateAvailable,
                            releaseURL: mParsed.result.releaseURL == Self.defaultReleasePage
                                ? parsed.result.releaseURL
                                : mParsed.result.releaseURL
                        ),
                        mParsed.target,
                        nil
                    )
                }
            }

            guard parsed.result.updateAvailable else {
                preparedUpdate = nil
                return .upToDate
            }

            if Self.isPackagedApp, let target = parsed.target {
                do {
                    let staged = try await stageVerifiedZip(version: parsed.result.latestVersion, target: target)
                    let ready = PreparedNativeUpdate(
                        state: .ready,
                        currentVersion: parsed.result.currentVersion,
                        version: parsed.result.latestVersion,
                        releaseURL: parsed.result.releaseURL,
                        stagedZipPath: staged,
                        expectedSha256: target.sha256,
                        downloadError: nil
                    )
                    preparedUpdate = ready
                    return .updateAvailable(ready)
                } catch {
                    let fallback = PreparedNativeUpdate(
                        state: .available,
                        currentVersion: parsed.result.currentVersion,
                        version: parsed.result.latestVersion,
                        releaseURL: parsed.result.releaseURL,
                        stagedZipPath: nil,
                        expectedSha256: nil,
                        downloadError: error.localizedDescription
                    )
                    preparedUpdate = fallback
                    return .updateAvailable(fallback)
                }
            }

            let available = PreparedNativeUpdate(
                state: .available,
                currentVersion: parsed.result.currentVersion,
                version: parsed.result.latestVersion,
                releaseURL: parsed.result.releaseURL,
                stagedZipPath: nil,
                expectedSha256: nil,
                downloadError: nil
            )
            preparedUpdate = available
            return .updateAvailable(available)
        } catch {
            let message = error.localizedDescription
            lastCheckFailed = true
            lastCheckError = message
            return .failed(message)
        }
    }

    public func checkAndPrepare(silent: Bool) async -> PreparedNativeUpdate? {
        let outcome = await checkAndPrepareOutcome()
        switch outcome {
        case .updateAvailable(let prepared):
            return prepared
        case .upToDate:
            return nil
        case .alreadyChecking:
            return preparedUpdate
        case .failed(let message):
            if !silent {
                presentCheckErrorAlert(message: message, i18n: .shared)
            }
            return nil
        }
    }

    private func presentCheckErrorAlert(message: String, i18n: LocalizationManager) {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = i18n.pick(
            en: "Could not check for updates",
            fr: "Impossible de vérifier les mises à jour",
            fa: "بررسی به‌روزرسانی‌ها ممکن نشد"
        )
        alert.informativeText = message
        alert.addButton(withTitle: "OK")
        NSApp.activate(ignoringOtherApps: true)
        alert.runModal()
    }

    internal func makeManualCheckingPanel(i18n: LocalizationManager = .shared) -> NSPanel {
        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 340, height: 108),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        panel.title = i18n.pick(
            en: "Check for Updates",
            fr: "Rechercher des mises à jour",
            fa: "بررسی به‌روزرسانی‌ها"
        )
        panel.level = .floating
        panel.isReleasedWhenClosed = false
        panel.hidesOnDeactivate = false
        panel.allowsToolTipsWhenApplicationIsInactive = true

        let spinner = NSProgressIndicator()
        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.startAnimation(nil)
        spinner.translatesAutoresizingMaskIntoConstraints = false

        let headline = NSTextField(labelWithString: i18n.pick(
            en: "Checking for updates…",
            fr: "Recherche de mises à jour…",
            fa: "در حال بررسی به‌روزرسانی…"
        ))
        headline.font = .systemFont(ofSize: 13, weight: .semibold)
        headline.lineBreakMode = .byWordWrapping

        let detail = NSTextField(labelWithString: i18n.pick(
            en: "Current version: v\(AppVersion.current)",
            fr: "Version actuelle : v\(AppVersion.current)",
            fa: "نسخهٔ فعلی: v\(AppVersion.current)"
        ))
        detail.font = .systemFont(ofSize: 11)
        detail.textColor = .secondaryLabelColor

        let textStack = NSStackView(views: [headline, detail])
        textStack.orientation = .vertical
        textStack.alignment = .leading
        textStack.spacing = 4

        let row = NSStackView(views: [spinner, textStack])
        row.orientation = .horizontal
        row.alignment = .centerY
        row.spacing = 12
        row.translatesAutoresizingMaskIntoConstraints = false

        let contentView = NSView(frame: panel.contentLayoutRect)
        contentView.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 20),
            row.trailingAnchor.constraint(lessThanOrEqualTo: contentView.trailingAnchor, constant: -20),
            row.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
        ])
        panel.contentView = contentView
        panel.center()
        return panel
    }

    public func checkManuallyAndPresent(i18n: LocalizationManager = .shared) {
        if let existing = checkingPanel {
            NSApp.activate(ignoringOtherApps: true)
            existing.makeKeyAndOrderFront(nil)
            return
        }
        let panel = makeManualCheckingPanel(i18n: i18n)
        checkingPanel = panel
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)

        Task { @MainActor in
            let outcome = await checkOrJoinInFlightOutcome()
            if self.checkingPanel === panel {
                panel.orderOut(nil)
                self.checkingPanel = nil
            }
            await presentManualCheckOutcome(outcome, i18n: i18n)
        }
    }

    private func presentManualCheckOutcome(_ outcome: ManualUpdateCheckOutcome, i18n: LocalizationManager) async {
        switch Self.alertKind(for: outcome) {
        case .updateReady(let prepared):
            let alert = NSAlert()
            alert.alertStyle = .informational
            alert.messageText = i18n.pick(
                en: "Update available: v\(prepared.version)",
                fr: "Mise à jour disponible : v\(prepared.version)",
                fa: "به‌روزرسانی جدید موجود است: v\(prepared.version)"
            )
            alert.informativeText = i18n.pick(
                en: "v\(prepared.version) is downloaded and verified (current: v\(prepared.currentVersion)). Restart to install now?",
                fr: "v\(prepared.version) est téléchargée et vérifiée (actuelle : v\(prepared.currentVersion)). Redémarrer pour l'installer ?",
                fa: "نسخهٔ v\(prepared.version) دانلود و تأیید شده است (نسخهٔ فعلی: v\(prepared.currentVersion)). برای نصب اکنون راه‌اندازی دوباره شود؟"
            )
            alert.addButton(withTitle: i18n.pick(en: "Install & Restart", fr: "Installer et redémarrer", fa: "نصب و راه‌اندازی دوباره"))
            alert.addButton(withTitle: i18n.pick(en: "Later", fr: "Plus tard", fa: "بعداً"))
            NSApp.activate(ignoringOtherApps: true)
            if alert.runModal() == .alertFirstButtonReturn {
                await installPreparedUpdate(skipConfirmation: true, i18n: i18n)
            }
        case .updateReleasePage(let prepared):
            let alert = NSAlert()
            alert.alertStyle = .informational
            alert.messageText = i18n.pick(
                en: "Update available: v\(prepared.version)",
                fr: "Mise à jour disponible : v\(prepared.version)",
                fa: "به‌روزرسانی جدید موجود است: v\(prepared.version)"
            )
            alert.informativeText = i18n.pick(
                en: "You are currently running v\(prepared.currentVersion).",
                fr: "Vous utilisez actuellement la version v\(prepared.currentVersion).",
                fa: "هم‌اکنون از نسخهٔ v\(prepared.currentVersion) استفاده می‌کنید."
            )
            alert.addButton(withTitle: i18n.pick(en: "Open Release Page", fr: "Télécharger", fa: "باز کردن صفحهٔ انتشار"))
            alert.addButton(withTitle: i18n.pick(en: "Later", fr: "Plus tard", fa: "بعداً"))
            NSApp.activate(ignoringOtherApps: true)
            if alert.runModal() == .alertFirstButtonReturn, let dl = URL(string: prepared.releaseURL) {
                NSWorkspace.shared.open(dl)
            }
        case .upToDate:
            let alert = NSAlert()
            alert.alertStyle = .informational
            alert.messageText = i18n.pick(en: "You are up to date", fr: "OpenScreen est à jour", fa: "OpenScreen به‌روز است")
            alert.informativeText = i18n.pick(
                en: "Current version: v\(AppVersion.current).",
                fr: "Version actuelle : v\(AppVersion.current).",
                fa: "نسخهٔ فعلی: v\(AppVersion.current)."
            )
            alert.addButton(withTitle: "OK")
            NSApp.activate(ignoringOtherApps: true)
            alert.runModal()
        case .error(let message):
            presentCheckErrorAlert(message: message, i18n: i18n)
        case .none:
            break
        }
    }

    /// Click-only install handoff: NEVER invoked during application termination.
    public func installPreparedUpdate(skipConfirmation: Bool = false, i18n: LocalizationManager = .shared) async {
        guard !isInstalling else { return }
        guard let prepared = preparedUpdate else { return }
        if NativeScreenCaptureManager.shared.isRecording || NativeScreenCaptureManager.shared.isSaving {
            return
        }

        let isFr = i18n.currentLocale.hasPrefix("fr")

        // App Translocation / non-/Applications protection matching v2.5.0 `auto-updater.ts`.
        guard prepared.state == .ready,
              let stagedZip = prepared.stagedZipPath,
              let expectedSha = prepared.expectedSha256,
              Self.isInApplicationsFolder() else {
            if let url = URL(string: prepared.releaseURL) {
                NSWorkspace.shared.open(url)
            }
            return
        }

        let skipEnv = ProcessInfo.processInfo.environment["OPENSCREEN_UPDATE_SKIP_CONFIRM"] == "1"
        if !skipConfirmation && !skipEnv {
            let confirm = NSAlert()
            confirm.alertStyle = .informational
            confirm.messageText = isFr
                ? "Installer OpenScreen v\(prepared.version) ?"
                : "Install OpenScreen v\(prepared.version)?"
            confirm.informativeText = isFr
                ? "OpenScreen va redémarrer pour appliquer la mise à jour. Vos projets et enregistrements sont conservés."
                : "OpenScreen will restart to apply the update. Your projects and recordings are preserved."
            confirm.addButton(withTitle: i18n.pick(en: "Restart & Install", fr: "Redémarrer et installer", fa: "راه‌اندازی دوباره و نصب"))
            confirm.addButton(withTitle: i18n.pick(en: "Later", fr: "Plus tard", fa: "بعداً"))
            NSApp.activate(ignoringOtherApps: true)
            guard confirm.runModal() == .alertFirstButtonReturn else { return }
        }

        isInstalling = true
        defer { isInstalling = false }

        do {
            try verifyStagedZipAndSwap(
                stagedZip: stagedZip,
                expectedSha256: expectedSha,
                targetBundleURL: Bundle.main.bundleURL
            )
            AppServicesStore.shared.stopMcpServer()
            NSApp.terminate(nil)
        } catch {
            let alert = NSAlert()
            alert.alertStyle = .warning
            alert.messageText = isFr
                ? "Échec de l'installation automatique"
                : "Automatic update failed"
            alert.informativeText = "\(error.localizedDescription)\n\n" + (isFr
                ? "Ouverture de la page de téléchargement…"
                : "Opening the GitHub release page instead.")
            alert.addButton(withTitle: "OK")
            NSApp.activate(ignoringOtherApps: true)
            alert.runModal()
            if let url = URL(string: prepared.releaseURL) {
                NSWorkspace.shared.open(url)
            }
        }
    }

    private func fetchData(url: URL, timeout: TimeInterval) async throws -> Data {
        var req = URLRequest(url: url, timeoutInterval: timeout)
        req.setValue("application/vnd.github+json, application/json", forHTTPHeaderField: "Accept")
        req.setValue("OpenScreen-Native/\(AppVersion.current)", forHTTPHeaderField: "User-Agent")
        let (data, resp) = try await URLSession.shared.data(for: req)
        if let http = resp as? HTTPURLResponse, !(200...299).contains(http.statusCode) {
            throw NSError(domain: "OpenScreenUpdate", code: http.statusCode, userInfo: [
                NSLocalizedDescriptionKey: "HTTP \(http.statusCode)"
            ])
        }
        return data
    }

    private func stageVerifiedZip(version: String, target: UpdateTargetAssetDTO) async throws -> URL {
        let expected = try Self.normalizeSha256(target.sha256)
        guard let dlURL = URL(string: target.url) else {
            throw NSError(domain: "OpenScreenUpdate", code: 3, userInfo: [
                NSLocalizedDescriptionKey: "Invalid update download URL"
            ])
        }
        let safeVer = version.map { ($0.isASCII && ($0.isLetter || $0.isNumber || $0 == "." || $0 == "-" || $0 == "_")) ? $0 : "_" }
        let verDir = Self.updaterCacheDir().appendingPathComponent(String(safeVer), isDirectory: true)
        try FileManager.default.createDirectory(at: verDir, withIntermediateDirectories: true)

        let rawName = target.fileName ?? dlURL.lastPathComponent
        let cleanName = rawName.isEmpty ? "OpenScreen-update.zip" : rawName
        let finalURL = verDir.appendingPathComponent(cleanName)

        if FileManager.default.fileExists(atPath: finalURL.path),
           let existingHash = try? Self.sha256Hex(ofFile: finalURL),
           existingHash == expected {
            if let wantSize = target.size {
                let attrs = try? FileManager.default.attributesOfItem(atPath: finalURL.path)
                if (attrs?[.size] as? UInt64) == wantSize {
                    return finalURL
                }
            } else {
                return finalURL
            }
        }

        var req = URLRequest(url: dlURL, timeoutInterval: 300)
        req.setValue("OpenScreen-Native/\(AppVersion.current)", forHTTPHeaderField: "User-Agent")
        let (tmpURL, resp) = try await URLSession.shared.download(for: req)
        defer { try? FileManager.default.removeItem(at: tmpURL) }
        if let http = resp as? HTTPURLResponse, !(200...299).contains(http.statusCode) {
            throw NSError(domain: "OpenScreenUpdate", code: http.statusCode, userInfo: [
                NSLocalizedDescriptionKey: "Update download HTTP \(http.statusCode)"
            ])
        }
        if let wantSize = target.size {
            let attrs = try FileManager.default.attributesOfItem(atPath: tmpURL.path)
            let gotSize = (attrs[.size] as? NSNumber)?.uint64Value ?? 0
            if gotSize != wantSize {
                throw NSError(domain: "OpenScreenUpdate", code: 4, userInfo: [
                    NSLocalizedDescriptionKey: "Update size mismatch: expected \(wantSize), got \(gotSize)"
                ])
            }
        }
        let actualHash = try Self.sha256Hex(ofFile: tmpURL)
        guard actualHash == expected else {
            throw NSError(domain: "OpenScreenUpdate", code: 5, userInfo: [
                NSLocalizedDescriptionKey: "Update SHA-256 mismatch"
            ])
        }
        if FileManager.default.fileExists(atPath: finalURL.path) {
            try FileManager.default.removeItem(at: finalURL)
        }
        try FileManager.default.moveItem(at: tmpURL, to: finalURL)
        return finalURL
    }

    private func verifyStagedZipAndSwap(stagedZip: URL, expectedSha256: String, targetBundleURL: URL) throws {
        let expected = try Self.normalizeSha256(expectedSha256)
        let actual = try Self.sha256Hex(ofFile: stagedZip)
        guard actual == expected else {
            throw NSError(domain: "OpenScreenUpdate", code: 5, userInfo: [
                NSLocalizedDescriptionKey: "Staged update SHA-256 verification failed"
            ])
        }

        let stagingRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("openscreen-update-stage-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: stagingRoot, withIntermediateDirectories: true)

        // Extract preserving macOS resource forks & symlinks.
        let ditto = Process()
        ditto.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        ditto.arguments = ["-x", "-k", stagedZip.path, stagingRoot.path]
        try ditto.run()
        ditto.waitUntilExit()
        guard ditto.terminationStatus == 0 else {
            try? FileManager.default.removeItem(at: stagingRoot)
            throw NSError(domain: "OpenScreenUpdate", code: 6, userInfo: [
                NSLocalizedDescriptionKey: "Failed to unpack update archive"
            ])
        }

        let items = try FileManager.default.contentsOfDirectory(at: stagingRoot, includingPropertiesForKeys: nil)
        guard let newApp = items.first(where: { $0.pathExtension == "app" }) else {
            try? FileManager.default.removeItem(at: stagingRoot)
            throw NSError(domain: "OpenScreenUpdate", code: 7, userInfo: [
                NSLocalizedDescriptionKey: "Update archive did not contain an .app bundle"
            ])
        }

        // Verify code signature & Team ID parity against running bundle.
        try Self.verifyCodeSignatureCompatibility(currentApp: targetBundleURL, candidateApp: newApp)

        // Spawn a detached swap helper that waits for our PID to exit, atomically swaps
        // the .app bundle (rolling back on error), clears quarantine, and relaunches.
        let pid = ProcessInfo.processInfo.processIdentifier
        let helperScript = """
        #!/bin/sh
        set -eu
        PID="$1"
        TARGET="$2"
        NEW_APP="$3"
        STAGE_ROOT="$4"
        BACKUP="${TARGET}.openscreen-backup.${PID}"
        i=0
        while kill -0 "$PID" 2>/dev/null && [ "$i" -lt 120 ]; do
          sleep 0.25
          i=$((i + 1))
        done
        rm -rf "$BACKUP"
        mv "$TARGET" "$BACKUP"
        if mv "$NEW_APP" "$TARGET"; then
          rm -rf "$BACKUP" "$STAGE_ROOT"
          /usr/bin/xattr -dr com.apple.quarantine "$TARGET" 2>/dev/null || true
          /usr/bin/open -n "$TARGET"
        else
          mv "$BACKUP" "$TARGET" || true
          rm -rf "$STAGE_ROOT"
          exit 1
        fi
        """
        let scriptURL = stagingRoot.appendingPathComponent("apply-update.sh")
        try helperScript.write(to: scriptURL, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: scriptURL.path)

        let launcher = Process()
        launcher.executableURL = URL(fileURLWithPath: "/bin/sh")
        launcher.arguments = [scriptURL.path, "\(pid)", targetBundleURL.path, newApp.path, stagingRoot.path]
        launcher.standardInput = FileHandle.nullDevice
        launcher.standardOutput = FileHandle.nullDevice
        launcher.standardError = FileHandle.nullDevice
        try launcher.run()
    }

    public static func verifyCodeSignatureCompatibility(currentApp: URL, candidateApp: URL) throws {
        func runCodesign(_ args: [String]) -> (status: Int32, stderr: String) {
            let p = Process()
            p.executableURL = URL(fileURLWithPath: "/usr/bin/codesign")
            p.arguments = args
            let errPipe = Pipe()
            p.standardOutput = Pipe()
            p.standardError = errPipe
            do {
                try p.run()
                p.waitUntilExit()
                let data = errPipe.fileHandleForReading.readDataToEndOfFile()
                return (p.terminationStatus, String(data: data, encoding: .utf8) ?? "")
            } catch {
                return (1, error.localizedDescription)
            }
        }

        let verify = runCodesign(["--verify", "--deep", "--strict", candidateApp.path])
        guard verify.status == 0 else {
            throw NSError(domain: "OpenScreenUpdate", code: 8, userInfo: [
                NSLocalizedDescriptionKey: "Update code signature verification failed: \(verify.stderr)"
            ])
        }

        func extractField(_ prefix: String, from output: String) -> String? {
            output.split(separator: "\n")
                .first { $0.hasPrefix(prefix) }
                .map { String($0.dropFirst(prefix.count)).trimmingCharacters(in: .whitespacesAndNewlines) }
        }

        let curInfo = runCodesign(["-dv", currentApp.path]).stderr
        let newInfo = runCodesign(["-dv", candidateApp.path]).stderr
        let curTeam = extractField("TeamIdentifier=", from: curInfo)
        let newTeam = extractField("TeamIdentifier=", from: newInfo)
        let curId = extractField("Identifier=", from: curInfo)
        let newId = extractField("Identifier=", from: newInfo)

        if let curId, let newId, curId != newId {
            throw NSError(domain: "OpenScreenUpdate", code: 9, userInfo: [
                NSLocalizedDescriptionKey: "Bundle identifier mismatch (\(newId) != \(curId))"
            ])
        }

        let allowAdhoc = ProcessInfo.processInfo.environment["OPENSCREEN_UPDATE_ALLOW_ADHOC"] == "1"
        if !allowAdhoc {
            guard let newTeam, newTeam != "not set" else {
                throw NSError(domain: "OpenScreenUpdate", code: 10, userInfo: [
                    NSLocalizedDescriptionKey: "Refusing unsigned/ad-hoc update package"
                ])
            }
            if let curTeam, curTeam != "not set", curTeam != newTeam {
                throw NSError(domain: "OpenScreenUpdate", code: 11, userInfo: [
                    NSLocalizedDescriptionKey: "Signing Team ID mismatch (\(newTeam) != \(curTeam))"
                ])
            }
        }
    }
}
