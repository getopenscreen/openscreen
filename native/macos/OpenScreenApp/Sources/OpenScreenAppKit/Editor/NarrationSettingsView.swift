import AVFoundation
import Foundation
import OpenScreenCoreBridge
import SwiftUI

/// The reference is local. Saving it and recording it never call a provider.
@MainActor
private final class PresenterCapture: NSObject, ObservableObject, AVCaptureFileOutputRecordingDelegate {
    @Published var preview: AVCaptureSession?
    @Published var countdown: Int?
    @Published var working = false
    @Published var message: String?
    @Published var profile: NativePresenter?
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

struct NarrationSettingsView: View {
    @ObservedObject var settings: SettingsViewModel
    let locale: String
    var showKeyField: Bool = true
    @StateObject private var capture = PresenterCapture()
    @StateObject private var devices = WebcamCaptureManager()
    @State private var key = ""
    @State private var saved = false
    @State private var expanded = false

    private var fr: Bool { locale.hasPrefix("fr") }
    private var account: String { OpenScreenSecretAccounts.llmProvider("fal") }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if showKeyField {
                Label(fr ? "Voix et synchronisation labiale" : "Voice & lip-sync", systemImage: "waveform")
                    .font(.system(size: 14, weight: .semibold))
                HStack {
                    SecureField(saved ? (fr ? "Clé fal.ai enregistrée" : "fal.ai key stored") :
                                    (fr ? "Clé API fal.ai" : "fal.ai API key"), text: $key)
                    Button(fr ? "Enregistrer" : "Save") {
                        do {
                            try settings.secretStore.setSecret(account: account, value: key.trimmingCharacters(in: .whitespacesAndNewlines))
                            key = ""
                            saved = true
                        } catch { settings.statusBanner = error.localizedDescription }
                    }.disabled(key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    if saved {
                        Button(fr ? "Retirer" : "Remove") {
                            do {
                                try settings.secretStore.deleteSecret(account: account)
                                saved = false
                            } catch { settings.statusBanner = error.localizedDescription }
                        }
                    }
                }
            }
            DisclosureGroup(isExpanded: $expanded) {
                VStack(alignment: .leading, spacing: 10) {
                    if let profile = capture.profile {
                        Text(profile.instruction).font(.caption)
                        Text(profile.script).font(.system(size: 15, weight: .medium)).fixedSize(horizontal: false, vertical: true)
                    }
                    Picker(fr ? "Caméra" : "Camera", selection: $devices.selectedCameraId) {
                        ForEach(devices.cameras, id: \.id) { device in
                            Text(device.name).tag(Optional(device.id))
                        }
                    }.disabled(capture.working)
                    Picker(fr ? "Micro" : "Microphone", selection: $devices.selectedMicrophoneId) {
                        ForEach(devices.microphones, id: \.id) { device in
                            Text(device.name).tag(Optional(device.id))
                        }
                    }.disabled(capture.working)
                    if let session = capture.preview {
                        CameraPreviewLayerView(session: session).frame(height: 154).clipShape(RoundedRectangle(cornerRadius: 9))
                    }
                    HStack {
                        if let left = capture.countdown {
                            Text("\(left) s").monospacedDigit()
                            Button(fr ? "Annuler" : "Cancel") { capture.cancel() }
                        } else if capture.working {
                            ProgressView().controlSize(.small)
                        } else {
                            Button(fr ? "Enregistrer 10 s" : "Record 10 s") {
                                capture.capture(camera: devices.selectedCameraId, mic: devices.selectedMicrophoneId)
                            }
                        }
                        if let message = capture.message { Text(message).font(.caption) }
                    }
                }.padding(.top, 8)
            } label: {
                Label(capture.profile?.ready == true ? (fr ? "Mon avatar est prêt" : "My avatar is ready") :
                        (fr ? "Créer ma référence caméra et voix" : "Record my camera and voice reference"),
                      systemImage: "video")
            }
        }
        .onAppear {
            capture.load(locale)
            saved = (try? settings.secretStore.getSecret(account: account))?.isEmpty == false
        }
        .onDisappear { capture.cancel() }
    }
}
