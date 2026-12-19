import AppKit
import AVFoundation
import Foundation
import OpenScreenCoreBridge
import SwiftUI
import UniformTypeIdentifiers

/// The reference is local. Saving it and recording it never call a provider.
@MainActor
private final class PresenterCapture: NSObject, ObservableObject, AVCaptureFileOutputRecordingDelegate {
    @Published var preview: AVCaptureSession?
    @Published var countdown: Int?
    @Published var working = false
    @Published var message: String?
    @Published var profile: NativePresenter?
    var onSaved: (() -> Void)?
    private var timer: Timer?
    private var output: AVCaptureMovieFileOutput?
    private var cancelled = false
    private var locale = "en"
    private var folder: URL?

    func load(_ locale: String) {
        self.locale = locale
        do { profile = try NativePresenter.profile(locale: locale) }
        catch { message = error.localizedDescription }
    }

    private var fr: Bool { locale.hasPrefix("fr") }

    func capture(camera: String?, mic: String?) {
        guard !working else { return }
        guard let camera, let mic, let lens = AVCaptureDevice(uniqueID: camera),
              let microphone = AVCaptureDevice(uniqueID: mic) else {
            message = fr ? "Vérifiez la caméra et le micro." : "Check the camera and microphone."
            return
        }
        working = true
        message = nil
        cancelled = false
        Task {
            guard await AVCaptureDevice.requestAccess(for: .video),
                  await AVCaptureDevice.requestAccess(for: .audio) else {
                message = fr ? "Autorisez la caméra et le micro dans Réglages Système." :
                    "Allow camera and microphone access in System Settings."
                working = false
                return
            }
            guard !cancelled else { return }
            do {
                let capture = AVCaptureSession()
                let writer = AVCaptureMovieFileOutput()
                for device in [lens, microphone] {
                    let input = try AVCaptureDeviceInput(device: device)
                    guard capture.canAddInput(input) else { throw CocoaError(.fileReadNoPermission) }
                    capture.addInput(input)
                }
                if capture.canSetSessionPreset(.hd1280x720) { capture.sessionPreset = .hd1280x720 }
                guard capture.canAddOutput(writer) else { throw CocoaError(.fileWriteUnknown) }
                capture.addOutput(writer)
                let dir = FileManager.default.temporaryDirectory.appendingPathComponent("OpenScreen-\(UUID().uuidString)")
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
                folder = dir
                output = writer
                preview = capture
                let seconds = profile?.seconds ?? 10
                writer.maxRecordedDuration = CMTime(seconds: seconds, preferredTimescale: 600)
                capture.startRunning()
                guard capture.isRunning else { throw CocoaError(.fileReadUnknown) }
                writer.startRecording(to: dir.appendingPathComponent("capture.mov"), recordingDelegate: self)
                countdown = Int(seconds)
                timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
                    Task { @MainActor in
                        guard let self, let output = self.output else { return }
                        self.countdown = Int(ceil(max(0, seconds - output.recordedDuration.seconds)))
                    }
                }
            } catch {
                message = error.localizedDescription
                stopDevices()
                cleanUp()
            }
        }
    }

    nonisolated func fileOutput(_ output: AVCaptureFileOutput, didFinishRecordingTo url: URL,
                                from connections: [AVCaptureConnection], error: Error?) {
        Task { @MainActor in
            stopDevices()
            defer { cleanUp() }
            guard !cancelled else { return }
            if let error, (error as NSError).userInfo[AVErrorRecordingSuccessfullyFinishedKey] as? Bool != true {
                message = error.localizedDescription
                return
            }
            let language = locale
            do {
                profile = try await Task.detached {
                    try NativePresenter.profile(locale: language, capture: url)
                }.value
                message = fr ? "Prise enregistrée sur ce Mac." : "Recording saved on this Mac."
                onSaved?()
            } catch { message = error.localizedDescription }
        }
    }

    private func cleanUp() {
        if let folder { try? FileManager.default.removeItem(at: folder) }
        folder = nil
        working = false
    }

    private func stopDevices() {
        timer?.invalidate()
        timer = nil
        countdown = nil
        preview?.stopRunning()
        preview = nil
        output = nil
    }

    func cancel() {
        cancelled = true
        if let output, output.isRecording { output.stopRecording() }
        else if countdown != nil { stopDevices(); cleanUp() }
    }
}

