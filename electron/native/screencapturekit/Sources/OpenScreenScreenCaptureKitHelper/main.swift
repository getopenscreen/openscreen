// JSON line helpers shared by every entry path in this helper.
//
// Everything else that used to live in this file — the Codable request types,
// `HelperError`, the `ScreenCaptureRecorder` class and the `@main` entry point —
// now lives in its own file (ScreenCaptureRecorder.swift, PickerSession.swift,
// SystemAudioTap.swift). Keeping the old copies here declared them twice in the
// same SwiftPM target and failed the build.

import Foundation

func emit(_ fields: [String: Any]) {
	if let data = try? JSONSerialization.data(withJSONObject: fields, options: []),
		let line = String(data: data, encoding: .utf8)
	{
		print(line)
		fflush(stdout)
	}
}

func emitError(code: String, message: String) {
	emit([
		"event": "error",
		"code": code,
		"message": message,
	])
}
