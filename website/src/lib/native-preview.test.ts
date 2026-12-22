import assert from "node:assert/strict";
import { test } from "node:test";

import { NATIVE_PREVIEW_TAG, nativePreviewDownloads, nativePreviewUrl } from "./native-preview.ts";

const repo = "https://github.com/getopenscreen/openscreen";
const name = "OpenScreen-3-Windows-x64.zip";
const url = `${repo}/releases/download/${NATIVE_PREVIEW_TAG}/${name}`;
const asset = { name, browser_download_url: url, state: "uploaded", size: 1024 };
const mk = (fileName: string) => ({
	name: fileName,
	browser_download_url: `${repo}/releases/download/${NATIVE_PREVIEW_TAG}/${fileName}`,
	state: "uploaded",
	size: 2048,
});
const release = {
	tag_name: NATIVE_PREVIEW_TAG,
	draft: false,
	prerelease: true,
	published_at: "2026-12-01T10:00:00Z",
	assets: [{ name: `${name}.sha256` }, asset],
};

test("the public native preview resolves to its exact Windows x64 ZIP", () => {
	assert.equal(NATIVE_PREVIEW_TAG, "0.0.0-native.3.0.0.rc.2");
	assert.equal(nativePreviewUrl(release, repo), url);
});

test("nativePreviewDownloads resolves all three platforms when uploaded", () => {
	const full = {
		...release,
		assets: [
			asset,
			mk("Openscreen.Setup.3.0.0-rc.2-x64.exe"),
			mk("OpenScreen-macOS-native.dmg"),
			mk("OpenScreen-Linux-3.0.0-rc.2-x86_64.AppImage"),
			mk("OpenScreen-Linux-3.0.0-rc.2-amd64.deb"),
			mk("openscreen-linux-native-3.0.0-rc.2-x86_64.tar.gz"),
		],
	};
	const dl = nativePreviewDownloads(full, repo);
	assert.ok(dl);
	assert.equal(dl.windowsZip, url);
	assert.ok(dl.windowsInstaller?.endsWith("Openscreen.Setup.3.0.0-rc.2-x64.exe"));
	assert.ok(dl.macosDmg?.endsWith("OpenScreen-macOS-native.dmg"));
	assert.ok(dl.linuxAppImage?.endsWith("OpenScreen-Linux-3.0.0-rc.2-x86_64.AppImage"));
	assert.ok(dl.linuxDeb?.endsWith("OpenScreen-Linux-3.0.0-rc.2-amd64.deb"));
	assert.ok(dl.linuxTar?.endsWith("openscreen-linux-native-3.0.0-rc.2-x86_64.tar.gz"));
	assert.equal(dl.releaseUrl, `${repo}/releases/tag/${NATIVE_PREVIEW_TAG}`);
});

test("no preview link for drafts, stable releases, other tags or missing data", () => {
	for (const unavailable of [
		null,
		{ message: "Not Found" },
		{ ...release, draft: true },
		{ ...release, published_at: null },
		{ ...release, prerelease: false },
		{ ...release, tag_name: "v2.1.0" },
		{ ...release, tag_name: "0.0.0-native.3.0.0.rc.1" },
		{ ...release, assets: null },
	]) {
		assert.equal(nativePreviewUrl(unavailable, repo), null);
	}
});

test("a missing, incomplete, misnamed or redirected ZIP keeps the demo-only page", () => {
	for (const missing of [
		null,
		{ ...asset, state: "starter" },
		{ ...asset, size: 0 },
		{ ...asset, name: "OpenScreen-3-Windows-arm64.zip" },
		{ ...asset, browser_download_url: "https://example.test/other.zip" },
	]) {
		assert.equal(nativePreviewUrl({ ...release, assets: [missing] }, repo), null);
	}
});
