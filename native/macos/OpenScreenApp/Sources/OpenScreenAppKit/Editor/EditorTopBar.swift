import AppKit
import Foundation
import OpenScreenCoreBridge
import SwiftUI

public enum TopBarMenuKind: Equatable, Sendable {
    case none
    case wordmark
    case presets
}

/// Pure responsive geometry solver for `EditorTopBar` so Left (`Chat + Wordmark + Title`),
/// Center (`Media | Edit | Record`), and Right (`Undo/Redo + Presets + Update + Export`)
/// NEVER collide, wrap, or clip across `960pt`..`1920pt` in EN or FR.
public struct EditorTopBarLayout: Equatable, Sendable {
    public let availableWidth: CGFloat
    public let tabWidth: CGFloat
    public let centerWidth: CGFloat
    public let showWordmarkText: Bool
    public let showPresetsLabel: Bool
    public let maxTitleWidth: CGFloat
    public let titleLeadingPadding: CGFloat
    public let rightClusterSpacing: CGFloat
    public let leadingInset: CGFloat
    public let trailingInset: CGFloat
    public let exportMinWidth: CGFloat
    public let useBalancedHStack: Bool
    public let estimatedLeftEndX: CGFloat
    public let estimatedCenterMinX: CGFloat
    public let estimatedCenterMaxX: CGFloat
    public let estimatedRightStartX: CGFloat

    /// Maps logical SwiftUI `.leading`/`.trailing` padding so window traffic-light clearance
    /// (`leadingInset`) stays on the physical left edge even under RTL locales.
    public func horizontalInsets(isRTL: Bool) -> (leading: CGFloat, trailing: CGFloat) {
        isRTL ? (trailingInset, leadingInset) : (leadingInset, trailingInset)
    }

    public static func compute(
        availableWidth: CGFloat,
        baseTabWidth: CGFloat,
        showChatButton: Bool,
        hasUpdatePill: Bool,
        isFrench: Bool,
        leadingInset: CGFloat,
        trailingInset: CGFloat
    ) -> EditorTopBarLayout {
        let width = max(640, availableWidth)
        let compactWindow = width < 1100
        let veryCompactWindow = width < 1040
        let tabWidth: CGFloat = (veryCompactWindow && baseTabWidth > 80)
            ? max(72, baseTabWidth - 14)
            : baseTabWidth
        let centerWidth = tabWidth * 3 + 4 + 6
        let centerMinX = (width - centerWidth) * 0.5
        let centerMaxX = centerMinX + centerWidth
        let minClearance: CGFloat = 10

        let effLeading = veryCompactWindow
            ? min(leadingInset, 76)
            : (compactWindow ? min(leadingInset, 82) : leadingInset)
        let effTrailing = veryCompactWindow
            ? min(trailingInset, 10)
            : (compactWindow ? min(trailingInset, 14) : trailingInset)
        let rightSpacing: CGFloat = compactWindow ? 6 : 8
        let titlePad: CGFloat = compactWindow ? 8 : 14
        let exportMinW: CGFloat = compactWindow ? 86 : 94

        // Estimate right cluster width (`Undo | Redo | Presets | Settings` + optional Update + Export)
        let undoRedoAndDiv: CGFloat = 83
        let presetsFullW: CGFloat = isFrench ? 118 : 96
        let presetsCompactW: CGFloat = 34
        let settingsBtnAndDivW: CGFloat = veryCompactWindow ? 34 : 39
        let exportEstW: CGFloat = isFrench
            ? max(exportMinW, veryCompactWindow ? 94 : 102)
            : max(exportMinW, veryCompactWindow ? 88 : 94)
        let updateW: CGFloat = hasUpdatePill
            ? (veryCompactWindow ? (isFrench ? 96 : 104) : (isFrench ? 112 : 120)) + rightSpacing
            : 0

        let rightFullW = undoRedoAndDiv + presetsFullW + settingsBtnAndDivW + rightSpacing + updateW + exportEstW + effTrailing
        let rightCompactW = undoRedoAndDiv + presetsCompactW + settingsBtnAndDivW + rightSpacing + updateW + exportEstW + effTrailing

        let showPresetsLabel = (width - rightFullW) >= (centerMaxX + minClearance)
        let chosenRightW = showPresetsLabel ? rightFullW : rightCompactW
        let rightStartX = width - chosenRightW

        // Estimate left cluster width (full "OpenScreen" wordmark vs compact brand emblem)
        let chatAndDiv: CGFloat = showChatButton ? 41 : 0
        let wordmarkFullW: CGFloat = 154
        let wordmarkCompactW: CGFloat = 62
        let fullLeftPillEnd = effLeading + chatAndDiv + wordmarkFullW
        let compactLeftPillEnd = effLeading + chatAndDiv + wordmarkCompactW

        let fullSlack = centerMinX - minClearance - fullLeftPillEnd - titlePad
        let showWordmarkText = fullSlack >= 80
        let chosenLeftPillEnd = showWordmarkText ? fullLeftPillEnd : compactLeftPillEnd
        let rawTitleSlack = centerMinX - minClearance - chosenLeftPillEnd - titlePad
        let maxTitleWidth = min(205, max(56, floor(rawTitleSlack)))
        let leftEndX = chosenLeftPillEnd + titlePad + maxTitleWidth

        // If even after compacting wordmark/presets (e.g. narrow FR window + blue Update pill),
        // true-centering would encroach on either cluster, switch to a collision-free 3-slot HStack.
        let leftWouldCollide = leftEndX > (centerMinX - minClearance)
        let rightWouldCollide = rightStartX < (centerMaxX + minClearance)
        let useBalancedHStack = leftWouldCollide || rightWouldCollide

        let resolvedMaxTitle: CGFloat
        let resolvedLeftEnd: CGFloat
        let resolvedCenterMin: CGFloat
        let resolvedCenterMax: CGFloat
        let resolvedRightStart: CGFloat
        if useBalancedHStack {
            let remainingForTitleAndSpacers = width - chosenLeftPillEnd - titlePad - centerWidth - chosenRightW - 24
            resolvedMaxTitle = min(205, max(44, floor(remainingForTitleAndSpacers)))
            resolvedLeftEnd = chosenLeftPillEnd + titlePad + resolvedMaxTitle
            let freeMiddle = max(0, width - resolvedLeftEnd - chosenRightW - centerWidth)
            resolvedCenterMin = resolvedLeftEnd + freeMiddle * 0.5
            resolvedCenterMax = resolvedCenterMin + centerWidth
            resolvedRightStart = width - chosenRightW
        } else {
            resolvedMaxTitle = maxTitleWidth
            resolvedLeftEnd = leftEndX
            resolvedCenterMin = centerMinX
            resolvedCenterMax = centerMaxX
            resolvedRightStart = rightStartX
        }

        return EditorTopBarLayout(
            availableWidth: width,
            tabWidth: tabWidth,
            centerWidth: centerWidth,
            showWordmarkText: showWordmarkText,
            showPresetsLabel: showPresetsLabel,
            maxTitleWidth: resolvedMaxTitle,
            titleLeadingPadding: titlePad,
            rightClusterSpacing: rightSpacing,
            leadingInset: effLeading,
            trailingInset: effTrailing,
            exportMinWidth: exportMinW,
            useBalancedHStack: useBalancedHStack,
            estimatedLeftEndX: resolvedLeftEnd,
            estimatedCenterMinX: resolvedCenterMin,
            estimatedCenterMaxX: resolvedCenterMax,
            estimatedRightStartX: resolvedRightStart
        )
    }
}

