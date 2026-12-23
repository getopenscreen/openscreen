/**
 * Shape of the build-time release data, shared between the config that
 * resolves it (docusaurus.config.ts) and the pages that render it, which read
 * it back off siteConfig.customFields.
 */

export type ReleaseAsset = {
	name: string;
	url: string;
	size: number;
};

/** null whenever the build-time lookup failed; callers must handle it. */
export type LatestRelease = {
	tag: string;
	/** Pre-formatted at build time in the build's locale, e.g. "19 July 2026".
	 *  Empty if unknown. */
	published: string;
	/** The same date as YYYY-MM-DD, for structured data. Empty if unknown. */
	publishedIso: string;
	assets: ReleaseAsset[];
} | null;

/** One interface language of that release: its BCP 47 code in the app, and the
 *  name the app's language picker shows for it. */
export type AppLanguage = { lang: string; name: string };

/**
 * Asset filenames carry the version, so these match on the stable parts only —
 * platform, arch, and extension — and keep working across releases without a
 * config change.
 *
 * The .dmg names changed under these patterns once already: 1.7.0 shipped
 * Openscreen-Mac-arm64-1.7.0.dmg, 1.11.0 ships Openscreen-macOS-Apple-Silicon-
 * 1.11.0.dmg and Openscreen-macOS-Intel-1.11.0.dmg, and the old arm64/x64-only
 * patterns matched neither, so both macOS buttons fell back to the releases
 * list without anyone noticing. Both spellings are accepted, and
 * docusaurus.config.ts now fails the build when a kind matches nothing.
 */
export const ASSET_PATTERNS = {
	macArm: /mac.*(arm64|apple-silicon|native).*\.dmg$/i,
	macIntel: /mac.*(x64|intel).*\.dmg$/i,
	// Never offer an ARM installer on x64.
	windows: /^(?!.*arm64).*\.exe$/i,
	windowsArm: /arm64\.exe$/i,
	deb: /\.deb$/i,
	rpm: /\.rpm$/i,
	pacman: /\.pacman$/i,
	appImage: /\.AppImage$/i,
	macZip: /macos.*arm64.*\.zip$/i,
	windowsZip: /windows.*x64.*\.zip$/i,
	linuxTar: /linux.*x86_64.*\.tar\.gz$/i,
} as const;

export type AssetKind = keyof typeof ASSET_PATTERNS;

export function findAsset(release: LatestRelease, kind: AssetKind): ReleaseAsset | null {
	return release?.assets.find((a) => ASSET_PATTERNS[kind].test(a.name)) ?? null;
}

// Native installers ship alongside portable archives. Keep the existing package
// checks for releases built with the previous packager until the public tag changes.
export const LEGACY_INSTALLERS = [
	"macArm",
	"macIntel",
	"windows",
	"windowsArm",
	"deb",
	"rpm",
	"pacman",
	"appImage",
] as const;
const NATIVE_INSTALLERS = ["macArm", "windows", "deb", "appImage"] as const;

export function hasNativePackages(release: LatestRelease): boolean {
	if (!release) return false;
	const major = Number(release.tag.match(/^v?(\d+)\./)?.[1]);
	return major >= 3 || release.assets.some(({ name }) => name === "latest-v3.json");
}

export function missingInstallers(release: NonNullable<LatestRelease>): AssetKind[] {
	const kinds = hasNativePackages(release) ? NATIVE_INSTALLERS : LEGACY_INSTALLERS;
	return kinds.filter((kind) => !findAsset(release, kind));
}