@MainActor
struct NarrationSettingsView: View {
    @ObservedObject var settings: SettingsViewModel
    let locale: String
    var showKeyField: Bool = true
    var onProfileChanged: (() -> Void)? = nil
    @StateObject private var capture = PresenterCapture()
    @StateObject private var devices = WebcamCaptureManager()
    @State private var diskProfile = AvatarProfileRecord()
    @State private var key = ""
    @State private var saved = false
    @State private var expanded = false
    @State private var isImporting = false
    @State private var statusMessage: String?

    private var fr: Bool { locale.hasPrefix("fr") }
    private var account: String { OpenScreenSecretAccounts.llmProvider("fal") }

    private var hasAnyReference: Bool {
        diskProfile.hasPortrait || diskProfile.hasVoiceSample || diskProfile.hasVideoSample || (capture.profile?.ready == true)
    }

    private var statusBadgeText: String {
        if (diskProfile.hasVideoSample || diskProfile.hasPortrait) && diskProfile.hasVoiceSample {
            return fr ? "Vidéo et voix prêtes" : "Video & voice ready"
        }
        if diskProfile.hasVoiceSample {
            return fr ? "Voix prête" : "Voice ready"
        }
        if diskProfile.hasPortrait || capture.profile?.ready == true {
            return fr ? "Portrait prêt" : "Portrait ready"
        }
        return fr ? "Optionnel" : "Optional"
    }

    private var statusBadgeReady: Bool {
        diskProfile.hasPortrait || diskProfile.hasVoiceSample || (capture.profile?.ready == true)
    }

    var body: some View {
        let p = settings.services.palette
        VStack(alignment: .leading, spacing: 10) {
            if showKeyField {
                Label(fr ? "Voix et synchronisation labiale" : "Voice & lip-sync", systemImage: "waveform")
                    .font(.system(size: 14, weight: .semibold))
                HStack {
                    SecureField(saved ? (fr ? "Clé fal.ai enregistrée" : "fal.ai key stored") :
                                    (fr ? "Clé API fal.ai" : "fal.ai API key"), text: $key)
                        .osTextCursor()
                    Button(fr ? "Enregistrer" : "Save") {
                        do {
                            try settings.secretStore.setSecret(account: account, value: key.trimmingCharacters(in: .whitespacesAndNewlines))
                            key = ""
                            saved = true
                        } catch { settings.statusBanner = error.localizedDescription }
                    }
                    .buttonStyle(.osBordered)
                    .disabled(key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    if saved {
                        Button(fr ? "Retirer" : "Remove") {
                            do {
                                try settings.secretStore.deleteSecret(account: account)
                                saved = false
                            } catch { settings.statusBanner = error.localizedDescription }
                        }
                        .buttonStyle(.osBordered)
                    }
                }
            }

            // Reference header & portrait preview + quick import/delete actions
            HStack(alignment: .center, spacing: 12) {
                if let portraitPath = diskProfile.portraitPath,
                   let img = NSImage(contentsOfFile: portraitPath) {
                    Image(nsImage: img)
                        .resizable()
                        .scaledToFill()
                        .frame(width: 46, height: 46)
                        .clipShape(RoundedRectangle(cornerRadius: 9))
                        .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.brand.opacity(0.6), lineWidth: 1.5))
                } else {
                    ZStack {
                        RoundedRectangle(cornerRadius: 9)
                            .fill(p.surface2)
                            .frame(width: 46, height: 46)
                        LucideIconView("user", size: 20, strokeWidth: 1.8, fallback: "person.crop.rectangle")
                            .foregroundStyle(p.muted)
                    }
                    .overlay(RoundedRectangle(cornerRadius: 9).stroke(p.border, lineWidth: 1))
                }

                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 8) {
                        Text(fr ? "Référence caméra et voix (10 s)" : "Camera & Voice Reference (10 s)")
                            .font(.system(size: 13.5, weight: .semibold))
                            .foregroundStyle(p.fgEmphasis)
                        Text(statusBadgeText)
                            .font(.system(size: 10.5, weight: .semibold))
                            .foregroundStyle(statusBadgeReady ? p.brand : p.muted)
                            .padding(.horizontal, 8)
                            .padding(.vertical, 2)
                            .background(statusBadgeReady ? p.accentSoft : p.surface2, in: Capsule())
                    }
                    Text(referenceDetailLine)
                        .font(.system(size: 11.5))
                        .foregroundStyle(p.muted)
                        .lineLimit(2)
                }