public struct EditorTopBar: View {
    @ObservedObject var controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var updater: NativeUpdateController = .shared
    @ObservedObject var capture: NativeScreenCaptureManager = .shared
    @Binding var openMenu: TopBarMenuKind
    public var onOpenExport: () -> Void
    public var onOpenSettings: () -> Void
    public var onOpenShortcuts: () -> Void
    public var onOpenRecordings: () -> Void
    public var onOpenProjectModal: () -> Void
    public var onOpenPermissions: () -> Void
    public var onImportVideo: () -> Void
    public var onSaveDiagnostics: () -> Void

    @State private var isEditingTitle = false
    @State private var draftTitle = ""

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        openMenu: Binding<TopBarMenuKind> = .constant(.none),
        onOpenExport: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onOpenShortcuts: @escaping () -> Void = {},
        onOpenRecordings: @escaping () -> Void = {},
        onOpenProjectModal: @escaping () -> Void = {},
        onOpenPermissions: @escaping () -> Void,
        onImportVideo: @escaping () -> Void,
        onSaveDiagnostics: @escaping () -> Void = {}
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self._openMenu = openMenu
        self.onOpenExport = onOpenExport
        self.onOpenSettings = onOpenSettings
        self.onOpenShortcuts = onOpenShortcuts
        self.onOpenRecordings = onOpenRecordings
        self.onOpenProjectModal = onOpenProjectModal
        self.onOpenPermissions = onOpenPermissions
        self.onImportVideo = onImportVideo
        self.onSaveDiagnostics = onSaveDiagnostics
    }

    static func modeTabWidth(_ i18n: LocalizationManager) -> CGFloat {
        let font = NSFont.systemFont(ofSize: 13, weight: .semibold)
        let widest = EditorMode.allCases.map { mode in
            (i18n.modeLabel(mode) as NSString).size(withAttributes: [.font: font]).width
        }.max() ?? 0
        return max(74, ceil(widest) + 24)
    }

    private var topBarLeadingInset: CGFloat {
        if #available(macOS 26, *) {
            return 90
        }
        return 82
    }

    private var topBarTrailingInset: CGFloat {
        if #available(macOS 26, *) {
            return 24
        }
        return 20
    }

    public var body: some View {
        let p = services.palette
        let snapshot = EditorTopBarSnapshot(
            mode: controller.mode,
            chatOpen: controller.chatOpen,
            projectTitle: controller.document.project.title,
            dirty: controller.dirty,
            canUndo: controller.canUndo,
            canRedo: controller.canRedo,
            isEmptyProject: controller.isEmptyProject,
            openMenu: openMenu,
            palette: p,
            locale: i18n.currentLocale,
            isManagedChannel: updater.isManagedChannel,
            preparedUpdateVersion: updater.preparedUpdate?.version,
            isRecordingOrSaving: capture.isRecording || capture.isSaving,
            isEditingTitle: isEditingTitle,
            draftTitle: draftTitle,
            leadingInset: topBarLeadingInset,
            trailingInset: topBarTrailingInset
        )
        EditorTopBarContentView(
            snapshot: snapshot,
            i18n: i18n,
            draftTitle: $draftTitle,
            onSelectMode: { mode in
                openMenu = .none
                controller.mode = mode
            },
            onToggleChat: {
                openMenu = .none
                withAnimation(.easeInOut(duration: 0.16)) {
                    controller.chatOpen.toggle()
                }
            },
            onToggleWordmark: {
                openMenu = (openMenu == .wordmark) ? .none : .wordmark
            },
            onStartEditingTitle: {
                draftTitle = controller.document.project.title
                isEditingTitle = true
            },
            onCommitTitle: {
                let trimmed = draftTitle.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    controller.mutate { $0.project.title = trimmed }
                }
                isEditingTitle = false
            },
            onCancelTitle: {
                isEditingTitle = false
            },
            onUndo: { controller.undo() },
            onRedo: { controller.redo() },
            onTogglePresets: {
                openMenu = (openMenu == .presets) ? .none : .presets
            },
            onOpenSettings: {
                openMenu = .none
                onOpenSettings()
            },
            onInstallUpdate: {
                openMenu = .none
                Task { @MainActor in
                    await updater.installPreparedUpdate(i18n: i18n)
                }
            },
            onExport: {
                guard !controller.isEmptyProject else { return }
                openMenu = .none
                onOpenExport()
            }
        )
        .equatable()
    }
}

