// Build the native Windows V3 NSIS installer (`Openscreen.Setup.<version>-x64.exe`)
// from an already-validated staged directory or portable ZIP, plus its `.sha256`.
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { parseArgs } from "node:util";

const ROOT = path.resolve(import.meta.dirname, "..");

function findMakensis() {
	const candidates = [
		process.env.MAKENSIS,
		"makensis.exe",
		"makensis",
		"C:\\Program Files (x86)\\NSIS\\makensis.exe",
		"C:\\Program Files\\NSIS\\makensis.exe",
	].filter(Boolean);
	for (const bin of candidates) {
		try {
			execFileSync(bin, ["/VERSION"], { stdio: "pipe", windowsHide: true });
			return bin;
		} catch {
			// try next
		}
	}
	throw new Error(
		"makensis not found. Install NSIS (or set MAKENSIS) before building the Windows installer.",
	);
}

function readWorkspaceVersion() {
	const toml = fs.readFileSync(path.join(ROOT, "crates/Cargo.toml"), "utf8");
	const m = toml.match(/^version\s*=\s*"([^"]+)"/m);
	if (!m) throw new Error("Could not read workspace version from crates/Cargo.toml");
	return m[1];
}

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

function main() {
	const { values } = parseArgs({
		options: {
			"stage-dir": { type: "string" },
			zip: { type: "string" },
			output: { type: "string", default: path.join(ROOT, "release/native-windows") },
			version: { type: "string" },
			arch: { type: "string", default: "x64" },
		},
	});

	const version = values.version || readWorkspaceVersion();
	const arch = values.arch || "x64";
	const outDir = path.resolve(values.output);
	fs.mkdirSync(outDir, { recursive: true });

	let stageDir = values["stage-dir"] ? path.resolve(values["stage-dir"]) : null;
	let tempExtract = null;

	try {
		if (!stageDir) {
			const zipPath = values.zip
				? path.resolve(values.zip)
				: fs
						.readdirSync(outDir)
						.filter((f) => f.endsWith(".zip"))
						.map((f) => path.join(outDir, f))[0];
			if (!zipPath || !fs.existsSync(zipPath)) {
				throw new Error("Provide --stage-dir <dir> or --zip <archive.zip>");
			}
			tempExtract = fs.mkdtempSync(path.join(os.tmpdir(), "openscreen-nsis-stage-"));
			execFileSync(
				"powershell",
				[
					"-NoProfile",
					"-Command",
					`Expand-Archive -LiteralPath '${zipPath.replace(/'/g, "''")}' -DestinationPath '${tempExtract.replace(/'/g, "''")}' -Force`,
				],
				{ stdio: "inherit", windowsHide: true },
			);
			stageDir = tempExtract;
		}

		if (!fs.existsSync(path.join(stageDir, "openscreen-win.exe"))) {
			throw new Error(`Stage directory missing openscreen-win.exe: ${stageDir}`);
		}

		const makensis = findMakensis();
		const outName = `Openscreen.Setup.${version}-${arch}.exe`;
		const outFile = path.join(outDir, outName);
		const nsiPath = path.join(ROOT, "scripts/windows-preview/installer.nsi");
		const iconPath = path.join(ROOT, "icons/icons/win/icon.ico");

		execFileSync(
			makensis,
			[
				"/V2",
				`/DAPP_VERSION=${version}`,
				`/DSTAGE_DIR=${stageDir}`,
				`/DOUT_FILE=${outFile}`,
				`/DICON_FILE=${iconPath}`,
				nsiPath,
			],
			{ stdio: "inherit", windowsHide: true },
		);

		const digest = sha256File(outFile);
		const size = fs.statSync(outFile).size;
		fs.writeFileSync(`${outFile}.sha256`, `${digest}  ${outName}\n`, "utf8");
		console.log(`Built ${outName} (${size} bytes, sha256=${digest})`);
	} finally {
		if (tempExtract) {
			fs.rmSync(tempExtract, { recursive: true, force: true });
		}
	}
}

main();
