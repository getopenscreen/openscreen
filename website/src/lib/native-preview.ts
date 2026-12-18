// The low SemVer tag keeps the native ZIP out of the Electron update channel.
// Only the RC number appears on the page.
export const NATIVE_PREVIEW_NUMBER = 1;
export const NATIVE_PREVIEW_TAG = `0.0.0-native.3.0.0.rc.${NATIVE_PREVIEW_NUMBER}`;
const WINDOWS_ZIP = "OpenScreen-3-Windows-x64.zip";

/** CI can see draft releases. Only link the exact public, fully uploaded build. */
export function nativePreviewUrl(release: unknown, repoUrl: string): string | null {
	if (!release || typeof release !== "object") return null;
	const data = release as Record<string, unknown>;
	if (
		data.tag_name !== NATIVE_PREVIEW_TAG ||
		data.draft !== false ||
		data.prerelease !== true ||
		!data.published_at ||
		!Array.isArray(data.assets)
	) {
		return null;
	}

	const expected = `${repoUrl}/releases/download/${NATIVE_PREVIEW_TAG}/${WINDOWS_ZIP}`;
	const uploaded = data.assets.some(
		(asset) =>
			asset?.name === WINDOWS_ZIP &&
			asset.state === "uploaded" &&
			asset.size > 0 &&
			asset.browser_download_url === expected,
	);
	return uploaded ? expected : null;
}
