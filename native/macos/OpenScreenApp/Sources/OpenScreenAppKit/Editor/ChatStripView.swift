import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// Docked Left ACP Chat Panel & OpenDesign-style ACP Harness Setup Wizard (`392px` width).
/// Connects strictly to Rust `OpenScreenAcpRuntime` (`os_app_acp_*`) wired to Live MCP
/// (`AppDocumentController.applyAgentDocumentJSON` + `Cmd+Z`).
public struct ChatStripView: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    public var panelWidth: CGFloat?
    public var onOpenAcpSettings: () -> Void
    public var onOpenVoiceSettings: () -> Void

    @State private var draftPrompt: String = ""
    @State private var showWizardOverride: Bool = false
    @State private var showHistoryPopover: Bool = false
    @State private var sessionPendingDelete: ChatSessionRecordDTO?
    @State private var turnPendingRewind: AcpChatTurn?
    @State private var copiedTag: String?
    @State private var customCommandDraft: String = ""
    @State private var customArgsDraft: String = ""
    @State private var showRegistrySection: Bool = false
    @State private var registryFilter: String = ""

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        panelWidth: CGFloat? = nil,
        onOpenAcpSettings: @escaping () -> Void,
        onOpenVoiceSettings: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self.panelWidth = panelWidth
        self.onOpenAcpSettings = onOpenAcpSettings
        self.onOpenVoiceSettings = onOpenVoiceSettings
    }

    private var showingWizard: Bool {
        !services.acpIsConnected || showWizardOverride
    }

    private func copyText(_ text: String, tag: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        copiedTag = tag
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            if copiedTag == tag {
                copiedTag = nil
            }
        }
    }

    public var body: some View {
        let p = services.palette
        VStack(spacing: 0) {
            if showingWizard {
                wizardHeader(palette: p)
                Divider().overlay(p.borderSoft)
                ScrollView(showsIndicators: true) {
                    wizardContent(palette: p)
                        .padding(14)
                }
            } else {
                activeChatHeader(palette: p)
                Divider().overlay(p.borderSoft)
                activeChatBody(palette: p)
                Divider().overlay(p.borderSoft)
                composerFooter(palette: p)
            }
        }
        .frame(width: panelWidth ?? p.chatW)
        .background(p.bg)
        .osDefaultCursor()
        .onAppear {
            customCommandDraft = services.acpConfig.customCommand ?? ""
            customArgsDraft = AcpWizardHelper.formatCustomArgs(services.acpConfig.customArgs)
            if services.acpDetection == nil {
                services.refreshAcpDetection()
            }
        }
        .onChange(of: services.acpIsConnected) { connected in
            if connected {
                showWizardOverride = false
            }
        }
        .onChange(of: services.acpConfig) { cfg in
            let nextCmd = cfg.customCommand ?? ""
            let nextArgs = AcpWizardHelper.formatCustomArgs(cfg.customArgs)
            if customCommandDraft != nextCmd { customCommandDraft = nextCmd }
            if customArgsDraft != nextArgs { customArgsDraft = nextArgs }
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
                services.deleteAcpSession(id: sess.id)
            }
        }
        .alert(
            i18n.string("editor.chat.rewindConfirmTitle"),
            isPresented: Binding(
                get: { turnPendingRewind != nil },
                set: { if !$0 { turnPendingRewind = nil } }
            ),
            presenting: turnPendingRewind
        ) { turn in
            Button(i18n.string("settings.cancel"), role: .cancel) {}
            Button(i18n.string("editor.chat.rewindConfirm"), role: .destructive) {
                services.rewindAcpChat(toTurnId: turn.id, controller: controller)
            }
        } message: { _ in
            Text(i18n.string("editor.chat.rewindConfirmBody"))
        }
    }

    // MARK: - Mode A: OpenDesign-style ACP Harness Setup Wizard

    private func wizardHeader(palette p: ResolvedThemePalette) -> some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 1) {
                Text(i18n.string("acp.wizard.title"))
                    .font(.system(size: 13.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .lineLimit(1)
                Text(services.acpIsConnected
                     ? (services.acpChat.activeAgentName ?? services.acpConfig.harnessId ?? i18n.string("acp.wizard.connected"))
                     : i18n.string("acp.wizard.notConnected"))
                    .font(.system(size: 10.5))
                    .foregroundStyle(services.acpIsConnected ? p.brand : p.muted)
                    .lineLimit(1)
            }

            Spacer(minLength: 4)

            if services.acpIsConnected {
                Button {
                    showWizardOverride = false
                } label: {
                    Text(i18n.string("acp.wizard.backToChat"))
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(p.brand)
                        .padding(.horizontal, 8)
                        .frame(height: 26)
                        .background(p.accentSoft, in: Capsule())
                        .overlay(Capsule().stroke(p.accentBorder, lineWidth: 0.8))
                }
                .buttonStyle(.osPlain)
            }

            Button {
                services.refreshAcpDetection()
            } label: {
                LucideIconView("rotate-ccw", size: 13.5, strokeWidth: 2.0, fallback: "arrow.clockwise")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("acp.wizard.checkAgain"))

            Button(action: onOpenAcpSettings) {
                LucideIconView("settings", size: 14.5, strokeWidth: 2.0, fallback: "gearshape")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("menu.aiSettings"))
        }
        .padding(.horizontal, 12)
        .frame(height: 47)
    }

    private func wizardContent(palette p: ResolvedThemePalette) -> some View {
        let _ = services.credentialsRevision
        let detection = services.acpDetection
        let harnesses = detection?.harnesses ?? []
        let isSandboxed = detection?.sandboxKind.blocksHostHarnesses == true
        let hasFal = services.hasFalApiKey

        return VStack(alignment: .leading, spacing: 12) {
            Text(i18n.string("acp.wizard.subtitle"))
                .font(.system(size: 11.5))
                .foregroundStyle(p.muted)
                .fixedSize(horizontal: false, vertical: true)

            if isSandboxed {
                sandboxBanner(palette: p)
            }

            if let err = services.acpConnectionError, !err.isEmpty {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: 12))
                        .foregroundStyle(p.danger)
                        .padding(.top, 1)
                    Text(err)
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.danger)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 0)
                }
                .padding(10)
                .background(p.dangerSoft, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.danger.opacity(0.45), lineWidth: 1))
            }

            if let banner = services.acpChat.authBanner {
                authOrQuotaBannerView(banner, palette: p, showWizardButton: false)
            }

            if let openCode = harnesses.first(where: { $0.id == "opencode" }) {
                openCodeFeaturedCard(openCode, hasFalKey: hasFal, palette: p)
            }

            ForEach(harnesses.filter { $0.id != "opencode" && $0.id != "custom" }) { entry in
                standardHarnessCard(entry, palette: p)
            }

            if let customEntry = harnesses.first(where: { $0.id == "custom" }) {
                customHarnessCard(customEntry, palette: p)
            }

            acpRegistrySection(palette: p)

            HStack(spacing: 8) {
                Button {
                    services.refreshAcpDetection()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("rotate-ccw", size: 12, strokeWidth: 2.0, fallback: "arrow.clockwise")
                        Text(i18n.string("acp.wizard.checkAgain"))
                            .font(.system(size: 12, weight: .medium))
                    }
                    .foregroundStyle(p.fg2)
                    .frame(maxWidth: .infinity, minHeight: 32)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 9))
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
            }
            .padding(.top, 2)
        }
    }

    private func sandboxBanner(palette p: ResolvedThemePalette) -> some View {
        let snippet = AcpWizardHelper.mcpHttpConfigSnippet(
            url: services.mcpStatus.url,
            token: services.mcpStatus.token
        )
        let isCopied = copiedTag == "sandbox-mcp"
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "lock.shield.fill")
                    .font(.system(size: 12.5))
                    .foregroundStyle(p.warn)
                Text(i18n.string("acp.wizard.sandboxTitle"))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                Text(i18n.string("acp.wizard.badge.sandbox"))
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(p.warn)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(p.warnSoft, in: Capsule())
            }
            Text(i18n.string("acp.wizard.sandboxBody"))
                .font(.system(size: 11.2))
                .foregroundStyle(p.fg2)
                .fixedSize(horizontal: false, vertical: true)
            Button {
                copyText(snippet, tag: "sandbox-mcp")
            } label: {
                HStack(spacing: 5) {
                    Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                        .font(.system(size: 11))
                    Text(isCopied ? i18n.string("acp.wizard.copied") : i18n.string("acp.wizard.copyMcpSnippet"))
                        .font(.system(size: 11.5, weight: .semibold))
                }
                .foregroundStyle(p.fgEmphasis)
                .padding(.horizontal, 10)
                .frame(height: 28)
                .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
            }
            .buttonStyle(.osPlain)
        }
        .padding(11)
        .background(p.warnSoft, in: RoundedRectangle(cornerRadius: 11))
        .overlay(RoundedRectangle(cornerRadius: 11).stroke(p.warn.opacity(0.45), lineWidth: 1))
    }

    private func openCodeFeaturedCard(
        _ entry: AcpHarnessEntryDTO,
        hasFalKey: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        let badge = AcpWizardHelper.badgeKind(for: entry)
        let isActiveConnected = services.acpIsConnected && services.acpConfig.harnessId == "opencode"
        let canConnectNow = AcpWizardHelper.canConnect(
            entry: entry,
            config: services.acpConfig,
            hasFalKey: hasFalKey
        )
        let falMissingHint = AcpWizardHelper.shouldShowFalKeyMissingHint(
            useFalWithOpencode: services.acpConfig.useFalWithOpencode,
            hasFalKey: hasFalKey
        )

        return VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(entry.label)
                            .font(.system(size: 13.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(i18n.string("acp.wizard.zeroNode"))
                            .font(.system(size: 9.5, weight: .semibold))
                            .foregroundStyle(p.brand)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(p.accentSoft, in: Capsule())
                    }
                    Text(entry.tagline)
                        .font(.system(size: 11))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                statusBadgePill(badge, palette: p)
            }

            // "Use my fal.ai key" toggle + Keychain status + link to Voice/Lip-Sync Settings
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    Toggle(
                        i18n.string("acp.wizard.useFalKey"),
                        isOn: Binding(
                            get: { services.acpConfig.useFalWithOpencode },
                            set: { val in
                                services.acpConfig.useFalWithOpencode = val
                                services.saveAcpConfig()
                            }
                        )
                    )
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .tint(p.brand)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(p.fg)
                    .osInteractiveCursor()
                }

                HStack(spacing: 6) {
                    Circle()
                        .fill(hasFalKey ? p.brand : p.warn)
                        .frame(width: 6, height: 6)
                    Text(hasFalKey
                         ? (services.falMaskedPlaceholder() ?? i18n.string("acp.wizard.falKeyReady"))
                         : i18n.string("acp.wizard.falKeyMissing"))
                        .font(.system(size: 10.5))
                        .foregroundStyle(hasFalKey ? p.fg2 : p.warn)
                        .lineLimit(1)
                    Spacer()
                    if !hasFalKey {
                        Button(action: onOpenVoiceSettings) {
                            Text(i18n.string("acp.wizard.openFalSettings"))
                                .font(.system(size: 10.5, weight: .semibold))
                                .foregroundStyle(p.brand)
                                .lineLimit(1)
                        }
                        .buttonStyle(.osPlain)
                    }
                }
            }
            .padding(9)
            .background(p.surface2.opacity(0.65), in: RoundedRectangle(cornerRadius: 8))
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .stroke(falMissingHint ? p.warn.opacity(0.6) : p.borderSoft, lineWidth: 1)
            )

            // Managed install + install commands if not ready
            if !badge.isReady {
                HStack(spacing: 8) {
                    Button {
                        services.installManagedOpenCode()
                    } label: {
                        HStack(spacing: 6) {
                            if services.acpManagedInstallInProgress {
                                ProgressView().controlSize(.mini)
                            } else {
                                Image(systemName: "arrow.down.circle.fill")
                                    .font(.system(size: 12))
                            }
                            Text(services.acpManagedInstallInProgress
                                 ? i18n.string("acp.wizard.installingOpencode")
                                 : i18n.string("acp.wizard.installOpencode"))
                                .font(.system(size: 12, weight: .semibold))
                        }
                        .foregroundStyle(p.accentOn)
                        .frame(maxWidth: .infinity, minHeight: 32)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                    .disabled(services.acpManagedInstallInProgress)
                }

                if let err = services.acpManagedInstallError {
                    Text(err)
                        .font(.system(size: 10.8))
                        .foregroundStyle(p.danger)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if case let .notInstalled(steps, _) = badge {
                    installStepsList(steps, prefix: "opencode", palette: p)
                }
            } else {
                if let installedPath = services.acpManagedInstallStatus {
                    Text("\(i18n.string("acp.wizard.installedOpencode")): \(URL(fileURLWithPath: installedPath).lastPathComponent)")
                        .font(.system(size: 10.5, design: .monospaced))
                        .foregroundStyle(p.brand)
                        .lineLimit(1)
                }

                Button {
                    Task {
                        await services.connectAcp(
                            harnessId: "opencode",
                            useFalWithOpencode: services.acpConfig.useFalWithOpencode,
                            controller: controller
                        )
                    }
                } label: {
                    HStack(spacing: 6) {
                        if services.acpIsConnecting && services.acpConfig.harnessId == "opencode" {
                            ProgressView().controlSize(.mini)
                        }
                        Text(isActiveConnected
                             ? i18n.string("acp.wizard.connected")
                             : (services.acpIsConnecting && services.acpConfig.harnessId == "opencode"
                                ? i18n.string("acp.wizard.connecting")
                                : i18n.string("acp.wizard.connect")))
                            .font(.system(size: 12, weight: .semibold))
                    }
                    .foregroundStyle(canConnectNow ? p.accentOn : p.muted)
                    .frame(maxWidth: .infinity, minHeight: 33)
                    .background(canConnectNow ? p.brand : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
                .disabled(!canConnectNow || services.acpIsConnecting)
            }
        }
        .padding(12)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .stroke(isActiveConnected ? p.brand : p.accentBorder, lineWidth: isActiveConnected ? 1.5 : 1)
        )
    }

    private func standardHarnessCard(
        _ entry: AcpHarnessEntryDTO,
        palette p: ResolvedThemePalette
    ) -> some View {
        let badge = AcpWizardHelper.badgeKind(for: entry)
        let isActiveConnected = services.acpIsConnected && services.acpConfig.harnessId == entry.id
        let isConnectingThis = services.acpIsConnecting && services.acpConfig.harnessId == entry.id

        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(entry.label)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(entry.tagline)
                        .font(.system(size: 10.8))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                statusBadgePill(badge, palette: p)
            }

            switch badge {
            case .ready:
                Button {
                    Task {
                        await services.connectAcp(harnessId: entry.id, controller: controller)
                    }
                } label: {
                    HStack(spacing: 6) {
                        if isConnectingThis {
                            ProgressView().controlSize(.mini)
                        }
                        Text(isActiveConnected
                             ? i18n.string("acp.wizard.connected")
                             : (isConnectingThis ? i18n.string("acp.wizard.connecting") : i18n.string("acp.wizard.connect")))
                            .font(.system(size: 11.8, weight: .semibold))
                    }
                    .foregroundStyle(isActiveConnected ? p.brand : p.accentOn)
                    .frame(maxWidth: .infinity, minHeight: 30)
                    .background(isActiveConnected ? p.accentSoft : p.brand, in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
                .disabled(services.acpIsConnecting)

            case let .missingAdapter(_, missingDetail, installHint):
                VStack(alignment: .leading, spacing: 6) {
                    Text(missingDetail)
                        .font(.system(size: 11))
                        .foregroundStyle(p.warn)
                        .fixedSize(horizontal: false, vertical: true)
                    if !installHint.isEmpty {
                        copyableCommandRow(installHint, tag: "adapter-\(entry.id)", palette: p)
                    }
                }

            case let .notInstalled(steps, _):
                installStepsList(steps, prefix: entry.id, palette: p)

            case let .sandboxBlocked(reason, _):
                Text(reason)
                    .font(.system(size: 11))
                    .foregroundStyle(p.warn)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(11)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 11))
        .overlay(
            RoundedRectangle(cornerRadius: 11)
                .stroke(isActiveConnected ? p.brand : p.border, lineWidth: isActiveConnected ? 1.5 : 1)
        )
    }

    private func customHarnessCard(
        _ entry: AcpHarnessEntryDTO,
        palette p: ResolvedThemePalette
    ) -> some View {
        let badge = AcpWizardHelper.badgeKind(for: entry)
        let isActiveConnected = services.acpIsConnected && services.acpConfig.harnessId == "custom"
        let trimmedCmd = customCommandDraft.trimmingCharacters(in: .whitespacesAndNewlines)

        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(entry.label)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Text(entry.tagline)
                        .font(.system(size: 10.8))
                        .foregroundStyle(p.muted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                statusBadgePill(badge, palette: p)
            }

            TextField(i18n.string("acp.wizard.customCommand"), text: $customCommandDraft)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 11.5, design: .monospaced))
                .osTextCursor()

            TextField(i18n.string("acp.wizard.customArgs"), text: $customArgsDraft)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 11.5, design: .monospaced))
                .osTextCursor()

            HStack(spacing: 8) {
                Button {
                    services.acpConfig.customCommand = trimmedCmd.isEmpty ? nil : trimmedCmd
                    services.acpConfig.customArgs = AcpWizardHelper.parseCustomArgs(customArgsDraft)
                    services.saveAcpConfig()
                    services.refreshAcpDetectionSync()
                } label: {
                    Text(i18n.string("acp.wizard.saveCustom"))
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                        .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)

                Button {
                    services.acpConfig.customCommand = trimmedCmd.isEmpty ? nil : trimmedCmd
                    services.acpConfig.customArgs = AcpWizardHelper.parseCustomArgs(customArgsDraft)
                    services.saveAcpConfig()
                    Task {
                        await services.connectAcp(harnessId: "custom", controller: controller)
                    }
                } label: {
                    Text(i18n.string("acp.wizard.connect"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(trimmedCmd.isEmpty ? p.muted : p.accentOn)
                        .frame(maxWidth: .infinity, minHeight: 28)
                        .background(trimmedCmd.isEmpty ? p.surface2 : p.brand, in: RoundedRectangle(cornerRadius: 7))
                }
                .buttonStyle(.osPlain)
                .disabled(trimmedCmd.isEmpty || services.acpIsConnecting)
            }
        }
        .padding(11)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 11))
        .overlay(
            RoundedRectangle(cornerRadius: 11)
                .stroke(isActiveConnected ? p.brand : p.border, lineWidth: isActiveConnected ? 1.5 : 1)
        )
    }

    private func acpRegistrySection(palette p: ResolvedThemePalette) -> some View {
        let filtered = services.acpRegistryCatalog.filter { agent in
            let q = registryFilter.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard !q.isEmpty else { return true }
            return agent.name.lowercased().contains(q)
                || agent.id.lowercased().contains(q)
                || (agent.description?.lowercased().contains(q) ?? false)
        }

        return VStack(alignment: .leading, spacing: 8) {
            Button {
                showRegistrySection.toggle()
                if showRegistrySection && services.acpRegistryCatalog.isEmpty && !services.acpRegistryLoading {
                    services.fetchAcpRegistryCatalog()
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "globe")
                        .font(.system(size: 12))
                        .foregroundStyle(p.aiViolet)
                    Text(i18n.string("acp.wizard.browseRegistry"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.fgEmphasis)
                    Spacer()
                    Image(systemName: showRegistrySection ? "chevron.up" : "chevron.down")
                        .font(.system(size: 10.5, weight: .semibold))
                        .foregroundStyle(p.muted)
                }
                .padding(.horizontal, 11)
                .frame(height: 34)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.border, lineWidth: 1))
            }
            .buttonStyle(.osPlain)

            if showRegistrySection {
                VStack(alignment: .leading, spacing: 8) {
                    if services.acpRegistryLoading {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text(i18n.string("acp.wizard.loadingRegistry"))
                                .font(.system(size: 11.5))
                                .foregroundStyle(p.muted)
                        }
                        .padding(8)
                    } else if let err = services.acpRegistryError {
                        Text(err)
                            .font(.system(size: 11))
                            .foregroundStyle(p.danger)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        TextField(i18n.string("acp.wizard.registrySearch"), text: $registryFilter)
                            .textFieldStyle(.roundedBorder)
                            .font(.system(size: 11.5))
                            .osTextCursor()

                        if filtered.isEmpty {
                            Text(i18n.string("acp.wizard.registryEmpty"))
                                .font(.system(size: 11))
                                .foregroundStyle(p.muted)
                        } else {
                            ForEach(filtered.prefix(20)) { agent in
                                HStack(alignment: .top, spacing: 8) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(agent.name)
                                            .font(.system(size: 12, weight: .semibold))
                                            .foregroundStyle(p.fgEmphasis)
                                        if let desc = agent.description, !desc.isEmpty {
                                            Text(desc)
                                                .font(.system(size: 10.5))
                                                .foregroundStyle(p.muted)
                                                .lineLimit(2)
                                        }
                                        Text("\(agent.command) \(agent.args.joined(separator: " "))")
                                            .font(.system(size: 10, design: .monospaced))
                                            .foregroundStyle(p.fg2)
                                            .lineLimit(1)
                                            .truncationMode(.tail)
                                    }
                                    Spacer(minLength: 4)
                                    Button {
                                        services.selectRegistryAgent(agent)
                                        customCommandDraft = agent.command
                                        customArgsDraft = AcpWizardHelper.formatCustomArgs(agent.args)
                                    } label: {
                                        Text(i18n.string("acp.wizard.useAgent"))
                                            .font(.system(size: 11, weight: .semibold))
                                            .foregroundStyle(p.brand)
                                            .padding(.horizontal, 8)
                                            .padding(.vertical, 4)
                                            .background(p.accentSoft, in: RoundedRectangle(cornerRadius: 6))
                                    }
                                    .buttonStyle(.osPlain)
                                }
                                .padding(8)
                                .background(p.surface2.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                            }
                        }
                    }
                }
                .padding(10)
                .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderSoft, lineWidth: 1))
            }
        }
    }

    private func statusBadgePill(_ badge: AcpWizardBadgeKind, palette p: ResolvedThemePalette) -> some View {
        let label: String
        let fg: Color
        let bg: Color
        let border: Color

        switch badge {
        case .ready:
            label = i18n.string("acp.wizard.badge.ready")
            fg = p.brand
            bg = p.accentSoft
            border = p.accentBorder
        case .missingAdapter:
            label = i18n.string("acp.wizard.badge.missingAdapter")
            fg = p.warn
            bg = p.warnSoft
            border = p.warn.opacity(0.45)
        case .notInstalled:
            label = i18n.string("acp.wizard.badge.notInstalled")
            fg = p.muted
            bg = p.surface2
            border = p.border
        case .sandboxBlocked:
            label = i18n.string("acp.wizard.badge.sandbox")
            fg = p.warn
            bg = p.warnSoft
            border = p.warn.opacity(0.45)
        }

        return Text(label)
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(fg)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(bg, in: Capsule())
            .overlay(Capsule().stroke(border, lineWidth: 0.9))
    }

    private func installStepsList(_ steps: [String], prefix: String, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            ForEach(Array(steps.enumerated()), id: \.offset) { idx, step in
                copyableCommandRow(step, tag: "\(prefix)-step-\(idx)", palette: p)
            }
        }
    }

    private func copyableCommandRow(_ rawText: String, tag: String, palette p: ResolvedThemePalette) -> some View {
        let isCopied = copiedTag == tag
        return HStack(alignment: .top, spacing: 6) {
            Text(rawText)
                .font(.system(size: 10.5, design: .monospaced))
                .foregroundStyle(p.fg2)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            Button {
                copyText(rawText, tag: tag)
            } label: {
                Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                    .font(.system(size: 10.5))
                    .foregroundStyle(isCopied ? p.brand : p.muted)
                    .frame(width: 22, height: 22)
            }
            .buttonStyle(.osPlain)
            .help(osNative: isCopied ? i18n.string("acp.wizard.copied") : i18n.string("acp.wizard.copy"))
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
    }

    // MARK: - Mode B: Active ACP Chat Panel

    private func activeChatHeader(palette p: ResolvedThemePalette) -> some View {
        let harnessLabel = services.acpChat.activeAgentName
            ?? services.acpConfig.harnessId.flatMap { services.acpHarnessEntry(id: $0)?.label }
            ?? services.acpConfig.harnessId
            ?? "ACP"

        return HStack(spacing: 6) {
            // Connected harness badge
            HStack(spacing: 6) {
                Circle()
                    .fill(p.brand)
                    .frame(width: 6, height: 6)
                Text(harnessLabel)
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 5)
            .background(p.accentSoft, in: Capsule())
            .overlay(Capsule().stroke(p.accentBorder, lineWidth: 0.8))

            Spacer(minLength: 4)

            // Undo AI button
            Button {
                _ = services.undoLastAcpAiEdit(controller: controller)
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "arrow.uturn.backward")
                        .font(.system(size: 10.5, weight: .semibold))
                    Text(i18n.string("acp.chat.undoAi"))
                        .font(.system(size: 11, weight: .semibold))
                }
                .foregroundStyle(services.acpChat.canUndoLastAiEdit ? p.brand : p.muted.opacity(0.45))
                .padding(.horizontal, 8)
                .frame(height: 26)
                .background(services.acpChat.canUndoLastAiEdit ? p.accentSoft : p.surface2, in: Capsule())
                .overlay(
                    Capsule()
                        .stroke(services.acpChat.canUndoLastAiEdit ? p.accentBorder : p.borderSoft, lineWidth: 0.8)
                )
            }
            .buttonStyle(.osPlain)
            .disabled(!services.acpChat.canUndoLastAiEdit || services.acpIsStreaming)
            .help(osNative: i18n.string("acp.chat.undoAiHelp"))

            // Switch Harness button
            Button {
                showWizardOverride = true
                services.refreshAcpDetection()
            } label: {
                Text(i18n.string("acp.chat.switchHarness"))
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 8)
                    .frame(height: 26)
                    .background(p.surface2, in: Capsule())
                    .overlay(Capsule().stroke(p.border, lineWidth: 0.8))
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("acp.chat.switchHarness"))

            // History popover
            Button {
                showHistoryPopover.toggle()
            } label: {
                LucideIconView("clock", size: 14.5, strokeWidth: 2.0, fallback: "clock")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("acp.chat.history"))
            .popover(isPresented: $showHistoryPopover) {
                chatHistoryPopover(palette: p)
            }

            // New chat session
            Button {
                let wasConnected = services.acpIsConnected
                services.createNewAcpSession()
                if wasConnected {
                    Task {
                        await services.connectAcp(controller: controller)
                    }
                }
            } label: {
                LucideIconView("message-square", size: 14.5, strokeWidth: 2.0, fallback: "plus.bubble")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("acp.chat.newChat"))

            // Settings gear
            Button(action: onOpenAcpSettings) {
                LucideIconView("settings", size: 14.5, strokeWidth: 2.0, fallback: "gearshape")
                    .foregroundStyle(p.muted)
                    .frame(width: 26, height: 26)
            }
            .buttonStyle(.osPlain)
            .help(osNative: i18n.string("menu.aiSettings"))
        }
        .padding(.horizontal, 10)
        .frame(height: 47)
    }

    private func activeChatBody(palette p: ResolvedThemePalette) -> some View {
        let models = services.acpChat.availableModels
        let modes = services.acpChat.availableModes

        return VStack(spacing: 0) {
            // Model & Mode Pickers when advertised by the connected ACP agent
            if !models.isEmpty || !modes.isEmpty {
                HStack(spacing: 8) {
                    if !models.isEmpty {
                        Picker(
                            i18n.string("acp.chat.model"),
                            selection: Binding(
                                get: { services.acpSelectedModelId ?? models.first?.id ?? "" },
                                set: { services.setAcpModel($0) }
                            )
                        ) {
                            ForEach(models) { model in
                                Text(model.name).tag(model.id)
                            }
                        }
                        .labelsHidden()
                        .controlSize(.small)
                        .osInteractiveCursor()
                    }

                    if !modes.isEmpty {
                        Picker(
                            i18n.string("acp.chat.mode"),
                            selection: Binding(
                                get: { services.acpSelectedModeId ?? modes.first?.id ?? "" },
                                set: { services.setAcpMode($0) }
                            )
                        ) {
                            ForEach(modes) { mode in
                                Text(mode.name).tag(mode.id)
                            }
                        }
                        .labelsHidden()
                        .controlSize(.small)
                        .osInteractiveCursor()
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .background(p.surface1)
                Divider().overlay(p.borderSoft)
            }

            if let banner = services.acpChat.authBanner {
                authOrQuotaBannerView(banner, palette: p, showWizardButton: true)
                    .padding(.horizontal, 12)
                    .padding(.top, 10)
            }

            if !services.acpChat.planEntries.isEmpty {
                planChecklistView(services.acpChat.planEntries, palette: p)
                    .padding(.horizontal, 12)
                    .padding(.top, 10)
            }

            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        if services.acpChat.turns.isEmpty {
                            emptyConnectedHint(palette: p)
                        } else {
                            ForEach(services.acpChat.turns) { turn in
                                turnCard(turn, palette: p)
                                    .id(turn.id)
                            }
                        }

                        ForEach(services.acpChat.pendingPermissions) { perm in
                            permissionRequestCard(perm, palette: p)
                                .id("perm-\(perm.requestId)")
                        }
                    }
                    .padding(14)
                }
                .onChange(of: services.acpChat.turns.count) { _ in
                    if let last = services.acpChat.turns.last {
                        withAnimation(.easeOut(duration: 0.15)) {
                            proxy.scrollTo(last.id, anchor: .bottom)
                        }
                    }
                }
                .onChange(of: services.acpChat.pendingPermissions.count) { _ in
                    if let lastPerm = services.acpChat.pendingPermissions.last {
                        withAnimation(.easeOut(duration: 0.15)) {
                            proxy.scrollTo("perm-\(lastPerm.requestId)", anchor: .bottom)
                        }
                    }
                }
            }
        }
    }

    private func emptyConnectedHint(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(i18n.string("acp.chat.emptyTitle"))
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(p.fgEmphasis)
            Text(i18n.string("acp.chat.emptyHint"))
                .font(.system(size: 12))
                .foregroundStyle(p.muted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderSoft, lineWidth: 1))
    }

    private func planChecklistView(_ entries: [AcpPlanEntryDTO], palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(i18n.string("acp.chat.planTitle"))
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(p.aiViolet)
            ForEach(Array(entries.enumerated()), id: \.offset) { _, item in
                let st = item.status.lowercased()
                let icon: String = (st == "completed" || st == "done")
                    ? "checkmark.circle.fill"
                    : (st == "in_progress" || st == "running" ? "circle.dotted" : "circle")
                let color: Color = (st == "completed" || st == "done")
                    ? p.brand
                    : (st == "in_progress" || st == "running" ? p.warn : p.muted)
                HStack(alignment: .top, spacing: 6) {
                    Image(systemName: icon)
                        .font(.system(size: 11))
                        .foregroundStyle(color)
                        .padding(.top, 2)
                    Text(item.content)
                        .font(.system(size: 11.5))
                        .foregroundStyle(st == "completed" ? p.muted : p.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(p.surface1, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).stroke(p.borderSoft, lineWidth: 1))
    }

    private func authOrQuotaBannerView(
        _ banner: AcpAuthBanner,
        palette p: ResolvedThemePalette,
        showWizardButton: Bool
    ) -> some View {
        let title = banner.isQuotaOrRateLimit
            ? i18n.string("acp.auth.quotaTitle")
            : i18n.string("acp.auth.title")
        let loginTag = "auth-login-cmd"

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: banner.isQuotaOrRateLimit ? "gauge.with.dots.needle.100percent" : "key.fill")
                    .font(.system(size: 12))
                    .foregroundStyle(p.warn)
                Text(title)
                    .font(.system(size: 12.5, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
            }

            Text(banner.message)
                .font(.system(size: 11.3))
                .foregroundStyle(p.fg2)
                .fixedSize(horizontal: false, vertical: true)

            if let rem = banner.remediation, !rem.isEmpty {
                Text(rem)
                    .font(.system(size: 11))
                    .foregroundStyle(p.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let loginCmd = banner.loginCommand, !loginCmd.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text(i18n.string("acp.auth.loginHint"))
                        .font(.system(size: 10.5, weight: .medium))
                        .foregroundStyle(p.muted)
                    copyableCommandRow(loginCmd, tag: loginTag, palette: p)
                }
            }

            HStack(spacing: 8) {
                Button {
                    Task {
                        await services.switchToOpenCodeWithFal(controller: controller)
                    }
                } label: {
                    Text(i18n.string("acp.auth.switchOpencodeFal"))
                        .font(.system(size: 11.5, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .padding(.horizontal, 10)
                        .frame(height: 28)
                        .background(p.brand, in: RoundedRectangle(cornerRadius: 7))
                }
                .buttonStyle(.osPlain)
                .disabled(services.acpIsConnecting)

                if showWizardButton {
                    Button {
                        showWizardOverride = true
                        services.refreshAcpDetection()
                    } label: {
                        Text(i18n.string("acp.auth.openWizard"))
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(p.fg2)
                            .padding(.horizontal, 10)
                            .frame(height: 28)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 7))
                            .overlay(RoundedRectangle(cornerRadius: 7).stroke(p.border, lineWidth: 1))
                    }
                    .buttonStyle(.osPlain)
                }
            }
        }
        .padding(11)
        .background(p.warnSoft, in: RoundedRectangle(cornerRadius: 11))
        .overlay(RoundedRectangle(cornerRadius: 11).stroke(p.warn.opacity(0.55), lineWidth: 1))
    }

    private func turnCard(_ turn: AcpChatTurn, palette p: ResolvedThemePalette) -> some View {
        let isCopied = copiedTag == "turn-\(turn.id)"
        let canUndoThisEdit = turn.role == .assistant && services.acpChat.hasUndoSnapshot(forTurnId: turn.id)
        let roleName = turn.role == .user
            ? i18n.string("acp.chat.you")
            : (services.acpChat.activeAgentName ?? "OpenScreen")

        return VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 8) {
                Text(roleName)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(turn.role == .user ? p.muted : p.brand)
                if turn.isStreaming {
                    ProgressView().controlSize(.mini)
                }
                Spacer()

                if canUndoThisEdit {
                    Button {
                        _ = services.undoAcpAiEdit(forTurnId: turn.id, controller: controller)
                    } label: {
                        HStack(spacing: 3) {
                            Image(systemName: "arrow.uturn.backward")
                                .font(.system(size: 9.5, weight: .semibold))
                            Text(i18n.string("acp.chat.undoAi"))
                                .font(.system(size: 10, weight: .semibold))
                        }
                        .foregroundStyle(p.brand)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(p.accentSoft, in: Capsule())
                    }
                    .buttonStyle(.osPlain)
                    .disabled(services.acpIsStreaming)
                    .help(osNative: i18n.string("acp.chat.revertReply"))
                }

                if !turn.text.isEmpty {
                    Button {
                        copyText(turn.text, tag: "turn-\(turn.id)")
                    } label: {
                        Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                            .font(.caption2)
                            .foregroundStyle(isCopied ? p.brand : p.muted)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("acp.chat.copyMessage"))
                }

                if turn.role == .user {
                    Button {
                        turnPendingRewind = turn
                    } label: {
                        Image(systemName: "arrow.uturn.backward")
                            .font(.caption2)
                            .foregroundStyle(p.muted)
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("acp.chat.rewindHere"))
                }
            }

            // Collapsible Thinking DisclosureGroup (`ThoughtDelta`)
            if !turn.thinking.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                DisclosureGroup {
                    Text(turn.thinking)
                        .font(.system(size: 11.2, design: .monospaced))
                        .foregroundStyle(p.fg2)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 4)
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "brain")
                            .font(.system(size: 10.5))
                            .foregroundStyle(p.aiViolet)
                        Text(turn.isStreaming ? i18n.string("acp.chat.thinking") : i18n.string("acp.chat.thoughtProcess"))
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(p.aiViolet)
                    }
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .background(p.aiViolet.opacity(0.10), in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.aiViolet.opacity(0.28), lineWidth: 0.8))
            }

            // Live ToolCall cards
            if !turn.toolCalls.isEmpty {
                VStack(alignment: .leading, spacing: 5) {
                    ForEach(turn.toolCalls) { tc in
                        toolCallRow(tc, palette: p)
                    }
                }
            }

            // Assistant / User markdown text
            if !turn.text.isEmpty {
                if let attributed = try? AttributedString(
                    markdown: turn.text,
                    options: AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
                ) {
                    Text(attributed)
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.fg)
                        .textSelection(.enabled)
                        .osTextCursor()
                } else {
                    Text(turn.text)
                        .font(.system(size: 12.5))
                        .foregroundStyle(p.fg)
                        .textSelection(.enabled)
                }
            }
        }
        .padding(10)
        .background(
            turn.role == .user ? p.accentSoft : p.surface1,
            in: RoundedRectangle(cornerRadius: 10)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(turn.role == .user ? p.accentBorder : p.border, lineWidth: 1)
        )
    }

    private func toolCallRow(_ tc: AcpToolCallItem, palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 6) {
                switch tc.status {
                case .running:
                    ProgressView().controlSize(.mini).tint(p.aiViolet)
                case .completed:
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(p.brand)
                case .failed:
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 11))
                        .foregroundStyle(p.danger)
                }

                Text(tc.title)
                    .font(.system(size: 11, weight: .semibold, design: .monospaced))
                    .foregroundStyle(tc.status == .running ? p.aiViolet : p.fg2)
                    .lineLimit(1)
                    .truncationMode(.tail)

                Spacer(minLength: 4)

                permissionScopePill(AcpPermissionBadgeKind(scope: tc.scope), compact: true, palette: p)
            }

            if let summary = tc.resultSummary ?? tc.argsSummary, !summary.isEmpty {
                Text(summary)
                    .font(.system(size: 10.5))
                    .foregroundStyle(tc.isError ? p.danger : p.muted)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 6)
        .background(
            tc.status == .running ? p.aiViolet.opacity(0.08) : p.surface2.opacity(0.65),
            in: RoundedRectangle(cornerRadius: 7)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 7)
                .stroke(
                    tc.scope.isExternal
                        ? p.danger.opacity(0.45)
                        : (tc.status == .running ? p.aiViolet.opacity(0.35) : p.borderSoft),
                    lineWidth: 0.8
                )
        )
    }

    private func permissionScopePill(
        _ kind: AcpPermissionBadgeKind,
        compact: Bool,
        palette p: ResolvedThemePalette
    ) -> some View {
        let label: String
        let fg: Color
        let bg: Color
        switch kind {
        case .openScreenRead:
            label = i18n.string("acp.permission.scope.read")
            fg = p.fg2
            bg = p.surface2
        case .openScreenEdit:
            label = i18n.string("acp.permission.scope.edit")
            fg = p.brand
            bg = p.accentSoft
        case .paidMedia:
            label = i18n.string("acp.permission.scope.paid")
            fg = p.warn
            bg = p.warnSoft
        case .externalLocal:
            label = i18n.string("acp.permission.scope.external")
            fg = p.danger
            bg = p.dangerSoft
        }
        return Text(label)
            .font(.system(size: compact ? 9.2 : 10.2, weight: .semibold))
            .foregroundStyle(fg)
            .padding(.horizontal, compact ? 6 : 8)
            .padding(.vertical, compact ? 2 : 3)
            .background(bg, in: Capsule())
    }

    private func permissionRequestCard(
        _ perm: AcpPendingPermission,
        palette p: ResolvedThemePalette
    ) -> some View {
        let borderColor: Color = {
            switch perm.badgeKind {
            case .openScreenRead, .openScreenEdit: return p.brand
            case .paidMedia: return p.warn
            case .externalLocal: return p.danger
            }
        }()
        let bgColor: Color = {
            switch perm.badgeKind {
            case .openScreenRead, .openScreenEdit: return p.accentSoft.opacity(0.5)
            case .paidMedia: return p.warnSoft
            case .externalLocal: return p.dangerSoft
            }
        }()

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: perm.badgeKind == .externalLocal
                      ? "exclamationmark.shield.fill"
                      : (perm.badgeKind == .paidMedia ? "creditcard.fill" : "checkmark.shield.fill"))
                    .font(.system(size: 12))
                    .foregroundStyle(borderColor)
                Text(i18n.string("acp.permission.title"))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                Spacer()
                permissionScopePill(perm.badgeKind, compact: false, palette: p)
            }

            VStack(alignment: .leading, spacing: 3) {
                Text(perm.title)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fg)
                Text(perm.toolName)
                    .font(.system(size: 10.5, design: .monospaced))
                    .foregroundStyle(p.muted)
                if let desc = perm.description, !desc.isEmpty {
                    Text(desc)
                        .font(.system(size: 11.2))
                        .foregroundStyle(p.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            if perm.badgeKind == .externalLocal {
                Text(i18n.string("acp.permission.externalWarning"))
                    .font(.system(size: 10.8, weight: .medium))
                    .foregroundStyle(p.danger)
                    .fixedSize(horizontal: false, vertical: true)
            } else if perm.badgeKind == .paidMedia {
                Text(i18n.string("acp.permission.paidWarning"))
                    .font(.system(size: 10.8, weight: .medium))
                    .foregroundStyle(p.warn)
                    .fixedSize(horizontal: false, vertical: true)
            }

            HStack(spacing: 8) {
                Button {
                    services.respondAcpPermission(
                        requestId: perm.requestId,
                        optionId: perm.preferredDenyOptionId,
                        allow: false
                    )
                } label: {
                    Text(i18n.string("acp.permission.deny"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.danger)
                        .frame(maxWidth: .infinity, minHeight: 30)
                        .background(p.surface1, in: RoundedRectangle(cornerRadius: 8))
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.danger.opacity(0.55), lineWidth: 1))
                }
                .buttonStyle(.osPlain)

                Button {
                    services.respondAcpPermission(
                        requestId: perm.requestId,
                        optionId: perm.preferredAllowOptionId,
                        allow: true
                    )
                } label: {
                    Text(i18n.string("acp.permission.allow"))
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(p.accentOn)
                        .frame(maxWidth: .infinity, minHeight: 30)
                        .background(borderColor, in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.osPlain)
            }
        }
        .padding(11)
        .background(bgColor, in: RoundedRectangle(cornerRadius: 11))
        .overlay(RoundedRectangle(cornerRadius: 11).stroke(borderColor, lineWidth: 1.25))
    }

    private func composerFooter(palette p: ResolvedThemePalette) -> some View {
        let canSend = !draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && services.acpIsConnected
            && !services.acpIsStreaming

        return VStack(spacing: 8) {
            TextField(
                i18n.string("acp.chat.placeholder"),
                text: $draftPrompt,
                axis: .vertical
            )
            .lineLimit(1...4)
            .textFieldStyle(.plain)
            .font(.system(size: 13))
            .foregroundStyle(p.fg)
            .padding(.horizontal, 12)
            .padding(.top, 10)
            .padding(.bottom, 12)
            .background(p.surface1, in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(p.border, lineWidth: 1))
            .osTextCursor()
            .onSubmit {
                submitPrompt()
            }

            HStack(spacing: 8) {
                if let modelId = services.acpSelectedModelId, !modelId.isEmpty {
                    Text(modelId)
                        .font(.system(size: 10.5, design: .monospaced))
                        .foregroundStyle(p.muted)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }

                Spacer(minLength: 4)

                if services.acpIsStreaming {
                    Button {
                        services.cancelAcpTurn(stoppedLabel: i18n.string("acp.chat.stopped"))
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "stop.fill")
                                .font(.system(size: 10, weight: .bold))
                            Text(i18n.string("acp.chat.stop"))
                                .font(.system(size: 11.5, weight: .semibold))
                        }
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 12)
                        .frame(height: 30)
                        .background(p.danger, in: Capsule())
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("acp.chat.stop"))
                } else {
                    Button {
                        submitPrompt()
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

    private func submitPrompt() {
        let prompt = draftPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty, services.acpIsConnected, !services.acpIsStreaming else { return }
        draftPrompt = ""
        Task {
            await services.sendAcpPrompt(prompt, controller: controller)
        }
    }

    private func chatHistoryPopover(palette p: ResolvedThemePalette) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(i18n.string("acp.chat.history"))
                .font(.system(size: 12.5, weight: .semibold))
                .foregroundStyle(p.fgEmphasis)
                .padding(.horizontal, 6)
            Divider().overlay(p.border)
            ForEach(services.chatStore.sessions) { sess in
                let active = sess.id == services.chatStore.activeSessionId
                HStack {
                    Button {
                        let wasConnected = services.acpIsConnected
                        services.selectAcpSession(id: sess.id)
                        showHistoryPopover = false
                        if wasConnected {
                            Task {
                                await services.connectAcp(controller: controller)
                            }
                        }
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(sess.title)
                                .font(.system(size: 12.5, weight: active ? .semibold : .regular))
                                .foregroundStyle(active ? p.brand : p.fg)
                                .lineLimit(1)
                            HStack(spacing: 4) {
                                Text("\(sess.messages.count) \(i18n.string("acp.chat.messagesCount"))")
                                if let hid = sess.harnessId, !hid.isEmpty {
                                    Text("· \(hid)")
                                }
                            }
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
                    .help(osNative: i18n.string("acp.chat.deleteChat"))
                }
                .padding(6)
                .background(active ? p.accentSoft : Color.clear, in: RoundedRectangle(cornerRadius: 7))
            }
        }
        .padding(10)
        .frame(width: 250)
        .background(p.surface1)
    }
}
