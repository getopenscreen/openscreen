// Generate the unified OpenScreen V3 self-updater manifest (`latest-v3.json`)
// from built release artifacts. Used by `.github/workflows/release-native.yml`
// and local loopback updater tests.
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";

function sha256File(filePath) {
	const hash = crypto.createHash("sha256");
	const fd = fs.openSync(filePath, "r");
	try {
		const buf = Buffer.alloc(64 * 1024);
		while (true) {
			const n = fs.readSync(fd, buf, 0, buf.length, null);
			if (n === 0) break;
			hash.update(buf.subarray(0, n));
		}
	} finally {
		fs.closeSync(fd);
	}
	return hash.digest("hex");
}

function classifyArtifactTarget(fileName) {
	const lower = fileName.toLowerCase();
	if (lower.endsWith(".exe") && lower.includes("setup")) {
		if (lower.includes("arm64")) return "windows-arm64-nsis";
		return "windows-x64-nsis";
	}
	if (lower.endsWith(".zip") && (lower.includes("macos") || lower.includes("mac-"))) {
		if (lower.includes("x64") || lower.includes("intel") || lower.includes("x86_64")) {
			return "macos-x64-zip";
		}
		return "macos-arm64-zip";
	}
	if (lower.endsWith(".appimage")) {
		if (lower.includes("arm64") || lower.includes("aarch64")) return "linux-arm64-appimage";
		return "linux-x64-appimage";
	}
	return null;
}

function main() {
	const { values } = parseArgs({
		options: {
			dir: { type: "string" },
			version: { type: "string" },
			"tag-name": { type: "string" },
			"base-url": { type: "string" },
			"release-url": { type: "string" },
			out: { type: "string" },
		},
	});

	if (!values.dir || !values.version || !values["base-url"]) {
		throw new Error(
			"Usage: node scripts/generate-v3-update-manifest.mjs --dir <artifacts> --version <ver> --base-url <url> [--tag-name <tag>] [--release-url <url>] [--out <path>]",
		);
	}

	const dir = path.resolve(values.dir);
	const version = values.version.replace(/^v/i, "");
	const tagName = values["tag-name"] || `v${version}`;
	const baseUrl = values["base-url"].replace(/\/+$/, "");
	const releaseUrl =
		values["release-url"] ||
		`https://github.com/getopenscreen/openscreen/releases/tag/${tagName}`;

	const targets = {};
	for (const entry of fs.readdirSync(dir)) {
		const full = path.join(dir, entry);
		if (!fs.statSync(full).isFile()) continue;
		const key = classifyArtifactTarget(entry);
		if (!key) continue;
		targets[key] = {
			url: `${baseUrl}/${encodeURIComponent(entry)}`,
			sha256: sha256File(full),
			size: fs.statSync(full).size,
			fileName: entry,
		};
	}

	const manifest = {
		schemaVersion: 1,
		version,
		tagName,
		releaseUrl,
		publishedAt: new Date().toISOString(),
		targets,
	};

	const outPath = path.resolve(values.out || path.join(dir, "latest-v3.json"));
	fs.writeFileSync(outPath, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");
	console.log(
		`Wrote ${outPath} (version=${version}, targets=[${Object.keys(targets).join(", ")}])`,
	);
}

main();
