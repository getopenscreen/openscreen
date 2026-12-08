// Ensures `resources/oneocr-runtime/` holds the Snipping Tool OCR runtime
// (oneocr.dll, oneocr.onemodel, onnxruntime.dll, libpng16.dll, zlib1.dll)
// before packaging. INTERNAL BUILDS ONLY: these are Microsoft binaries —
// the repo is private and installers must never leave the internal channel.
//
// Staging sources, in order:
//   1. Files already present (idempotent no-op)
//   2. OPENSCREEN_ONEOCR_RUNTIME_SRC directory
//   3. The locally installed Snipping Tool (Microsoft.ScreenSketch), located
//      via PowerShell — every Windows 11 build machine has it.

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUT = path.join(ROOT, "resources", "oneocr-runtime");
const FILES = ["oneocr.dll", "oneocr.onemodel", "onnxruntime.dll", "libpng16.dll", "zlib1.dll"];

function run(command, args) {
	return execFileSync(command, args, { encoding: "utf8", windowsHide: true, timeout: 60_000 });
}

function snippingToolLocation() {
	try {
		const out = run("powershell.exe", [
			"-NoProfile",
			"-NonInteractive",
			"-Command",
			"(Get-AppxPackage -Name Microsoft.ScreenSketch).InstallLocation",
		]);
		const location = out.trim().split(/\r?\n/).filter(Boolean).pop();
		if (location && fs.existsSync(path.join(location, "SnippingTool", "oneocr.dll"))) {
			return path.join(location, "SnippingTool");
		}
	} catch {
		// Fall through to the error below.
	}
	return null;
}

function stageFrom(sourceDir) {
	for (const file of FILES) {
		const source = path.join(sourceDir, file);
		const destination = path.join(OUT, file);
		if (fs.existsSync(destination) && fs.statSync(destination).size > 0) continue;
		if (!fs.existsSync(source)) {
			throw new Error(`Missing ${file} in ${sourceDir}`);
		}
		fs.copyFileSync(source, destination);
	}
}

fs.mkdirSync(OUT, { recursive: true });

const alreadyStaged = FILES.every((file) => {
	const p = path.join(OUT, file);
	return fs.existsSync(p) && fs.statSync(p).size > 0;
});
if (alreadyStaged) {
	console.log(`oneocr runtime already staged in ${path.relative(ROOT, OUT)}/`);
	process.exit(0);
}

const sources = [];
if (process.env.OPENSCREEN_ONEOCR_RUNTIME_SRC) {
	sources.push(process.env.OPENSCREEN_ONEOCR_RUNTIME_SRC);
}
const localSnippingTool = snippingToolLocation();
if (localSnippingTool) {
	sources.push(localSnippingTool);
}

for (const source of sources) {
	try {
		stageFrom(source);
		console.log(`oneocr runtime staged from: ${source}`);
		process.exit(0);
	} catch (error) {
		console.warn(`source failed (${source}): ${error.message}`);
	}
}

console.error(
	`Could not stage the oneocr runtime. Install Snipping Tool (Microsoft.ScreenSketch) ` +
		`or set OPENSCREEN_ONEOCR_RUNTIME_SRC to a directory containing: ${FILES.join(", ")}`,
);
process.exit(1);