                Spacer()
            }

            // Quick actions row: Import Voice / Import Portrait / Record 10s / Delete Reference
            HStack(spacing: 8) {
                Button {
                    expanded.toggle()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("video", size: 12.5, strokeWidth: 2.0, fallback: "video")
                        Text(expanded
                            ? (fr ? "Masquer la capture" : "Hide Capture")
                            : (fr ? "Enregistrer 10 s…" : "Record 10 s…"))
                    }
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(p.fgEmphasis)
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .background(expanded ? p.accentSoft : p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(expanded ? p.brand : p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .disabled(isImporting)

                Button {
                    importVoiceFromPanel()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("upload", size: 12, strokeWidth: 2.0, fallback: "waveform.badge.plus")
                        Text(fr ? "Importer voix…" : "Import Voice…")
                    }
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .disabled(isImporting || capture.working)

                Button {
                    importPortraitFromPanel()
                } label: {
                    HStack(spacing: 5) {
                        LucideIconView("image", size: 12, strokeWidth: 2.0, fallback: "photo")
                        Text(fr ? "Importer portrait…" : "Import Portrait…")
                    }
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(p.fg2)
                    .padding(.horizontal, 10)
                    .frame(height: 30)
                    .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).stroke(p.border, lineWidth: 1))
                }
                .buttonStyle(.osPlain)
                .disabled(isImporting || capture.working)

                Spacer()

                if hasAnyReference {
                    Button {
                        deleteReference()
                    } label: {
                        HStack(spacing: 4) {
                            LucideIconView("trash-2", size: 12, strokeWidth: 2.0, fallback: "trash")
                            Text(fr ? "Supprimer" : "Delete")
                        }
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(p.danger)
                        .padding(.horizontal, 9)
                        .frame(height: 30)
                        .background(p.danger.opacity(0.1), in: RoundedRectangle(cornerRadius: 8))
                    }
                    .buttonStyle(.osPlain)
                    .disabled(isImporting || capture.working)
                }
            }

            if isImporting {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(fr ? "Conversion de l'échantillon vocal…" : "Converting voice sample…")
                        .font(.caption)
                        .foregroundStyle(p.muted)
                }
            } else if let msg = statusMessage ?? capture.message {
                Text(msg)
                    .font(.caption)
                    .foregroundStyle(p.muted)
            }

            if expanded {
                VStack(alignment: .leading, spacing: 10) {
                    Divider().overlay(p.borderSoft)
                    if let profile = capture.profile {
                        Text(profile.instruction)
                            .font(.caption)
                            .foregroundStyle(p.muted)
                        Text(profile.script)
                            .font(.system(size: 14, weight: .medium))
                            .foregroundStyle(p.fgEmphasis)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(p.surface2, in: RoundedRectangle(cornerRadius: 8))
                    }
                    Picker(fr ? "Caméra" : "Camera", selection: $devices.selectedCameraId) {
                        ForEach(devices.cameras, id: \.id) { device in
                            Text(device.name).tag(Optional(device.id))
                        }
                    }
                    .osInteractiveCursor()
                    .disabled(capture.working)
                    Picker(fr ? "Micro" : "Microphone", selection: $devices.selectedMicrophoneId) {
                        ForEach(devices.microphones, id: \.id) { device in
                            Text(device.name).tag(Optional(device.id))
                        }
                    }
                    .osInteractiveCursor()
                    .disabled(capture.working)
                    if let session = capture.preview {
                        CameraPreviewLayerView(session: session)
                            .frame(height: 154)
                            .clipShape(RoundedRectangle(cornerRadius: 9))
                    }
                    HStack(spacing: 10) {
                        if let left = capture.countdown {
                            Text("\(left) s")
                                .font(.system(size: 13, weight: .semibold, design: .monospaced))
                                .foregroundStyle(p.brand)
                            Button(fr ? "Annuler" : "Cancel") { capture.cancel() }
                                .buttonStyle(.osBordered)
                                .controlSize(.small)
                        } else if capture.working {
                            ProgressView().controlSize(.small)
                        } else {
                            Button(fr ? "Enregistrer 10 s" : "Record 10 s") {
                                statusMessage = nil
                                capture.capture(camera: devices.selectedCameraId, mic: devices.selectedMicrophoneId)
                            }
                            .buttonStyle(.osBorderedProminent)
                            .tint(p.brand)
                            .controlSize(.small)
                        }
                    }
                }
                .padding(.top, 4)
            }
        }
        .onAppear {
            capture.onSaved = {
                reloadDiskProfile()
                onProfileChanged?()
            }
            capture.load(locale)
            reloadDiskProfile()
            saved = (try? settings.secretStore.getSecret(account: account))?.isEmpty == false
        }
        .onDisappear { capture.cancel() }
    }

    private var referenceDetailLine: String {
        var parts: [String] = []
        if diskProfile.hasVoiceSample {
            if let dur = diskProfile.voiceDurationSec, dur > 0 {
                parts.append(String(format: fr ? "Échantillon vocal (%.1fs)" : "Voice sample (%.1fs)", dur))
            } else {
                parts.append(fr ? "Échantillon vocal enregistré" : "Voice sample saved")
            }
        }
        if diskProfile.hasPortrait {
            parts.append(fr ? "Portrait enregistré" : "Portrait saved")
        }
        if diskProfile.hasIdleLoop {
            parts.append(fr ? "Boucle Idle prête" : "Idle loop ready")
        }
        if parts.isEmpty {
            return fr
                ? "Enregistrez 10 s au micro/caméra ou importez une voix / photo pour cloner votre voix et animer votre avatar."
                : "Record a 10 s mic/camera take or import a voice file & portrait to clone your voice and drive your avatar."
        }
        return parts.joined(separator: " · ")
    }

    private func reloadDiskProfile() {
        diskProfile = AvatarProfileDiskStore.load(configDir: settings.services.configDir)
    }

    private func importVoiceFromPanel() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = [.audio, .wav, .mp3, .mpeg4Audio, .movie, .mpeg4Movie, .quickTimeMovie]
        panel.title = fr ? "Importer un échantillon vocal" : "Import Voice Sample"
        guard panel.runModal() == .OK, let url = panel.url else { return }

        isImporting = true
        statusMessage = nil
        let configDir = settings.services.configDir
        Task { @MainActor in
            defer { isImporting = false }
            do {
                diskProfile = try await AvatarProfileDiskStore.importVoiceSample(from: url, configDir: configDir)
                capture.load(locale)
                statusMessage = fr
                    ? "Échantillon vocal importé (clones en cache réinitialisés)."
                    : "Voice sample imported (cached voice clones reset)."
                onProfileChanged?()
            } catch {
                statusMessage = error.localizedDescription
            }
        }
    }

    private func importPortraitFromPanel() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        var types: [UTType] = [.png, .jpeg]
        if let webp = UTType(filenameExtension: "webp") {
            types.append(webp)
        }
        panel.allowedContentTypes = types
        panel.title = fr ? "Importer un portrait avatar" : "Import Avatar Portrait"
        guard panel.runModal() == .OK, let url = panel.url else { return }

        do {
            diskProfile = try AvatarProfileDiskStore.importPortrait(from: url, configDir: settings.services.configDir)
            capture.load(locale)
            statusMessage = fr ? "Portrait importé localement." : "Portrait saved locally."
            onProfileChanged?()
        } catch {
            statusMessage = error.localizedDescription
        }
    }

    private func deleteReference() {
        do {
            diskProfile = try AvatarProfileDiskStore.clearProfile(configDir: settings.services.configDir)
            capture.load(locale)
            statusMessage = fr ? "Référence locale supprimée." : "Local reference deleted."
            onProfileChanged?()
        } catch {
            statusMessage = error.localizedDescription
        }
    }
}
