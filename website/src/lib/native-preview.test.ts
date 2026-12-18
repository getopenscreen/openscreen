import assert from "node:assert/strict";
import { test } from "node:test";

import { NATIVE_PREVIEW_TAG, nativePreviewUrl } from "./native-preview.ts";

const repo = "https://github.com/getopenscreen/openscreen";
const name = "OpenScreen-3-Windows-x64.zip";
const url = `${repo}/releases/download/${NATIVE_PREVIEW_TAG}/${name}`;
const asset = { name, browser_download_url: url, state: "uploaded", size: 1024 };
const release = {
	tag_name: NATIVE_PREVIEW_TAG,
	draft: false,
	prerelease: true,
	published_at: "2026-12-01T10:00:00Z",
	assets: [{ name: `${name}.sha256` }, asset],
};

test("the public native preview resolves to its exact Windows x64 ZIP", () => {
	assert.equal(NATIVE_PREVIEW_TAG, "0.0.0-native.3.0.0.rc.1");
	assert.equal(nativePreviewUrl(release, repo), url);
});

test("no preview link for drafts, stable releases, other tags or missing data", () => {
	for (const unavailable of [
		null,
		{ message: "Not Found" },
		{ ...release, draft: true },
		{ ...release, published_at: null },
		{ ...release, prerelease: false },
		{ ...release, tag_name: "v2.1.0" },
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