/// Non-`timelineSec` value snapshot isolating `EditorTopBar` from 60Hz playback ticks.
private struct EditorTopBarSnapshot: Equatable, Sendable {
    let mode: EditorMode
    let chatOpen: Bool
    let projectTitle: String
    let dirty: Bool
    let canUndo: Bool
    let canRedo: Bool
    let isEmptyProject: Bool
    let openMenu: TopBarMenuKind
    let palette: ResolvedThemePalette
    let locale: String
    let isManagedChannel: Bool
    let preparedUpdateVersion: String?
    let isRecordingOrSaving: Bool
    let isEditingTitle: Bool
    let draftTitle: String
    let leadingInset: CGFloat
    let trailingInset: CGFloat
}

private struct EditorTopBarContentView: View, Equatable {
    let snapshot: EditorTopBarSnapshot
    let i18n: LocalizationManager
    @Binding var draftTitle: String
    let onSelectMode: @MainActor (EditorMode) -> Void
    let onToggleChat: @MainActor () -> Void
    let onToggleWordmark: @MainActor () -> Void
    let onStartEditingTitle: @MainActor () -> Void
    let onCommitTitle: @MainActor () -> Void
    let onCancelTitle: @MainActor () -> Void
    let onUndo: @MainActor () -> Void
    let onRedo: @MainActor () -> Void
    let onTogglePresets: @MainActor () -> Void
    let onOpenSettings: @MainActor () -> Void
    let onInstallUpdate: @MainActor () -> Void
    let onExport: @MainActor () -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.snapshot == rhs.snapshot
    }

    var body: some View {
        let p = snapshot.palette
        let baseTabWidth = EditorTopBar.modeTabWidth(i18n)
        let capsuleIconFg = p.isDark ? Color.white.opacity(0.86) : p.fg2
        let capsuleMutedFg = p.isDark ? Color.white.opacity(0.76) : p.fg2
        let capsuleDisabledFg = p.isDark ? Color.white.opacity(0.32) : p.muted.opacity(0.45)
        let capsuleDivider = p.isDark ? Color.white.opacity(0.16) : p.border
        let hasUpdatePill = !snapshot.isManagedChannel
            && snapshot.preparedUpdateVersion != nil
            && !snapshot.isRecordingOrSaving

        GeometryReader { geo in
            let layout = EditorTopBarLayout.compute(
                availableWidth: geo.size.width > 1 ? geo.size.width : 1440,
                baseTabWidth: baseTabWidth,
                showChatButton: snapshot.mode == .edit,
                hasUpdatePill: hasUpdatePill,
                isFrench: snapshot.locale.hasPrefix("fr"),
                leadingInset: snapshot.leadingInset,
                trailingInset: snapshot.trailingInset
            )

            let insets = layout.horizontalInsets(isRTL: i18n.isRTL)

            OpenScreenGlassContainer(spacing: 12) {
                if layout.useBalancedHStack {
                    HStack(spacing: 8) {
                        leftCluster(
                            layout: layout,
                            palette: p,
                            capsuleIconFg: capsuleIconFg,
                            capsuleMutedFg: capsuleMutedFg,
                            capsuleDivider: capsuleDivider
                        )
                        Spacer(minLength: 6)
                        modeSwitcher(
                            layout: layout,
                            palette: p,
                            capsuleMutedFg: capsuleMutedFg
                        )
                        Spacer(minLength: 6)
                        rightCluster(
                            layout: layout,
                            palette: p,
                            capsuleIconFg: capsuleIconFg,
                            capsuleDisabledFg: capsuleDisabledFg,
                            capsuleDivider: capsuleDivider
                        )
                    }
                    .padding(.leading, insets.leading)
                    .padding(.trailing, insets.trailing)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    ZStack {
                        modeSwitcher(
                            layout: layout,
                            palette: p,
                            capsuleMutedFg: capsuleMutedFg
                        )
                        HStack(spacing: 0) {
                            leftCluster(
                                layout: layout,
                                palette: p,
                                capsuleIconFg: capsuleIconFg,
                                capsuleMutedFg: capsuleMutedFg,
                                capsuleDivider: capsuleDivider
                            )
                            Spacer(minLength: 8)
                            rightCluster(
                                layout: layout,
                                palette: p,
                                capsuleIconFg: capsuleIconFg,
                                capsuleDisabledFg: capsuleDisabledFg,
                                capsuleDivider: capsuleDivider
                            )
                        }
                        .padding(.leading, insets.leading)
                        .padding(.trailing, insets.trailing)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .frame(height: 58)
        .background(p.bg)
        .osDefaultCursor()
    }

    private func modeSwitcher(
        layout: EditorTopBarLayout,
        palette p: ResolvedThemePalette,
        capsuleMutedFg: Color
    ) -> some View {
        // 3-equal-column Liquid Glass Mode Switch (`Media | Edit | Record`, h=36, concentric 18/3/15)
        HStack(spacing: 2) {
            ForEach(EditorMode.allCases, id: \.self) { m in
                let active = snapshot.mode == m
                Button {
                    onSelectMode(m)
                } label: {
                    Text(i18n.modeLabel(m))
                        .font(.system(size: 13, weight: active ? .semibold : .medium))
                        .foregroundStyle(active ? (p.isDark ? Color.white : p.fgEmphasis) : capsuleMutedFg)
                        .lineLimit(1)
                        .minimumScaleFactor(0.86)
                        .frame(width: layout.tabWidth, height: 30)
                        .contentShape(Rectangle())
                        .background {
                            if active {
                                Capsule(style: .continuous)
                                    .fill(p.isDark ? Color.white.opacity(0.18) : Color.white.opacity(0.92))
                                    .overlay(
                                        Capsule(style: .continuous)
                                            .strokeBorder(
                                                p.isDark ? Color.white.opacity(0.24) : Color.black.opacity(0.08),
                                                lineWidth: 0.75
                                            )
                                    )
                                    .shadow(
                                        color: .black.opacity(p.isDark ? 0.22 : 0.08),
                                        radius: 3,
                                        y: 1
                                    )
                            }
                        }
                }
                .buttonStyle(.osPlain)
            }
        }
        .padding(3)
        .openScreenGlassSurface(
            .controlPill,
            cornerRadius: 18,
            isCapsule: true,
            isDark: p.isDark,
            solidFill: p.surface1,
            solidBorder: p.border,
            shadowRadius: 8,
            shadowY: 2
        )
    }

    private func leftCluster(
        layout: EditorTopBarLayout,
        palette p: ResolvedThemePalette,
        capsuleIconFg: Color,
        capsuleMutedFg: Color,
        capsuleDivider: Color
    ) -> some View {
        HStack(spacing: 0) {
            // Left floating glass control cluster (`Chat toggle` + `OpenScreen` Wordmark trigger)
            HStack(spacing: 2) {
                if snapshot.mode == .edit {
                    Button {
                        onToggleChat()
                    } label: {
                        LucideIconView("panel-left", size: 16, strokeWidth: 2.0, fallback: "sidebar.left")
                            .foregroundStyle(snapshot.chatOpen ? p.brand : capsuleIconFg)
                            .frame(width: 30, height: 30)
                            .contentShape(Circle())
                            .background(
                                snapshot.chatOpen ? p.accentSoft : Color.clear,
                                in: Circle()
                            )
                    }
                    .buttonStyle(.osPlain)
                    .help(osNative: i18n.string("topbar.aiChat"))

                    Rectangle()
                        .fill(capsuleDivider)
                        .frame(width: 1, height: 16)
                        .padding(.horizontal, 4)
                }

                // Wordmark App Menu Trigger (`03_wordmark_menu.png`)
                Button {
                    onToggleWordmark()
                } label: {
                    HStack(spacing: layout.showWordmarkText ? 7 : 5) {
                        OpenScreenBrandMark(size: 22)
                        if layout.showWordmarkText {
                            Text("OpenScreen")
                                .font(.system(size: 14, weight: .semibold))
                                .foregroundStyle(p.isDark ? Color.white.opacity(0.96) : p.fgEmphasis)
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        LucideIconView("chevron-down", size: 12, strokeWidth: 2.0, fallback: "chevron.down")
                            .foregroundStyle(capsuleMutedFg)
                    }
                    .padding(.horizontal, layout.showWordmarkText ? 8 : 6)
                    .frame(height: 30)
                    .contentShape(Rectangle())
                    .background(
                        snapshot.openMenu == .wordmark ? (p.isDark ? Color.white.opacity(0.14) : p.fg.opacity(0.08)) : Color.clear,
                        in: Capsule(style: .continuous)
                    )
                }
                .buttonStyle(.osPlain)
                .help(osNative: "OpenScreen")
            }
            .padding(.horizontal, 4)
            .padding(.vertical, 3)
            .openScreenGlassSurface(
                .controlPill,
                cornerRadius: 18,
                isCapsule: true,
                isDark: p.isDark,
                solidFill: p.surface1,
                solidBorder: p.border,
                shadowRadius: 8,
                shadowY: 2
            )

            // Inline Project Title (plain text until clicked) + 7px save dot
            HStack(spacing: 7) {
                if snapshot.isEditingTitle {
                    TextField(i18n.string("topbar.projectTitle"), text: $draftTitle)
                        .onSubmit {
                            onCommitTitle()
                        }
                        .onExitCommand {
                            onCancelTitle()
                        }
                        .textFieldStyle(.plain)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.fg2)
                        .frame(width: min(148, max(72, layout.maxTitleWidth - 16)))
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .background(p.surface2, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        .osTextCursor()
                } else {
                    Text(snapshot.projectTitle)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(p.isDark ? Color.white.opacity(0.84) : p.fg2)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .osInteractiveCursor()
                        .onTapGesture {
                            onStartEditingTitle()
                        }
                        .help(osNative: i18n.string("topbar.projectTitle"))
                }

                Circle()
                    .fill(snapshot.dirty ? p.warn : p.brand)
                    .frame(width: 7, height: 7)
                    .help(osNative: snapshot.dirty ? i18n.string("topbar.unsaved") : i18n.string("topbar.saved"))
            }
            .frame(maxWidth: layout.maxTitleWidth, alignment: .leading)
            .padding(.leading, layout.titleLeadingPadding)
            .layoutPriority(-1)
        }
    }

    private func rightCluster(
        layout: EditorTopBarLayout,
        palette p: ResolvedThemePalette,
        capsuleIconFg: Color,
        capsuleDisabledFg: Color,
        capsuleDivider: Color
    ) -> some View {
        // Right cluster: floating Liquid Glass `Undo | Redo | Presets` capsule + Update + Emerald Export CTA
        HStack(spacing: layout.rightClusterSpacing) {
            HStack(spacing: 2) {
                Button {
                    onUndo()
                } label: {
                    LucideIconView("undo-2", size: 15, strokeWidth: 2.0, fallback: "arrow.uturn.backward")
                        .foregroundStyle(snapshot.canUndo ? capsuleIconFg : capsuleDisabledFg)
                        .frame(width: 30, height: 30)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .disabled(!snapshot.canUndo)
                .help(osNative: i18n.string("topbar.undo"))

                Button {
                    onRedo()
                } label: {
                    LucideIconView("redo-2", size: 15, strokeWidth: 2.0, fallback: "arrow.uturn.forward")
                        .foregroundStyle(snapshot.canRedo ? capsuleIconFg : capsuleDisabledFg)
                        .frame(width: 30, height: 30)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .disabled(!snapshot.canRedo)
                .help(osNative: i18n.string("topbar.redo"))

                Rectangle()
                    .fill(capsuleDivider)
                    .frame(width: 1, height: 16)
                    .padding(.horizontal, 4)

                // Presets Popover trigger (`04_presets_menu.png`)
                Button {
                    onTogglePresets()
                } label: {
                    HStack(spacing: layout.showPresetsLabel ? 6 : 0) {
                        LucideIconView("swatch-book", size: 14, strokeWidth: 2.0, fallback: "swatchpalette")
                        if layout.showPresetsLabel {
                            Text(i18n.string("topbar.presets"))
                                .font(.system(size: 13, weight: .medium))
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                    }
                    .foregroundStyle(p.isDark ? Color.white.opacity(0.92) : p.fg2)
                    .padding(.horizontal, layout.showPresetsLabel ? 10 : 8)
                    .frame(height: 30)
                    .contentShape(Rectangle())
                    .background(
                        snapshot.openMenu == .presets ? (p.isDark ? Color.white.opacity(0.14) : p.fg.opacity(0.08)) : Color.clear,
                        in: Capsule(style: .continuous)
                    )
                }
                .buttonStyle(.osPlain)
                .help(osNative: i18n.string("topbar.presets"))

                Rectangle()
                    .fill(capsuleDivider)
                    .frame(width: 1, height: 16)
                    .padding(.horizontal, layout.availableWidth < 1040 ? 2 : 4)

                // Promoted Settings gear button (`topbar.settings`, Cmd+,)
                Button {
                    onOpenSettings()
                } label: {
                    LucideIconView("settings", size: 15, strokeWidth: 2.0, fallback: "gearshape")
                        .foregroundStyle(capsuleIconFg)
                        .frame(width: 30, height: 30)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.osPlain)
                .accessibilityIdentifier("topbar.settings")
                .help(osNative: LocalizationManager.pick(
                    locale: snapshot.locale,
                    en: "Settings (⌘,)",
                    fr: "Paramètres (⌘,)",
                    fa: "تنظیمات (⌘,)"
                ))
            }
            .padding(.horizontal, 4)
            .padding(.vertical, 3)
            .openScreenGlassSurface(
                .controlPill,
                cornerRadius: 18,
                isCapsule: true,
                isDark: p.isDark,
                solidFill: p.surface1,
                solidBorder: p.border,
                shadowRadius: 8,
                shadowY: 2
            )

            // Blue self-update pill just before Export when an update is available/ready (`manual-e2e-checklist.md:987`)
            if !snapshot.isManagedChannel,
               let preparedVersion = snapshot.preparedUpdateVersion,
               !snapshot.isRecordingOrSaving {
                Button {
                    onInstallUpdate()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("download", size: 14, strokeWidth: 2.2, fallback: "arrow.down.circle.fill")
                        Text(LocalizationManager.pick(
                            locale: snapshot.locale,
                            en: "Update v\(preparedVersion)",
                            fr: "Maj v\(preparedVersion)",
                            fa: "به‌روزرسانی v\(preparedVersion)"
                        ))
                            .font(.system(size: 12.5, weight: .semibold))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .foregroundStyle(.white)
                    .padding(.horizontal, layout.availableWidth < 1100 ? 9 : 12)
                    .frame(height: 34)
                    .contentShape(Rectangle())
                    .background(
                        Color(red: 0x25 / 255.0, green: 0x63 / 255.0, blue: 0xeb / 255.0),
                        in: Capsule(style: .continuous)
                    )
                }
                .buttonStyle(.osPlain)
                .help(osNative: LocalizationManager.pick(
                    locale: snapshot.locale,
                    en: "Install OpenScreen v\(preparedVersion)",
                    fr: "Installer OpenScreen v\(preparedVersion)",
                    fa: "نصب OpenScreen v\(preparedVersion)"
                ))
            }

            // Sole solid mint CTA: Export (disabled when project has no clips)
            Button {
                onExport()
            } label: {
                HStack(spacing: 6) {
                    LucideIconView("download", size: 15, strokeWidth: 2.2, fallback: "square.and.arrow.up")
                    Text(i18n.string("topbar.export"))
                        .font(.system(size: 13, weight: .semibold))
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                }
                .foregroundStyle(snapshot.isEmptyProject ? p.muted : p.accentOn)
                .padding(.horizontal, layout.availableWidth < 1100 ? 12 : 15)
                .frame(minWidth: layout.exportMinWidth, minHeight: 34, maxHeight: 34)
                .contentShape(Rectangle())
                .background(
                    snapshot.isEmptyProject ? p.surface2 : p.brand,
                    in: Capsule(style: .continuous)
                )
                .overlay(
                    Capsule(style: .continuous)
                        .stroke(snapshot.isEmptyProject ? p.border : Color.clear, lineWidth: 1)
                )
            }
            .buttonStyle(.osPlain)
            .disabled(snapshot.isEmptyProject)
            .help(osNative: i18n.string("topbar.export"))
        }
        .fixedSize(horizontal: true, vertical: false)
    }
}

/// Official OpenScreen brand emblem (`src/assets/openscreen-mark.png`), with vector fallback if the PNG is absent.
public struct OpenScreenBrandMark: View {
    public let size: CGFloat

    public init(size: CGFloat = 24) {
        self.size = size
    }

    public var body: some View {
        Group {
            if let img = BundledAssetLoader.shared.brandMarkImage() {
                Image(nsImage: img)
                    .resizable()
                    .interpolation(.high)
                    .antialiased(true)
                    .scaledToFit()
            } else {
                Image(systemName: "camera.aperture")
                    .resizable()
                    .scaledToFit()
                    .foregroundStyle(ResolvedThemePalette.brandGreen)
            }
        }
        .frame(width: size, height: size)
        .clipShape(Circle())
    }
}

/// Keep the full candidate label visible next to the About action.
public struct WordmarkAppMenuView: View {
    private enum MenuItem: Equatable {
        case newProject
        case openProject
        case manageRecordings
        case saveProject
        case shortcuts
        case aiSettings
        case themeToggle
        case language
        case checkUpdates
        case about
        case saveDiagnostics
        case starGithub
    }

    public static func shouldShowCheckForUpdates(isManagedChannel: Bool, isRecording: Bool) -> Bool {
        !isManagedChannel && !isRecording
    }

    @MainActor
    public static func visibleItemCount(
        isManagedChannel: Bool = NativeUpdateController.isManagedChannel,
        isRecording: Bool? = nil
    ) -> Int {
        let recording = isRecording ?? (NativeScreenCaptureManager.shared.isRecording || NativeScreenCaptureManager.shared.isSaving)
        return shouldShowCheckForUpdates(isManagedChannel: isManagedChannel, isRecording: recording) ? 12 : 11
    }

    @MainActor
    public static var itemCount: Int {
        visibleItemCount()
    }

    let controller: AppDocumentController
    @ObservedObject var i18n: LocalizationManager
    @ObservedObject var services: AppServicesStore
    @ObservedObject var updater: NativeUpdateController = .shared
    @ObservedObject var capture: NativeScreenCaptureManager = .shared
    @Binding var highlightedIndex: Int
    @Binding var activateHighlightNonce: Int
    public var onNewProjectModal: (() -> Void)?
    public var onOpenProjectModal: () -> Void
    public var onOpenRecordings: () -> Void
    public var onOpenShortcuts: () -> Void
    public var onOpenSettings: () -> Void
    public var onSaveDiagnostics: () -> Void
    public var onClose: () -> Void

    @State private var showLangList = false

    public init(
        controller: AppDocumentController,
        i18n: LocalizationManager,
        services: AppServicesStore = .shared,
        highlightedIndex: Binding<Int> = .constant(-1),
        activateHighlightNonce: Binding<Int> = .constant(0),
        onNewProjectModal: (() -> Void)? = nil,
        onOpenProjectModal: @escaping () -> Void,
        onOpenRecordings: @escaping () -> Void,
        onOpenShortcuts: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onSaveDiagnostics: @escaping () -> Void,
        onClose: @escaping () -> Void
    ) {
        self.controller = controller
        self.i18n = i18n
        self.services = services
        self._highlightedIndex = highlightedIndex
        self._activateHighlightNonce = activateHighlightNonce
        self.onNewProjectModal = onNewProjectModal
        self.onOpenProjectModal = onOpenProjectModal
        self.onOpenRecordings = onOpenRecordings
        self.onOpenShortcuts = onOpenShortcuts
        self.onOpenSettings = onOpenSettings
        self.onSaveDiagnostics = onSaveDiagnostics
        self.onClose = onClose
    }

    private var showCheckUpdates: Bool {
        Self.shouldShowCheckForUpdates(
            isManagedChannel: updater.isManagedChannel,
            isRecording: capture.isRecording || capture.isSaving
        )
    }

    private var visibleItems: [MenuItem] {
        var items: [MenuItem] = [
            .newProject,
            .openProject,
            .manageRecordings,
            .saveProject,
            .aiSettings,
            .shortcuts,
            .themeToggle,
            .language,
        ]
        if showCheckUpdates {
            items.append(.checkUpdates)
        }
        items.append(contentsOf: [.about, .saveDiagnostics, .starGithub])
        return items
    }

    private func rowIndex(of item: MenuItem) -> Int {
        visibleItems.firstIndex(of: item) ?? -1
    }

    private func triggerItem(_ item: MenuItem) {
        switch item {
        case .newProject:
            if let onNewProjectModal {
                onClose()
                onNewProjectModal()
            } else {
                controller.createProject(title: i18n.pick(
                    en: "Untitled project",
                    fr: "Projet sans titre",
                    fa: "پروژهٔ بدون عنوان"
                ))
                onClose()
            }
        case .openProject:
            onClose()
            onOpenProjectModal()
        case .manageRecordings:
            onClose()
            onOpenRecordings()
        case .saveProject:
            controller.saveProject()
            onClose()
        case .shortcuts:
            onClose()
            onOpenShortcuts()
        case .aiSettings:
            onClose()
            onOpenSettings()
        case .themeToggle:
            services.darkMode.toggle()
            onClose()
        case .language:
            showLangList.toggle()
        case .checkUpdates:
            guard showCheckUpdates else {
                onClose()
                return
            }
            updater.checkManuallyAndPresent(i18n: i18n)
            onClose()
        case .about:
            NSApp.orderFrontStandardAboutPanel(options: [.applicationVersion: AppVersion.current])
            onClose()
        case .saveDiagnostics:
            onClose()
            onSaveDiagnostics()
        case .starGithub:
            if let url = URL(string: "https://github.com/getopenscreen/openscreen") {
                NSWorkspace.shared.open(url)
            }
            onClose()
        }
    }

    public var body: some View {
        let p = services.palette
        let items = visibleItems
        let iconFg = p.isDark ? Color.white.opacity(0.84) : p.fg2
        let titleFg = p.isDark ? Color.white.opacity(0.96) : p.fgEmphasis
        let secondaryFg = p.isDark ? Color.white.opacity(0.78) : p.fg2
        let dividerColor = p.isDark ? Color.white.opacity(0.14) : p.borderSoft
        let highlightBg = p.isDark ? Color.white.opacity(0.14) : p.fg.opacity(0.08)

        VStack(alignment: .leading, spacing: 2) {
            menuRow(index: rowIndex(of: .newProject), icon: "folder-plus", fallback: "plus.rectangle.on.folder", title: i18n.string("menu.newProject"), palette: p) {
                triggerItem(.newProject)
            }
            menuRow(index: rowIndex(of: .openProject), icon: "folder-open", fallback: "folder", title: i18n.string("menu.openProject"), palette: p) {
                triggerItem(.openProject)
            }
            menuRow(index: rowIndex(of: .manageRecordings), icon: "hard-drive", fallback: "internaldrive", title: i18n.string("menu.manageRecordings"), palette: p) {
                triggerItem(.manageRecordings)
            }
            menuRow(index: rowIndex(of: .saveProject), icon: "save", fallback: "square.and.arrow.down", title: i18n.string("menu.saveProject"), palette: p) {
                triggerItem(.saveProject)
            }

            Divider().overlay(dividerColor).padding(.vertical, 5)

            Button {
                triggerItem(.aiSettings)
            } label: {
                HStack(spacing: 10) {
                    LucideIconView("settings", size: 15, strokeWidth: 1.9, fallback: "gearshape")
                        .foregroundStyle(iconFg)
                    Text(i18n.string("menu.settings"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(titleFg)
                    Spacer()
                    Text("⌘,")
                        .font(.system(size: 11.5, weight: .medium, design: .monospaced))
                        .foregroundStyle(secondaryFg)
                }
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(
                    highlightedIndex == rowIndex(of: .aiSettings) ? highlightBg : Color.clear,
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)
            menuRow(index: rowIndex(of: .shortcuts), icon: "keyboard", fallback: "keyboard", title: i18n.string("menu.shortcuts"), palette: p) {
                triggerItem(.shortcuts)
            }
            menuRow(
                index: rowIndex(of: .themeToggle),
                icon: services.darkMode ? "sun" : "moon",
                fallback: services.darkMode ? "sun.max" : "moon",
                title: services.darkMode ? i18n.string("menu.switchToLight") : i18n.string("menu.switchToDark"),
                palette: p
            ) {
                triggerItem(.themeToggle)
            }
            Button {
                triggerItem(.language)
            } label: {
                HStack(spacing: 10) {
                    LucideIconView("languages", size: 15, strokeWidth: 1.9, fallback: "globe")
                        .foregroundStyle(iconFg)
                    Text(i18n.string("menu.changeLanguage"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(titleFg)
                    Spacer()
                    Text(i18n.descriptor.nativeName)
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(secondaryFg)
                    LucideIconView("chevron-down", size: 13, strokeWidth: 1.9, fallback: "chevron.down")
                        .foregroundStyle(secondaryFg)
                }
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(
                    highlightedIndex == rowIndex(of: .language) ? highlightBg : Color.clear,
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)

            if showLangList {
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(LocalizationManager.supportedLocales) { loc in
                            Button {
                                i18n.currentLocale = loc.code
                                showLangList = false
                                onClose()
                            } label: {
                                HStack {
                                    Text("\(loc.nativeName) (\(loc.shortCode))")
                                        .font(.system(size: 12, weight: i18n.currentLocale == loc.code ? .semibold : .regular))
                                        .foregroundStyle(i18n.currentLocale == loc.code ? p.brand : titleFg)
                                    Spacer()
                                    if i18n.currentLocale == loc.code {
                                        LucideIconView("check", size: 12, strokeWidth: 2.2, fallback: "checkmark")
                                            .foregroundStyle(p.brand)
                                    }
                                }
                                .padding(.horizontal, 12)
                                .padding(.vertical, 4)
                            }
                            .buttonStyle(.osPlain)
                        }
                    }
                }
                .frame(maxHeight: 140)
            }

            Divider().overlay(dividerColor).padding(.vertical, 5)

            if showCheckUpdates {
                menuRow(index: rowIndex(of: .checkUpdates), icon: "refresh-cw", fallback: "arrow.clockwise", title: i18n.string("menu.checkUpdates"), palette: p) {
                    triggerItem(.checkUpdates)
                }
            }
            Button {
                triggerItem(.about)
            } label: {
                HStack(spacing: 10) {
                    LucideIconView("info", size: 15, strokeWidth: 1.9, fallback: "info.circle")
                        .foregroundStyle(iconFg)
                    Text(i18n.string("menu.about"))
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(titleFg)
                    Spacer()
                    Text(AppVersion.current)
                        .font(.system(size: 12, weight: .medium, design: .monospaced))
                        .foregroundStyle(secondaryFg)
                        .fixedSize(horizontal: true, vertical: false)
                }
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(
                    highlightedIndex == rowIndex(of: .about) ? highlightBg : Color.clear,
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(.osPlain)

            menuRow(index: rowIndex(of: .saveDiagnostics), icon: "life-buoy", fallback: "lifepreserver", title: i18n.string("menu.saveDiagnostics"), palette: p) {
                triggerItem(.saveDiagnostics)
            }
            menuRow(index: rowIndex(of: .starGithub), icon: "star", fallback: "star", title: i18n.string("menu.starGithub"), palette: p) {
                triggerItem(.starGithub)
            }
        }
        .padding(8)
        .frame(width: 288)
        .openScreenGlassSurface(
            .popoverChrome,
            cornerRadius: 14,
            isDark: p.isDark,
            solidFill: p.surface,
            solidBorder: p.border,
            shadowRadius: 20,
            shadowY: 8
        )
        .osDefaultCursor()
        .onChange(of: activateHighlightNonce) { _ in
            if items.indices.contains(highlightedIndex) {
                triggerItem(items[highlightedIndex])
            }
        }
    }

    private func menuRow(index: Int, icon: String, fallback: String, title: String, palette p: ResolvedThemePalette, action: @escaping () -> Void) -> some View {
        let iconFg = p.isDark ? Color.white.opacity(0.84) : p.fg2
        let titleFg = p.isDark ? Color.white.opacity(0.96) : p.fgEmphasis
        let highlightBg = p.isDark ? Color.white.opacity(0.14) : p.fg.opacity(0.08)
        return Button(action: action) {
            HStack(spacing: 10) {
                LucideIconView(icon, size: 15, strokeWidth: 1.9, fallback: fallback)
                    .foregroundStyle(iconFg)
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(titleFg)
                Spacer()
            }
            .padding(.horizontal, 10)
            .frame(height: 34)
            .background(
                highlightedIndex == index ? highlightBg : Color.clear,
                in: RoundedRectangle(cornerRadius: 8, style: .continuous)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.osPlain)
    }
}
