import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { checkLatestRelease } from "../electron/update-checker.ts";
import {
	previewIdentity,
	previewInputs,
	smokeEnvironment,
	verifyExtraction,
} from "./package-windows-preview.mjs";
import { completeCrateLicenses, sha256 } from "./windows-preview/licenses.mjs";

describe("portable OpenScreen 3 preview", () => {
	it("pins the download name and keeps test builds outside the release channel", () => {
		const version = "3.0.0-preview.1";
		expect(previewIdentity(version, false)).toEqual({
			archive: "OpenScreen-3-Windows-x64.zip",
			tag: "0.0.0-native.3.0.0.preview.1",
			testOnly: false,
			version,
		});
		expect(previewIdentity(version, true)).toMatchObject({
			tag: null,
			archive: "OpenScreen-3-Windows-x64.TEST-ONLY.zip",
		});
		expect(previewIdentity("3.0.0-rc.1", false).tag).toBe("0.0.0-native.3.0.0.rc.1");
		for (const bad of ["2.5.0", "3.0.0", "3.0.0-rc.0", "v3.0.0-preview.1", "3.0.0-preview.0"]) {
			expect(() => previewIdentity(bad, false)).toThrow("preview version");
		}
	});

	it("leaves the next Electron RC discoverable even when the preview was published last", async () => {
		const { tag } = previewIdentity("3.0.0-preview.1", false);
		expect(tag).not.toMatch(/^v/);
		const releases = [tag, "v2.5.0-rc.2"].map((name) => ({
			tag_name: name,
			html_url: `https://github.com/getopenscreen/openscreen/releases/tag/${name}`,
			prerelease: true,
			draft: false,
		}));
		const result = await checkLatestRelease({
			currentVersion: "2.5.0-rc.1",
			fetchLatest: async () => ({ ok: true, status: 200, json: async () => releases }),
		});
		expect(result.latestVersion).toBe("2.5.0-rc.2");
	});

	it("allows only desktop runtime inputs and the assets used outside a checkout", () => {
		const inputs = previewInputs("build.exe", "speech");
		const names = [...inputs.keys()];
		expect(inputs.get("openscreen-win.exe")).toBe("build.exe");
		expect(inputs.get("whisper-stt-server.exe")).toBe(
			path.join("speech", "whisper-stt-server.exe"),
		);
		expect(inputs.get("vulkan-1.dll")).toBe(path.join("speech", "vulkan-1.dll"));
		expect(inputs.get("VulkanRT-License.txt")).toBe(path.join("speech", "VulkanRT-License.txt"));
		expect(names.filter((name) => name.startsWith("locales/"))).toHaveLength(18 * 7);
		expect(names.filter((name) => name.endsWith(".ttf"))).toHaveLength(12);
		expect(names.filter((name) => name.endsWith("-OFL.txt"))).toHaveLength(7);
		expect(names.filter((name) => name.startsWith("public/cursors/"))).toHaveLength(29);
		expect(names).toContain("public/cursors/touch/disk.png");
		expect(names.filter((name) => name.startsWith("public/wallpapers/"))).toHaveLength(36);
		expect(names.filter((name) => name.endsWith(".exe")).sort()).toEqual([
			"cursor-sampler.exe",
			"ffmpeg-shared.exe",
			"openscreen-cli.exe",
			"openscreen-mcp.exe",
			"openscreen-win.exe",
			"wgc-capture.exe",
			"whisper-stt-server.exe",
		]);
		expect(names).toContain("public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx");
		expect(names).toContain(
			"public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx",
		);
		expect(names).toContain("public/sounds/click-down.wav");
		expect(names).toContain("public/sounds/click-up.wav");
		for (const [name, source] of inputs) {
			expect(name).not.toMatch(/(^\.|\\|:|\.\.|\.(?:pdb|bin|log|mp4|openscreen|node)$)/);
			if (name === "VulkanRT-License.txt") continue;
			if (name.includes("/") || !/\.(exe|dll)$/.test(name)) {
				expect(fs.existsSync(source), name).toBe(true);
			}
		}
	});

	it("checks both payload hashes and the exact file count on extraction", () => {
		const temp = fs.realpathSync(os.tmpdir());
		const folder = fs.mkdtempSync(path.join(temp, "openscreen-preview-test-"));
		const expected = [{ name: "app.exe", sha256: sha256("expected") }];
		try {
			expect(() => verifyExtraction(folder, expected)).toThrow("Unexpected ZIP contents");
			fs.writeFileSync(path.join(folder, "app.exe"), "changed");
			expect(() => verifyExtraction(folder, expected)).toThrow("SHA-256 mismatch");
			fs.writeFileSync(path.join(folder, "app.exe"), "expected");
			verifyExtraction(folder, expected);
			fs.writeFileSync(path.join(folder, ".env"), "private");
			expect(() => verifyExtraction(folder, expected)).toThrow("Unexpected ZIP contents");
		} finally {
			if (fs.realpathSync(folder) === folder && path.dirname(folder) === temp) {
				fs.rmSync(folder, { recursive: true, force: true });
			}
		}
	});

	it("uses an isolated Windows profile and no inherited developer tools or credentials", () => {
		const env = smokeEnvironment("private", "C:\\Windows");
		expect(env.PATH).toBe("C:\\Windows\\System32;C:\\Windows");
		for (const key of ["APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME", "TEMP", "TMP"]) {
			expect(env[key]).toBe("private");
		}
		expect(Object.keys(env)).not.toContain("FAL_KEY");
		expect(Object.keys(env)).not.toContain("OPENSCREEN_WHISPER_MODEL");
	});

	it("fills missing licence texts only when a corresponding licence is available", () => {
		const missing = { label: "missing 1.0.0 (MIT)", texts: [] };
		expect(() => completeCrateLicenses([missing], {})).toThrow(missing.label);
		const apache = { label: "shared 2.0.0 (MIT OR Apache-2.0)", texts: [] };
		completeCrateLicenses([missing, apache], {
			[missing.label]: "MIT licence and notice",
			"MediaPipe (Apache-2.0)": "Apache licence",
		});
		expect(missing.texts).toEqual(["MIT licence and notice"]);
		expect(apache.texts).toEqual(["Apache licence"]);
	});
});
