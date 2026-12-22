// The low SemVer tag keeps the native ZIP out of the Electron update channel.
// Only the RC number appears on the page.
export const NATIVE_PREVIEW_NUMBER = 3;
export const NATIVE_PREVIEW_TAG = `0.0.0-native.3.0.0.rc.${NATIVE_PREVIEW_NUMBER}`;
const WINDOWS_ZIP = "OpenScreen-3-Windows-x64.zip";
const MACOS_DMG = "OpenScreen-macOS-native.dmg";

export type NativePreviewDownloads = {
	windowsZip: string | null;
	windowsInstaller: string | null;
	macosDmg: string | null;
	linuxAppImage: string | null;
	linuxDeb: string | null;
	linuxTar: string | null;
	releaseUrl: string;
};

type ReleaseAsset = {
	name?: unknown;
	state?: unknown;
	size?: unknown;
	browser_download_url?: unknown;
};

function uploadedAssetUrl(
	assets: ReleaseAsset[],
	repoUrl: string,
	matches: (name: string) => boolean,
): string | null {
	const prefix = `${repoUrl}/releases/download/${NATIVE_PREVIEW_TAG}/`;
	for (const asset of assets) {
		if (
			typeof asset?.name !== "string" ||
			!matches(asset.name) ||
			asset.state !== "uploaded" ||
			typeof asset.size !== "number" ||
			asset.size <= 0 ||
			typeof asset.browser_download_url !== "string"
		) {
			continue;
		}
		if (asset.browser_download_url === `${prefix}${asset.name}`) {
			return asset.browser_download_url;
		}
	}
	return null;
}

/** CI can see draft releases. Only link exact public, fully uploaded assets for all 3 OSes. */
export function nativePreviewDownloads(
	release: unknown,
	repoUrl: string,
): NativePreviewDownloads | null {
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
	const assets = data.assets as ReleaseAsset[];
	const downloads: NativePreviewDownloads = {
		windowsZip: uploadedAssetUrl(assets, repoUrl, (n) => n === WINDOWS_ZIP),
		windowsInstaller: uploadedAssetUrl(
			assets,
			repoUrl,
			(n) => n.toLowerCase().endsWith(".exe") && n.toLowerCase().includes("setup"),
		),
		macosDmg: uploadedAssetUrl(assets, repoUrl, (n) => n === MACOS_DMG),
		linuxAppImage: uploadedAssetUrl(assets, repoUrl, (n) => n.toLowerCase().endsWith(".appimage")),
		linuxDeb: uploadedAssetUrl(assets, repoUrl, (n) => n.toLowerCase().endsWith(".deb")),
		linuxTar: uploadedAssetUrl(assets, repoUrl, (n) => n.toLowerCase().endsWith(".tar.gz")),
		releaseUrl: `${repoUrl}/releases/tag/${NATIVE_PREVIEW_TAG}`,
	};
	const hasAny = Boolean(
		downloads.windowsZip ||
			downloads.windowsInstaller ||
			downloads.macosDmg ||
			downloads.linuxAppImage ||
			downloads.linuxDeb ||
			downloads.linuxTar,
	);
	return hasAny ? downloads : null;
}

/** CI can see draft releases. Only link the exact public, fully uploaded build. */
export function nativePreviewUrl(release: unknown, repoUrl: string): string | null {
	return nativePreviewDownloads(release, repoUrl)?.windowsZip ?? null;
}
